#[cfg(target_arch = "wasm32")]
#[rustfmt::skip]
mod markesteijn_wasm;

#[cfg(target_arch = "wasm32")]
use markesteijn_wasm::XTransMarkesteijnDemosaic;
#[cfg(not(target_arch = "wasm32"))]
use rawler::imgop::sensor::xtrans::markesteijn::XTransMarkesteijnDemosaic;

use quanta_core::QResult;
use quanta_io::RawPlane;
use rawler::{
    CFA,
    cfa::PlaneColor,
    imgop::{Dim2, Point, Rect, sensor::Demosaic},
    pixarray::PixF32,
};

use crate::pixels::{allocation_error, calibrated};

// Rawler's three-pass kernel writes a 30-pixel tile interior and has a 17-pixel
// halo. Align stripe origins to the same tile grid and to the CFA period.
const HALO: usize = 18;
const STRIPE_ROWS: usize = 240;

pub(crate) fn scratch_bytes(width: u32, height: u32) -> u64 {
    let width = u64::from(width) + 2 * HALO as u64;
    let rows = u64::from(height).min(STRIPE_ROWS as u64) + 2 * HALO as u64;
    // Padded input, the upstream ROI copy, green bounds, and camera RGB.
    let stripe = width * rows * (4 + 4 + 8 + 12);
    // Each worker can hold eight directions of RGB, Lab, gradients and voting maps.
    let tiles = width.div_ceil(30) * rows.div_ceil(30);
    #[cfg(target_arch = "wasm32")]
    let workers = 1;
    #[cfg(not(target_arch = "wasm32"))]
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    #[cfg(not(target_arch = "wasm32"))]
    let workers = std::env::var("RAYON_NUM_THREADS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&threads| threads > 0)
        .unwrap_or(workers);
    stripe + tiles.min(workers) * 64 * 64 * 8 * (12 + 12 + 4 + 1)
}

pub(crate) fn develop(
    plane: &RawPlane,
    pattern: [[u8; 6]; 6],
    output: &mut [[f32; 4]],
    finish: impl Fn(&mut [f32; 4], [f32; 3]) -> QResult<()>,
) -> QResult<()> {
    let [left, top, right, bottom] = plane.active_area.map(|v| v as usize);
    let width = right - left;
    let height = bottom - top;
    let stride = width + 2 * HALO;
    let colors = PlaneColor::new("RGB");
    let cfa: String = pattern
        .into_iter()
        .flatten()
        .map(|c| char::from(b"RGB"[c as usize]))
        .collect();
    let cfa = CFA::new(&cfa).shift(left, top);
    let demosaic = XTransMarkesteijnDemosaic::new_pass_3();
    for start in (0..height).step_by(STRIPE_ROWS) {
        let rows = STRIPE_ROWS.min(height - start);
        let lines = rows + 2 * HALO;
        let mut mosaic = Vec::new();
        mosaic
            .try_reserve_exact(stride * lines)
            .map_err(|_| allocation_error())?;
        for row in start..start + lines {
            let y = top + extend_site(row, height);
            for column in 0..stride {
                let x = left + extend_site(column, width);
                let channel = pattern[y % 6][x % 6] as usize;
                mosaic.push(
                    calibrated(plane, x as u32, y as u32, channel) * plane.as_shot_wb[channel],
                );
            }
        }
        let rgb = demosaic.demosaic(
            &PixF32::new_with(mosaic, stride, lines),
            &cfa,
            &colors,
            Rect::new(Point::zero(), Dim2::new(stride, lines)),
        );
        for (row, output) in output[start * width..(start + rows) * width]
            .chunks_exact_mut(width)
            .enumerate()
        {
            let offset = (row + HALO) * stride + HALO;
            for (x, (pixel, rgb)) in output
                .iter_mut()
                .zip(&rgb.data[offset..offset + width])
                .enumerate()
            {
                let (sensor_x, sensor_y) = (left + x, top + start + row);
                let known = pattern[sensor_y % 6][sensor_x % 6] as usize;
                let mut camera = std::array::from_fn(|c| rgb[c] / plane.as_shot_wb[c]);
                camera[known] = calibrated(plane, sensor_x as u32, sensor_y as u32, known);
                finish(pixel, camera)?;
            }
        }
    }
    Ok(())
}

fn extend_site(padded: usize, length: usize) -> usize {
    // Extend the active area using the nearest sample with the same CFA phase.
    // Without a halo the upstream 3×3 border can return a missing red or blue.
    if padded < HALO {
        padded % 6
    } else {
        let site = padded - HALO;
        if site >= length {
            length - 6 + (site - length) % 6
        } else {
            site
        }
    }
}

#[cfg(test)]
mod tests {
    use quanta_io::RawLayout;

    use super::*;

    const CFA_PATTERN: [[u8; 6]; 6] = [
        [1, 1, 0, 1, 1, 2],
        [1, 1, 2, 1, 1, 0],
        [2, 0, 1, 0, 2, 1],
        [1, 1, 2, 1, 1, 0],
        [1, 1, 0, 1, 1, 2],
        [0, 2, 1, 2, 0, 1],
    ];

    fn develop_chart(camera: impl Fn(usize, usize) -> [u16; 3]) -> Vec<[f32; 4]> {
        let (width, height) = (99, 279);
        let active_area = [4, 7, 93, 268];
        let mut samples = vec![u16::MAX; width * height];
        let site_black = std::array::from_fn(|y| std::array::from_fn(|x| (64 + y * 6 + x) as f32));
        for y in active_area[1]..active_area[3] {
            for x in active_area[0]..active_area[2] {
                let black = site_black[y % 6][x % 6] as u16;
                let signal = camera(x, y)[CFA_PATTERN[y % 6][x % 6] as usize];
                samples[y * width + x] =
                    black + ((u32::from(4096 - black) * u32::from(signal) + 2048) / 4096) as u16;
            }
        }
        let plane = RawPlane {
            samples,
            width: width as u32,
            height: height as u32,
            active_area: active_area.map(|v| v as u32),
            layout: RawLayout::XTrans(CFA_PATTERN),
            black_levels: [82.0; 3],
            white_levels: [4096.0; 3],
            bayer_black_levels: None,
            bayer_white_levels: None,
            xtrans_black_levels: Some(site_black),
            as_shot_wb: [2.0, 1.0, 1.6],
            camera_to_xyz: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        };
        let mut out = vec![[0.; 4]; 89 * 261];
        develop(&plane, CFA_PATTERN, &mut out, |output, [r, g, b]| {
            *output = [r, g, b, 1.0];
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn xtrans_preserves_site_calibration_and_chroma_at_edges_and_stripe_boundary() {
        let rgb = [1024, 512, 1280];
        let result = develop_chart(|_, _| rgb);
        for (i, pixel) in result.iter().enumerate() {
            for (c, expected) in rgb.into_iter().enumerate() {
                assert!(
                    (pixel[c] - (f32::from(expected) / 4096.0)).abs() < 0.0008,
                    "{i} {pixel:?}"
                );
            }
            assert_eq!(pixel[3], 1.0);
        }
    }

    #[test]
    fn xtrans_preserves_achromatic_high_contrast_edges() {
        let result = develop_chart(|x, _| {
            let y = if x < 49 { 480 } else { 3200 };
            [y / 2, y, 5 * y / 8]
        });
        let mut squared = 0.0;
        let mut count = 0;
        for (y, row) in result.chunks_exact(89).enumerate() {
            for (x, pixel) in row.iter().enumerate() {
                let expected = if x < 45 { 480.0 } else { 3200.0 } / 4096.0;
                let balanced = [2.0 * pixel[0], pixel[1], 1.6 * pixel[2]];
                assert!(
                    balanced.iter().all(|v| v.is_finite()),
                    "{x}, {y}: {balanced:?}"
                );
                if y >= 12 && y < 249 && x.abs_diff(45) < 12 {
                    for value in balanced {
                        squared += (value - expected).powi(2);
                        count += 1;
                    }
                }
            }
        }
        assert!(
            (squared / count as f32).sqrt() < 0.045,
            "edge RMSE {}",
            (squared / count as f32).sqrt()
        );
    }
}
