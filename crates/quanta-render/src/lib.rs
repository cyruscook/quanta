//! Scalar, deterministic reference rendering and measurement.

mod adaptive_lut;
mod adjust;
mod bayer;
mod checkpoint;
mod cutout;
mod dehaze;
mod detail;
mod frequency_heal;
mod geometry;
mod grain;
mod graph;
mod highlight_diffusion;
mod masks;
mod measure;
mod optical_artifacts;
mod optics;
mod pixels;
mod raw_highlight;
mod relative_depth;
mod remove;
mod repair;
pub mod restoration;
mod selection;
mod styled_rgb;
mod tone_equalizer;
mod view;
#[cfg(feature = "native")]
mod xtrans;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufWriter, Write},
    sync::Arc,
};

pub(crate) use quanta_core::pixel_count;
use quanta_core::{
    Affine, CanvasGeometry, Error, Frame, MaskKind, PlanStepKind, QResult, Recipe, Rect,
    ResolvedPlan, Stage, operation_masks,
};
use quanta_io::DecodedImage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use checkpoint::WorkingPixels;
use geometry::append_affine;
use graph::{CompiledInputs, Compiler, Development};
use masks::MaskEvaluator;
use pixels::{build_working_pixels, resize, sharpen};
use view::{apply_view, encode_srgb};

pub use adaptive_lut::AdaptiveLut;
pub use adjust::{blur_scratch_bytes, linear_srgb_luminance};
pub use bayer::scratch_bytes as bayer_scratch_bytes;
pub use checkpoint::{CheckpointCache, CheckpointStats};
pub use cutout::cutout_scratch_bytes;
pub use dehaze::{AtmosphericLightMethod, DehazeInspection, dehaze_scratch_bytes};
pub use detail::detail_scratch_bytes;
pub use frequency_heal::frequency_heal_scratch_bytes;
pub use geometry::{point_from_source, point_to_source};
pub use graph::{ExecutionGraph, GraphInput, GraphNode, KernelClass};
pub use highlight_diffusion::scratch_bytes as highlight_diffusion_scratch_bytes;
pub use masks::{MaskResources, RasterCoverage, RasterSource, create_mask};
pub use measure::{
    BlackMeasurement, ChannelMeasurement, Comparison, ComparisonChannel, MeasureSpec, MeasureStage,
    Measurement, compare, compare_aligned, measure, measure_observation, measure_with_checkpoints,
};
pub use optical_artifacts::optical_artifact_scratch_bytes;
pub use raw_highlight::scratch_bytes as raw_highlight_scratch_bytes;
pub use relative_depth::{DepthRange, RelativeDepth};
pub use remove::{REMOVE_FIXED_SCRATCH_BYTES, REMOVE_SCRATCH_BYTES_PER_PIXEL};
pub use repair::REPAIR_SCRATCH_BYTES_PER_PIXEL;
pub use selection::{SELECTION_SCRATCH_BYTES_PER_PIXEL, selection_scratch_bytes_per_pixel};
pub use styled_rgb::StyledRgb;
pub use tone_equalizer::TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL;
pub use view::{FilmicRgbSettings, GamutMapping, PrintProof, ProofSettings};

#[cfg(feature = "native")]
pub fn xtrans_scratch_bytes(width: u32, height: u32) -> u64 {
    xtrans::scratch_bytes(width, height)
}

pub const PIXEL_FORMAT: &str = "rgba-f32-le";
const BACKEND: &str = "scalar-cpu-v1";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputProfile {
    #[default]
    Srgb,
    LinearSrgb,
    DisplayP3,
    Working,
}

