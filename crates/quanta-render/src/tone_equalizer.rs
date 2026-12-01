use quanta_core::{Node, QResult};

use crate::{
    adjust::{LUMA, blend, dot},
    number,
    pixels::allocation_error,
};

pub const TONE_EQUALIZER_SCRATCH_BYTES_PER_PIXEL: u64 = 3 * size_of::<f32>() as u64;

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let ev = number(node, "ev")?;
    if ev == 0.0 {
        return Ok(());
    }
    let center = number(node, "center_ev")? as f32;
    let half_width = number(node, "width_ev")? as f32 / 2.0;
    let radius = number(node, "radius")? as usize;
    let edge_scale = (number(node, "edge_ev")? as f32).recip();

    let mut guide = plane(pixels.len())?;
    for ([r, g, b, alpha], log_luminance) in pixels.iter().copied().zip(&mut guide) {
        let luminance = dot([r, g, b].map(f64::from), LUMA);
        if alpha > 0.0 && luminance > 0.0 {
            *log_luminance = libm::log2(luminance / 0.18) as f32;
        }
    }
    let mut horizontal = plane(pixels.len())?;
    let mut base = plane(pixels.len())?;
    base.copy_from_slice(&guide);
    let filter = Filter {
        width: width as usize,
        height: height as usize,
        pixels,
        guide: &guide,
        edge_scale,
    };

    // Increasing tap spacing smooths broad areas with a finite footprint. Every pass
    // uses the original guide so successive passes do not relax the edge threshold.
    let mut remaining = radius;
    let mut spacing = 1;
    while remaining > 0 {
        let offset = spacing.min(remaining);
        filter.pass(&base, &mut horizontal, offset, false);
        filter.pass(&horizontal, &mut base, offset, true);
        remaining -= offset;
        spacing *= 2;
    }

    for (index, (pixel, tone)) in pixels.iter_mut().zip(base).enumerate() {
        let distance = (tone - center).abs();
        if distance < half_width {
            let weight = coverage(index);
            if weight > 0.0 {
                let t = f64::from((2.0 * (1.0 - distance / half_width)).min(1.0));
                let gain = libm::exp2(ev * t * t * (3.0 - 2.0 * t));
                let adjusted = [pixel[0], pixel[1], pixel[2]].map(|v| f64::from(v) * gain);
                blend(node, pixel, adjusted, weight)?;
            }
        }
    }
    Ok(())
}

fn plane(samples: usize) -> QResult<Vec<f32>> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(samples)
        .map_err(|_| allocation_error())?;
    values.resize(samples, f32::NAN);
    Ok(values)
}

struct Filter<'a> {
    width: usize,
    height: usize,
    pixels: &'a [[f32; 4]],
    guide: &'a [f32],
    edge_scale: f32,
}

impl Filter<'_> {
    fn pass(&self, input: &[f32], output: &mut [f32], offset: usize, vertical: bool) {
        let stride = if vertical { self.width } else { 1 };
        let length = if vertical { self.height } else { self.width };
        if offset >= length {
            output.copy_from_slice(input);
            return;
        }
        let step = stride * offset;
        for (index, value) in output.iter_mut().enumerate() {
            let tone = self.guide[index];
            if !tone.is_finite() {
                continue;
            }
            let position = if vertical {
                index / self.width
            } else {
                index % self.width
            };
            let center = input[index];
            let mut delta = 0.0;
            let mut total_weight = 2.0;
            for neighbor in [
                (position >= offset).then(|| index - step),
                (position + offset < length).then(|| index + step),
            ]
            .into_iter()
            .flatten()
            {
                let similarity = 1.0 - (self.guide[neighbor] - tone).abs() * self.edge_scale;
                if similarity > 0.0 {
                    let weight = similarity * similarity * self.pixels[neighbor][3];
                    delta += weight * (input[neighbor] - center);
                    total_weight += weight;
                }
            }
            *value = center + delta / total_weight;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shadow_band_uses_a_smoothed_base_up_to_a_strong_edge() {
        let node = serde_json::from_value(json!({
            "id": "burn", "type": "tone_equalizer", "version": 1, "params": {
                "ev": -0.5, "center_ev": -2.0, "width_ev": 0.6,
                "radius": 16, "edge_ev": 0.75
            }
        }))
        .unwrap();
        let mut pixels = [[0.6, 0.55, 0.5, 1.0]; 64];
        for (i, pixel) in pixels[..32].iter_mut().enumerate() {
            let value = if i % 2 == 0 { 0.04 } else { 0.05 };
            *pixel = [value * 1.05, value, value * 0.95, 1.0];
        }
        let original = pixels;
        let coverage = |index| if index == 2 { 0.25 } else { 1.0 };
        apply(&node, &mut pixels, 64, 1, coverage).unwrap();
        for (i, (&input, output)) in original.iter().zip(&pixels).enumerate() {
            let factor = if i < 32 {
                1.0 + f64::from(coverage(i)) * (libm::exp2(-0.5) - 1.0)
            } else {
                1.0
            };
            for channel in 0..3 {
                assert_eq!(output[channel], (f64::from(input[channel]) * factor) as f32);
            }
            assert_eq!(output[3], input[3]);
        }
    }
}
