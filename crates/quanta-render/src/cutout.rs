use quanta_core::{Node, QResult};

use crate::{number, pixels::allocation_error};

const MIN_UNMIX_COVERAGE: f64 = 0.125;

pub fn cutout_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    if node
        .params
        .get("decontaminate")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0)
        == 0.0
    {
        return 0;
    }
    let radius = node
        .params
        .get("radius")
        .and_then(serde_json::Value::as_u64)
        .filter(|radius| (1..=16).contains(radius))
        .unwrap_or(16);
    u64::from(width) * u64::from(height) * size_of::<f32>() as u64
        + (2 * radius + 1).pow(2) * size_of::<(i32, i32, i32)>() as u64
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let strength = number(node, "decontaminate")?;
    if strength == 0.0 {
        apply_alpha(pixels, (0..).map(coverage));
        return Ok(());
    }
    let mut matte = Vec::new();
    matte
        .try_reserve_exact(pixels.len())
        .map_err(|_| allocation_error())?;
    matte.extend((0..pixels.len()).map(coverage));
    let opaque = |sample: (&f32, &[f32; 4]), expected| *sample.0 == expected && sample.1[3] == 1.0;
    if matte
        .iter()
        .zip(pixels.iter())
        .any(|sample| opaque(sample, 0.0))
    {
        let has_foreground = matte
            .iter()
            .zip(pixels.iter())
            .any(|sample| opaque(sample, 1.0));
        let radius = number(node, "radius")? as i32;
        let mut offsets = Vec::new();
        offsets
            .try_reserve_exact(((2 * radius + 1).pow(2)) as usize)
            .map_err(|_| allocation_error())?;
        for y in -radius..=radius {
            for x in -radius..=radius {
                let distance = x * x + y * y;
                if (1..=radius * radius).contains(&distance) {
                    offsets.push((distance, y, x));
                }
            }
        }
        offsets.sort_unstable();
        // Donors have exact zero or full coverage, so their original RGB survives the edge pass.
        for (index, &alpha) in matte.iter().enumerate() {
            if alpha > 0.0 && alpha < 1.0 && pixels[index][3] > 0.0 {
                let (x, y) = (
                    (index % width as usize) as i32,
                    (index / width as usize) as i32,
                );
                let alpha = f64::from(alpha);
                let seek_foreground = has_foreground && alpha < MIN_UNMIX_COVERAGE;
                let mut background = None;
                let mut foreground = None;
                for &(_, dy, dx) in &offsets {
                    let (x, y) = (x + dx, y + dy);
                    if !(0..width as i32).contains(&x) || !(0..height as i32).contains(&y) {
                        continue;
                    }
                    let donor = y as usize * width as usize + x as usize;
                    let sample = (&matte[donor], &pixels[donor]);
                    if background.is_none() && opaque(sample, 0.0) {
                        background = Some(pixels[donor]);
                    }
                    if seek_foreground && foreground.is_none() && opaque(sample, 1.0) {
                        foreground = Some(pixels[donor]);
                    }
                    if background.is_some() && (!seek_foreground || foreground.is_some()) {
                        break;
                    }
                }
                if let Some(background) = background {
                    unmix(&mut pixels[index], background, foreground, alpha, strength);
                }
            }
        }
    }
    apply_alpha(pixels, matte);
    Ok(())
}

fn unmix(
    pixel: &mut [f32; 4],
    background: [f32; 4],
    foreground: Option<[f32; 4]>,
    coverage: f64,
    strength: f64,
) {
    // Fade toward a nearby foreground sample at low coverage to limit noise amplification.
    let reliable = (coverage / MIN_UNMIX_COVERAGE).min(1.0);
    for channel in 0..3 {
        let observed = f64::from(pixel[channel]);
        let background = f64::from(background[channel]);
        let fallback = foreground.map_or(observed, |sample| f64::from(sample[channel]));
        let restored = (observed - (1.0 - coverage) * background)
            / MIN_UNMIX_COVERAGE.max(coverage)
            + (1.0 - reliable) * fallback;
        let edited = observed + strength * (restored - observed);
        pixel[channel] = edited.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32;
    }
}

fn apply_alpha(pixels: &mut [[f32; 4]], matte: impl IntoIterator<Item = f32>) {
    for (pixel, coverage) in pixels.iter_mut().zip(matte) {
        pixel[3] *= coverage;
        if pixel[3] == 0.0 {
            *pixel = [0.0; 4];
        }
    }
}