impl OutputProfile {
    pub fn is_srgb_encoded(self) -> bool {
        matches!(self, Self::Srgb | Self::DisplayP3)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    #[default]
    Exact,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct RenderSpec {
    pub long_edge: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// Rectangle on the full resized grid. Its output frame uses a local origin.
    pub region: Option<Rect>,
    pub profile: OutputProfile,
    /// Override the view's default gamut mapping in the destination primaries.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gamut_mapping: Option<GamutMapping>,
    /// Simulate a pinned printing condition on an sRGB display for review.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<PrintProof>,
    pub quality: Quality,
    pub overlay: Option<String>,
    pub coverage: Option<String>,
    /// Preview backdrop as three sRGB byte values. Composite in linear light.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<[u8; 3]>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RenderSettings {
    pub renderer_version: String,
    pub profile: OutputProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamut_mapping: Option<GamutMapping>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<ProofSettings>,
    pub quality: Quality,
    pub working_domain: String,
    pub view: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filmic_rgb: Option<FilmicRgbSettings>,
    pub full_width: u32,
    pub full_height: u32,
    pub region: Rect,
    pub overlay: Option<String>,
    pub coverage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<[u8; 3]>,
    pub backend: String,
    pub precision: String,
    pub resampling: String,
    pub edge_handling: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lens_calibrations: Vec<String>,
    pub sharpening: Vec<SharpenSettings>,
    pub pixel_format: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SharpenSettings {
    pub amount: f32,
    pub radius_x: u32,
    pub radius_y: u32,
}

impl SharpenSettings {
    fn is_active(&self) -> bool {
        self.amount != 0.0 && (self.radius_x != 0 || self.radius_y != 0)
    }
}

#[derive(Debug)]
pub struct Rendered {
    pub frame: Frame,
    pub settings: RenderSettings,
    pub pixel_digest: String,
    pub pixels: Vec<[f32; 4]>,
}

pub fn pack_pixels(pixels: &[[f32; 4]]) -> Vec<u8> {
    let mut packed = Vec::with_capacity(pixels.len() * 16);
    for pixel in pixels {
        packed.extend_from_slice(&pack_pixel(*pixel));
    }
    packed
}

pub fn write_packed_pixels(pixels: &[[f32; 4]], writer: impl Write) -> io::Result<()> {
    let mut writer = BufWriter::with_capacity(64 * 1024, writer);
    for pixel in pixels {
        writer.write_all(&pack_pixel(*pixel))?;
    }
    writer.flush()
}

pub fn pixel_digest(pixels: &[[f32; 4]]) -> String {
    let mut hasher = Sha256::new();
    for pixel in pixels {
        hasher.update(pack_pixel(*pixel));
    }
    hex::encode(hasher.finalize())
}

fn pack_pixel(pixel: [f32; 4]) -> [u8; 16] {
    let mut packed = [0; 16];
    for (sample, bytes) in pixel.iter().zip(packed.chunks_exact_mut(4)) {
        bytes.copy_from_slice(&sample.to_le_bytes());
    }
    packed
}

pub(crate) fn hash_value(value: &impl Serialize) -> QResult<String> {
    let bytes = serde_json::to_vec(value).map_err(|error| {
        Error::new(
            "invalid_parameter",
            format!("Invalid identity data: {error}"),
        )
    })?;
    Ok(quanta_core::sha256(&bytes))
}

pub fn render(
    decoded: &DecodedImage,
    recipe: &Recipe,
    revision_id: &str,
    spec: &RenderSpec,
    resources: MaskResources<'_>,
) -> QResult<Rendered> {
    verify_decoded(decoded, recipe)?;
    compile(recipe, revision_id, spec, resources)?.execute(decoded, None)
}

/// Evaluate the full resized grid before cropping, using the reference traversal.
pub fn render_reference(
    decoded: &DecodedImage,
    recipe: &Recipe,
    revision_id: &str,
    spec: &RenderSpec,
    resources: MaskResources<'_>,
) -> QResult<Rendered> {
    verify_decoded(decoded, recipe)?;
    compile(recipe, revision_id, spec, resources)?.evaluate(decoded, None, true)
}

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputTraversal {
    RequestedRegion,
    SharpenPrefix,
    FullGridSharpening,
}

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceTraversal {
    FullGrid,
    /// The bounded raster validates before a source-grid pointwise slice is developed.
    PointwiseRegionIfBounded,
    CoverageOnly,
}

#[derive(Clone, Copy, Debug, JsonSchema, Serialize)]
pub struct PhysicalPlan {
    pub source_traversal: SourceTraversal,
    pub output_traversal: OutputTraversal,
    pub output_work: Rect,
}

pub struct CompiledRender<'a> {
    resources: MaskResources<'a>,
    development: Development,
    inputs: CompiledInputs,
    frame: Frame,
    settings: RenderSettings,
    full_rect: Rect,
    full_map: Option<quanta_core::GeometryMap>,
    to_full: Affine,
    area_reduction: bool,
    physical: PhysicalPlan,
    graph: ExecutionGraph,
    action_key: String,
}

/// Compile against an admitted snapshot. Adapters verify source and raster object bytes
/// before accepting reusable results from the action key.
pub fn compile<'a>(
    recipe: &Recipe,
    revision_id: &str,
    spec: &RenderSpec,
    resources: MaskResources<'a>,
) -> QResult<CompiledRender<'a>> {
    let plan = recipe.resolve_plan()?;
    let geometry = &plan.geometry;
    let (full_width, full_height) = output_dimensions(spec, geometry)?;
    pixel_count(full_width, full_height)?;
    let full_rect = Rect {
        x: 0,
        y: 0,
        width: full_width,
        height: full_height,
    };
    let region = spec.region.unwrap_or(full_rect);
    if !region.fits(full_width, full_height) {
        return Err(Error::new(
            "invalid_parameter",
            "Region exceeds the full output grid or is empty",
        )
        .field("region"));
    }
    if spec.overlay.is_some() && spec.coverage.is_some() {
        return Err(
            Error::new("invalid_parameter", "Select a single mask visualization").field("coverage"),
        );
    }
    if spec.proof.is_some()
        && (spec.profile != OutputProfile::Srgb
            || spec.coverage.is_some()
            || spec.overlay.is_some()
            || spec.background.is_some())
    {
        return Err(Error::new(
            "invalid_parameter",
            "Print proof requires an sRGB photographic preview",
        )
        .field("proof"));
    }
    if spec.gamut_mapping.is_some()
        && (spec.profile == OutputProfile::Working || spec.coverage.is_some())
    {
        return Err(Error::new(
            "invalid_parameter",
            "Gamut mapping requires a photographic output profile",
        )
        .field("gamut_mapping"));
    }
    if spec.profile == OutputProfile::Working && (spec.overlay.is_some() || spec.coverage.is_some())
    {
        return Err(Error::new(
            "invalid_parameter",
            "Mask visualization requires an output profile",
        )
        .field("profile"));
    }
    if spec.background.is_some()
        && (spec.profile == OutputProfile::Working
            || spec.overlay.is_some()
            || spec.coverage.is_some())
    {
        return Err(Error::new(
            "invalid_parameter",
            "A preview backdrop requires an output profile and a photograph without mask visualization",
        ).field("background"));
    }
    let sx = f64::from(full_width) / f64::from(geometry.width);
    let sy = f64::from(full_height) / f64::from(geometry.height);
    let to_full = geometry.source_to_canvas.then(Affine::scale(sx, sy));
    let to_region = to_full.then(Affine::translate(
        -f64::from(region.x),
        -f64::from(region.y),
    ));
    let full_map = geometry.explicit_map.then(|| {
        let mut map = geometry.map.clone();
        append_affine(&mut map, [full_width, full_height], Affine::scale(sx, sy));
        map
    });
    let region_map = full_map.as_ref().map(|map| {
        let mut map = map.clone();
        append_affine(
            &mut map,
            [region.width, region.height],
            Affine::translate(-f64::from(region.x), -f64::from(region.y)),
        );
        map
    });
    let lens_calibrations = quanta_core::available_lens_calibrations()
        .into_iter()
        .map(|calibration| calibration.digest)
        .chain(
            quanta_core::available_lens_profiles()
                .into_iter()
                .map(|profile| profile.digest),
        )
        .filter(|digest| recipe.dependencies.contains(digest))
        .collect();
    let area_reduction = (full_width < geometry.width || full_height < geometry.height)
        && recipe.operations.iter().any(|n| {
            n.kind == "film_grain" && n.params["strength"].as_f64().is_some_and(|s| s > 0.0)
        });
    let sharpening = sharpening_settings(&plan, spec, full_width, full_height)?;
    let filmic_rgb = if spec.profile != OutputProfile::Working && spec.coverage.is_none() {
        plan.steps.iter().find_map(|step| match &step.kind {
            PlanStepKind::Operation {
                node,
                stage: Stage::View,
            } => {
                let value = |name| {
                    node.params[name]
                        .as_f64()
                        .expect("normalized Filmic RGB parameter")
                };
                Some(FilmicRgbSettings {
                    black_ev: value("black_ev"),
                    white_ev: value("white_ev"),
                    contrast: value("contrast"),
                    highlight_desaturation: value("highlight_desaturation"),
                })
            }
            _ => None,
        })
    } else {
        None
    };
    let settings = RenderSettings {
        renderer_version: recipe.renderer_version.clone(),
        profile: spec.profile,
        profile_digest: (spec.profile == OutputProfile::DisplayP3)
            .then(|| quanta_io::DISPLAY_P3_ICC_DIGEST.into()),
        gamut_mapping: spec.gamut_mapping.or_else(|| {
            (spec.coverage.is_none()
                && (spec.profile == OutputProfile::DisplayP3 || spec.proof.is_some()))
            .then_some(GamutMapping::LuminancePreserving)
        }),
        proof: spec.proof.map(PrintProof::settings),
        quality: spec.quality,
        working_domain: recipe.baseline.working_space.clone(),
        view: match (spec.profile, spec.coverage.is_some()) {
            (_, true) => "mask-coverage".into(),
            (OutputProfile::Working, _) => "working-identity".into(),
            _ => plan.view.as_str().into(),
        },
        filmic_rgb,
        full_width,
        full_height,
        region,
        overlay: spec.overlay.clone(),
        coverage: spec.coverage.clone(),
        background: spec.background,
        backend: BACKEND.into(),
        precision: "ieee754-binary32-pixels-binary64-coordinates".into(),
        resampling: if area_reduction {
            if full_map.is_some() {
                "stepwise-bilinear-area-reduction-v1"
            } else {
                "area-reduction-v1"
            }
        } else if full_map.is_some() {
            "stepwise-bilinear-straight-alpha-v1"
        } else {
            "bilinear-straight-alpha-v1"
        }
        .into(),
        edge_handling: if full_map.is_some() {
            "transparent-outside-input-clamp-inside"
        } else {
            "clamp-to-canvas"
        }
        .into(),
        lens_calibrations,
        sharpening,
        pixel_format: PIXEL_FORMAT.into(),
    };
    let frame = Frame {
        id: if let Some(map) = &region_map {
            hash_value(&(revision_id, recipe.digest(), &settings, map))?
        } else {
            hash_value(&(revision_id, recipe.digest(), &settings, to_region.0))?
        },
        source_fingerprint: recipe.source.fingerprint(),
        revision: revision_id.to_owned(),
        width: region.width,
        height: region.height,
        region,
        full_width,
        full_height,
        source_to_frame: region_map.is_none().then_some(to_region.0),
        geometry: region_map,
    };

