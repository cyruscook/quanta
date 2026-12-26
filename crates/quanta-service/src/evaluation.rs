use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
    sync::Arc,
    time::Instant,
};

use quanta_core::{
    Error, Frame, InputDomain, MAX_IMAGE_PIXELS, Mask, MaskKind, Recipe, Result, digest_json,
    operation_masks, pixel_count,
};
use quanta_io::{DecodedImage, DecodedPixels, PreparedExport};
use quanta_render::output_working_bytes;
use quanta_render::{
    CheckpointCache, CompiledRender, MaskResources, MeasureSpec, MeasureStage, Measurement,
    OutputProfile, REMOVE_FIXED_SCRATCH_BYTES, REMOVE_SCRATCH_BYTES_PER_PIXEL,
    REPAIR_SCRATCH_BYTES_PER_PIXEL, RasterCoverage, RasterSource, RenderSpec, Rendered,
    SourceTraversal, TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL, blur_scratch_bytes, compile,
    measure_observation, output_dimensions, render_reference, write_packed_pixels,
};
use quanta_store::{Manifest, Store};

use crate::{
    CompareMode, ExplainResult, Service,
    action_cache::{DiskCache, Memo, Mode, memory_budget, working_budget},
    artifacts,
    schedule::{Budget, Cancellation, Reservation},
    source_profile_digests, trace,
};

pub(crate) const MAX_ENCODED_CACHE_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PERSISTENT_RASTER_BYTES: u64 = 64 * 1024 * 1024;

pub(crate) struct Engine {
    pub mode: Mode,
    pub disk: DiskCache,
    renders: Memo<Rendered>,
    decodes: Memo<DecodedImage>,
    pub encoded: Memo<Vec<u8>>,
    pub exports: Memo<PreparedExport>,
    measurements: Memo<Vec<u8>>,
    checkpoints: CheckpointCache,
    budget: Budget,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Engine")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Engine {
    pub(crate) fn new(retain_checkpoints: bool) -> Self {
        let mode = Mode::from_env();
        let budget = if mode.memory_enabled() {
            memory_budget()
        } else {
            0
        };
        Self {
            mode,
            disk: DiskCache::from_env(mode),
            renders: Memo::new(budget.saturating_mul(5) / 16),
            decodes: Memo::new(budget / 4),
            encoded: Memo::new(budget / 32),
            exports: Memo::new(budget / 16),
            measurements: Memo::new(budget / 32),
            checkpoints: CheckpointCache::new(if retain_checkpoints {
                budget.saturating_mul(5) / 16
            } else {
                0
            }),
            budget: Budget::new(working_budget()),
        }
    }
    pub(crate) fn reserve_import(&self, cancellation: &Cancellation) -> Result<Reservation<'_>> {
        self.budget.reserve_import(cancellation)
    }

    pub(crate) fn reserve_model<'a>(
        &'a self,
        bytes: u64,
        cancellation: &Cancellation,
    ) -> Result<Reservation<'a>> {
        self.budget.reserve(bytes, cancellation)
    }

    pub(crate) fn decode(
        &self,
        bytes: &[u8],
        digest: &str,
        plane: Option<u32>,
        interpretation: Option<&str>,
    ) -> Result<Arc<DecodedImage>> {
        let key = digest_json(&(
            "native-decode-v1",
            digest,
            plane.unwrap_or_default(),
            interpretation,
        ));
        self.decodes.get_or_compute(
            &key,
            || {
                let start = Instant::now();
                let decoded = quanta_io::decode(bytes, plane, interpretation);
                trace::record(|trace| {
                    trace.decodes += 1;
                    trace.decode_us += trace::micros(start.elapsed());
                });
                decoded
            },
            |decoded| {
                4096 + match &decoded.pixels {
                    DecodedPixels::Raster(pixels) => pixels.capacity() * size_of::<[f32; 4]>(),
                    DecodedPixels::Raw(raw) => raw.samples.capacity() * size_of::<u16>(),
                }
            },
        )
    }
}

struct VerifiedRasters<'a> {
    coverage: BTreeMap<String, Vec<u8>>,
    manifest: &'a Manifest,
}

impl RasterSource for VerifiedRasters<'_> {
    fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>> {
        self.coverage
            .get(digest)
            .map(|bytes| RasterCoverage::Bytes(bytes))
    }

    fn adaptive_grade_lut(&self, digest: &str) -> Option<&[u8]> {
        self.manifest.grade_lut(digest)
    }
}

