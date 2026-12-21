use std::f64::consts::{PI, TAU};

use quanta_core::{Error, MAX_BLUR_SIGMA, Node, QResult, SelectiveColorAnchor};

use crate::{
    frequency_heal::Bands,
    number, pixel_center,
    pixels::{
        PixelBounds, accumulate, allocation_error, associated, box_neighborhood, sample_bilinear,
    },
};

pub(crate) const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    sample: Option<&[[f32; 4]]>,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    match node.kind.as_str() {
        "exposure" => exposure(node, pixels, coverage),
        "film_grain" => crate::grain::apply(node, pixels, width, coverage),
        "tone_equalizer" => crate::tone_equalizer::apply(node, pixels, width, height, coverage),
        "dehaze" => crate::dehaze::apply(node, pixels, width, height, coverage),
        "denoise" if node.version == 1 => denoise(node, pixels, width, height, coverage),
        "denoise" => crate::detail::denoise(node, pixels, width, height, coverage),
        "texture" | "local_contrast" => {
            crate::detail::adjust_detail(node, pixels, width, height, coverage)
        }
        "blur" => blur(node, pixels, width, height, coverage),
        "highlight_diffusion" => {
            crate::highlight_diffusion::apply(node, pixels, width, height, coverage)
        }
        "clone" | "heal" => retouch(node, pixels, width, height, sample, coverage),
        _ => {
            if let Some(adjustment) = PointAdjustment::new(node)? {
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let weight = coverage(index);
                    if weight > 0.0 {
                        let input = [pixel[0], pixel[1], pixel[2]].map(f64::from);
                        if let Some(adjusted) = adjustment.evaluate(input) {
                            blend(node, pixel, adjusted, weight)?;
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

// Propagate a conservative absolute channel bound so that skipping pixels cannot
// hide a nonfinite result from an operation outside the requested region.
pub(crate) fn regional_bound(node: &Node, bound: f64) -> QResult<Option<f64>> {
    if node.mask.is_some()
        || matches!(
            node.kind.as_str(),
            "tone_equalizer" | "adaptive_grade" | "dehaze"
        )
    {
        return Ok(None);
    }
    let high = if node.kind == "exposure" {
        // The exact binary32 factor is computed as 1 + (gain - 1).
        let gain = libm::exp2f(number(node, "ev")? as f32);
        bound * f64::from(1.0 + (gain - 1.0))
    } else {
        match PointAdjustment::new(node)? {
            None => return Ok(Some(bound)),
            Some(PointAdjustment::Levels { black, scale }) => (bound + black.abs()) * scale.abs(),
            Some(PointAdjustment::Curve(_) | PointAdjustment::RgbCurves(_)) => bound + 1.0,
            Some(PointAdjustment::Contrast { factor, pivot }) => {
                pivot.abs() + (bound + pivot.abs()) * factor.abs()
            }
            Some(PointAdjustment::Saturation(factor)) => bound * (1.0 + 2.0 * factor.abs()),
            Some(PointAdjustment::Hue { .. }) => bound * 16.0,
            Some(PointAdjustment::Monochrome(weights)) => bound * row_sum(weights),
            Some(PointAdjustment::RgbMatrix(matrix)) => {
                bound * matrix.into_iter().map(row_sum).fold(0.0, f64::max)
            }
            Some(PointAdjustment::SelectiveColor(color)) => {
                bound
                    + color
                        .anchors
                        .iter()
                        .flat_map(|anchor| anchor.shift)
                        .map(f64::abs)
                        .fold(0.0, f64::max)
            }
            Some(PointAdjustment::LuminanceCurve(_) | PointAdjustment::HueGrade(_)) => {
                return Ok(None);
            }
        }
    };
    // Allow for binary32 rounding, and leave ample headroom for arithmetic near f32::MAX.
    let high = (high * 1.000_001).max(1.0);
    Ok((high.is_finite() && high <= f64::from(f32::MAX) / 4.0).then_some(high))
}

fn row_sum(weights: [f64; 3]) -> f64 {
    weights.into_iter().map(f64::abs).sum()
}

fn exposure(node: &Node, pixels: &mut [[f32; 4]], coverage: impl Fn(usize) -> f32) -> QResult<()> {
    let gain = libm::exp2f(number(node, "ev")? as f32);
    // Keep the established binary32 exposure arithmetic, including masked blending.
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let factor = 1.0 + coverage(index) * (gain - 1.0);
        for channel in &mut pixel[..3] {
            *channel *= factor;
            if !channel.is_finite() {
                return Err(nonfinite(node));
            }
        }
    }
    Ok(())
}

enum PointAdjustment {
    Levels { black: f64, scale: f64 },
    Curve(Vec<[f64; 2]>),
    LuminanceCurve(Vec<[f64; 2]>),
    RgbCurves([Option<Vec<[f64; 2]>>; 3]),
    Contrast { factor: f64, pivot: f64 },
    Saturation(f64),
    Hue { sine: f64, cosine: f64 },
    HueGrade(HueGrade),
    SelectiveColor(SelectiveColor),
    Monochrome([f64; 3]),
    RgbMatrix([[f64; 3]; 3]),
}

impl PointAdjustment {
    fn new(node: &Node) -> QResult<Option<Self>> {
        let parameter = |name| number(node, name);
        let adjustment = match node.kind.as_str() {
            "black_white_points" => {
                let (black, white) = (parameter("black")?, parameter("white")?);
                if black == 0.0 && white == 1.0 {
                    return Ok(None);
                }
                Self::Levels {
                    black,
                    scale: 1.0 / (white - black),
                }
            }
            "tone_curve" | "luminance_curve" => {
                let Some(points) = active_curve(node, "points")? else {
                    return Ok(None);
                };
                if node.kind == "luminance_curve" {
                    Self::LuminanceCurve(points)
                } else {
                    Self::Curve(points)
                }
            }
            "rgb_curves" => {
                let [red, green, blue] =
                    ["red", "green", "blue"].map(|name| active_curve(node, name));
                let curves = [red?, green?, blue?];
                if curves.iter().all(Option::is_none) {
                    return Ok(None);
                }
                Self::RgbCurves(curves)
            }
            "contrast" => {
                let factor = parameter("factor")?;
                if factor == 1.0 {
                    return Ok(None);
                }
                Self::Contrast {
                    factor,
                    pivot: parameter("pivot")?,
                }
            }
            "saturation" => {
                let factor = parameter("factor")?;
                if factor == 1.0 {
                    return Ok(None);
                }
                Self::Saturation(factor)
            }
            "hue" => {
                let degrees = parameter("degrees")?;
                if degrees == 0.0 {
                    return Ok(None);
                }
                let radians = degrees.to_radians();
                Self::Hue {
                    sine: libm::sin(radians),
                    cosine: libm::cos(radians),
                }
            }
            "hue_grade" => {
                let shift = parameter("shift_degrees")?.to_radians();
                let chroma_delta = parameter("chroma_factor")? - 1.0;
                let (lightness_delta, feather_fraction) = if node.version == 2 {
                    (
                        parameter("lightness_delta")?,
                        parameter("feather_fraction")?,
                    )
                } else {
                    (0.0, 1.0)
                };
                if shift == 0.0 && chroma_delta == 0.0 && lightness_delta == 0.0 {
                    return Ok(None);
                }
                Self::HueGrade(HueGrade {
                    center: parameter("center_degrees")?.to_radians(),
                    half_width: parameter("width_degrees")?.to_radians() * 0.5,
                    shift,
                    chroma_delta,
                    lightness_delta,
                    feather_fraction,
                })
            }
            "selective_color" => {
                let strength = parameter("strength")?;
                let anchors: Vec<SelectiveColorAnchor> = parameter_value(node, "anchors")?;
                if strength == 0.0 || anchors.iter().all(|anchor| anchor.source == anchor.target) {
                    return Ok(None);
                }
                Self::SelectiveColor(SelectiveColor {
                    strength,
                    anchors: anchors.into_iter().map(ColorAnchor::from).collect(),
                })
            }
            "monochrome" => {
                Self::Monochrome([parameter("red")?, parameter("green")?, parameter("blue")?])
            }
            "rgb_matrix" => {
                let matrix: [[f64; 3]; 3] = parameter_value(node, "matrix")?;
                if matrix == [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
                    return Ok(None);
                }
                Self::RgbMatrix(matrix)
            }
            _ => return Ok(None),
        };
        Ok(Some(adjustment))
    }

    fn evaluate(&self, input: [f64; 3]) -> Option<[f64; 3]> {
        Some(match self {
            Self::Levels { black, scale } => input.map(|value| (value - black) * scale),
            Self::Curve(points) => input.map(|value| curve(points, value)),
            Self::LuminanceCurve(points) => return luminance_curve(points, input),
            Self::RgbCurves(curves) => std::array::from_fn(|channel| {
                let value = input[channel];
                curves[channel]
                    .as_ref()
                    .map_or(value, |points| curve(points, value))
            }),
            Self::Contrast { factor, pivot } => input.map(|value| pivot + (value - pivot) * factor),
            Self::Saturation(factor) => {
                let y = linear_srgb_luminance(input);
                input.map(|value| y + (value - y) * factor)
            }
            Self::Hue { sine, cosine } => {
                let y = linear_srgb_luminance(input);
                let cr = input[0] - y;
                let cb = input[2] - y;
                let red = y + cr * cosine - cb * sine;
                let blue = y + cr * sine + cb * cosine;
                let green = (y - red * LUMA[0] - blue * LUMA[2]) / LUMA[1];
                [red, green, blue]
            }
            Self::Monochrome(weights) => [dot(input, *weights); 3],
            Self::RgbMatrix(matrix) => matrix.map(|row| dot(input, row)),
            Self::HueGrade(grade) => return grade.evaluate(input),
            Self::SelectiveColor(color) => return color.evaluate(input),
        })
    }
}

struct HueGrade {
    center: f64,
    half_width: f64,
    shift: f64,
    chroma_delta: f64,
    lightness_delta: f64,
    feather_fraction: f64,
}

impl HueGrade {
    fn evaluate(&self, rgb: [f64; 3]) -> Option<[f64; 3]> {
        let [lightness, a, b] = linear_srgb_to_oklab(rgb);
        let neutral_fade = neutral_fade(lightness, a, b);
        if neutral_fade == 0.0 {
            return None;
        }

        let hue = libm::atan2(b, a).rem_euclid(TAU);
        let separation = (hue - self.center).abs();
        let distance = separation.min(TAU - separation);
        if distance >= self.half_width {
            return None;
        }
        let feather_start = self.half_width * (1.0 - self.feather_fraction);
        let feather_width = self.half_width - feather_start;
        let offset = (distance - feather_start).max(0.0);
        let angular = 0.5 * (1.0 + libm::cos(PI * offset / feather_width));
        let neutral = neutral_fade * neutral_fade * (3.0 - 2.0 * neutral_fade);
        let strength = angular * neutral;
        if strength == 0.0 {
            return None;
        }

        let shift = self.shift * strength;
        let scale = 1.0 + self.chroma_delta * strength;
        let (sine, cosine) = libm::sincos(shift);
        let lightness = if self.lightness_delta == 0.0 {
            lightness
        } else {
            lightness + self.lightness_delta * strength
        };
        Some(oklab_to_linear_srgb([
            lightness,
            scale * (a * cosine - b * sine),
            scale * (a * sine + b * cosine),
        ]))
    }
}

struct SelectiveColor {
    anchors: Vec<ColorAnchor>,
    strength: f64,
}

struct ColorAnchor {
    source_lab: [f64; 3],
    radius_squared: f64,
    shift: [f64; 3],
    target: [f64; 3],
}

impl From<SelectiveColorAnchor> for ColorAnchor {
    fn from(anchor: SelectiveColorAnchor) -> Self {
        Self {
            source_lab: linear_srgb_to_oklab(anchor.source),
            radius_squared: anchor.radius * anchor.radius,
            shift: std::array::from_fn(|index| anchor.target[index] - anchor.source[index]),
            target: anchor.target,
        }
    }
}

impl SelectiveColor {
    fn evaluate(&self, input: [f64; 3]) -> Option<[f64; 3]> {
        let lab @ [lightness, a, b] = linear_srgb_to_oklab(input);
        let fade = neutral_fade(lightness, a, b);
        if fade == 0.0 {
            return None;
        }

        let strength = self.strength * fade * fade * (3.0 - 2.0 * fade);
        let apply_shift = |shift: [f64; 3], total| {
            (shift != [0.0; 3]).then(|| {
                let gain = strength / total;
                std::array::from_fn(|channel| input[channel] + shift[channel] * gain)
            })
        };

        // The identity contributes weight 1. Each anchor dominates at its own
        // source and reaches zero with zero slope at its support boundary.
        let mut total = 1.0;
        let mut shift = [0.0; 3];
        for anchor in &self.anchors {
            let delta = std::array::from_fn(|index| lab[index] - anchor.source_lab[index]);
            let distance = dot(delta, delta) / anchor.radius_squared;
            if distance >= 1.0 {
                continue;
            }
            if distance == 0.0 {
                if strength == 1.0 && anchor.shift != [0.0; 3] {
                    return Some(anchor.target);
                }
                return apply_shift(anchor.shift, 1.0);
            }
            let remaining = 1.0 - distance;
            let weight = remaining * remaining * remaining / distance;
            total += weight;
            for (channel, delta) in shift.iter_mut().zip(anchor.shift) {
                *channel += weight * delta;
            }
        }
        apply_shift(shift, total)
    }
}

fn neutral_fade(lightness: f64, a: f64, b: f64) -> f64 {
    let relative_chroma = libm::hypot(a, b) / lightness.abs().max(0.1);
    ((relative_chroma - 0.01) / 0.04).clamp(0.0, 1.0)
}

// Standard D65 linear sRGB matrices from the OKLab definition.
pub(crate) fn linear_srgb_to_oklab(rgb: [f64; 3]) -> [f64; 3] {
    let lms = [
        [0.4122214708, 0.5363325363, 0.0514459929],
        [0.2119034982, 0.6806995451, 0.1073969566],
        [0.0883024619, 0.2817188376, 0.6299787005],
    ]
    .map(|row| libm::cbrt(dot(rgb, row)));
    [
        [0.2104542553, 0.7936177850, -0.0040720468],
        [1.9779984951, -2.4285922050, 0.4505937099],
        [0.0259040371, 0.7827717662, -0.8086757660],
    ]
    .map(|row| dot(lms, row))
}

fn oklab_to_linear_srgb(lab: [f64; 3]) -> [f64; 3] {
    let lms = [
        [1.0, 0.3963377774, 0.2158037573],
        [1.0, -0.1055613458, -0.0638541728],
        [1.0, -0.0894841775, -1.2914855480],
    ]
    .map(|row| {
        let sample = dot(lab, row);
        sample * sample * sample
    });
    [
        [4.0767416621, -3.3077115913, 0.2309699292],
        [-1.2684380046, 2.6097574011, -0.3413193965],
        [-0.0041960863, -0.7034186147, 1.7076147010],
    ]
    .map(|row| dot(lms, row))
}

fn active_curve(node: &Node, name: &str) -> QResult<Option<Vec<[f64; 2]>>> {
    let points = parameter_value::<Vec<[f64; 2]>>(node, name)?;
    if points.len() < 2 || points.windows(2).any(|pair| pair[0][0] >= pair[1][0]) {
        return Err(invalid(node, name, "Expected increasing tone curve points"));
    }
    Ok(points.iter().any(|[x, y]| x != y).then_some(points))
}

fn curve(points: &[[f64; 2]], value: f64) -> f64 {
    let index = points.partition_point(|point| point[0] < value);
    if index == 0 {
        let [x, y] = points[0];
        return y + (value - x);
    }
    if index == points.len() {
        let [x, y] = points[index - 1];
        return y + (value - x);
    }
    let ([xa, ya], [xb, yb]) = (points[index - 1], points[index]);
    let fraction = (value - xa) / (xb - xa);
    ya + fraction * (yb - ya)
}

fn luminance_curve(points: &[[f64; 2]], rgb: [f64; 3]) -> Option<[f64; 3]> {
    let luminance = linear_srgb_luminance(rgb);
    let mapped = curve(points, luminance);
    let change = mapped - luminance;
    if change == 0.0 {
        return None;
    }
    Some(with_luminance(rgb, luminance, mapped))
}

pub(crate) fn with_luminance(rgb: [f64; 3], luminance: f64, mapped: f64) -> [f64; 3] {
    let change = mapped - luminance;
    // A signed RGB sample can have almost no luminance despite large channel values.
    let floor = 0.000_001 * rgb.into_iter().map(f64::abs).fold(1.0, f64::max);
    if luminance <= floor {
        return rgb.map(|channel| channel + change);
    }

    // Both the proportional and neutral adjustments reach the mapped luminance.
    let t = ((luminance - floor) / floor).min(1.0);
    let proportional = t * t * (3.0 - 2.0 * t);
    let neutral = 1.0 - proportional;
    let scale = neutral + proportional * (mapped / luminance);
    let offset = neutral * change;
    rgb.map(|channel| channel * scale + offset)
}

pub(crate) fn dot(input: [f64; 3], weights: [f64; 3]) -> f64 {
    input[0] * weights[0] + input[1] * weights[1] + input[2] * weights[2]
}

pub fn linear_srgb_luminance(rgb: [f64; 3]) -> f64 {
    dot(rgb, LUMA)
}

fn denoise(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let amount = number(node, "amount")? as f32;
    if amount == 0.0 {
        return Ok(());
    }
    let radius = number(node, "radius")? as usize;
    box_neighborhood(
        pixels,
        width,
        height,
        radius,
        radius,
        |pixel, index, sum| {
            let weight = amount * coverage(index);
            if weight > 0.0 && pixel[3] > 0.0 && sum[3] > 0.0 {
                let rgb = [sum[0], sum[1], sum[2]].map(|value| value / sum[3]);
                blend(node, pixel, rgb, weight)?;
            }
            Ok(())
        },
    )
}

pub(crate) fn blur_radius(sigma: f64) -> usize {
    libm::ceil(3.0 * sigma) as usize
}

pub(crate) fn gaussian_weights(sigma: f64) -> Vec<f64> {
    (0..=blur_radius(sigma))
        .map(|offset| {
            let distance = offset as f64 / sigma;
            libm::exp(-0.5 * distance * distance)
        })
        .collect()
}

pub(crate) fn gaussian_row_pixel(source: &[[f32; 4]], x: usize, weights: &[f64]) -> [f64; 4] {
    let radius = weights.len() - 1;
    let left = x.saturating_sub(radius);
    let right = (x + radius).min(source.len() - 1);
    let mut sum = [0.0; 4];
    for (offset, &sample) in source[left..=right].iter().enumerate() {
        accumulate(
            &mut sum,
            associated(sample),
            weights[x.abs_diff(left + offset)],
        );
    }
    sum
}

pub fn blur_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    // Budgeting can precede recipe validation, so reserve for the largest kernel
    // if the stored value is missing or invalid.
    let sigma = node.params["sigma"]
        .as_f64()
        .filter(|sigma| (0.0..=MAX_BLUR_SIGMA).contains(sigma))
        .unwrap_or(MAX_BLUR_SIGMA);
    if sigma == 0.0 {
        return 0;
    }
    let radius = blur_radius(sigma);
    let rows = (2 * radius + 1).min(height as usize);
    u64::from(width) * rows as u64 * size_of::<[f64; 4]>() as u64
        + ((radius + 1) * size_of::<f64>()) as u64
}

fn blur(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let sigma = number(node, "sigma")?;
    if sigma == 0.0 {
        return Ok(());
    }
    let (width, height) = (width as usize, height as usize);
    let radius = blur_radius(sigma);
    let weights = gaussian_weights(sigma);
    let rows = (2 * radius + 1).min(height);
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact(width * rows)
        .map_err(|_| allocation_error())?;
    horizontal.resize(width * rows, [0.0; 4]);
    let row = |y| y * width..(y + 1) * width;
    let slot = |y| row(y % rows);

    // Cache each horizontal row before its original pixels can be overwritten.
    let mut next = 0;
    for y in 0..height {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius).min(height - 1);
        while next <= bottom {
            let source = &pixels[row(next)];
            for (x, sum) in horizontal[slot(next)].iter_mut().enumerate() {
                *sum = gaussian_row_pixel(source, x, &weights);
            }
            next += 1;
        }
        for (x, pixel) in pixels[row(y)].iter_mut().enumerate() {
            let weight = coverage(y * width + x);
            if weight > 0.0 && pixel[3] > 0.0 {
                let mut sum = [0.0; 4];
                for sample_y in top..=bottom {
                    accumulate(
                        &mut sum,
                        horizontal[slot(sample_y).start + x],
                        weights[y.abs_diff(sample_y)],
                    );
                }
                let rgb = [sum[0], sum[1], sum[2]].map(|channel| channel / sum[3]);
                blend(node, pixel, rgb, weight)?;
            }
        }
    }
    Ok(())
}

fn retouch(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    sample: Option<&[[f32; 4]]>,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let amount = number(node, "amount")? as f32;
    if amount == 0.0 {
        return Ok(());
    }
    let frame: String = parameter_value(node, "frame")?;
    if frame != "source" {
        return Err(invalid(
            node,
            "frame",
            "Retouch requires source-frame coordinates",
        ));
    }
    let [sx, sy]: [f64; 2] = parameter_value(node, "source")?;
    let [tx, ty]: [f64; 2] = parameter_value(node, "target")?;
    let explicit_sample: String = parameter_value(node, "sample_revision")?;
    if sample.is_none() && explicit_sample != "upstream" {
        return Err(invalid(
            node,
            "sample_revision",
            "Named working pixels are unavailable",
        ));
    }
    let radius = number(node, "radius")?;
    let feather = number(node, "feather")?;
    let heal = node.kind == "heal";
    let bounds = PixelBounds {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    let frequency = heal && node.version == 2;
    let snapshot = if !frequency && (sample.is_none() || heal) {
        let mut copy = Vec::new();
        copy.try_reserve_exact(pixels.len())
            .map_err(|_| allocation_error())?;
        copy.extend_from_slice(pixels);
        copy
    } else {
        Vec::new()
    };
    let bands = frequency
        .then(|| {
            Bands::new(
                node,
                pixels,
                sample.unwrap_or(pixels),
                (width, height),
                [sx, sy],
                [tx, ty],
                radius,
            )
        })
        .transpose()?;
    let sample = sample.unwrap_or(&snapshot);
    let visible = |[x, y]: [f64; 2]| {
        (0.0..f64::from(width)).contains(&x) && (0.0..f64::from(height)).contains(&y)
    };
    let x_bounds =
        (tx - radius).floor().max(0.0) as u32..(tx + radius).ceil().min(f64::from(width)) as u32;
    let y_bounds =
        (ty - radius).floor().max(0.0) as u32..(ty + radius).ceil().min(f64::from(height)) as u32;
    for y in y_bounds {
        for x in x_bounds.clone() {
            let index = y as usize * width as usize + x as usize;
            let point = pixel_center(index, width);
            let distance = libm::hypot(point[0] - tx, point[1] - ty);
            if distance > radius || pixels[index][3] == 0.0 {
                continue;
            }
            let sample_point = [point[0] + (sx - tx), point[1] + (sy - ty)];
            if !visible(sample_point) {
                continue;
            }
            let sampled = match &bands {
                Some(bands) => bands.sample_donor(sample_point),
                None => sample_bilinear(sample, width, bounds, sample_point),
            };
            let edge = if feather == 0.0 {
                1.0
            } else {
                ((radius - distance) / feather).min(1.0) as f32
            };
            let weight = amount * edge * sampled[3] * coverage(index);
            if weight <= 0.0 {
                continue;
            }
            let mut rgb = [sampled[0], sampled[1], sampled[2]].map(f64::from);
            if let Some(bands) = &bands {
                rgb = bands.transfer(pixels[index], sampled, point, sample_point);
            } else if heal {
                let source_mean = local_mean(sample, width, bounds, sample_point, visible);
                let target_mean = local_mean(&snapshot, width, bounds, point, visible);
                for (channel, (src, dst)) in
                    rgb.iter_mut().zip(source_mean.into_iter().zip(target_mean))
                {
                    *channel = dst + (*channel - src);
                }
            }
            blend(node, &mut pixels[index], rgb, weight)?;
        }
    }
    Ok(())
}

fn local_mean(
    pixels: &[[f32; 4]],
    width: u32,
    bounds: PixelBounds,
    center: [f64; 2],
    visible: impl Fn([f64; 2]) -> bool,
) -> [f64; 3] {
    let mut sum = [0.0; 4];
    for dy in [-1.0, 0.0, 1.0] {
        for dx in [-1.0, 0.0, 1.0] {
            let point = [center[0] + dx, center[1] + dy];
            if visible(point) {
                accumulate(
                    &mut sum,
                    associated(sample_bilinear(pixels, width, bounds, point)),
                    1.0,
                );
            }
        }
    }
    if sum[3] == 0.0 {
        [0.0; 3]
    } else {
        [sum[0], sum[1], sum[2]].map(|value| value / sum[3])
    }
}

pub(crate) fn blend(
    node: &Node,
    pixel: &mut [f32; 4],
    adjusted: [f64; 3],
    weight: f32,
) -> QResult<()> {
    for (channel, adjusted) in pixel[..3].iter_mut().zip(adjusted) {
        *channel = if weight == 1.0 {
            adjusted as f32
        } else {
            let base = f64::from(*channel);
            (base + (adjusted - base) * f64::from(weight)) as f32
        };
        if !channel.is_finite() {
            return Err(nonfinite(node));
        }
    }
    Ok(())
}

pub(crate) fn parameter_value<T: serde::de::DeserializeOwned>(
    node: &Node,
    name: &str,
) -> QResult<T> {
    serde_json::from_value(node.params.get(name).cloned().unwrap_or_default())
        .map_err(|_| invalid(node, name, "Expected a normalized operation parameter"))
}

fn invalid(node: &Node, name: &str, message: &str) -> Error {
    Error::new("invalid_parameter", message)
        .field(format!("params.{name}"))
        .node(&node.id)
}

fn nonfinite(node: &Node) -> Error {
    Error::new(
        "render_error",
        "Adjustment produced a nonfinite working sample",
    )
    .node(&node.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hue_grade_controls_lightness_independently_and_feathers_band_edges() {
        let mut grade = HueGrade {
            center: 0.0,
            half_width: 40.0_f64.to_radians(),
            shift: 0.0,
            chroma_delta: 0.0,
            lightness_delta: 0.1,
            feather_fraction: 0.5,
        };
        let grade_at = |grade: &HueGrade, angle: f64| {
            let (sine, cosine) = libm::sincos(angle.to_radians());
            let rgb = oklab_to_linear_srgb([0.65, 0.12 * cosine, 0.12 * sine]);
            linear_srgb_to_oklab(grade.evaluate(rgb).unwrap_or(rgb))
        };
        for (angle, expected) in [(350.0, 0.75), (20.0, 0.75), (30.0, 0.70), (41.0, 0.65)] {
            let [lightness, a, b] = grade_at(&grade, angle);
            assert!((lightness - expected).abs() < 1e-6);
            assert!((libm::hypot(a, b) - 0.12).abs() < 1e-6);
        }
        for boundary in [20.0, 40.0] {
            let center = grade_at(&grade, boundary)[0];
            for nearby in [boundary - 0.01, boundary + 0.01] {
                assert!((center - grade_at(&grade, nearby)[0]).abs() < 1e-6);
            }
        }
        assert!(grade.evaluate([0.4; 3]).is_none());
        grade.chroma_delta = -0.2;
        let [lightness, a, b] = grade_at(&grade, 0.0);
        assert!((lightness - 0.75).abs() < 1e-6);
        assert!((libm::hypot(a, b) - 0.096).abs() < 1e-6);
    }
}
