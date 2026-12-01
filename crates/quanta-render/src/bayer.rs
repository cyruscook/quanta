use quanta_core::QResult;
use quanta_io::RawPlane;

use crate::pixels::{allocation_error, calibrated};

pub fn scratch_bytes(width: u32) -> u64 {
    3 * u64::from(width) * 8
}

pub(crate) fn develop(
    plane: &RawPlane,
    pattern: [u8; 4],
    suppression: f32,
    pixels: &mut [[f32; 4]],
) -> QResult<()> {
    let [left, top, right, bottom] = plane.active_area;
    let width = (right - left) as usize;
    let height = (bottom - top) as usize;
    let color = |x: usize, y: usize| {
        usize::from(pattern[((y + top as usize) % 2) * 2 + (x + left as usize) % 2])
    };
    let gains = plane
        .as_shot_wb
        .map(|gain| (gain / plane.as_shot_wb[1]).clamp(0.125, 8.0));
    for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            pixel[3] = calibrated(plane, left + x as u32, top + y as u32, color(x, y));
        }
    }

    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let known = color(x, y);
            pixels[i][1] = if known == 1 {
                pixels[i][3]
            } else {
                let estimate = |step: usize| {
                    let near = (pixels[i - step][3] + pixels[i + step][3]) * 0.5;
                    let curvature =
                        2.0 * pixels[i][3] - pixels[i - 2 * step][3] - pixels[i + 2 * step][3];
                    let gradient = (pixels[i - step][3] - pixels[i + step][3]).abs()
                        + curvature.abs() * gains[known];
                    (near + 0.25 * curvature * gains[known], 0.001 + gradient)
                };
                let horizontal = x >= 2 && x + 2 < width;
                let vertical = y >= 2 && y + 2 < height;
                match (horizontal, vertical) {
                    (true, true) => {
                        let (h, gh) = estimate(1);
                        let (v, gv) = estimate(width);
                        let (wh, wv) = (gv * gv, gh * gh);
                        (h * wh + v * wv) / (wh + wv)
                    }
                    (true, false) => estimate(1).0,
                    (false, true) => estimate(width).0,
                    (false, false) => {
                        let mut sum = 0.0;
                        let mut count = 0;
                        for neighbor in [
                            (x > 0).then(|| i - 1),
                            (x + 1 < width).then(|| i + 1),
                            (y > 0).then(|| i - width),
                            (y + 1 < height).then(|| i + width),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            sum += pixels[neighbor][3];
                            count += 1;
                        }
                        sum / count as f32
                    }
                }
                .clamp(0.0, 1.0)
            };
        }
    }

    let mut chroma = Vec::new();
    chroma
        .try_reserve_exact(3 * width)
        .map_err(|_| allocation_error())?;
    chroma.resize(3 * width, [0.0; 2]);
    let color_differences = |y: usize, row: &mut [[f32; 2]], pixels: &[[f32; 4]]| {
        let center = y * width;
        let above = if y == 0 {
            center + width
        } else {
            center - width
        };
        let below = if y + 1 == height {
            center - width
        } else {
            center + width
        };
        for (x, value) in row.iter_mut().enumerate() {
            let i = center + x;
            let known = color(x, y);
            let green = pixels[i][1];
            // Reflect the border without changing the CFA color of any contributor.
            let left = if x == 0 { 1 } else { x - 1 };
            let right = if x + 1 == width { x - 1 } else { x + 1 };
            let interpolate = |channel: usize, indices: &[usize]| {
                let mut sum = 0.0;
                let mut total_weight = 0.0;
                for &index in indices {
                    let neighbor = pixels[index];
                    let weight = 1.0 / (0.015 + (neighbor[1] - green).abs());
                    sum += weight * (neighbor[3] * gains[channel] - neighbor[1]);
                    total_weight += weight;
                }
                sum / total_weight
            };
            if known == 1 {
                let horizontal = color(left, y);
                value[horizontal / 2] = interpolate(horizontal, &[center + left, center + right]);
                value[1 - horizontal / 2] = interpolate(2 - horizontal, &[above + x, below + x]);
            } else {
                value[known / 2] = pixels[i][3] * gains[known] - green;
                value[1 - known / 2] = interpolate(
                    2 - known,
                    &[above + left, above + right, below + left, below + right],
                );
            }
        }
    };
    color_differences(0, &mut chroma[..width], pixels);
    for y in 0..height {
        if y + 1 < height {
            let start = ((y + 1) % 3) * width;
            color_differences(y + 1, &mut chroma[start..start + width], pixels);
        }
        let rows = [y.saturating_sub(1), y, (y + 1).min(height - 1)].map(|y| (y % 3) * width);
        for x in 0..width {
            let i = y * width + x;
            let known = color(x, y);
            let mut difference = chroma[rows[1] + x];
            if suppression > 0.0 {
                let xs = [x.saturating_sub(1), x, (x + 1).min(width - 1)];
                for (channel, difference) in difference.iter_mut().enumerate() {
                    let neighbors =
                        std::array::from_fn(|i| chroma[rows[i / 3] + xs[i % 3]][channel]);
                    *difference += (median(neighbors) - *difference) * suppression;
                }
            }
            // Anchor filtered color differences on the measured photosite.
            let offsets = [difference[0], 0.0, difference[1]];
            let sample = pixels[i][3];
            let green = sample * gains[known] - offsets[known];
            pixels[i] = std::array::from_fn(|c| match c {
                3 => 1.0,
                c if c == known => sample,
                c => ((green + offsets[c]) / gains[c]).clamp(0.0, 1.0),
            });
        }
    }
    Ok(())
}

fn median(mut x: [f32; 9]) -> f32 {
    // A selection network needs only the center value, with predictable work per pixel.
    for (a, b) in [
        (1, 2),
        (4, 5),
        (7, 8),
        (0, 1),
        (3, 4),
        (6, 7),
        (1, 2),
        (4, 5),
        (7, 8),
        (0, 3),
        (5, 8),
        (4, 7),
        (3, 6),
        (1, 4),
        (2, 5),
        (4, 7),
        (4, 2),
        (6, 4),
        (4, 2),
    ] {
        (x[a], x[b]) = (x[a].min(x[b]), x[a].max(x[b]));
    }
    x[4]
}