pub(crate) struct Evaluation<'a> {
    service: &'a Service,
    manifest: &'a Manifest,
    rasters: VerifiedRasters<'a>,
    recipes: BTreeMap<String, Recipe>,
    source: Vec<u8>,
    decoded: OnceCell<Result<Arc<DecodedImage>>>,
    disk_safe: bool,
    _working: Reservation<'a>,
}

pub(crate) enum Work<'a> {
    Render {
        preview: bool,
    },
    Measure(&'a MeasureSpec),
    Compare {
        frame: Option<&'a Frame>,
        mode: CompareMode,
    },
    Export,
    Segment,
    InspectDehaze,
}

impl Service {
    pub(crate) fn evaluation<'a>(
        &'a self,
        store: &'a Store,
        manifest: &'a Manifest,
        revisions: &[&str],
        settings: &RenderSpec,
        extra_mask: Option<&str>,
    ) -> Result<Evaluation<'a>> {
        self.evaluation_for(
            store,
            manifest,
            revisions,
            settings,
            extra_mask,
            Work::Segment,
        )
    }

    pub(crate) fn evaluation_for<'a>(
        &'a self,
        store: &'a Store,
        manifest: &'a Manifest,
        revisions: &[&str],
        settings: &RenderSpec,
        extra_mask: Option<&str>,
        work: Work<'_>,
    ) -> Result<Evaluation<'a>> {
        let mut dependencies = Dependencies {
            manifest,
            rasters: BTreeMap::new(),
            retained: BTreeSet::new(),
            luminance_guides: BTreeSet::new(),
            selection_planes: 0,
            selection_scratch_bytes_per_pixel: 0,
            visited_masks: BTreeSet::new(),
            recipes: BTreeMap::new(),
        };
        for revision in revisions {
            dependencies.add_revision(revision, 0)?;
        }
        for mask in [
            settings.overlay.as_deref(),
            settings.coverage.as_deref(),
            extra_mask,
        ]
        .into_iter()
        .flatten()
        {
            dependencies.add_mask(mask, 0)?;
        }

        let encoded_size = store.source_length_from(manifest)?;
        let working = dependencies.estimated_working_bytes(
            revisions,
            settings,
            work,
            encoded_size,
            self.engine.mode,
        )?;
        let permit = self.engine.budget.reserve(working, &self.cancellation)?;
        let mut raster_bytes = BTreeMap::new();
        for (digest, (mask, _)) in dependencies.rasters {
            let bytes = store.read_raster(mask)?;
            trace::record(|trace| trace.blob_bytes += bytes.len() as u64);
            raster_bytes.insert(digest, bytes);
        }
        let start = Instant::now();
        let source = store.read_source_limited_from(manifest, encoded_size)?;
        trace::record(|trace| {
            trace.source_bytes += source.len() as u64;
            trace.source_verify_us += trace::micros(start.elapsed());
        });

        Ok(Evaluation {
            service: self,
            manifest,
            rasters: VerifiedRasters {
                coverage: raster_bytes,
                manifest,
            },
            recipes: dependencies.recipes,
            source,
            decoded: OnceCell::new(),
            disk_safe: self.engine.disk.outside(store.root()),
            _working: permit,
        })
    }
}

