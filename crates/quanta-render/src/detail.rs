use quanta_core::{Node, QResult};

use crate::{
    adjust::{LUMA, blend, dot, with_luminance},
    number,
    pixels::allocation_error,
};

const STRIPE_ROWS: usize = 128;
const MAX_NOISE_RADIUS: usize = 4;
const CONTRAST_RADIUS: usize = 1 + 2 + 4 + 8 + 16;

pub fn detail_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    let active =
        |name: &str| node.params.get(name).and_then(serde_json::Value::as_f64) != Some(0.0);
    let (radius, bytes_per_pixel) = match node.kind.as_str() {
        "denoise" if node.version == 1 => {
            return (u64::from(width) * u64::from(height)).saturating_mul(32);
        }
        "denoise" if active("luminance") || active("chroma") => (
            node.params
                .get("radius")
                .and_then(serde_json::Value::as_u64)
                .filter(|radius| (1..=MAX_NOISE_RADIUS as u64).contains(radius))
                .unwrap_or(MAX_NOISE_RADIUS as u64) as usize,
            2 * size_of::<[f64; 3]>(),
        ),
        "texture" if active("amount") => (1, 3 * size_of::<f64>()),
        "local_contrast" if active("amount") => (CONTRAST_RADIUS, 5 * size_of::<f64>()),
        _ => return 0,
    };
    let height = height as usize;
    let rows = height.min(STRIPE_ROWS + 2 * radius);
    let staging = if height > STRIPE_ROWS {
        (rows + radius) * size_of::<[f32; 4]>()
    } else {
        0
    };
    u64::from(width) * (rows * bytes_per_pixel + staging) as u64
}

const TOE: f64 = 0.05;

fn luminance_scale(luma: f64) -> f64 {
    (luma.abs() + TOE * TOE).sqrt() + TOE
}

fn linear_luminance(compressed: f64) -> f64 {
    compressed * (compressed.abs() + 2.0 * TOE)
}

fn working_rgb(pixel: [f32; 4]) -> [f64; 3] {
    [pixel[0], pixel[1], pixel[2]].map(f64::from)
}

fn buffer<T>(size: usize, mut initialize: impl FnMut(usize) -> T) -> QResult<Vec<T>> {
    let mut pixels = Vec::new();
    pixels
        .try_reserve_exact(size)
        .map_err(|_| allocation_error())?;
    pixels.extend((0..size).map(&mut initialize));
    Ok(pixels)
}

#[derive(Clone, Copy)]
struct Grid {
    width: usize,
    height: usize,
}

fn stripes(
    pixels: &mut [[f32; 4]],
    grid: Grid,
    radius: usize,
    coverage: impl Fn(usize) -> f32,
    mut filter: impl FnMut(&mut [[f32; 4]], Grid, &dyn Fn(usize) -> f32) -> QResult<()>,
) -> QResult<()> {
    if grid.height <= STRIPE_ROWS {
        return filter(pixels, grid, &coverage);
    }
    let width = grid.width;
    let rows = grid.height.min(STRIPE_ROWS + 2 * radius);
    let mut stripe_buffer = buffer(width * rows, |_| [0.0; 4])?;
    let mut history = buffer(width * radius, |_| [0.0; 4])?;

    for start in (0..grid.height).step_by(STRIPE_ROWS) {
        let bottom = (start + STRIPE_ROWS).min(grid.height);
        let first = start.saturating_sub(radius);
        let last = (bottom + radius).min(grid.height);
        let origin = first * width;
        let writable = (start * width - origin)..(bottom * width - origin);
        let stripe = &mut stripe_buffer[..(last - first) * width];
        // Keep the original preceding rows after their destinations are overwritten.
        stripe[..writable.start].copy_from_slice(&history[..writable.start]);
        stripe[writable.start..].copy_from_slice(&pixels[start * width..last * width]);
        history.copy_from_slice(&pixels[(bottom - radius) * width..bottom * width]);
        filter(
            stripe,
            Grid {
                width,
                height: last - first,
            },
            &|index| {
                if writable.contains(&index) {
                    coverage(origin + index)
                } else {
                    0.0
                }
            },
        )?;
        pixels[start * width..bottom * width].copy_from_slice(&stripe[writable]);
    }
    Ok(())
}

impl Grid {
    fn window(
        self,
        index: usize,
        horizontal: bool,
        step: usize,
        radius: usize,
    ) -> impl Iterator<Item = (usize, usize)> {
        let (coordinate, size, stride) = if horizontal {
            (index % self.width, self.width, 1)
        } else {
            (index / self.width, self.height, self.width)
        };
        let left = radius.min(coordinate / step);
        let right = radius.min((size - 1 - coordinate) / step);
        let origin = index - left * step * stride;
        (0..=left + right).map(move |i| (origin + i * step * stride, i.abs_diff(left)))
    }
}

// Finite support prevents even a weak contribution from the far side of a strong edge.
fn edge_weight(difference: f64, threshold: f64) -> f64 {
    let ratio = difference / threshold;
    let weight = (1.0 - ratio * ratio).max(0.0);
    weight * weight
}

