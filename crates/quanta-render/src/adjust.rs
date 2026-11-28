use quanta_core::{Error, Node, QResult};

use crate::{
    number, pixel_center,
    pixels::{
        PixelBounds, accumulate, allocation_error, associated, box_neighborhood, sample_bilinear,
    },
};

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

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
        "denoise" => denoise(node, pixels, width, height, coverage),
        "clone" | "heal" => retouch(node, pixels, width, height, sample, coverage),
        _ => {
            if let Some(adjustment) = PointAdjustment::new(node)? {
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    let weight = coverage(index);
                    if weight > 0.0 {
                        let input = [pixel[0], pixel[1], pixel[2]].map(f64::from);
                        blend(node, pixel, adjustment.evaluate(input), weight)?;
                    }
                }
            }
            Ok(())
        }
    }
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
    Contrast { factor: f64, pivot: f64 },
    Saturation(f64),
    Hue { sine: f64, cosine: f64 },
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
            "tone_curve" => {
                let points = parameter_value::<Vec<[f64; 2]>>(node, "points")?;
                if points.len() < 2 || points.windows(2).any(|pair| pair[0][0] >= pair[1][0]) {
                    return Err(invalid(
                        node,
                        "points",
                        "Expected increasing tone curve points",
                    ));
                }
                if points.iter().all(|[x, y]| x == y) {
                    return Ok(None);
                }
                Self::Curve(points)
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

    fn evaluate(&self, input: [f64; 3]) -> [f64; 3] {
        match self {
            Self::Levels { black, scale } => input.map(|value| (value - black) * scale),
            Self::Curve(points) => input.map(|value| curve(points, value)),
            Self::Contrast { factor, pivot } => input.map(|value| pivot + (value - pivot) * factor),
            Self::Saturation(factor) => {
                let y = dot(input, LUMA);
                input.map(|value| y + (value - y) * factor)
            }
            Self::Hue { sine, cosine } => {
                let y = dot(input, LUMA);
                let cr = input[0] - y;
                let cb = input[2] - y;
                let red = y + cr * cosine - cb * sine;
                let blue = y + cr * sine + cb * cosine;
                let green = (y - red * LUMA[0] - blue * LUMA[2]) / LUMA[1];
                [red, green, blue]
            }
            Self::Monochrome(weights) => [dot(input, *weights); 3],
            Self::RgbMatrix(matrix) => matrix.map(|row| dot(input, row)),
        }
    }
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

fn dot(input: [f64; 3], weights: [f64; 3]) -> f64 {
    input[0] * weights[0] + input[1] * weights[1] + input[2] * weights[2]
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
    let snapshot = if sample.is_none() || heal {
        let mut copy = Vec::new();
        copy.try_reserve_exact(pixels.len())
            .map_err(|_| allocation_error())?;
        copy.extend_from_slice(pixels);
        copy
    } else {
        Vec::new()
    };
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
            let sampled = sample_bilinear(sample, width, bounds, sample_point);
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
            if heal {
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

fn blend(node: &Node, pixel: &mut [f32; 4], adjusted: [f64; 3], weight: f32) -> QResult<()> {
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

fn parameter_value<T: serde::de::DeserializeOwned>(node: &Node, name: &str) -> QResult<T> {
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