impl Evaluation<'_> {
    fn action_key(&self, compiled: &CompiledRender<'_>) -> String {
        digest_json(&(
            "native-render-rgba-v1",
            compiled.action_key(),
            &self.manifest.source.identity,
            &self.manifest.source.interpretation_override,
        ))
    }

    pub(crate) fn explain(
        &self,
        revision: &str,
        settings: &RenderSpec,
        dehaze_node: Option<&str>,
    ) -> Result<ExplainResult> {
        let compiled = compile(
            &self.manifest.revision(revision)?.recipe,
            revision,
            settings,
            self.resources(),
        )?;
        let engine = &self.service.engine;
        let frame = compiled.frame();
        let bytes = u64::from(frame.width) * u64::from(frame.height) * 16;
        Ok(ExplainResult {
            frame: frame.clone(),
            settings: compiled.settings().clone(),
            graph: compiled.graph().clone(),
            physical_plan: compiled.physical_plan(),
            action_key: self.action_key(&compiled),
            memory_cache: engine.mode.memory_enabled(),
            disk_cache: self.disk_safe
                && bytes <= MAX_PERSISTENT_RASTER_BYTES
                && engine.disk.allows(bytes),
            reference_path: engine.mode == Mode::Reference,
            dehaze: dehaze_node
                .map(|node| {
                    compiled.inspect_dehaze(self.decoded()?, node, Some(&engine.checkpoints))
                })
                .transpose()?,
        })
    }

    pub(crate) fn decoded(&self) -> Result<&DecodedImage> {
        let engine = &self.service.engine;
        self.decoded
            .get_or_init(|| {
                let source = &self.manifest.source;
                let identity = &source.identity;
                let decoded = engine.decode(
                    &self.source,
                    &identity.digest,
                    Some(identity.plane),
                    quanta_io::retained_interpretation_override(source),
                )?;
                if decoded.info.interpretation != identity.interpretation
                    || decoded.info.plane != identity.plane
                    || source_profile_digests(&decoded.info).any(|digest| {
                        self.recipes
                            .values()
                            .any(|recipe| !recipe.dependencies.contains(digest))
                    })
                {
                    return Err(Error::new(
                        "decoder_mismatch",
                        "The active decoder does not reproduce the recorded interpretation",
                    )
                    .field("source")
                    .detail("required_decoder", identity.interpretation.decoder.as_str())
                    .detail(
                        "active_decoder",
                        decoded.info.interpretation.decoder.as_str(),
                    ));
                }
                Ok(decoded)
            })
            .as_deref()
            .map_err(Clone::clone)
    }

    pub(crate) fn resources(&self) -> MaskResources<'_> {
        MaskResources {
            masks: &self.manifest.masks,
            rasters: &self.rasters,
            recipes: &self.recipes,
        }
    }

    pub(crate) fn render(&self, revision: &str, settings: &RenderSpec) -> Result<Arc<Rendered>> {
        let engine = &self.service.engine;
        let recipe = &self.manifest.revision(revision)?.recipe;
        if engine.mode == Mode::Reference {
            return self
                .run_render(|| {
                    render_reference(
                        self.decoded()?,
                        recipe,
                        revision,
                        settings,
                        self.resources(),
                    )
                })
                .map(Arc::new);
        }

        let start = Instant::now();
        let compiled = compile(recipe, revision, settings, self.resources())?;
        let action = self.action_key(&compiled);
        let frame = compiled.frame();
        let physical = compiled.physical_plan();
        trace::record(|trace| {
            trace.compile_us += trace::micros(start.elapsed());
            trace.requested_output_pixels += u64::from(frame.width) * u64::from(frame.height);
            trace.planned_output_work_pixels +=
                u64::from(physical.output_work.width) * u64::from(physical.output_work.height);
            match physical.source_traversal {
                SourceTraversal::PointwiseRegionIfBounded => trace.planned_pointwise_regions += 1,
                SourceTraversal::FullGrid => trace.planned_full_grid_roots += 1,
                SourceTraversal::CoverageOnly => {}
            }
        });
        let dimensions = (frame.width, frame.height);
        let bytes = u64::from(dimensions.0) * u64::from(dimensions.1) * 16;
        let disk_eligible = self.disk_safe && bytes <= MAX_PERSISTENT_RASTER_BYTES;
        let rendered = engine.renders.get_or_compute(
            &action,
            || {
                if disk_eligible
                    && let Some((pixels, digest)) =
                        engine.disk.read_verified(&action, bytes, |reader, length| {
                            read_pixels(reader, length, bytes)
                        })
                    && let Ok(rendered) = compiled.restore_verified(pixels, hex::encode(digest))
                {
                    return Ok(rendered);
                }
                let decoded = self.decoded()?;
                let checkpoints = engine.mode.memory_enabled().then_some(&engine.checkpoints);
                let rendered = self.run_render(|| compiled.execute(decoded, checkpoints))?;
                if disk_eligible {
                    engine.disk.write(&action, bytes, |writer| {
                        write_packed_pixels(&rendered.pixels, writer)
                    });
                }
                Ok(rendered)
            },
            |rendered| rendered.pixels.capacity() * size_of::<[f32; 4]>() + 4096,
        )?;
        if &rendered.frame == frame && &rendered.settings == compiled.settings() {
            Ok(rendered)
        } else {
            Ok(Arc::new(Rendered {
                frame: frame.clone(),
                settings: compiled.settings().clone(),
                pixel_digest: rendered.pixel_digest.clone(),
                pixels: rendered.pixels.clone(),
            }))
        }
    }

    pub(crate) fn measure(&self, rendered: &Rendered, spec: &MeasureSpec) -> Result<Measurement> {
        let engine = &self.service.engine;
        let needs_source = spec.mask.is_some() || spec.stage == MeasureStage::Capture;
        let compute = || {
            let start = Instant::now();
            let decoded = needs_source.then(|| self.decoded()).transpose()?;
            let measurement = measure_observation(
                decoded,
                rendered,
                spec,
                self.resources(),
                engine.mode.memory_enabled().then_some(&engine.checkpoints),
            );
            trace::record(|trace| {
                trace.measurements += 1;
                trace.measure_us += trace::micros(start.elapsed());
            });
            measurement
        };
        if needs_source || matches!(engine.mode, Mode::Off | Mode::Reference) {
            return compute();
        }
        let key = digest_json(&(
            "native-measurement-v1",
            &rendered.pixel_digest,
            &rendered.frame,
            &rendered.settings,
            spec,
        ));
        let cached = engine.measurements.get_or_compute(
            &key,
            || {
                if self.disk_safe
                    && let Some(bytes) = engine.disk.read(&key, 512 * 1024, |reader, len| {
                        let bytes = artifacts::read_encoded(reader, len)?;
                        read_measurement(&bytes, rendered, spec)?;
                        Ok(bytes)
                    })
                {
                    return Ok(bytes);
                }
                let result = compute()?;
                let bytes = serde_json::to_vec(&result)
                    .map_err(|error| Error::new("serialization_error", error.to_string()))?;
                if self.disk_safe {
                    engine
                        .disk
                        .write(&key, bytes.len() as u64, |writer| writer.write_all(&bytes));
                }
                Ok(bytes)
            },
            |bytes| bytes.capacity() + 128,
        )?;
        read_measurement(&cached, rendered, spec)
            .map_err(|error| Error::new("render_error", error.to_string()))
    }

    fn run_render(&self, run: impl FnOnce() -> Result<Rendered>) -> Result<Rendered> {
        let checkpoints = &self.service.engine.checkpoints;
        let before = checkpoints.stats();
        let start = Instant::now();
        let result = run();
        let after = checkpoints.stats();
        trace::record(|trace| {
            trace.renders += 1;
            trace.render_us += trace::micros(start.elapsed());
            trace.checkpoint_hits += after.hits.saturating_sub(before.hits);
            trace.checkpoint_misses += after.misses.saturating_sub(before.misses);
        });
        result
    }
}