struct NoiseFilter {
    radius: usize,
    luma_threshold: f64,
    chroma_threshold: f64,
    luminance: f64,
    chroma: f64,
}

impl NoiseFilter {
    fn sample(
        &self,
        index: usize,
        neighbors: impl Iterator<Item = (usize, usize)>,
        pixels: &[[f32; 4]],
        guide: &[[f64; 3]],
        input: &[[f64; 3]],
    ) -> [f64; 3] {
        let [y, red, blue] = guide[index];
        let mut total = [0.0; 3];
        let (mut luma_sum, mut chroma_sum) = (0.0, 0.0);
        for (neighbor, distance) in neighbors {
            let alpha = f64::from(pixels[neighbor][3]);
            let [yn, rn, bn] = guide[neighbor];
            let spatial = (self.radius + 1 - distance) as f64 * alpha;
            let luma_weight = spatial * edge_weight(yn - y, self.luma_threshold);
            let chroma_difference = (red - rn).abs().max((blue - bn).abs());
            let chroma_weight = spatial
                * edge_weight(yn - y, 2.0 * self.luma_threshold)
                * edge_weight(chroma_difference, self.chroma_threshold);
            total[0] += luma_weight * (input[neighbor][0] - y);
            total[1] += chroma_weight * (input[neighbor][1] - red);
            total[2] += chroma_weight * (input[neighbor][2] - blue);
            luma_sum += luma_weight;
            chroma_sum += chroma_weight;
        }
        if luma_sum == 0.0 {
            return guide[index];
        }
        [
            y + total[0] / luma_sum,
            red + total[1] / chroma_sum,
            blue + total[2] / chroma_sum,
        ]
    }
}

pub(crate) fn denoise(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let luminance = number(node, "luminance")?;
    let chroma = number(node, "chroma")?;
    if luminance == 0.0 && chroma == 0.0 {
        return Ok(());
    }
    let grid = Grid {
        width: width as usize,
        height: height as usize,
    };
    let filter = NoiseFilter {
        radius: number(node, "radius")? as usize,
        luma_threshold: number(node, "luma_threshold")?,
        chroma_threshold: number(node, "chroma_threshold")?,
        luminance,
        chroma,
    };
    stripes(
        pixels,
        grid,
        filter.radius,
        coverage,
        |stripe, grid, coverage| denoise_stripe(node, stripe, grid, &filter, coverage),
    )
}

fn denoise_stripe(
    node: &Node,
    pixels: &mut [[f32; 4]],
    grid: Grid,
    filter: &NoiseFilter,
    coverage: &dyn Fn(usize) -> f32,
) -> QResult<()> {
    let guide = buffer(pixels.len(), |index| {
        let rgb = working_rgb(pixels[index]);
        let y = dot(rgb, LUMA);
        let scale = luminance_scale(y);
        [y / scale, (rgb[0] - y) / scale, (rgb[2] - y) / scale]
    })?;
    let horizontal = buffer(pixels.len(), |index| {
        filter.sample(
            index,
            grid.window(index, true, 1, filter.radius),
            pixels,
            &guide,
            &guide,
        )
    })?;

    for index in 0..pixels.len() {
        let weight = coverage(index);
        if weight <= 0.0 || pixels[index][3] <= 0.0 {
            continue;
        }
        let result = filter.sample(
            index,
            grid.window(index, false, 1, filter.radius),
            pixels,
            &guide,
            &horizontal,
        );
        let [y, r, b] = guide[index];
        let rgb = working_rgb(pixels[index]);
        let original_luma = dot(rgb, LUMA);
        let chroma_scale = filter.chroma * luminance_scale(original_luma);
        let red = (result[1] - r) * chroma_scale;
        let blue = (result[2] - b) * chroma_scale;
        let green = -(LUMA[0] * red + LUMA[2] * blue) / LUMA[1];
        let mut adjusted = [rgb[0] + red, rgb[1] + green, rgb[2] + blue];
        let change = (result[0] - y) * filter.luminance;
        if change != 0.0 {
            adjusted = with_luminance(adjusted, original_luma, linear_luminance(y + change));
        }
        blend(node, &mut pixels[index], adjusted, weight)?;
    }
    Ok(())
}

pub(crate) fn adjust_detail(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let amount = number(node, "amount")?;
    if amount == 0.0 {
        return Ok(());
    }
    let grid = Grid {
        width: width as usize,
        height: height as usize,
    };
    let radius = if node.kind == "texture" {
        1
    } else {
        CONTRAST_RADIUS
    };
    stripes(pixels, grid, radius, coverage, |stripe, grid, coverage| {
        detail_stripe(node, stripe, grid, amount, coverage)
    })
}

