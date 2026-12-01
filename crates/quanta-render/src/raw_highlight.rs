use quanta_core::QResult;
use quanta_io::{RawLayout, RawPlane};

use crate::pixels::{allocation_error, calibrated};

const RADIUS: u32 = 6;
const HISTORY_ROWS: usize = RADIUS as usize + 1;

pub fn scratch_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height.min(HISTORY_ROWS as u32)) * 16
}

pub(crate) fn finish_rows(
    plane: &RawPlane,
    pixels: &mut [[f32; 4]],
    finish: impl Fn(&mut [f32; 4], [f32; 3], Neighborhood<'_>) -> QResult<()>,
) -> QResult<()> {
    let [left, top, right, bottom] = plane.active_area;
    let width = (right - left) as usize;
    let history = HISTORY_ROWS.min((bottom - top) as usize);
    let mut rows = Vec::new();
    rows.try_reserve_exact(width * history)
        .map_err(|_| allocation_error())?;
    rows.resize(width * history, [0.0; 4]);
    // Keep only the original rows that can still be read as donors.
    for y in 0..(bottom - top) as usize {
        let offset = (y % history) * width;
        let (current, upcoming) = pixels[y * width..].split_at_mut(width);
        rows[offset..offset + width].copy_from_slice(current);
        for (x, pixel) in current.iter_mut().enumerate() {
            let [r, g, b, _] = *pixel;
            finish(
                pixel,
                [r, g, b],
                Neighborhood {
                    plane,
                    preceding: &rows,
                    upcoming,
                    width,
                    history,
                    center: [left + x as u32, top + y as u32],
                },
            )?;
        }
    }
    Ok(())
}

pub(crate) struct Neighborhood<'a> {
    plane: &'a RawPlane,
    preceding: &'a [[f32; 4]],
    upcoming: &'a [[f32; 4]],
    width: usize,
    history: usize,
    center: [u32; 2],
}

impl Neighborhood<'_> {
    fn sample(&self, x: u32, y: u32) -> [f32; 4] {
        let [left, top, _, _] = self.plane.active_area;
        let x = (x - left) as usize;
        if y <= self.center[1] {
            let row = (y - top) as usize % self.history;
            self.preceding[row * self.width + x]
        } else {
            let row = (y - self.center[1] - 1) as usize;
            self.upcoming[row * self.width + x]
        }
    }

    pub(crate) fn reconstruct(
        &self,
        camera: &mut [f32; 3],
        gains: [f32; 3],
        threshold: f32,
        strength: f32,
    ) {
        let [x, y] = self.center;
        let [left, top, right, bottom] = self.plane.active_area;
        let original = self.sample(x, y);
        if strength == 0.0 || original[..3].iter().all(|&value| value < threshold) {
            return;
        }
        let clipped = clipped_channels(self.plane, x, y, original, threshold);
        if clipped.iter().all(|&value| value) || clipped.iter().all(|&value| !value) {
            return;
        }
        let surviving = |rgb: [f32; 4]| {
            rgb.iter()
                .zip(clipped)
                .filter_map(|(&value, clipped)| (!clipped).then_some(value.max(0.0)))
                .sum::<f32>()
        };
        let signal = surviving(original);
        if signal < 0.02 {
            return;
        }

        let mut estimates = [0.0; 3];
        let mut total_weight = 0.0;
        for ny in y.saturating_sub(RADIUS).max(top)..=y.saturating_add(RADIUS).min(bottom - 1) {
            for nx in x.saturating_sub(RADIUS).max(left)..=x.saturating_add(RADIUS).min(right - 1) {
                let dx = x.abs_diff(nx);
                let dy = y.abs_diff(ny);
                let distance = dx * dx + dy * dy;
                if distance == 0 || distance > RADIUS * RADIUS {
                    continue;
                }
                let donor = self.sample(nx, ny);
                if donor[..3].iter().any(|&value| value >= threshold) {
                    continue;
                }
                let donor_signal = surviving(donor);
                if donor_signal < 0.02 {
                    continue;
                }
                let scale = signal / donor_signal;
                let predicted = [0, 1, 2].map(|c| donor[c] * scale);
                // Reject neighbors with a color balance that contradicts the recorded floor
                // or the ratios between the surviving channels.
                if scale > 4.0
                    || clipped.iter().enumerate().any(|(c, &clipped)| {
                        if clipped {
                            predicted[c] < threshold * 0.95
                        } else {
                            (predicted[c] - original[c]).abs() > 0.08 * signal
                        }
                    })
                {
                    continue;
                }
                let intensity_difference = (donor_signal - signal).abs() / signal;
                let weight = 1.0 / ((distance + 1) as f32 * (1.0 + 4.0 * intensity_difference));
                total_weight += weight;
                for c in 0..3 {
                    estimates[c] += predicted[c] * weight;
                }
            }
        }
        if total_weight > 0.0 {
            for c in 0..3 {
                if clipped[c] {
                    let floor = original[c].clamp(threshold, 1.0);
                    let estimate = (estimates[c] / total_weight).clamp(floor, 4.0) * gains[c];
                    camera[c] += (estimate - camera[c]) * strength;
                }
            }
        }
    }
}

fn clipped_channels(
    plane: &RawPlane,
    x: u32,
    y: u32,
    camera: [f32; 4],
    threshold: f32,
) -> [bool; 3] {
    let Some(known) = plane.layout.mosaic_channel(x, y) else {
        return [0, 1, 2].map(|c| camera[c] >= threshold);
    };
    let [left, top, right, bottom] = plane.active_area;
    let radius = match plane.layout {
        RawLayout::Bayer(_) => 1,
        RawLayout::XTrans(_) => 2,
        RawLayout::LinearRgb => unreachable!(),
    };
    let mut counts = [0; 3];
    let mut saturated = [0; 3];
    for ny in y.saturating_sub(radius).max(top)..=y.saturating_add(radius).min(bottom - 1) {
        for nx in x.saturating_sub(radius).max(left)..=x.saturating_add(radius).min(right - 1) {
            let color = plane.layout.mosaic_channel(nx, ny).expect("mosaic site");
            counts[color] += 1;
            if calibrated(plane, nx, ny, color) >= threshold {
                saturated[color] += 1;
            }
        }
    }
    [0, 1, 2].map(|c| {
        if c == known {
            camera[c] >= threshold
        } else {
            saturated[c] > 0 && (saturated[c] == counts[c] || camera[c] >= threshold)
        }
    })
}
