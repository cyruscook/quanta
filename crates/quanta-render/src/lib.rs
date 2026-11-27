//! Scalar, deterministic reference rendering and measurement.

mod geometry;
mod masks;
mod measure;
mod pixels;

use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufWriter, Write},
};

use quanta_core::{Error, Frame, InputDomain, QResult, Recipe, Rect};
use quanta_io::DecodedImage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use geometry::{Affine, Geometry};
use masks::{MaskEvaluator, mask_dependencies};
use pixels::{build_working_pixels, convert_output, resize, sharpen};

pub use geometry::point_to_source;
pub use masks::{MaskResources, create_mask};
pub use measure::{
    ChannelMeasurement, Comparison, ComparisonChannel, MeasureSpec, MeasureStage, Measurement,
    compare, measure,
};

pub const PIXEL_FORMAT: &str = "rgba-f32-le";
const BACKEND: &str = "scalar-cpu-v1";
const MAX_PIXELS: u64 = 64_000_000;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputProfile {
    #[default]
    Srgb,
    LinearSrgb,
    Working,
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
    pub quality: Quality,
    pub overlay: Option<String>,
    pub coverage: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderSettings {
    pub renderer_version: String,
    pub profile: OutputProfile,
    pub quality: Quality,
    pub working_domain: String,
    pub view: String,
    pub full_width: u32,
    pub full_height: u32,
    pub region: Rect,
    pub overlay: Option<String>,
    pub coverage: Option<String>,
    pub backend: String,
    pub precision: String,
    pub resampling: String,
    pub edge_handling: String,
    pub sharpening: Vec<SharpenSettings>,
    pub pixel_format: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharpenSettings {
    pub amount: f32,
    pub radius_x: u32,
    pub radius_y: u32,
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
    let mut pipeline = Pipeline::new(decoded, recipe, resources)?;
    let interpretation = &recipe.source.interpretation;
    let geometry = geometry_for(recipe)?;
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
    if spec.profile == OutputProfile::Working && (spec.overlay.is_some() || spec.coverage.is_some())
    {
        return Err(Error::new(
            "invalid_parameter",
            "Mask visualization requires an output profile",
        )
        .field("profile"));
    }
    let sx = f64::from(full_width) / f64::from(geometry.width);
    let sy = f64::from(full_height) / f64::from(geometry.height);
    let to_full = geometry.source_to_canvas.then(Affine::scale(sx, sy));
    let to_region = to_full.then(Affine::translate(
        -f64::from(region.x),
        -f64::from(region.y),
    ));
    let sharpening = if spec.profile == OutputProfile::Working || spec.coverage.is_some() {
        Vec::new()
    } else {
        recipe
            .operations
            .iter()
            .filter(|node| node.kind == "sharpen")
            .map(|node| {
                let radius = number(node, "radius")?;
                Ok(SharpenSettings {
                    amount: number(node, "amount")? as f32,
                    radius_x: (radius * sx).round().min(f64::from(full_width)) as u32,
                    radius_y: (radius * sy).round().min(f64::from(full_height)) as u32,
                })
            })
            .collect::<QResult<Vec<_>>>()?
    };
    let settings = RenderSettings {
        renderer_version: recipe.renderer_version.clone(),
        profile: spec.profile,
        quality: spec.quality,
        working_domain: recipe.baseline.working_space.clone(),
        view: match (spec.profile, spec.coverage.is_some()) {
            (_, true) => "mask-coverage".into(),
            (OutputProfile::Working, _) => "working-identity".into(),
            (OutputProfile::LinearSrgb, _) => "linear-srgb-sdr".into(),
            (OutputProfile::Srgb, _) => recipe.baseline.view.clone(),
        },
        full_width,
        full_height,
        region,
        overlay: spec.overlay.clone(),
        coverage: spec.coverage.clone(),
        backend: BACKEND.into(),
        precision: "ieee754-binary32-pixels-binary64-coordinates".into(),
        resampling: "bilinear-straight-alpha-v1".into(),
        edge_handling: "clamp-to-canvas".into(),
        sharpening,
        pixel_format: PIXEL_FORMAT.into(),
    };
    let frame = Frame {
        id: hash_value(&(revision_id, recipe.digest(), &settings, to_region.0))?,
        source_fingerprint: pipeline.fingerprint.clone(),
        revision: revision_id.to_owned(),
        width: region.width,
        height: region.height,
        region,
        full_width,
        full_height,
        source_to_frame: to_region.0,
    };

    let visualize = spec.coverage.as_ref().or(spec.overlay.as_ref());
    if let Some(mask) = visualize {
        pipeline.prepare_masks([mask.as_str()])?;
    }
    let mut full = if spec.coverage.is_some() {
        pixels::allocate_pixels(pixel_count(full_width, full_height)?)?
    } else {
        let mut working = pipeline.develop(recipe)?;
        convert_output(&mut working, interpretation.domain, spec.profile);
        let mut output = if to_full == geometry::IDENTITY
            && full_width == interpretation.width
            && full_height == interpretation.height
        {
            working
        } else {
            resize(
                &working,
                interpretation.width,
                geometry,
                full_width,
                full_height,
                to_full,
            )?
        };
        for sharpen_settings in &settings.sharpening {
            sharpen(&mut output, full_width, full_height, sharpen_settings)?;
        }
        output
    };
    if let Some(mask) = visualize {
        let to_source = to_full.inverse()?;
        let evaluator = pipeline.evaluator();
        for (index, pixel) in full.iter_mut().enumerate() {
            let point = pixel_center(index, full_width);
            let coverage = evaluator.coverage(mask, to_source.point(point));
            if spec.coverage.is_some() {
                *pixel = [coverage, coverage, coverage, 1.0];
            } else {
                let opacity = 0.5 * coverage;
                for (channel, tint) in pixel[..3].iter_mut().zip([1.0, 0.0, 0.0]) {
                    *channel = *channel * (1.0 - opacity) + tint * opacity;
                }
            }
        }
    }
    let pixels = if region == full_rect {
        full
    } else {
        crop_pixels(&full, full_width, region)?
    };
    Ok(Rendered {
        frame,
        settings,
        pixel_digest: pixel_digest(&pixels),
        pixels,
    })
}

pub fn validate_geometry(recipe: &Recipe) -> QResult<()> {
    geometry_for(recipe).map(|_| ())
}

fn geometry_for(recipe: &Recipe) -> QResult<Geometry> {
    let input = &recipe.source.interpretation;
    pixel_count(input.width, input.height)?;
    let mut geometry = Geometry::oriented(input.width, input.height, input.orientation)?;
    for node in &recipe.operations {
        geometry.apply(node)?;
    }
    Ok(geometry)
}

fn output_dimensions(spec: &RenderSpec, geometry: Geometry) -> QResult<(u32, u32)> {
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

pub(crate) fn pixel_count(width: u32, height: u32) -> QResult<usize> {
    let count = u64::from(width) * u64::from(height);
    if !(1..=MAX_PIXELS).contains(&count) || count > isize::MAX as u64 / 32 {
        return Err(Error::new(
            "unsupported_dimensions",
            "Pixel grid lies outside the supported dimensions",
        )
        .field("resolution")
        .detail("max_pixels", MAX_PIXELS));
    }
    Ok(count as usize)
}

pub(crate) fn pixel_center(index: usize, width: u32) -> [f64; 2] {
    [
        ((index % width as usize) as f64) + 0.5,
        ((index / width as usize) as f64) + 0.5,
    ]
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
    fingerprint: String,
    luminance: BTreeMap<String, Vec<f32>>,
    active_revisions: BTreeSet<String>,
}

impl<'a> Pipeline<'a> {
    fn new(
        decoded: &'a DecodedImage,
        recipe: &Recipe,
        resources: MaskResources<'a>,
    ) -> QResult<Self> {
        verify_recipe(decoded, recipe)?;
        Ok(Self::with_source(
            decoded,
            recipe.source.fingerprint(),
            resources,
        ))
    }

    fn for_frame(decoded: &'a DecodedImage, frame: &Frame, resources: MaskResources<'a>) -> Self {
        Self::with_source(decoded, frame.source_fingerprint.clone(), resources)
    }

    fn with_source(
        decoded: &'a DecodedImage,
        fingerprint: String,
        resources: MaskResources<'a>,
    ) -> Self {
        Self {
            decoded,
            resources,
            fingerprint,
            luminance: BTreeMap::new(),
            active_revisions: BTreeSet::new(),
        }
    }

    fn prepare_masks<'b>(&mut self, ids: impl IntoIterator<Item = &'b str>) -> QResult<()> {
        let mut luminance_revisions = BTreeMap::new();
        let mut active = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for id in ids {
            mask_dependencies(
                self.resources,
                id,
                &self.fingerprint,
                &mut seen,
                &mut active,
                &mut luminance_revisions,
            )?;
        }
        for (revision, mask) in luminance_revisions {
            if self.luminance.contains_key(&revision) {
                continue;
            }
            if !self.active_revisions.insert(revision.clone()) {
                return Err(Error::new(
                    "mask_cycle",
                    "A luminance mask depends on its own developed pixels",
                )
                .field("mask")
                .detail("mask", mask.as_str())
                .detail("revision", revision));
            }
            let recipe = self.resources.recipes.get(&revision).ok_or_else(|| {
                Error::new(
                    "frame_mismatch",
                    "The luminance mask needs its retained source revision",
                )
                .field("mask")
                .detail("mask", mask.as_str())
                .detail("revision", revision.as_str())
            })?;
            if recipe.source.fingerprint() != self.fingerprint {
                return Err(Error::new(
                    "frame_mismatch",
                    "The luminance mask source revision is incompatible",
                )
                .field("mask")
                .detail("mask", mask.as_str())
                .detail("revision", revision));
            }
            verify_recipe(self.decoded, recipe)
                .map_err(|error| error.detail("mask", mask.as_str()))?;
            let domain = recipe.source.interpretation.domain;
            let pixels = self.develop(recipe)?;
            let values = pixels
                .into_iter()
                .map(|p| {
                    let [r, g, b] = [p[0], p[1], p[2]].map(|channel| {
                        if domain == InputDomain::DisplayReferred {
                            pixels::srgb_to_linear(channel.clamp(0.0, 1.0))
                        } else {
                            channel
                        }
                    });
                    if p[3] > 0.0 {
                        (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b))
                            .max(0.0) as f32
                    } else {
                        0.0
                    }
                })
                .collect();
            self.active_revisions.remove(&revision);
            self.luminance.insert(revision, values);
        }
        Ok(())
    }

    fn evaluator(&self) -> MaskEvaluator<'_> {
        let input = &self.decoded.info.interpretation;
        MaskEvaluator {
            resources: self.resources,
            luminance: &self.luminance,
            width: input.width,
            height: input.height,
        }
    }

    fn develop(&mut self, recipe: &Recipe) -> QResult<Vec<[f32; 4]>> {
        self.prepare_masks(
            recipe
                .operations
                .iter()
                .filter_map(|node| node.mask.as_deref()),
        )?;
        let mut pixels = build_working_pixels(self.decoded, recipe)?;
        let evaluator = self.evaluator();
        let width = recipe.source.interpretation.width;
        for node in &recipe.operations {
            if node.kind != "exposure" {
                continue;
            }
            let gain = libm::exp2f(number(node, "ev")? as f32);
            for (index, pixel) in pixels.iter_mut().enumerate() {
                let coverage = node.mask.as_ref().map_or(1.0, |mask| {
                    evaluator.coverage(mask, pixel_center(index, width))
                });
                let factor = 1.0 + coverage * (gain - 1.0);
                for channel in &mut pixel[..3] {
                    *channel *= factor;
                    if !channel.is_finite() {
                        return Err(Error::new(
                            "render_error",
                            "Exposure produced a nonfinite working sample",
                        )
                        .node(&node.id));
                    }
                }
            }
        }
        Ok(pixels)
    }
}

fn verify_recipe(decoded: &DecodedImage, recipe: &Recipe) -> QResult<()> {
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
    if recipe.baseline != quanta_core::Baseline::for_domain(recipe.source.interpretation.domain) {
        return Err(Error::new(
            "renderer_unavailable",
            "The baseline working space or view is unavailable",
        )
        .field("baseline"));
    }
    for node in &recipe.operations {
        let schema = quanta_core::operation_schema(&node.kind, node.version)
            .map_err(|error| error.node(&node.id))?;
        if !schema
            .domains
            .contains(&recipe.source.interpretation.domain)
            || (node.mask.is_some() && !schema.supports_mask)
        {
            return Err(Error::new(
                "unsupported_operation",
                "Operation does not support this source or mask",
            )
            .node(&node.id));
        }
    }
    Ok(())
}