fn read_measurement(
    bytes: &[u8],
    rendered: &Rendered,
    spec: &MeasureSpec,
) -> io::Result<Measurement> {
    let measurement: Measurement = serde_json::from_slice(bytes)?;
    if measurement.frame != rendered.frame.id
        || measurement.stage != spec.stage
        || measurement.profile != rendered.settings.profile
        || measurement.mask != spec.mask
        || measurement.point != spec.point
        || measurement.channels.iter().any(|channel| {
            channel.histogram.len() != spec.bins as usize
                || channel.percentiles.len() != spec.percentiles.len()
        })
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(measurement)
}

fn read_pixels(reader: &mut dyn Read, length: u64, expected: u64) -> io::Result<Vec<[f32; 4]>> {
    if length != expected || length % 16 != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let count = usize::try_from(length / 16).map_err(|_| io::ErrorKind::InvalidData)?;
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(count)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    let mut buffer = [0u8; 64 * 1024];
    let mut remaining = count;
    while remaining > 0 {
        let size = remaining.min(buffer.len() / 16);
        reader.read_exact(&mut buffer[..size * 16])?;
        for packed in buffer[..size * 16].chunks_exact(16) {
            let pixel = std::array::from_fn(|index| {
                let start = index * 4;
                f32::from_le_bytes(packed[start..start + 4].try_into().unwrap())
            });
            pixels.push(pixel);
        }
        remaining -= size;
    }
    Ok(pixels)
}

struct Dependencies<'a> {
    manifest: &'a Manifest,
    rasters: BTreeMap<String, (&'a Mask, u64)>,
    retained: BTreeSet<String>,
    luminance_guides: BTreeSet<String>,
    selection_planes: u64,
    selection_scratch_bytes_per_pixel: u64,
    visited_masks: BTreeSet<String>,
    recipes: BTreeMap<String, Recipe>,
}