fn detail_stripe(
    node: &Node,
    pixels: &mut [[f32; 4]],
    grid: Grid,
    amount: f64,
    coverage: &dyn Fn(usize) -> f32,
) -> QResult<()> {
    let guide = buffer(pixels.len(), |index| {
        let y = dot(working_rgb(pixels[index]), LUMA);
        y / luminance_scale(y)
    })?;
    let filter = LuminanceFilter {
        grid,
        pixels,
        guide: &guide,
    };
    let mut horizontal = buffer(pixels.len(), |_| 0.0)?;
    let mut low = buffer(pixels.len(), |_| 0.0)?;
    let band = if node.kind == "texture" {
        filter.layer(&guide, &mut horizontal, &mut low, 1, 0.075);
        None
    } else {
        let mut layer = buffer(pixels.len(), |_| 0.0)?;
        filter.layer(&guide, &mut horizontal, &mut layer, 1, 0.14);
        filter.layer(&layer, &mut horizontal, &mut low, 2, 0.14);
        let band = buffer(pixels.len(), |index| low[index])?;
        // Keep all scales on the source grid so the bands stay aligned with fine detail.
        for step in [4, 8, 16] {
            filter.layer(&low, &mut horizontal, &mut layer, step, 0.14);
            std::mem::swap(&mut low, &mut layer);
        }
        Some(band)
    };
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let weight = coverage(index);
        if weight <= 0.0 || pixel[3] <= 0.0 {
            continue;
        }
        let detail = band.as_ref().unwrap_or(&guide)[index] - low[index];
        let gain = if band.is_some() {
            amount * 0.75
        } else if amount > 0.0 {
            let energy = detail * detail;
            amount * energy / (energy + 0.002 * 0.002)
        } else {
            amount
        };
        let change = gain * detail;
        if change != 0.0 {
            let rgb = working_rgb(*pixel);
            let luma = dot(rgb, LUMA);
            let mapped = linear_luminance(guide[index] + change);
            blend(node, pixel, with_luminance(rgb, luma, mapped), weight)?;
        }
    }
    Ok(())
}

struct LuminanceFilter<'a> {
    grid: Grid,
    pixels: &'a [[f32; 4]],
    guide: &'a [f64],
}

impl LuminanceFilter<'_> {
    fn layer(
        &self,
        input: &[f64],
        horizontal: &mut [f64],
        output: &mut [f64],
        step: usize,
        threshold: f64,
    ) {
        let sample = |index: usize, source: &[f64], horizontal: bool| {
            let center = source[index];
            let mut sum = 0.0;
            let mut total = 0.0;
            for (neighbor, distance) in self.grid.window(index, horizontal, step, 1) {
                let spatial = (2 - distance) as f64 * f64::from(self.pixels[neighbor][3]);
                let weight =
                    spatial * edge_weight(self.guide[neighbor] - self.guide[index], threshold);
                sum += weight * (source[neighbor] - center);
                total += weight;
            }
            if total > 0.0 {
                center + sum / total
            } else {
                center
            }
        };
        for (index, value) in horizontal.iter_mut().enumerate() {
            *value = sample(index, input, true);
        }
        for (index, value) in output.iter_mut().enumerate() {
            *value = sample(index, horizontal, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stripe_boundaries_match_full_grid_with_partial_alpha_and_coverage() {
        let width = 19;
        let height = 2 * STRIPE_ROWS + 7;
        let grid = Grid { width, height };
        let original: Vec<_> = (0..width * height)
            .map(|i| {
                let y = 0.25 + (i % 79) as f32 / 1000.0;
                [y - 0.01, y, y + 0.03, [1.0, 1.0, 0.7, 0.0, 0.4][i % 5]]
            })
            .collect();
        let coverage = |i: usize| [1.0, 0.25, 0.0, 0.8, 1.0][i % 5];
        let make_node = |kind: &str, version, params| Node {
            id: kind.into(),
            kind: kind.into(),
            version,
            params: serde_json::from_value(params).unwrap(),
            mask: None,
        };
        let filter = NoiseFilter {
            radius: MAX_NOISE_RADIUS,
            luma_threshold: 0.035,
            chroma_threshold: 0.075,
            luminance: 0.8,
            chroma: 0.9,
        };
        let noise = make_node(
            "denoise",
            2,
            json!({
                "radius": filter.radius, "luma_threshold": filter.luma_threshold,
                "chroma_threshold": filter.chroma_threshold, "luminance": filter.luminance,
                "chroma": filter.chroma,
            }),
        );
        let mut expected = original.clone();
        denoise_stripe(&noise, &mut expected, grid, &filter, &coverage).unwrap();
        let mut actual = original.clone();
        denoise(&noise, &mut actual, width as u32, height as u32, coverage).unwrap();
        assert_eq!(actual, expected);

        for kind in ["texture", "local_contrast"] {
            let node = make_node(kind, 1, json!({"amount": 0.65}));
            let mut expected = original.clone();
            detail_stripe(&node, &mut expected, grid, 0.65, &coverage).unwrap();
            let mut actual = original.clone();
            adjust_detail(&node, &mut actual, width as u32, height as u32, coverage).unwrap();
            assert_eq!(actual, expected);
        }
    }
}
