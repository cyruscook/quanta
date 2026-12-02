use quanta_core::{CHROMA_MOIRE_MAX_RADIUS, DEFRINGE_MAX_RADIUS, Node, QResult};

use crate::{
    adjust::{LUMA, blend, dot},
    number,
    pixels::allocation_error,
};

const DIRECTIONS: [[isize; 2]; 4] = [[1, 0], [0, 1], [1, 1], [1, -1]];

pub fn optical_artifact_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    if node
        .params
        .get("strength")
        .and_then(serde_json::Value::as_f64)
        == Some(0.0)
    {
        return 0;
    }
    let (min, max) = if node.kind == "defringe" {
        (1, DEFRINGE_MAX_RADIUS)
    } else {
        (2, CHROMA_MOIRE_MAX_RADIUS)
    };
    let radius = node
        .params
        .get("radius")
        .and_then(serde_json::Value::as_u64)
        .filter(|radius| (min as u64..=max as u64).contains(radius))
        .map_or(max, |radius| radius as usize);
    u64::from(width) * ((2 * radius + 1) as u64).min(u64::from(height)) * 16
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let strength = number(node, "strength")? as f32;
    if strength == 0.0 {
        return Ok(());
    }
    let width = width as usize;
    let height = height as usize;
    let radius = number(node, "radius")? as usize;
    let threshold = number(node, "threshold")?;
    let color = node.params.get("color").and_then(serde_json::Value::as_str);
    let rows = (2 * radius + 1).min(height);
    let mut original = Vec::new();
    original
        .try_reserve_exact(width * rows)
        .map_err(|_| allocation_error())?;
    original.resize(width * rows, [0.0; 4]);
    let source_row = |y| y * width..(y + 1) * width;
    let slot = |y| source_row(y % rows);

    // Retain unmodified neighboring rows so the result does not depend on scan order.
    let mut next = 0;
    for y in 0..height {
        let bottom = (y + radius).min(height - 1);
        while next <= bottom {
            original[slot(next)].copy_from_slice(&pixels[source_row(next)]);
            next += 1;
        }
        for (x, pixel) in pixels[source_row(y)].iter_mut().enumerate() {
            let weight = strength * coverage(y * width + x);
            if weight <= 0.0 || pixel[3] < 0.125 {
                continue;
            }
            let sample = |[dx, dy]: [isize; 2], offset: isize| {
                let x = x.checked_add_signed(dx * offset).filter(|x| *x < width)?;
                let y = y.checked_add_signed(dy * offset).filter(|y| *y < height)?;
                let sample = original[slot(y).start + x];
                (sample[3] >= 0.125).then(|| color_sample(sample))
            };
            let center = color_sample(*pixel);
            let change = if let Some(color) = color {
                defringe(center, radius, threshold, color, sample)
            } else {
                moire(center, radius, threshold, sample)
            };
            if change != [0.0; 2] {
                let [red, blue] = change;
                let green = -LUMA[0] * red - LUMA[2] * blue;
                let rgb = [
                    f64::from(pixel[0]) + green + red,
                    f64::from(pixel[1]) + green,
                    f64::from(pixel[2]) + green + blue,
                ];
                blend(node, pixel, rgb, weight)?;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct ColorSample {
    luma: f64,
    chroma: [f64; 2],
}

fn color_sample(pixel: [f32; 4]) -> ColorSample {
    let [r, g, b, _] = pixel.map(f64::from);
    ColorSample {
        luma: dot([r, g, b], LUMA),
        chroma: [r - g, b - g],
    }
}

fn smooth(value: f64, lo: f64, hi: f64) -> f64 {
    let t = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn defringe(
    center: ColorSample,
    radius: usize,
    threshold: f64,
    color: &str,
    sample: impl Fn([isize; 2], isize) -> Option<ColorSample>,
) -> [f64; 2] {
    let [red, blue] = center.chroma;
    let sign = if red > 0.0 && blue > 0.0 && color != "green" {
        1.0
    } else if red < 0.0 && blue < 0.0 && color != "purple" {
        -1.0
    } else {
        return [0.0; 2];
    };
    let component = |sample: ColorSample| (sign * sample.chroma[0]).min(sign * sample.chroma[1]);
    let central = component(center);
    if central < 0.24 * red.abs().max(blue.abs()) {
        return [0.0; 2];
    }
    let mut correction: f64 = 0.0;
    for direction in DIRECTIONS {
        let (Some(left), Some(right)) = (
            sample(direction, -(radius as isize)),
            sample(direction, radius as isize),
        ) else {
            continue;
        };
        let scale = left
            .luma
            .abs()
            .max(right.luma.abs())
            .max(center.luma.abs())
            .max(0.04);
        let edge = smooth((left.luma - right.luma).abs() / scale, 0.12, 0.4);
        let lo = left.luma.min(right.luma);
        let hi = left.luma.max(right.luma);
        let beyond_edge = (lo - center.luma).max(center.luma - hi).max(0.0);
        let on_edge = 1.0 - smooth(beyond_edge / scale, 0.03, 0.12);
        let supported = component(left).max(component(right)).max(0.0);
        let excess = (central - supported).max(0.0);
        let gate = smooth(excess / scale, threshold, 2.0 * threshold + 0.01);
        correction = correction.max(edge * on_edge * gate * excess);
    }
    [-sign * correction; 2]
}

fn moire(
    center: ColorSample,
    radius: usize,
    threshold: f64,
    sample: impl Fn([isize; 2], isize) -> Option<ColorSample>,
) -> [f64; 2] {
    let mut change = [0.0; 2];
    let mut best_score = 0.0;
    for direction in DIRECTIONS {
        let mut line = [ColorSample::default(); 2 * CHROMA_MOIRE_MAX_RADIUS + 1];
        let mut count = 0;
        for offset in -(radius as isize)..=radius as isize {
            if let Some(sample) = sample(direction, offset) {
                line[count] = sample;
                count += 1;
            } else if offset <= 0 {
                count = 0;
            } else {
                break;
            }
        }
        let line = &line[..count];
        if count < 4 {
            continue;
        }
        let delta = |samples: &[ColorSample]| {
            [
                samples[1].chroma[0] - samples[0].chroma[0],
                samples[1].chroma[1] - samples[0].chroma[1],
            ]
        };
        let norm2 = |[r, b]: [f64; 2]| r * r + b * b;
        let dominant = line
            .windows(2)
            .map(delta)
            .max_by(|a, b| norm2(*a).total_cmp(&norm2(*b)))
            .expect("four or more samples");
        let amplitude = libm::sqrt(norm2(dominant));
        let scale = line
            .iter()
            .fold(0.04_f64, |scale, sample| scale.max(sample.luma.abs()));
        let score = smooth(amplitude / scale, threshold, 2.0 * threshold + 0.015);
        if score <= best_score {
            continue;
        }
        let axis = dominant.map(|value| value / amplitude);
        let project = |[r, b]: [f64; 2]| axis[0] * r + axis[1] * b;
        let significant = (threshold * scale).max(0.18 * amplitude);
        let mut previous = 0.0;
        let mut reversals = 0;
        let mut average = 0.0;
        let mut total_weight = 0.0;
        for (index, &sample) in line.iter().enumerate() {
            if index != 0 {
                let step = project(delta(&line[index - 1..=index]));
                if step.abs() > significant {
                    reversals += usize::from(previous * step < 0.0);
                    previous = step;
                }
            }
            let distance = (sample.luma - center.luma).abs() / scale;
            let weight = 1.0 - 0.75 * smooth(distance, 0.12, 0.65);
            average += weight * project(sample.chroma);
            total_weight += weight;
        }
        // A single chromatic edge or a narrow band creates at most one reversal.
        if reversals >= 2 {
            best_score = score;
            let correction = score * (average / total_weight - project(center.chroma));
            change = axis.map(|coefficient| coefficient * correction);
        }
    }
    change
}