    let mut compiler = Compiler::new(&plan, resources);
    let development = compiler.development(plan)?;
    let action_key = compiler.observation(&development, &settings, &(&full_map, to_full.0))?;
    let (output_traversal, output_work) = output_footprint(full_rect, region, &settings.sharpening);
    let source = &development.plan.recipe.source.interpretation;
    let full_source = full_map.is_none()
        && to_full == Affine::IDENTITY
        && [full_width, full_height] == [source.width, source.height];
    let source_traversal = if settings.coverage.is_some() {
        SourceTraversal::CoverageOnly
    } else if full_source && output_work != full_rect && development.pointwise_region_safe()? {
        SourceTraversal::PointwiseRegionIfBounded
    } else {
        SourceTraversal::FullGrid
    };
    let physical = PhysicalPlan {
        source_traversal,
        output_traversal,
        output_work,
    };
    Ok(CompiledRender {
        resources,
        development,
        inputs: compiler.inputs,
        frame,
        settings,
        full_rect,
        full_map,
        to_full,
        physical,
        area_reduction,
        graph: compiler.graph,
        action_key,
    })
}

fn sharpening_settings(
    plan: &ResolvedPlan,
    spec: &RenderSpec,
    full_width: u32,
    full_height: u32,
) -> QResult<Vec<SharpenSettings>> {
    let sx = f64::from(full_width) / f64::from(plan.geometry.width);
    let sy = f64::from(full_height) / f64::from(plan.geometry.height);
    Ok(
        if spec.profile == OutputProfile::Working || spec.coverage.is_some() {
            Vec::new()
        } else {
            plan.steps
                .iter()
                .filter_map(|step| match &step.kind {
                    PlanStepKind::Operation {
                        node,
                        stage: Stage::Output,
                    } if node.kind == "sharpen" => Some(node),
                    _ => None,
                })
                .map(|node| {
                    let radius = number(node, "radius")?;
                    Ok(SharpenSettings {
                        amount: number(node, "amount")? as f32,
                        radius_x: (radius * sx).round().min(f64::from(full_width)) as u32,
                        radius_y: (radius * sy).round().min(f64::from(full_height)) as u32,
                    })
                })
                .collect::<QResult<Vec<_>>>()?
        },
    )
}

