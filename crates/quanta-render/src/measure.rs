use quanta_core::{Affine, Error, Frame, QResult, Rect};
use quanta_io::{DecodedImage, DecodedPixels, quantize_sample};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::geometry::{Mapping, contains, frame_mapping_error};
use crate::pixels::{PixelBounds, allocate_pixels, raw_site, sample_bilinear, validate_raw};
use crate::{
    MaskResources, OutputProfile, Pipeline, Rendered, pixel_center, pixel_count, pixel_digest,
};

const CHANNELS: [&str; 3] = ["red", "green", "blue"];

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasureStage {
    #[default]
    Output,
    Working,
    Capture,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct MeasureSpec {
    pub stage: MeasureStage,
    pub mask: Option<String>,
    /// Rectangle on the observed frame, with coordinates relative to its origin.
    pub region: Option<Rect>,
    pub point: Option<[f64; 2]>,
    /// Threshold in normalized output values, inclusive.
    pub threshold: f64,
    /// Inclusive joint RGB black threshold in 8-bit sRGB codes. Requires sRGB output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub black_threshold_srgb8: Option<u8>,
    pub bins: u32,
    /// Requested quantiles on the interval 0–1.
    pub percentiles: Vec<f64>,
}

impl Default for MeasureSpec {
    fn default() -> Self {
        Self {
            stage: MeasureStage::Output,
            mask: None,
            region: None,
            point: None,
            threshold: 1.0,
            black_threshold_srgb8: None,
            bins: 32,
            percentiles: vec![0.01, 0.5, 0.99],
        }
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct Measurement {
    pub stage: MeasureStage,
    pub units: String,
    pub profile: OutputProfile,
    pub frame: String,
    pub region: Rect,
    pub point: Option<[f64; 2]>,
    pub mask: Option<String>,
    pub sample_count: u64,
    pub weight: f64,
    pub channels: [ChannelMeasurement; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub black: Option<BlackMeasurement>,
}

/// Joint RGB coverage measured on quantized straight sRGB samples.
#[derive(Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct BlackMeasurement {
    pub threshold_srgb8: u8,
    pub exact_weight: f64,
    pub exact_fraction: Option<f64>,
    pub near_weight: f64,
    pub near_fraction: Option<f64>,
}

impl BlackMeasurement {
    fn record(&mut self, pixel: [f32; 4], weight: f32) {
        if weight <= 0.0 {
            return;
        }
        let brightest = pixel[0].max(pixel[1]).max(pixel[2]);
        let code = quantize_sample(brightest, 255);
        if code == 0 {
            self.exact_weight += f64::from(weight);
        }
        if code <= u16::from(self.threshold_srgb8) {
            self.near_weight += f64::from(weight);
        }
    }

    fn with_fractions(mut self, weight: f64) -> Self {
        if weight > 0.0 {
            self.exact_fraction = Some(self.exact_weight / weight);
            self.near_fraction = Some(self.near_weight / weight);
        }
        self
    }
}

#[derive(Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct ChannelMeasurement {
    pub channel: String,
    pub sample_count: u64,
    pub weight: f64,
    pub minimum: Option<f32>,
    pub maximum: Option<f32>,
    pub mean: Option<f64>,
    pub histogram: Vec<f64>,
    pub histogram_range: [f64; 2],
    pub percentiles: Vec<Percentile>,
    pub thresholds: Vec<f64>,
    pub clipped_weight: f64,
    pub clipped_fraction: Option<f64>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct Percentile {
    pub quantile: f64,
    pub value: Option<f32>,
}

#[derive(Default)]
struct Samples {
    values: Vec<(f32, f32)>,
    weight: f64,
    sum: f64,
    clipped: f64,
    count: u64,
    thresholds: Vec<f64>,
}

impl Samples {
    fn record(&mut self, value: f32, weight: f32, threshold: Option<f64>) {
        self.count += 1;
        if let Some(threshold) = threshold {
            if !self.thresholds.contains(&threshold) {
                self.thresholds.push(threshold);
            }
            if f64::from(value) >= threshold {
                self.clipped += f64::from(weight);
            }
        }
        if weight > 0.0 {
            self.values.push((value, weight));
            self.weight += f64::from(weight);
            self.sum += f64::from(weight) * f64::from(value);
        }
    }

    fn finish(mut self, channel: &'static str, spec: &MeasureSpec) -> ChannelMeasurement {
        self.values.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        self.thresholds.sort_unstable_by(f64::total_cmp);
        let minimum = self.values.first().map(|(value, _)| *value);
        let maximum = self.values.last().map(|(value, _)| *value);
        let histogram_range = match spec.stage {
            MeasureStage::Output => [0.0, 1.0],
            MeasureStage::Capture => [0.0, 65536.0],
            MeasureStage::Working => [
                f64::from(minimum.unwrap_or(0.0)),
                f64::from(maximum.unwrap_or(1.0)),
            ],
        };
        let length = histogram_range[1] - histogram_range[0];
        let mut histogram = vec![0.0; spec.bins as usize];
        for &(value, weight) in &self.values {
            let offset = f64::from(value) - histogram_range[0];
            let bin = if length > 0.0 {
                (offset / length * f64::from(spec.bins)) as usize
            } else {
                0
            };
            histogram[bin.min(spec.bins as usize - 1)] += f64::from(weight);
        }
        let percentiles = spec
            .percentiles
            .iter()
            .map(|&quantile| {
                let mut accumulated = 0.0;
                let threshold = self.weight * quantile;
                let value = self
                    .values
                    .iter()
                    .find_map(|&(value, weight)| {
                        accumulated += f64::from(weight);
                        (accumulated >= threshold).then_some(value)
                    })
                    .or(maximum);
                Percentile { quantile, value }
            })
            .collect();
        ChannelMeasurement {
            channel: channel.into(),
            sample_count: self.count,
            weight: self.weight,
            minimum,
            maximum,
            mean: (self.weight > 0.0).then(|| self.sum / self.weight),
            histogram,
            histogram_range,
            percentiles,
            thresholds: self.thresholds,
            clipped_weight: self.clipped,
            clipped_fraction: (self.weight > 0.0 && spec.stage != MeasureStage::Working)
                .then(|| self.clipped / self.weight),
        }
    }
}

pub fn measure(
    decoded: &DecodedImage,
    rendered: &Rendered,
    spec: &MeasureSpec,
    resources: MaskResources<'_>,
) -> QResult<Measurement> {
    measure_with_checkpoints(decoded, rendered, spec, resources, None)
}

pub fn measure_with_checkpoints(
    decoded: &DecodedImage,
    rendered: &Rendered,
    spec: &MeasureSpec,
    resources: MaskResources<'_>,
    checkpoints: Option<&crate::CheckpointCache>,
) -> QResult<Measurement> {
    measure_observation(Some(decoded), rendered, spec, resources, checkpoints)
}

/// Measure an admitted observation independently of source decoding when the target
/// consumes only its output pixels.
pub fn measure_observation(
    decoded: Option<&DecodedImage>,
    rendered: &Rendered,
    spec: &MeasureSpec,
    resources: MaskResources<'_>,
    checkpoints: Option<&crate::CheckpointCache>,
) -> QResult<Measurement> {
    let frame = &rendered.frame;
    let region = spec.region.unwrap_or(Rect {
        x: 0,
        y: 0,
        width: frame.width,
        height: frame.height,
    });
    let invalid = |field, message| Error::new("invalid_parameter", message).field(field);
    if !region.fits(frame.width, frame.height) {
        return Err(invalid(
            "measurement.region",
            "Measurement region exceeds the observed frame or is empty",
        ));
    }
    if spec.bins == 0 || spec.bins > 4096 {
        return Err(invalid(
            "measurement.bins",
            "Histogram bin count must be between 1 and 4096",
        ));
    }
    if spec.percentiles.len() > 256 || spec.percentiles.iter().any(|q| !(0.0..=1.0).contains(q)) {
        return Err(invalid(
            "measurement.percentiles",
            "Provide up to 256 quantiles, each between zero and one",
        ));
    }
    if spec.stage == MeasureStage::Output && !(0.0..=1.0).contains(&spec.threshold) {
        return Err(invalid(
            "measurement.threshold",
            "Output threshold must lie between zero and one",
        ));
    }
    if spec.black_threshold_srgb8.is_some()
        && (spec.stage != MeasureStage::Output || rendered.settings.profile != OutputProfile::Srgb)
    {
        return Err(invalid(
            "measurement.black_threshold_srgb8",
            "Joint RGB black measurements require the output stage and sRGB profile",
        ));
    }
    match (spec.stage, rendered.settings.profile) {
        (MeasureStage::Working, OutputProfile::Working) | (MeasureStage::Capture, _) => {}
        (MeasureStage::Working, _) | (MeasureStage::Output, OutputProfile::Working) => {
            return Err(invalid(
                "measurement.stage",
                "The render profile is incompatible with the requested measurement stage",
            ));
        }
        (MeasureStage::Output, _)
            if rendered.settings.coverage.is_some() || rendered.settings.overlay.is_some() =>
        {
            return Err(invalid(
                "measurement.stage",
                "Photographic output measurements require developed RGB pixels",
            ));
        }
        (MeasureStage::Output, _) => {}
    }
    if let Some(point) = spec.point
        && !contains(
            region.width,
            region.height,
            [
                point[0] - f64::from(region.x),
                point[1] - f64::from(region.y),
            ],
        )
    {
        return Err(invalid(
            "measurement.point",
            "Sample point lies outside the requested frame region",
        ));
    }
    let mask_program = if let Some(id) = spec.mask.as_deref() {
        let source = decoded.ok_or_else(|| missing_measurement_source("measurement.mask"))?;
        let interpretation = &source.info.interpretation;
        let grid = quanta_core::PlanGrid {
            space: quanta_core::GridSpace::Source,
            width: interpretation.width,
            height: interpretation.height,
        };
        let mut compiler =
            crate::graph::Compiler::for_source(frame.source_fingerprint.clone(), grid, resources);
        compiler.mask(id)?;
        Some((id, source, compiler.inputs))
    } else {
        None
    };
    let mut mask_pipeline = None;
    if let Some((id, source, inputs)) = &mask_program {
        let mut pipeline = Pipeline::new(source, resources, inputs, checkpoints);
        pipeline.prepare_masks([*id])?;
        mask_pipeline = Some((*id, pipeline));
    }
    let mask = mask_pipeline
        .as_ref()
        .map(|(id, pipeline)| (*id, pipeline.evaluator()));
    let coverage = |source| {
        mask.as_ref()
            .map_or(1.0, |(id, evaluator)| evaluator.coverage(id, source))
    };
    let mapping = Mapping::frame(frame)?;
    let source_point = spec
        .point
        .map(|point| {
            mapping
                .to_source(point)
                .ok_or_else(|| frame_mapping_error(&frame.id).field("measurement.point"))
        })
        .transpose()?;
    let mut samples = [Samples::default(), Samples::default(), Samples::default()];
    let mut count = 0;
    let mut weight = 0.0;
    let mut black = spec
        .black_threshold_srgb8
        .map(|threshold_srgb8| BlackMeasurement {
            threshold_srgb8,
            exact_weight: 0.0,
            exact_fraction: None,
            near_weight: 0.0,
            near_fraction: None,
        });
    let units = match spec.stage {
        MeasureStage::Capture => {
            let decoded = decoded.ok_or_else(|| missing_measurement_source("measurement.stage"))?;
            let DecodedPixels::Raw(plane) = &decoded.pixels else {
                return Err(Error::new(
                    "unsupported_measurement",
                    "Capture saturation requires uncalibrated RAW samples",
                )
                .field("measurement.stage"));
            };
            let input = &decoded.info.interpretation;
            validate_raw(plane, input.width, input.height)?;
            let [left, top, right, bottom] = plane.active_area;
            let site = source_point.map(|[x, y]| {
                [
                    left + (x.floor() as u32).min(input.width - 1),
                    top + (y.floor() as u32).min(input.height - 1),
                ]
            });
            let (xs, ys) = site.map_or((left..right, top..bottom), |[x, y]| (x..x + 1, y..y + 1));
            for y in ys {
                for x in xs.clone() {
                    let local_site = [x - left, y - top];
                    let source = local_site.map(|v| f64::from(v) + 0.5);
                    let in_region = mapping.map_from_source(source).is_some_and(|mapped| {
                        contains(
                            region.width,
                            region.height,
                            [
                                mapped[0] - f64::from(region.x),
                                mapped[1] - f64::from(region.y),
                            ],
                        )
                    });
                    if site.is_none() && !in_region {
                        continue;
                    }
                    let local_weight = coverage(source);
                    let mosaic_channel = plane.layout.mosaic_channel(x, y);
                    for (channel, samples) in samples.iter_mut().enumerate() {
                        if mosaic_channel.is_none_or(|known| known == channel) {
                            let (value, _, white) = raw_site(plane, x, y, channel);
                            samples.record(value, local_weight, Some(f64::from(white)));
                            count += 1;
                            weight += f64::from(local_weight);
                        }
                    }
                }
            }
            "raw-code-value"
        }
        MeasureStage::Working | MeasureStage::Output => {
            if rendered.pixels.len() != pixel_count(frame.width, frame.height)? {
                return Err(Error::new(
                    "render_error",
                    "Rendered pixel count disagrees with its frame",
                ));
            }
            let selection = spec.point.map_or(region, |[x, y]| Rect {
                x: x.floor() as u32,
                y: y.floor() as u32,
                width: 1,
                height: 1,
            });
            let threshold = (spec.stage == MeasureStage::Output).then_some(spec.threshold);
            for y in selection.y..selection.y + selection.height {
                for x in selection.x..selection.x + selection.width {
                    let pixel = rendered.pixels[y as usize * frame.width as usize + x as usize];
                    let local_weight = if spec.mask.is_some() {
                        let point = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                        pixel[3] * mapping.to_source(point).map_or(0.0, coverage)
                    } else {
                        pixel[3]
                    };
                    for (channel, samples) in samples.iter_mut().enumerate() {
                        samples.record(pixel[channel], local_weight, threshold);
                    }
                    if let Some(black) = &mut black {
                        black.record(pixel, local_weight);
                    }
                    count += 1;
                    weight += f64::from(local_weight);
                }
            }
            match spec.stage {
                MeasureStage::Working => rendered.settings.working_domain.as_str(),
                _ => "normalized-output-channel",
            }
        }
    };
    let [r, g, b] = samples;
    let channels = [
        r.finish(CHANNELS[0], spec),
        g.finish(CHANNELS[1], spec),
        b.finish(CHANNELS[2], spec),
    ];
    Ok(Measurement {
        stage: spec.stage,
        units: units.to_owned(),
        profile: rendered.settings.profile,
        frame: frame.id.clone(),
        region,
        point: spec.point,
        mask: spec.mask.clone(),
        sample_count: count,
        weight,
        channels,
        black: black.map(|black| black.with_fractions(weight)),
    })
}

fn missing_measurement_source(field: &str) -> Error {
    Error::new(
        "unsupported_measurement",
        "This measurement requires verified source samples",
    )
    .field(field)
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Comparison {
    pub frame: Frame,
    pub left_revision: String,
    pub right_revision: String,
    pub alignment: String,
    pub numeric_domain: String,
    pub difference_scale: f32,
    pub sample_count: u64,
    pub weight: f64,
    pub channels: [ComparisonChannel; 3],
    pub difference_pixel_digest: String,
    #[serde(skip)]
    pub difference: Vec<[f32; 4]>,
    #[serde(skip)]
    pub left: Vec<[f32; 4]>,
    #[serde(skip)]
    pub right: Vec<[f32; 4]>,
}

#[derive(Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct ComparisonChannel {
    pub channel: String,
    pub mean_signed_difference: Option<f64>,
    pub mean_absolute_difference: Option<f64>,
    pub maximum_absolute_difference: Option<f64>,
}

pub fn compare(
    left: &Rendered,
    right: &Rendered,
    common_frame: Option<&Frame>,
    difference_scale: f32,
) -> QResult<Comparison> {
    compare_rendered(left, right, common_frame, difference_scale, true)
}

/// Align two revisions after each has been rendered through its own view into a shared output profile.
pub fn compare_aligned(
    left: &Rendered,
    right: &Rendered,
    common_frame: Option<&Frame>,
    difference_scale: f32,
) -> QResult<Comparison> {
    compare_rendered(left, right, common_frame, difference_scale, false)
}

fn compare_rendered(
    left: &Rendered,
    right: &Rendered,
    common_frame: Option<&Frame>,
    difference_scale: f32,
    require_same_view: bool,
) -> QResult<Comparison> {
    let mismatch = |message| Error::new("frame_mismatch", message).field("frame");
    if !difference_scale.is_finite() || difference_scale <= 0.0 {
        return Err(Error::new(
            "invalid_parameter",
            "Difference scaling must be finite and positive",
        )
        .field("difference_scale"));
    }
    if left.frame.source_fingerprint != right.frame.source_fingerprint {
        return Err(mismatch(
            "Comparison requires two revisions of the same source",
        ));
    }
    let same_view = left.settings.view == right.settings.view
        && left.settings.working_domain == right.settings.working_domain;
    if left.settings.profile != right.settings.profile
        || left.settings.proof != right.settings.proof
        || left.settings.gamut_mapping != right.settings.gamut_mapping
        || (require_same_view && !same_view)
    {
        return Err(Error::new(
            "invalid_parameter",
            "Comparison requires the same numeric domain and view",
        )
        .field("profile"));
    }
    if !require_same_view && left.settings.profile == OutputProfile::Working {
        return Err(Error::new(
            "invalid_request",
            "Aligned previews require an output profile",
        )
        .field("profile"));
    }
    let same_geometry = left.frame.width == right.frame.width
        && left.frame.height == right.frame.height
        && left.frame.source_to_frame == right.frame.source_to_frame
        && left.frame.geometry == right.frame.geometry;
    let frame = match common_frame {
        Some(frame) if frame.source_fingerprint == left.frame.source_fingerprint => frame,
        Some(frame) => {
            return Err(
                mismatch("Common frame belongs to a different source interpretation")
                    .detail("frame", frame.id.as_str()),
            );
        }
        None if same_geometry => &left.frame,
        None => {
            return Err(mismatch(
                "Different geometry requires an explicit common frame",
            ));
        }
    };
    let count = pixel_count(frame.width, frame.height)?;
    let from_common = Mapping::frame(frame)?;
    let to_left = Mapping::frame(&left.frame)?;
    let to_right = Mapping::frame(&right.frame)?;
    let mapper = |observed: &Frame| {
        if observed.source_to_frame == frame.source_to_frame && observed.geometry == frame.geometry
        {
            Some(Affine::IDENTITY)
        } else if let Some(from) = frame.source_to_frame
            && let Some(to) = observed.source_to_frame
        {
            Affine(from).inverse().map(|from| from.then(Affine(to)))
        } else {
            None
        }
    };
    let left_affine = mapper(&left.frame);
    let right_affine = mapper(&right.frame);
    for render in [left, right] {
        if render.pixels.len() != pixel_count(render.frame.width, render.frame.height)? {
            return Err(Error::new(
                "render_error",
                "Compared pixel count disagrees with its frame",
            ));
        }
    }
    let mut aligned_left = allocate_pixels(count)?;
    let mut aligned_right = allocate_pixels(count)?;
    let mut difference = allocate_pixels(count)?;
    let mut weight = 0.0;
    let mut sample_count = 0;
    let mut signed = [0.0; 3];
    let mut absolute = [0.0; 3];
    let mut maximum = [0.0_f64; 3];
    let sample = |render: &Rendered, point| {
        let (width, height) = (render.frame.width, render.frame.height);
        contains(width, height, point).then(|| {
            sample_bilinear(
                &render.pixels,
                width,
                PixelBounds {
                    left: 0,
                    top: 0,
                    right: width,
                    bottom: height,
                },
                point,
            )
        })
    };
    for index in 0..count {
        let point = pixel_center(index, frame.width);
        let source = from_common.to_source(point);
        let align = |render, affine: Option<Affine>, map: Mapping<'_>| {
            let mapped = if let Some(affine) = affine {
                Some(affine.point(point))
            } else {
                source.and_then(|source| map.map_from_source(source))
            };
            mapped.and_then(|mapped| sample(render, mapped))
        };
        let lp = align(left, left_affine, to_left);
        let rp = align(right, right_affine, to_right);
        aligned_left[index] = lp.unwrap_or([0.0; 4]);
        aligned_right[index] = rp.unwrap_or([0.0; 4]);
        if let (Some(lp), Some(rp)) = (lp, rp) {
            sample_count += 1;
            let overlap = lp[3].min(rp[3]);
            weight += f64::from(overlap);
            if overlap > 0.0 {
                for channel in 0..3 {
                    let delta = f64::from(rp[channel]) - f64::from(lp[channel]);
                    signed[channel] += f64::from(overlap) * delta;
                    absolute[channel] += f64::from(overlap) * delta.abs();
                    maximum[channel] = maximum[channel].max(delta.abs());
                    difference[index][channel] =
                        (f64::from(difference_scale) * delta.abs()).clamp(0.0, 1.0) as f32;
                }
                difference[index][3] = overlap;
            }
        }
    }
    let channels = [0, 1, 2].map(|i| ComparisonChannel {
        channel: CHANNELS[i].into(),
        mean_signed_difference: (weight > 0.0).then(|| signed[i] / weight),
        mean_absolute_difference: (weight > 0.0).then(|| absolute[i] / weight),
        maximum_absolute_difference: (weight > 0.0).then_some(maximum[i]),
    });
    let numeric_domain = match left.settings.profile {
        OutputProfile::Working => left.settings.working_domain.as_str(),
        OutputProfile::LinearSrgb => "linear-srgb",
        OutputProfile::DisplayP3 => "display-p3",
        OutputProfile::Srgb if left.settings.proof.is_some() => "srgb-print-proof",
        OutputProfile::Srgb => "srgb-display",
    };
    Ok(Comparison {
        frame: frame.clone(),
        left_revision: left.frame.revision.clone(),
        right_revision: right.frame.revision.clone(),
        alignment: if common_frame.is_some() {
            "explicit-common-frame"
        } else {
            "identical-geometry"
        }
        .into(),
        numeric_domain: numeric_domain.into(),
        difference_scale,
        sample_count,
        weight,
        channels,
        difference_pixel_digest: pixel_digest(&difference),
        difference,
        left: aligned_left,
        right: aligned_right,
    })
}
