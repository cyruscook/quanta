use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    io::{self, Read},
    sync::Arc,
    time::Instant,
};

use quanta_core::{Error, MaskKind, Recipe, Result, digest_json, operation_masks};
use quanta_io::{DecodedImage, DecodedPixels, PreparedExport};
use quanta_render::{
    CheckpointCache, CompiledRender, MaskResources, MeasureSpec, MeasureStage, Measurement,
    RasterCoverage, RasterSource, RenderSpec, Rendered, compile, measure_observation,
    render_reference, write_packed_pixels,
};
use quanta_store::{Manifest, Store};

use crate::{
    ExplainResult, Service,
    action_cache::{DiskCache, Memo, Mode, memory_budget},
    artifacts, source_profile_digests, trace,
};

pub(crate) const MAX_ENCODED_CACHE_BYTES: u64 = 128 * 1024 * 1024;

pub(crate) struct Engine {
    pub mode: Mode,
    pub disk: DiskCache,
    renders: Memo<Rendered>,
    decodes: Memo<DecodedImage>,
    pub encoded: Memo<Vec<u8>>,
    pub exports: Memo<PreparedExport>,
    measurements: Memo<Vec<u8>>,
    checkpoints: CheckpointCache,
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
            checkpoints: CheckpointCache::new(budget.saturating_mul(5) / 16),
        }
    }
}

impl Engine {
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

struct VerifiedRasters(BTreeMap<String, Vec<u8>>);

impl RasterSource for VerifiedRasters {
    fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>> {
        self.0.get(digest).map(|bytes| RasterCoverage::Bytes(bytes))
    }
}

pub(crate) struct Evaluation<'a> {
    service: &'a Service,
    manifest: &'a Manifest,
    rasters: VerifiedRasters,
    recipes: BTreeMap<String, Recipe>,
    source: Vec<u8>,
    decoded: OnceCell<Result<Arc<DecodedImage>>>,
    disk_safe: bool,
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
        let mut dependencies = Dependencies {
            store,
            manifest,
            raster_bytes: BTreeMap::new(),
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

        let start = Instant::now();
        let source = store.read_source_from(manifest)?;
        trace::record(|trace| {
            trace.source_bytes += source.len() as u64;
            trace.source_verify_us += trace::micros(start.elapsed());
        });

        Ok(Evaluation {
            service: self,
            manifest,
            rasters: VerifiedRasters(dependencies.raster_bytes),
            recipes: dependencies.recipes,
            source,
            decoded: OnceCell::new(),
            disk_safe: self.engine.disk.outside(store.root()),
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

    pub(crate) fn explain(&self, revision: &str, settings: &RenderSpec) -> Result<ExplainResult> {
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
            disk_cache: self.disk_safe && engine.disk.allows(bytes),
            reference_path: engine.mode == Mode::Reference,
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
                    source.interpretation_override.as_deref(),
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
        trace::record(|trace| trace.compile_us += trace::micros(start.elapsed()));

        let frame = compiled.frame();
        let dimensions = (frame.width, frame.height);
        let bytes = u64::from(dimensions.0) * u64::from(dimensions.1) * 16;
        let rendered = engine.renders.get_or_compute(
            &action,
            || {
                if self.disk_safe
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
                if self.disk_safe {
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
    store: &'a Store,
    manifest: &'a Manifest,
    raster_bytes: BTreeMap<String, Vec<u8>>,
    visited_masks: BTreeSet<String>,
    recipes: BTreeMap<String, Recipe>,
}

impl Dependencies<'_> {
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
        match &mask.kind {
            MaskKind::Combine { left, right, .. } => {
                self.add_mask(left, depth + 1)?;
                self.add_mask(right, depth + 1)?;
            }
            MaskKind::LuminanceRange {
                upstream_revision, ..
            } => {
                self.add_revision(upstream_revision, depth + 1)?;
            }
            MaskKind::Raster {
                digest,
                width,
                height,
            } => {
                let bytes = match self.raster_bytes.entry(digest.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let bytes = self.store.read_raster(mask)?;
                        trace::record(|trace| trace.blob_bytes += bytes.len() as u64);
                        entry.insert(bytes)
                    }
                };
                if (*width as usize).checked_mul(*height as usize) != Some(bytes.len()) {
                    return Err(Error::new(
                        "invalid_mask",
                        "Stored raster coverage does not match its recorded dimensions",
                    )
                    .field("mask")
                    .detail("mask_id", id));
                }
            }
            _ => {}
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