impl Dependencies<'_> {
    fn estimated_working_bytes(
        &self,
        revisions: &[&str],
        settings: &RenderSpec,
        work: Work<'_>,
        encoded_size: u64,
        mode: Mode,
    ) -> Result<u64> {
        let source = &self.manifest.source;
        let interpretation = &source.identity.interpretation;
        let source_pixels = pixel_count(interpretation.width, interpretation.height)? as u64;
        let raw = interpretation.domain == InputDomain::Raw;
        let sensor_pixels = if raw {
            let raw_shape = &source.metadata["raw"];
            let width = raw_shape["width"].as_u64().unwrap_or(0);
            let height = raw_shape["height"].as_u64().unwrap_or(0);
            width
                .saturating_mul(height)
                .clamp(source_pixels, MAX_IMAGE_PIXELS)
        } else {
            source_pixels
        };
        let decoded = sensor_pixels * if raw { 6 } else { 16 };
        let decode_peak = sensor_pixels * if raw { 24 } else { 40 };
        let retained = (source_pixels * 16).saturating_mul(self.retained.len() as u64);
        let scratch = self
            .recipes
            .values()
            .flat_map(|recipe| &recipe.operations)
            .map(|node| match node.kind.as_str() {
                "demosaic" => quanta_render::bayer_scratch_bytes(interpretation.width),
                "highlight_reconstruction" if node.version == 2 => {
                    quanta_render::raw_highlight_scratch_bytes(
                        interpretation.width,
                        interpretation.height,
                    )
                }
                "tone_equalizer" => source_pixels * TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL,
                "dehaze" => quanta_render::dehaze_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "denoise" | "texture" | "local_contrast" => quanta_render::detail_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "blur" => blur_scratch_bytes(node, interpretation.width, interpretation.height),
                "highlight_diffusion" => quanta_render::highlight_diffusion_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "mask_to_alpha" => quanta_render::cutout_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "heal" if node.version == 2 => quanta_render::frequency_heal_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "defringe" | "chroma_moire" => quanta_render::optical_artifact_scratch_bytes(
                    node,
                    interpretation.width,
                    interpretation.height,
                ),
                "clone" | "heal" | "lens_chromatic_aberration" => source_pixels * 16,
                "repair" => source_pixels * REPAIR_SCRATCH_BYTES_PER_PIXEL as u64,
                "remove" => {
                    source_pixels * REMOVE_SCRATCH_BYTES_PER_PIXEL as u64
                        + REMOVE_FIXED_SCRATCH_BYTES as u64
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0);
        let xtrans_scratch = if raw && source.metadata["format"] == "raf" {
            quanta_render::xtrans_scratch_bytes(interpretation.width, interpretation.height)
        } else {
            0
        };
        let selection = (source_pixels * 4)
            .saturating_mul(self.selection_planes + self.luminance_guides.len() as u64);
        let selection_scratch = source_pixels * self.selection_scratch_bytes_per_pixel;
        let develop = if settings.coverage.is_none()
            || !self.retained.is_empty()
            || matches!(work, Work::InspectDehaze)
        {
            (source_pixels * 16)
                .saturating_add(retained)
                .saturating_add(scratch.max(xtrans_scratch))
                .saturating_add(selection_scratch)
        } else {
            selection_scratch
        }
        .saturating_add(selection);
        let mut output_bytes = 0_u64;
        let mut largest_output = 0;
        let mut render_peak = 0;
        for id in revisions {
            let recipe = &self.manifest.revision(id)?.recipe;
            let plan = recipe.resolve_plan()?;
            let (width, height) = output_dimensions(settings, &plan.geometry)?;
            let full = pixel_count(width, height)? as u64;
            let output = if let Some(region) = settings.region {
                if !region.fits(width, height) {
                    return Err(Error::new(
                        "invalid_parameter",
                        "Region exceeds the full output grid or is empty",
                    )
                    .field("region"));
                }
                u64::from(region.width) * u64::from(region.height)
            } else {
                full
            };
            let grid_scratch = output_working_bytes(&plan, settings, mode == Mode::Reference)?;
            render_peak = render_peak.max(
                output_bytes
                    .saturating_add(develop)
                    .saturating_add(grid_scratch),
            );
            output_bytes = output_bytes.saturating_add(output * 16);
            largest_output = largest_output.max(output);
        }
        let preview = if settings.profile == OutputProfile::LinearSrgb {
            32
        } else {
            16
        };
        let after_render = match work {
            Work::Render { preview: true } if settings.profile != OutputProfile::Working => {
                largest_output * preview
            }
            Work::Render { .. } => 0,
            Work::Segment => largest_output * 3,
            Work::InspectDehaze => 0,
            Work::Export => largest_output * 40,
            Work::Compare { frame, mode } => {
                let common = frame
                    .map(|frame| pixel_count(frame.width, frame.height).map(|count| count as u64))
                    .transpose()?
                    .unwrap_or(largest_output);
                common
                    * (48
                        + if matches!(mode, CompareMode::Statistics) {
                            0
                        } else {
                            preview
                        })
            }
            Work::Measure(spec) => {
                let available = if spec.stage == MeasureStage::Capture {
                    sensor_pixels
                } else {
                    largest_output
                };
                let selected = match (spec.point, spec.region) {
                    (Some(_), _) => 1,
                    (None, Some(region)) if spec.stage != MeasureStage::Capture => {
                        (u64::from(region.width) * u64::from(region.height)).min(available)
                    }
                    _ => available,
                };
                // Three growable weighted-sample arrays, plus optional retained mask work.
                (selected * 48).saturating_add(if spec.mask.is_some() { develop } else { 0 })
            }
        };
        let masks = self
            .rasters
            .values()
            .fold(0_u64, |bytes, (_, len)| bytes.saturating_add(*len));
        // Decode and downstream peaks are sequential. The compressed snapshot and raster bytes
        // remain alive across both, and the decoded plane remains leased after it is used.
        Ok((256 * 1024_u64)
            .saturating_add(encoded_size.saturating_mul(2))
            .saturating_add(masks.saturating_mul(2))
            .saturating_add(decode_peak.max(
                decoded.saturating_add(render_peak.max(output_bytes.saturating_add(after_render))),
            )))
    }

    fn add_revision(&mut self, id: &str, depth: usize) -> Result<()> {
        check_dependency_depth(depth)?;
        if self.recipes.contains_key(id) {
            return Ok(());
        }
        let revision = self.manifest.revision(id)?;
        revision.recipe.require_renderer()?;
        self.recipes.insert(id.to_owned(), revision.recipe.clone());
        for node in &revision.recipe.operations {
            for mask in operation_masks(node) {
                self.add_mask(mask, depth + 1)?;
            }
            if let Some(sample) = quanta_core::retouch_sample_revision(node) {
                self.retained.insert(sample.to_owned());
                self.add_revision(sample, depth + 1).map_err(|error| {
                    error
                        .field("params.sample_revision")
                        .node(&node.id)
                        .detail("revision", sample)
                })?;
            }
        }
        Ok(())
    }

    fn add_mask(&mut self, id: &str, depth: usize) -> Result<()> {
        check_dependency_depth(depth)?;
        if !self.visited_masks.insert(id.to_owned()) {
            return Ok(());
        }
        let mask = self.manifest.mask(id)?;
        for (_, child) in mask.kind.child_masks() {
            self.add_mask(child, depth + 1)?;
        }
        if let Some(revision) = mask.kind.upstream_revision() {
            if matches!(mask.kind, MaskKind::LuminanceRange { .. }) {
                self.luminance_guides.insert(revision.to_owned());
            }
            if mask.kind.uses_working_pixels() {
                self.retained.insert(revision.to_owned());
            }
            self.add_revision(revision, depth + 1)?;
        }
        self.selection_planes += u64::from(mask.kind.has_selection_plane());
        self.selection_scratch_bytes_per_pixel = self
            .selection_scratch_bytes_per_pixel
            .max(quanta_render::selection_scratch_bytes_per_pixel(&mask.kind));
        if let MaskKind::Raster {
            digest,
            width,
            height,
        } = &mask.kind
        {
            let expected = u64::from(*width) * u64::from(*height);
            let (_, existing) = self
                .rasters
                .entry(digest.clone())
                .or_insert((mask, expected));
            if *existing != expected {
                return Err(Error::new(
                    "invalid_mask",
                    "Stored raster coverage does not match its recorded dimensions",
                )
                .field("mask")
                .detail("mask_id", id));
            }
        }
        Ok(())
    }
}

fn check_dependency_depth(depth: usize) -> Result<()> {
    if depth >= 128 {
        return Err(Error::new(
            "resource_limit",
            "The retained dependency graph exceeds its depth limit",
        )
        .field("revision"));
    }
    Ok(())
}
