use quanta_core::{Node, QResult};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    adjust::{blend, linear_srgb_luminance, parameter_value},
    number,
    pixels::allocation_error,
};

const BINS: usize = 256;
const CANDIDATE_FRACTION: f64 = 0.01;

#[derive(Clone, Copy, Debug, JsonSchema, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AtmosphericLightMethod {
    Estimated,
    Override,
    NoVisibleSamples,
}

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub struct DehazeInspection {
    pub node_id: String,
    pub atmospheric_light: Option<[f64; 3]>,
    pub method: AtmosphericLightMethod,
}

pub fn dehaze_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    if node
        .params
        .get("amount")
        .and_then(serde_json::Value::as_f64)
        == Some(0.0)
        || node
            .params
            .get("minimum_transmission")
            .and_then(serde_json::Value::as_f64)
            == Some(1.0)
    {
        return 0;
    }
    (u64::from(width) * u64::from(height)).saturating_mul(2 * size_of::<f32>() as u64)
}

pub(crate) fn inspect(
    node: &Node,
    pixels: &[[f32; 4]],
    width: u32,
    height: u32,
) -> QResult<DehazeInspection> {
    let (atmospheric_light, method) = light(node, pixels, width as usize, height as usize)?;
    Ok(DehazeInspection {
        node_id: node.id.clone(),
        atmospheric_light,
        method,
    })
}

fn light(
    node: &Node,
    pixels: &[[f32; 4]],
    width: usize,
    height: usize,
) -> QResult<(Option<[f64; 3]>, AtmosphericLightMethod)> {
    if node.params.contains_key("atmospheric_light") {
        Ok((
            Some(parameter_value(node, "atmospheric_light")?),
            AtmosphericLightMethod::Override,
        ))
    } else if let Some(atmosphere) = estimate(pixels, width, height) {
        Ok((Some(atmosphere), AtmosphericLightMethod::Estimated))
    } else {
        Ok((None, AtmosphericLightMethod::NoVisibleSamples))
    }
}

