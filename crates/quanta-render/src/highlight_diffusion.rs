use quanta_core::{MAX_BLUR_SIGMA, Node, QResult};

use crate::{
    adjust::{blend, blur_radius, gaussian_weights, linear_srgb_luminance},
    number,
    pixels::allocation_error,
};

pub fn scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    let sigma = node.params["sigma"]
        .as_f64()
        .filter(|sigma| (0.0..=MAX_BLUR_SIGMA).contains(sigma))
        .unwrap_or(MAX_BLUR_SIGMA);
    if sigma == 0.0 || node.params["strength"].as_f64() == Some(0.0) {
        return 0;
    }
    let radius = blur_radius(sigma) as u64;
    let rows = (2 * radius + 1).min(u64::from(height));
    (u64::from(width) * (rows + 2) + radius + 1) * size_of::<f64>() as u64
}

fn highlight(pixel: [f32; 4], threshold: f64) -> f64 {
    let rgb = [pixel[0], pixel[1], pixel[2]].map(f64::from);
    (linear_srgb_luminance(rgb) - threshold).max(0.0) * f64::from(pixel[3])
}

fn edge_sum(weights: &[f64], pos: usize, len: usize) -> f64 {
    let last = weights.len() - 1;
    weights[0]
        + weights[1..=pos.min(last)].iter().sum::<f64>()
        + weights[1..=(len - 1 - pos).min(last)].iter().sum::<f64>()
}

fn plane(len: usize) -> QResult<Vec<f64>> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(len)
        .map_err(|_| allocation_error())?;
    result.resize(len, 0.0);
    Ok(result)
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    width: u32,
    height: u32,
    coverage: impl Fn(usize) -> f32,
) -> QResult<()> {
    let strength = number(node, "strength")?;
    let sigma = number(node, "sigma")?;
    if strength == 0.0 || sigma == 0.0 || pixels.is_empty() {
        return Ok(());
    }
    let threshold = number(node, "threshold")?;
    let warmth = number(node, "warmth")?;
    let tint = [1.0 + 0.6 * warmth, 1.0 - 0.1 * warmth, 1.0 - 0.6 * warmth];
    let tint_luma = linear_srgb_luminance(tint);
    let width = width as usize;
    let height = height as usize;
    let weights = gaussian_weights(sigma);
    let radius = weights.len() - 1;
    let rows = (2 * radius + 1).min(height);
    let mut source = plane(width)?;
    let mut horizontal = plane(width * rows)?;
    let mut norm_x = plane(width)?;
    for (x, norm) in norm_x.iter_mut().enumerate() {
        *norm = edge_sum(&weights, x, width);
    }

    // Horizontally filter untouched rows into a ring before writing any output.
    let mut next = 0;
    for y in 0..height {
        let top = y.saturating_sub(radius);
        let bottom = (y + radius).min(height - 1);
        while next <= bottom {
            for (value, &pixel) in source.iter_mut().zip(&pixels[next * width..][..width]) {
                *value = highlight(pixel, threshold);
            }
            let start = (next % rows) * width;
            for (x, result) in horizontal[start..][..width].iter_mut().enumerate() {
                let left = x.saturating_sub(radius);
                let right = (x + radius).min(width - 1);
                *result = (left..=right)
                    .map(|sx| source[sx] * weights[x.abs_diff(sx)])
                    .sum::<f64>()
                    / norm_x[x];
            }
            next += 1;
        }
        let norm_y = edge_sum(&weights, y, height);
        for (x, pixel) in pixels[y * width..][..width].iter_mut().enumerate() {
            let mask = coverage(y * width + x);
            if mask <= 0.0 || pixel[3] <= 0.0 {
                continue;
            }
            let spread = (top..=bottom)
                .map(|sy| horizontal[(sy % rows) * width + x] * weights[y.abs_diff(sy)])
                .sum::<f64>()
                / norm_y;
            // Use only incoming spill so a uniformly bright sky or the light
            // source itself doesn't get a tint merely for exceeding threshold.
            let local = highlight(*pixel, threshold);
            let incoming = spread - local;
            if incoming > spread * 1e-12 {
                let amount = strength * incoming / tint_luma;
                let rgb = std::array::from_fn(|c| f64::from(pixel[c]) + amount * tint[c]);
                blend(node, pixel, rgb, mask)?;
            }
        }
    }
    Ok(())
}