/// Peak output-grid bytes, including mapped geometry passes, neighborhood scratch and cropping.
/// Source decoding, development, retained mask data and encoding have separate lifetimes.
pub fn output_working_bytes(
    plan: &ResolvedPlan,
    spec: &RenderSpec,
    reference: bool,
) -> QResult<u64> {
    let (width, height) = output_dimensions(spec, &plan.geometry)?;
    pixel_count(width, height)?;
    let full = Rect {
        x: 0,
        y: 0,
        width,
        height,
    };
    let region = spec.region.unwrap_or(full);
    if !region.fits(width, height) {
        return Err(Error::new(
            "invalid_parameter",
            "Region exceeds the full output grid or is empty",
        )
        .field("region"));
    }
    let sharpening = sharpening_settings(plan, spec, width, height)?;
    let work = if reference {
        full
    } else {
        output_footprint(full, region, &sharpening).1
    };
    let plane = |width: u32, height: u32| u64::from(width) * u64::from(height) * 16;
    let work_bytes = plane(work.width, work.height);
    let bounded = !reference && region != full;
    let scratch = sharpening
        .iter()
        .filter(|kernel| kernel.is_active())
        .map(|kernel| {
            u64::from(work.width)
                * pixels::sharpen_scratch_rows(work.height, kernel.radius_y, bounded) as u64
                * 32
        })
        .max()
        .unwrap_or(0);
    let crop = if work != region {
        plane(region.width, region.height)
    } else {
        0
    };
    let geometry = &plan.geometry;
    let maps = if geometry.explicit_map && spec.coverage.is_none() {
        let final_resize = plane(geometry.width, geometry.height) + work_bytes;
        geometry
            .map
            .steps
            .iter()
            .map(|step| plane(step.input[0], step.input[1]) + plane(step.output[0], step.output[1]))
            .fold(final_resize, u64::max)
    } else {
        0
    };
    let proof_bytes = if spec.proof.is_some() {
        plane(region.width, region.height) + quanta_io::PRINT_PROOF_SCRATCH_BYTES
    } else {
        0
    };
    Ok((work_bytes + scratch.max(crop)).max(maps).max(proof_bytes))
}

fn output_footprint(
    full: Rect,
    region: Rect,
    sharpening: &[SharpenSettings],
) -> (OutputTraversal, Rect) {
    let mut work = region;
    let mut active = false;
    for kernel in sharpening.iter().filter(|kernel| kernel.is_active()) {
        active = true;
        // The box filter's rolling sums start at zero on both axes. Keep that
        // prefix as well as the far-edge neighborhood, accumulating each pass's halo.
        work = Rect {
            x: 0,
            y: 0,
            width: (work.x + work.width + kernel.radius_x).min(full.width),
            height: (work.y + work.height + kernel.radius_y).min(full.height),
        };
    }
    let traversal = match (active, work == full) {
        (false, _) => OutputTraversal::RequestedRegion,
        (true, true) => OutputTraversal::FullGridSharpening,
        (true, false) => OutputTraversal::SharpenPrefix,
    };
    (traversal, work)
}