fn estimate(pixels: &[[f32; 4]], width: usize, height: usize) -> Option<[f64; 3]> {
    let mut bins = [[0.0; 4]; BINS];
    let mut total_weight = 0.0;
    let dark = |pixel: [f32; 4]| pixel[0].min(pixel[1]).min(pixel[2]).max(0.0);
    for (index, &pixel) in pixels.iter().enumerate() {
        if pixel[3] <= 0.0 {
            continue;
        }
        let center = dark(pixel);
        let mut score = center;
        let x = index % width;
        let y = index / width;
        // A neighboring dark sample lowers the rank of an isolated reflection or light.
        for (axis, step, limit) in [(x, 1, width), (y, width, height)] {
            for neighbor in [
                (axis > 0).then(|| index - step),
                (axis + 1 < limit).then_some(index + step),
            ]
            .into_iter()
            .flatten()
            {
                let sample = pixels[neighbor];
                if sample[3] > 0.0 {
                    score = score.min(dark(sample));
                }
            }
        }
        if center - score > 0.01 + 0.1 * center {
            continue;
        }
        let score = f64::from(score);
        let bin = (score / (score + 0.25) * BINS as f64) as usize;
        let weight = f64::from(pixel[3]);
        total_weight += weight;
        let sum = &mut bins[bin.min(BINS - 1)];
        sum[3] += weight;
        for channel in 0..3 {
            sum[channel] += f64::from(pixel[channel].clamp(0.0, 64.0)) * weight;
        }
    }
    if total_weight == 0.0 {
        return None;
    }
    let candidate_weight = total_weight * CANDIDATE_FRACTION;
    let mut remaining = candidate_weight;
    let mut sum = [0.0; 3];
    for bin in bins.into_iter().rev().filter(|bin| bin[3] > 0.0) {
        let used = remaining.min(bin[3]);
        for channel in 0..3 {
            sum[channel] += bin[channel] * (used / bin[3]);
        }
        remaining -= used;
        if remaining <= 0.0 {
            break;
        }
    }
    Some(sum.map(|channel| (channel / candidate_weight).clamp(0.005, 64.0)))
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let amount = number(node, "amount")?;
    let minimum_transmission = number(node, "minimum_transmission")?;
    if amount == 0.0 || minimum_transmission == 1.0 {
        return Ok(());
    }
    let (width, height) = (width as usize, height as usize);
    let (Some(atmosphere), _) = light(node, pixels, width, height)? else {
        return Ok(());
    };
    let edge_protection = number(node, "edge_protection")?;
    let shadow_protection = number(node, "shadow_protection")?;
    let radius = number(node, "radius")? as usize;
    let taps = [1, radius.div_ceil(2), radius];
    let dark_scale = atmosphere.map(f64::recip);
    let edge_scale = atmosphere.map(|channel| channel.max(0.075).recip());
    let guide = TransmissionGuide {
        pixels,
        edge_scale,
        edge_protection,
        taps,
    };
    let mut row = Vec::new();
    let mut transmission = Vec::new();
    row.try_reserve_exact(pixels.len())
        .map_err(|_| allocation_error())?;
    transmission
        .try_reserve_exact(pixels.len())
        .map_err(|_| allocation_error())?;
    for index in 0..pixels.len() {
        row.push(guide.smooth(index, index % width, width, 1, |sample| {
            (0..3)
                .map(|channel| f64::from(pixels[sample][channel]) * dark_scale[channel])
                .fold(1.0, f64::min)
                .max(0.0)
        }) as f32);
    }
    for index in 0..pixels.len() {
        transmission.push(guide.smooth(index, index / width, height, width, |sample| {
            f64::from(row[sample])
        }) as f32);
    }
    drop(row);

    let atmospheric_luminance = linear_srgb_luminance(atmosphere);
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let weight = coverage(index);
        if weight <= 0.0 || pixel[3] <= 0.0 {
            continue;
        }
        let rgb = [pixel[0], pixel[1], pixel[2]].map(f64::from);
        let luminance = linear_srgb_luminance(rgb);
        let shadow =
            shadow_protection * (1.0 - smoothstep(0.035, 0.30, luminance / atmospheric_luminance));
        let transmission = (1.0 - 0.95 * amount * (1.0 - shadow) * f64::from(transmission[index]))
            .max(minimum_transmission);
        if transmission == 1.0 {
            continue;
        }
        let corrected = std::array::from_fn(|channel| {
            atmosphere[channel] + (rgb[channel] - atmosphere[channel]) / transmission
        });
        let corrected = if shadow > 0.0 && luminance > 0.0 {
            let luminance_gain = (linear_srgb_luminance(corrected) / luminance).max(0.0);
            std::array::from_fn(|channel| {
                corrected[channel] + shadow * (rgb[channel] * luminance_gain - corrected[channel])
            })
        } else {
            corrected
        };
        blend(node, pixel, corrected, weight)?;
    }
    Ok(())
}

struct TransmissionGuide<'a> {
    pixels: &'a [[f32; 4]],
    edge_scale: [f64; 3],
    edge_protection: f64,
    taps: [usize; 3],
}

impl TransmissionGuide<'_> {
    fn smooth(
        &self,
        index: usize,
        coordinate: usize,
        limit: usize,
        stride: usize,
        sample: impl Fn(usize) -> f64,
    ) -> f64 {
        let center = self.pixels[index];
        let mut weight = f64::from(center[3]);
        let mut sum = sample(index) * weight;
        for direction in [-1, 1] {
            let mut edge = 1.0_f64;
            let mut previous = 0;
            for (tap, spatial) in self.taps.into_iter().zip([0.85, 0.65, 0.35]) {
                if tap == previous {
                    continue;
                }
                previous = tap;
                let offset = tap as isize * direction;
                if !coordinate
                    .checked_add_signed(offset)
                    .is_some_and(|position| position < limit)
                {
                    break;
                }
                let neighbor = if direction < 0 {
                    index - tap * stride
                } else {
                    index + tap * stride
                };
                let pixel = self.pixels[neighbor];
                if pixel[3] == 0.0 {
                    continue;
                }
                let difference = (0..3)
                    .map(|channel| {
                        (f64::from(center[channel]) - f64::from(pixel[channel])).abs()
                            * self.edge_scale[channel]
                    })
                    .fold(0.0, f64::max);
                // A stronger boundary at a nearer tap also limits more distant taps.
                edge = edge.min(1.0 - self.edge_protection * smoothstep(0.035, 0.20, difference));
                if edge == 0.0 {
                    break;
                }
                let tap_weight = f64::from(pixel[3]) * edge * spatial;
                sum += sample(neighbor) * tap_weight;
                weight += tap_weight;
            }
        }
        if weight > 0.0 { sum / weight } else { 0.0 }
    }
}

fn smoothstep(start: f64, end: f64, value: f64) -> f64 {
    let t = ((value - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
