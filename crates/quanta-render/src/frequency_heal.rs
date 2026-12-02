use quanta_core::{MAX_BLUR_SIGMA, MIN_HEAL_SIGMA, Node, QResult};

use crate::{
    adjust::{blur_radius, gaussian_row_pixel, gaussian_weights, parameter_value},
    number, pixel_count,
    pixels::{PixelBounds, accumulate, allocate_pixels, allocation_error, sample_bilinear},
};

pub fn frequency_heal_scratch_bytes(node: &Node, width: u32, height: u32) -> u64 {
    if node.params.get("amount").and_then(|value| value.as_f64()) == Some(0.0) {
        return 0;
    }
    let sigma = node
        .params
        .get("sigma")
        .and_then(|value| value.as_f64())
        .filter(|sigma| (MIN_HEAL_SIGMA..=MAX_BLUR_SIGMA).contains(sigma))
        .unwrap_or(MAX_BLUR_SIGMA);
    let radius = node
        .params
        .get("radius")
        .and_then(|value| value.as_f64())
        .filter(|radius| (0.25..=1024.0).contains(radius))
        .unwrap_or(1024.0);
    // Bound both patches using the donor's extra bilinear support and rounding at both ends.
    let side = libm::ceil(2.0 * (radius + 1.0)) as u64 + 2;
    let patch_width = side.min(u64::from(width));
    let patch_height = side.min(u64::from(height));
    let support = blur_radius(sigma) as u64;
    let rows = (2 * support + 1).min(u64::from(height));
    3 * patch_width * patch_height * 16 + patch_width * rows * 32 + (support + 1) * 8
}

pub(crate) struct Bands {
    target: LowBand,
    donor: LowBand,
    original_donor: Vec<[f32; 4]>,
    transfer_low: bool,
}

impl Bands {
    pub(crate) fn new(
        node: &Node,
        pixels: &[[f32; 4]],
        sample: &[[f32; 4]],
        dimensions: (u32, u32),
        source: [f64; 2],
        target: [f64; 2],
        radius: f64,
    ) -> QResult<Self> {
        let transfer_low = parameter_value::<String>(node, "band")? == "low";
        let weights = gaussian_weights(number(node, "sigma")?);
        let donor = LowBand::new(sample, dimensions, source, radius + 1.0, &weights)?;
        let original_donor = donor.copy_original(sample, dimensions.0)?;
        Ok(Self {
            target: LowBand::new(pixels, dimensions, target, radius, &weights)?,
            donor,
            original_donor,
            transfer_low,
        })
    }

    pub(crate) fn sample_donor(&self, point: [f64; 2]) -> [f32; 4] {
        self.donor.sample(&self.original_donor, point)
    }

    pub(crate) fn transfer(
        &self,
        original: [f32; 4],
        sampled: [f32; 4],
        target_point: [f64; 2],
        sample_point: [f64; 2],
    ) -> [f64; 3] {
        let target = self.target.sample(&self.target.pixels, target_point);
        let donor = self.donor.sample(&self.donor.pixels, sample_point);
        std::array::from_fn(|channel| {
            let target_low = f64::from(target[channel]);
            let donor_low = f64::from(donor[channel]);
            if self.transfer_low {
                donor_low + (f64::from(original[channel]) - target_low)
            } else {
                target_low + (f64::from(sampled[channel]) - donor_low)
            }
        })
    }
}

struct LowBand {
    pixels: Vec<[f32; 4]>,
    origin: [u32; 2],
    width: u32,
    height: u32,
}

impl LowBand {
    fn new(
        source: &[[f32; 4]],
        (width, height): (u32, u32),
        [cx, cy]: [f64; 2],
        extent: f64,
        weights: &[f64],
    ) -> QResult<Self> {
        let left = (cx - extent).floor().max(0.0) as u32;
        let top = (cy - extent).floor().max(0.0) as u32;
        let right = (cx + extent).ceil().min(f64::from(width)) as u32;
        let bottom = (cy + extent).ceil().min(f64::from(height)) as u32;
        let patch_width = (right - left) as usize;
        let mut pixels = allocate_pixels(pixel_count(right - left, bottom - top)?)?;
        let (width, height) = (width as usize, height as usize);
        let radius = weights.len() - 1;
        let rows = (2 * radius + 1).min(height);
        let mut horizontal = Vec::new();
        horizontal
            .try_reserve_exact(patch_width * rows)
            .map_err(|_| allocation_error())?;
        horizontal.resize(patch_width * rows, [0.0; 4]);
        let slot = |y: usize| (y % rows) * patch_width;
        let mut next = (top as usize).saturating_sub(radius);
        for (dy, output) in pixels.chunks_exact_mut(patch_width).enumerate() {
            let y = top as usize + dy;
            let bottom = (y + radius).min(height - 1);
            while next <= bottom {
                let row = &source[next * width..(next + 1) * width];
                let start = slot(next);
                for (dx, sum) in horizontal[start..start + patch_width]
                    .iter_mut()
                    .enumerate()
                {
                    *sum = gaussian_row_pixel(row, left as usize + dx, weights);
                }
                next += 1;
            }
            for (dx, pixel) in output.iter_mut().enumerate() {
                let mut sum = [0.0; 4];
                for sample_y in y.saturating_sub(radius)..=bottom {
                    accumulate(
                        &mut sum,
                        horizontal[slot(sample_y) + dx],
                        weights[y.abs_diff(sample_y)],
                    );
                }
                if sum[3] > 0.0 {
                    *pixel = std::array::from_fn(|channel| {
                        if channel == 3 {
                            source[y * width + left as usize + dx][3]
                        } else {
                            (sum[channel] / sum[3]) as f32
                        }
                    });
                }
            }
        }
        Ok(Self {
            pixels,
            origin: [left, top],
            width: right - left,
            height: bottom - top,
        })
    }

    fn copy_original(&self, source: &[[f32; 4]], source_width: u32) -> QResult<Vec<[f32; 4]>> {
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(self.pixels.len())
            .map_err(|_| allocation_error())?;
        let [left, top] = self.origin;
        let width = source_width as usize;
        for row in top..top + self.height {
            let start = row as usize * width + left as usize;
            pixels.extend_from_slice(&source[start..start + self.width as usize]);
        }
        Ok(pixels)
    }

    fn sample(&self, pixels: &[[f32; 4]], [x, y]: [f64; 2]) -> [f32; 4] {
        sample_bilinear(
            pixels,
            self.width,
            PixelBounds {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            },
            [x - f64::from(self.origin[0]), y - f64::from(self.origin[1])],
        )
    }
}