impl CompiledRender<'_> {
    pub fn action_key(&self) -> &str {
        &self.action_key
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn settings(&self) -> &RenderSettings {
        &self.settings
    }

    pub fn graph(&self) -> &ExecutionGraph {
        &self.graph
    }

    pub fn physical_plan(&self) -> PhysicalPlan {
        self.physical
    }

    pub fn inspect_dehaze(
        &self,
        decoded: &DecodedImage,
        node_id: &str,
        checkpoints: Option<&CheckpointCache>,
    ) -> QResult<DehazeInspection> {
        let plan = &self.development.plan;
        verify_decoded(decoded, &plan.recipe)?;
        let (position, node) = self
            .development
            .steps
            .iter()
            .enumerate()
            .find_map(|(position, &step)| match &plan.steps[step].kind {
                PlanStepKind::Operation { node, .. }
                    if node.id == node_id && node.kind == "dehaze" =>
                {
                    Some((position, node))
                }
                _ => None,
            })
            .ok_or_else(|| {
                Error::new(
                    "invalid_parameter",
                    "Select a dehaze node in the inspected revision",
                )
                .field("dehaze_node")
                .node(node_id)
            })?;
        let mut pipeline = Pipeline::new(decoded, self.resources, &self.inputs, checkpoints);
        let upstream = pipeline.develop_until(&self.development, position)?;
        dehaze::inspect(
            node,
            &upstream,
            plan.source_grid.width,
            plan.source_grid.height,
        )
    }

    pub fn restore(&self, pixels: Vec<[f32; 4]>) -> QResult<Rendered> {
        self.validate_cached_pixels(&pixels)?;
        Ok(self.finish(pixels))
    }

    /// Rebind already digest-verified result bytes to this observation's provenance.
    pub fn restore_verified(&self, pixels: Vec<[f32; 4]>, digest: String) -> QResult<Rendered> {
        self.validate_cached_pixels(&pixels)?;
        Ok(self.with_digest(pixels, digest))
    }

    fn validate_cached_pixels(&self, pixels: &[[f32; 4]]) -> QResult<()> {
        if pixels.len() != pixel_count(self.frame.width, self.frame.height)?
            || pixels
                .iter()
                .any(|p| !p.iter().all(|v| v.is_finite()) || !(0.0..=1.0).contains(&p[3]))
        {
            return Err(Error::new(
                "invalid_cached_pixels",
                "Cached samples do not match the render contract",
            ));
        }
        Ok(())
    }

    pub fn execute(
        &self,
        decoded: &DecodedImage,
        checkpoints: Option<&CheckpointCache>,
    ) -> QResult<Rendered> {
        self.evaluate(decoded, checkpoints, false)
    }

    fn evaluate(
        &self,
        decoded: &DecodedImage,
        checkpoints: Option<&CheckpointCache>,
        reference: bool,
    ) -> QResult<Rendered> {
        let plan = &self.development.plan;
        verify_decoded(decoded, &plan.recipe)?;
        let settings = &self.settings;
        let p3 = settings.profile == OutputProfile::DisplayP3 || settings.proof.is_some();
        let interpretation = &plan.recipe.source.interpretation;
        let visualize = settings.coverage.as_ref().or(settings.overlay.as_ref());
        let work = if reference {
            self.full_rect
        } else {
            self.physical.output_work
        };
        let mut pipeline = Pipeline::new(decoded, self.resources, &self.inputs, checkpoints);
        if let Some(mask) = visualize {
            pipeline.prepare_masks([mask.as_str()])?;
        }
        let mut output = if settings.coverage.is_some() {
            pixels::allocate_pixels(pixel_count(work.width, work.height)?)?
        } else {
            let mut output = match self.try_pointwise_region(decoded, checkpoints, work)? {
                Some(region) => region,
                None => {
                    let working = pipeline.develop_compiled(&self.development)?;
                    if let Some(map) = &self.full_map {
                        pixels::resize_mapped(working, map, work, self.area_reduction)?
                    } else if self.to_full == Affine::IDENTITY
                        && self.full_rect.width == interpretation.width
                        && self.full_rect.height == interpretation.height
                    {
                        extract_region(working, self.full_rect, work)?
                    } else {
                        resize(
                            &working,
                            interpretation.width,
                            &plan.geometry,
                            work,
                            self.to_full,
                            self.area_reduction,
                        )?
                    }
                }
            };
            if settings.profile != OutputProfile::Working {
                apply_view(
                    &mut output,
                    plan.view,
                    settings.filmic_rgb,
                    p3,
                    settings.gamut_mapping,
                );
            }
            for sharpen_settings in &settings.sharpening {
                sharpen(
                    &mut output,
                    work.width,
                    work.height,
                    sharpen_settings,
                    !reference && settings.region != self.full_rect,
                )?;
            }
            output
        };
        if let Some(mask) = visualize {
            let to_source = self
                .to_full
                .inverse()
                .ok_or_else(|| geometry::frame_mapping_error(&self.frame.id))?;
            let evaluator = pipeline.evaluator();
            for (index, pixel) in output.iter_mut().enumerate() {
                let point = region_pixel_center(index, work);
                let source = if let Some(map) = &self.full_map {
                    map.to_source(point)
                } else {
                    Some(to_source.point(point))
                };
                let coverage = source.map_or(0.0, |source| evaluator.coverage(mask, source));
                if settings.coverage.is_some() {
                    *pixel = [coverage, coverage, coverage, 1.0];
                } else {
                    let opacity = 0.5 * coverage;
                    for (channel, tint) in pixel[..3].iter_mut().zip([1.0, 0.0, 0.0]) {
                        *channel = *channel * (1.0 - opacity) + tint * opacity;
                    }
                }
            }
        }
        if let Some(background) = settings.background {
            let background = background.map(|code| pixels::srgb_to_linear(f32::from(code) / 255.0));
            let background = if p3 {
                quanta_io::linear_srgb_to_p3(background.map(f64::from)).map(|value| value as f32)
            } else {
                background
            };
            for pixel in &mut output {
                let alpha = pixel[3];
                for (channel, backdrop) in pixel[..3].iter_mut().zip(background) {
                    *channel = *channel * alpha + backdrop * (1.0 - alpha);
                }
                pixel[3] = 1.0;
            }
        }
        if settings.profile.is_srgb_encoded() && settings.coverage.is_none() {
            encode_srgb(&mut output);
        }
        let mut pixels = if work == settings.region {
            output
        } else {
            crop_pixels(&output, work.width, settings.region)?
        };
        if let Some(proof) = &settings.proof {
            match proof.profile {
                PrintProof::Fogra39Coated => quanta_io::simulate_fogra39_coated(&mut pixels)?,
            }
        }
        Ok(self.finish(pixels))
    }

    fn try_pointwise_region(
        &self,
        decoded: &DecodedImage,
        checkpoints: Option<&CheckpointCache>,
        work: Rect,
    ) -> QResult<Option<Vec<[f32; 4]>>> {
        if self.physical.source_traversal != SourceTraversal::PointwiseRegionIfBounded
            || work == self.full_rect
        {
            return Ok(None);
        }
        let development = &self.development;
        let final_cut = &development.cuts[&development.steps.len()];
        if let Some(pixels) = checkpoints.and_then(|cache| cache.get(final_cut)) {
            return extract_region(pixels, self.full_rect, work).map(Some);
        }
        let Some(mut pixels) = pixels::bounded_raster_region(decoded, work)? else {
            return Ok(None);
        };
        for &index in &development.steps {
            let PlanStepKind::Operation { node, .. } = &development.plan.steps[index].kind else {
                unreachable!("working steps are operations");
            };
            adjust::apply(node, &mut pixels, work.width, work.height, None, |_| 1.0)?;
        }
        Ok(Some(pixels))
    }

    fn finish(&self, pixels: Vec<[f32; 4]>) -> Rendered {
        let digest = pixel_digest(&pixels);
        self.with_digest(pixels, digest)
    }

    fn with_digest(&self, pixels: Vec<[f32; 4]>, pixel_digest: String) -> Rendered {
        Rendered {
            frame: self.frame.clone(),
            settings: self.settings.clone(),
            pixel_digest,
            pixels,
        }
    }
}

pub fn validate_geometry(recipe: &Recipe) -> QResult<()> {
    recipe.resolve_plan().map(|_| ())
}

/// Resolve the requested preview grid using the renderer's aspect-ratio rounding.
pub fn output_dimensions(spec: &RenderSpec, geometry: &CanvasGeometry) -> QResult<(u32, u32)> {
    let (w, h) = (geometry.width, geometry.height);
    let aspect_dimension = |size: u32, numerator: u32, denominator: u32| {
        let scaled = (u64::from(size) * u64::from(numerator) + u64::from(denominator) / 2)
            / u64::from(denominator);
        u32::try_from(scaled.max(1)).map_err(|_| {
            Error::new("invalid_parameter", "Scaled dimension is too large").field("resolution")
        })
    };
    for (field, value) in [
        ("long_edge", spec.long_edge),
        ("width", spec.width),
        ("height", spec.height),
    ] {
        if value == Some(0) {
            return Err(
                Error::new("invalid_parameter", "Output dimensions must be positive").field(field),
            );
        }
    }
    match (spec.long_edge, spec.width, spec.height) {
        (None, None, None) => Ok((w, h)),
        (None, Some(width), Some(height)) => Ok((width, height)),
        (None, Some(width), None) => Ok((width, aspect_dimension(width, h, w)?)),
        (None, None, Some(height)) => Ok((aspect_dimension(height, w, h)?, height)),
        (Some(edge), None, None) if w >= h => Ok((edge, aspect_dimension(edge, h, w)?)),
        (Some(edge), None, None) => Ok((aspect_dimension(edge, w, h)?, edge)),
        _ => Err(Error::new(
            "invalid_parameter",
            "Specify either long_edge or output width and height",
        )
        .field("long_edge")),
    }
}

pub(crate) fn number(node: &quanta_core::Node, parameter: &str) -> QResult<f64> {
    node.params
        .get(parameter)
        .and_then(serde_json::Value::as_f64)
        .filter(|v| v.is_finite())
        .ok_or_else(|| {
            Error::new(
                "invalid_parameter",
                "Expected a normalized numeric parameter",
            )
            .field(format!("params.{parameter}"))
            .node(&node.id)
        })
}

pub(crate) fn pixel_center(index: usize, width: u32) -> [f64; 2] {
    [
        ((index % width as usize) as f64) + 0.5,
        ((index / width as usize) as f64) + 0.5,
    ]
}

pub(crate) fn region_pixel_center(index: usize, region: Rect) -> [f64; 2] {
    let [x, y] = pixel_center(index, region.width);
    [x + f64::from(region.x), y + f64::from(region.y)]
}

pub(crate) fn extract_region(
    pixels: WorkingPixels,
    full: Rect,
    region: Rect,
) -> QResult<Vec<[f32; 4]>> {
    if full == region {
        match Arc::try_unwrap(pixels) {
            Ok(pixels) => Ok(pixels),
            Err(pixels) => copy_pixels(&pixels),
        }
    } else {
        crop_pixels(&pixels, full.width, region)
    }
}

fn copy_pixels(pixels: &[[f32; 4]]) -> QResult<Vec<[f32; 4]>> {
    let mut copy = pixels::allocate_pixels(pixels.len())?;
    copy.copy_from_slice(pixels);
    Ok(copy)
}

fn working_mut(pixels: &mut WorkingPixels) -> QResult<&mut Vec<[f32; 4]>> {
    if Arc::get_mut(pixels).is_none() {
        *pixels = Arc::new(copy_pixels(pixels)?);
    }
    Ok(Arc::get_mut(pixels).expect("exclusive working buffer"))
}

fn crop_pixels(pixels: &[[f32; 4]], width: u32, region: Rect) -> QResult<Vec<[f32; 4]>> {
    let mut cropped = pixels::allocate_pixels(pixel_count(region.width, region.height)?)?;
    for (row, output) in cropped.chunks_exact_mut(region.width as usize).enumerate() {
        let start = (region.y as usize + row) * width as usize + region.x as usize;
        output.copy_from_slice(&pixels[start..start + region.width as usize]);
    }
    Ok(cropped)
}

pub(crate) struct Pipeline<'a> {
    decoded: &'a DecodedImage,
    resources: MaskResources<'a>,
    luminance: BTreeMap<String, Vec<f32>>,
    selections: BTreeMap<String, Vec<f32>>,
    prepared_masks: BTreeSet<String>,
    retouch_samples: BTreeMap<String, WorkingPixels>,
    inputs: &'a CompiledInputs,
    checkpoints: Option<&'a CheckpointCache>,
}

impl<'a> Pipeline<'a> {
    fn new(
        decoded: &'a DecodedImage,
        resources: MaskResources<'a>,
        inputs: &'a CompiledInputs,
        checkpoints: Option<&'a CheckpointCache>,
    ) -> Self {
        Self {
            decoded,
            resources,
            inputs,
            checkpoints,
            luminance: BTreeMap::new(),
            selections: BTreeMap::new(),
            prepared_masks: BTreeSet::new(),
            retouch_samples: BTreeMap::new(),
        }
    }

    fn prepare_masks<'b>(&mut self, ids: impl IntoIterator<Item = &'b str>) -> QResult<()> {
        for id in ids {
            self.prepare_mask(id)?;
        }
        Ok(())
    }

    fn prepare_mask(&mut self, id: &str) -> QResult<()> {
        let mask = &self.resources.masks[id];
        if self.prepared_masks.contains(id) {
            return Ok(());
        }
        for (_, child) in mask.kind.child_masks() {
            self.prepare_mask(child)?;
        }
        let load = |pipeline: &mut Self, revision: &str| {
            pipeline.develop_retained(revision, |error| {
                error
                    .field("mask")
                    .detail("mask", id)
                    .detail("revision", revision)
            })
        };
        let input = &self.decoded.info.interpretation;
        let (width, height) = (input.width, input.height);
        match &mask.kind {
            MaskKind::LuminanceRange {
                upstream_revision, ..
            } if !self.luminance.contains_key(upstream_revision) => {
                let pixels = load(self, upstream_revision)?;
                let values = pixels
                    .iter()
                    .map(|&[r, g, b, alpha]| {
                        if alpha > 0.0 {
                            (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b))
                                .max(0.0) as f32
                        } else {
                            0.0
                        }
                    })
                    .collect();
                self.luminance.insert(upstream_revision.clone(), values);
            }
            MaskKind::SampledColor {
                upstream_revision, ..
            } => {
                let pixels = load(self, upstream_revision)?;
                let coverage = selection::sampled_color(mask, &pixels, width, height)
                    .map_err(|error| error.detail("mask", id))?;
                self.selections.insert(id.to_owned(), coverage);
            }
            MaskKind::Adjust { mask, feather, .. } if *feather > 0 => {
                let evaluator = self.evaluator();
                let coverage = selection::input_coverage(width, height, |point| {
                    evaluator.coverage(mask, point)
                })?;
                let result = selection::feather(coverage, width as usize, *feather)?;
                self.selections.insert(id.to_owned(), result);
            }
            MaskKind::Refine {
                mask,
                upstream_revision,
                offset,
                edge_radius,
                ..
            } => {
                let guide = if *edge_radius > 0 {
                    Some(load(self, upstream_revision)?)
                } else {
                    None
                };
                let evaluator = self.evaluator();
                let coverage = selection::input_coverage(width, height, |point| {
                    evaluator.coverage(mask, point)
                })?;
                let result = selection::refine(
                    coverage,
                    width as usize,
                    height as usize,
                    *offset,
                    *edge_radius,
                    guide.as_deref().map(Vec::as_slice),
                )?;
                self.selections.insert(id.to_owned(), result);
            }
            _ => {}
        }
        self.prepared_masks.insert(id.to_owned());
        Ok(())
    }

    fn evaluator(&self) -> MaskEvaluator<'_> {
        let input = &self.decoded.info.interpretation;
        MaskEvaluator {
            resources: self.resources,
            luminance: &self.luminance,
            selections: &self.selections,
            width: input.width,
            height: input.height,
        }
    }

    fn develop_compiled(&mut self, development: &Development) -> QResult<WorkingPixels> {
        self.develop_until(development, development.steps.len())
    }

    fn develop_until(&mut self, development: &Development, end: usize) -> QResult<WorkingPixels> {
        let plan = &development.plan;
        let cached = self.checkpoints.and_then(|cache| {
            development
                .cuts
                .range(..=end)
                .rev()
                .find_map(|(position, key)| cache.get(key).map(|pixels| (*position, pixels)))
        });
        let (start, mut pixels) = if let Some(cached) = cached {
            cached
        } else {
            let pixels = Arc::new(build_working_pixels(self.decoded, &plan.recipe)?);
            self.retain_cut(development, 0, &pixels);
            (0, pixels)
        };
        if start < end {
            // Only dependencies of operations downstream of a reusable cut need evaluation.
            self.prepare_masks(development.steps[start..end].iter().flat_map(|&index| {
                match &plan.steps[index].kind {
                    PlanStepKind::Operation { node, .. } => operation_masks(node),
                    _ => unreachable!("working steps are operations"),
                }
            }))?;
        }
        for (index, &step) in development.steps[..end].iter().enumerate().skip(start) {
            self.apply_step(plan, step, working_mut(&mut pixels)?)?;
            self.retain_cut(development, index + 1, &pixels);
        }
        Ok(pixels)
    }

    fn retain_cut(&self, development: &Development, position: usize, pixels: &WorkingPixels) {
        if let Some((cache, key)) = self.checkpoints.zip(development.cuts.get(&position)) {
            cache.insert(key, Arc::clone(pixels));
        }
    }

    fn apply_step(
        &mut self,
        plan: &ResolvedPlan,
        index: usize,
        pixels: &mut Vec<[f32; 4]>,
    ) -> QResult<()> {
        let PlanStepKind::Operation { node, stage } = &plan.steps[index].kind else {
            unreachable!("working steps are operations");
        };
        let interpretation = &plan.recipe.source.interpretation;
        let (width, height) = (interpretation.width, interpretation.height);
        if *stage == Stage::Optics {
            if matches!(node.kind.as_str(), "defringe" | "chroma_moire") {
                let evaluator = self.evaluator();
                return optical_artifacts::apply(node, pixels, width, height, |index| {
                    node.mask.as_ref().map_or(1.0, |mask| {
                        evaluator.coverage(mask, pixel_center(index, width))
                    })
                });
            }
            return optics::apply_optics(pixels, node, interpretation);
        }
        if node.kind == "remove" {
            let evaluator = self.evaluator();
            let target = node.mask.as_deref().ok_or_else(|| {
                Error::new("invalid_parameter", "Remove requires a target mask")
                    .field("mask")
                    .node(&node.id)
            })?;
            let sampling = node
                .params
                .get("sampling_mask")
                .and_then(serde_json::Value::as_str);
            let protection = node
                .params
                .get("protection_mask")
                .and_then(serde_json::Value::as_str);
            let guides = adjust::parameter_value::<Vec<Vec<[f64; 2]>>>(node, "guides")?;
            let regions = if node.params.contains_key("donor_regions") {
                adjust::parameter_value(node, "donor_regions")?
            } else {
                Vec::new()
            };
            return remove::apply_remove(
                pixels,
                width,
                height,
                remove::RemoveMasks {
                    target,
                    sampling,
                    protection,
                    regions: &regions,
                    coverage: &|mask, point| evaluator.coverage(mask, point),
                },
                &guides,
                number(node, "grain")? as f32,
            )
            .map_err(|error| error.node(&node.id));
        }
        if node.kind == "repair" {
            return repair::apply(node, pixels, &self.evaluator());
        }
        let sampling_revision = quanta_core::retouch_sample_revision(node);
        if let Some(revision) = sampling_revision {
            self.prepare_retouch_sample(node, revision)?;
        }
        let evaluator = self.evaluator();
        let coverage = |index| {
            node.mask.as_ref().map_or(1.0, |mask| {
                evaluator.coverage(mask, pixel_center(index, width))
            })
        };
        if node.kind == "mask_to_alpha" {
            return cutout::apply(node, pixels, width, height, coverage);
        }
        if let Some(digest) = quanta_core::adaptive_grade_lut(node) {
            let bytes = adaptive_lut::load(&self.resources, digest, node)?;
            let lut = AdaptiveLut::from_bytes(quanta_core::ADAPTIVE_GRADE_LUT_DIMENSION, bytes)?;
            let strength = number(node, "strength")? as f32;
            for (index, pixel) in pixels.iter_mut().enumerate() {
                *pixel = lut.grade(*pixel, strength, coverage(index));
            }
            return Ok(());
        }
        let sample = sampling_revision
            .and_then(|revision| self.retouch_samples.get(revision))
            .map(|pixels| pixels.as_slice());
        adjust::apply(node, pixels, width, height, sample, coverage)
    }

    fn prepare_retouch_sample(&mut self, node: &quanta_core::Node, revision: &str) -> QResult<()> {
        if !self.retouch_samples.contains_key(revision) {
            let sample = self.develop_retained(revision, |error| {
                error
                    .field("params.sample_revision")
                    .node(&node.id)
                    .detail("revision", revision)
            })?;
            self.retouch_samples.insert(revision.to_owned(), sample);
        }
        Ok(())
    }

    fn develop_retained(
        &mut self,
        revision: &str,
        annotate: impl FnOnce(Error) -> Error,
    ) -> QResult<WorkingPixels> {
        let development = &self.inputs.retained[revision];
        verify_decoded(self.decoded, &development.plan.recipe).map_err(annotate)?;
        self.develop_compiled(development)
    }
}

fn verify_decoded(decoded: &DecodedImage, recipe: &Recipe) -> QResult<()> {
    recipe.require_renderer()?;
    if decoded.info.interpretation != recipe.source.interpretation
        || decoded.info.plane != recipe.source.plane
    {
        return Err(Error::new(
            "source_mismatch",
            "Decoded samples differ from the recorded interpretation",
        )
        .field("source"));
    }
    Ok(())
}
