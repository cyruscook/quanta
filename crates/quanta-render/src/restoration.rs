use quanta_core::{Error, QResult, Rect, pixel_count};

/// Composite a native-grid RGB patch in the same linear encoding as the frame.
/// Coverage is zero for known pixels, one for full replacement, or absent for a
/// dense result with unit coverage. Alpha remains from
/// the frame and hidden colors of fully transparent pixels are preserved.
pub fn composite_patch(
    frame: &mut [[f32; 4]],
    width: u32,
    height: u32,
    region: Rect,
    replacement: &[[f32; 3]],
    coverage: Option<&[f32]>,
    strength: f32,
) -> QResult<()> {
    let samples = pixel_count(region.width, region.height)?;
    if !region.fits(width, height)
        || pixel_count(width, height)? != frame.len()
        || replacement.len() != samples
        || coverage.is_some_and(|values| values.len() != samples)
    {
        return Err(invalid(
            "Patch and coverage must match their rectangle on the frame",
        ));
    }
    if !(0.0..=1.0).contains(&strength)
        || coverage.is_some_and(|values| values.iter().any(|value| !(0.0..=1.0).contains(value)))
        || replacement.iter().flatten().any(|value| !value.is_finite())
    {
        return Err(invalid(
            "Patch requires finite RGB and coverage and strength in [0, 1]",
        ));
    }
    let row_width = region.width as usize;
    for (y, row_rgb) in replacement.chunks_exact(row_width).enumerate() {
        let start = (region.y as usize + y) * width as usize + region.x as usize;
        for (x, (pixel, rgb)) in frame[start..start + row_width]
            .iter_mut()
            .zip(row_rgb)
            .enumerate()
        {
            let mask = coverage.map_or(1.0, |values| values[y * row_width + x]);
            let amount = f64::from(mask) * f64::from(strength);
            if amount == 0.0 || pixel[3] == 0.0 {
                continue;
            }
            blend(pixel, *rgb, amount);
        }
    }
    Ok(())
}

fn blend(pixel: &mut [f32; 4], rgb: [f32; 3], amount: f64) {
    for (destination, candidate) in pixel[..3].iter_mut().zip(rgb) {
        *destination = if amount == 1.0 {
            candidate
        } else {
            let original = f64::from(*destination);
            (original + (f64::from(candidate) - original) * amount) as f32
        };
    }
}

pub(crate) fn apply_retained(
    patch: &quanta_core::RepairPatch<'_>,
    frame: &mut [[f32; 4]],
    width: u32,
    height: u32,
    strength: f32,
) -> QResult<()> {
    apply_retained_with_mask(patch, frame, width, height, strength, |_| 1.0)
}

pub(crate) fn apply_retained_with_mask(
    patch: &quanta_core::RepairPatch<'_>,
    frame: &mut [[f32; 4]],
    width: u32,
    height: u32,
    strength: f32,
    mask: impl Fn(usize) -> f32,
) -> QResult<()> {
    let region = patch.region;
    if !region.fits(width, height) || frame.len() != pixel_count(width, height)? {
        return Err(invalid("Repair patch exceeds the working source grid"));
    }
    let mut samples = patch.pixels();
    for y in region.y..region.y + region.height {
        let start = (y * width + region.x) as usize;
        for (x, pixel) in frame[start..start + region.width as usize]
            .iter_mut()
            .enumerate()
        {
            let (rgb, coverage) = samples.next().expect("verified patch dimensions");
            let amount = f64::from(coverage) * f64::from(strength) * f64::from(mask(start + x));
            if amount != 0.0 && pixel[3] != 0.0 {
                blend(pixel, rgb, amount);
            }
        }
    }
    Ok(())
}

pub(crate) fn load<'a>(
    resources: &'a crate::MaskResources<'_>,
    digest: &str,
    node: &quanta_core::Node,
) -> QResult<quanta_core::RepairPatch<'a>> {
    let bytes = resources.rasters.repair_patch(digest).ok_or_else(|| {
        Error::new("artifact_unavailable", "Retained repair patch is missing")
            .detail("digest", digest)
    })?;
    if quanta_core::sha256(bytes) != digest {
        return Err(Error::new(
            "blob_digest_mismatch",
            "Retained repair patch digest differs",
        )
        .field("params.patch")
        .node(&node.id)
        .detail("digest", digest));
    }
    quanta_core::RepairPatch::parse(bytes)
}

/// A fixed square of developed pixels centered on the target. Outside-frame
/// coordinates sample the nearest edge for RGB and count as known for the model
/// mask. There is no resize or rotation. `target_in_window` is the inverse offset
/// for copying the target rectangle out of a same-size model result.
#[derive(Debug, PartialEq, Eq)]
pub struct RepairWindow {
    pub origin: [i64; 2],
    pub edge: u32,
    pub target_in_window: Rect,
}

impl RepairWindow {
    pub fn new(target: Rect, width: u32, height: u32, edge: u32, context: u32) -> QResult<Self> {
        pixel_count(width, height)?;
        pixel_count(edge, edge)?;
        let required = u64::from(target.width.max(target.height)) + 2 * u64::from(context);
        if !target.fits(width, height) || required > u64::from(edge) {
            return Err(invalid(
                "Repair target and context must fit the model window",
            ));
        }
        let left = (edge - target.width) / 2;
        let top = (edge - target.height) / 2;
        Ok(Self {
            origin: [
                i64::from(target.x) - i64::from(left),
                i64::from(target.y) - i64::from(top),
            ],
            edge,
            target_in_window: Rect {
                x: left,
                y: top,
                width: target.width,
                height: target.height,
            },
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct DenoiseTile {
    /// Native-grid window after adding the halo and clipping to the frame.
    pub input: Rect,
    /// Nonoverlapping native-grid output region written from this inference.
    pub output: Rect,
}

/// FFDNet operates on phase-aligned 2 x 2 subimages and its color graph uses twelve
/// 3 x 3 convolutions. Keep the input origin even and use a 24-pixel halo. At the true
/// frame edge the caller replicates the last row or column if needed for an even
/// model input. At all convolution boundaries the graph itself supplies zero padding.
pub fn denoise_tiles(
    width: u32,
    height: u32,
    tile_edge: u32,
) -> QResult<impl Iterator<Item = DenoiseTile>> {
    const HALO: u32 = 24;
    pixel_count(width, height)?;
    if tile_edge == 0 || !tile_edge.is_multiple_of(2) {
        return Err(invalid("Denoise needs a nonzero even tile edge"));
    }
    let columns = width.div_ceil(tile_edge);
    let rows = height.div_ceil(tile_edge);
    Ok((0..rows).flat_map(move |row| {
        (0..columns).map(move |column| {
            let x = column * tile_edge;
            let y = row * tile_edge;
            let output = Rect {
                x,
                y,
                width: (width - x).min(tile_edge),
                height: (height - y).min(tile_edge),
            };
            let left = x.saturating_sub(HALO);
            let top = y.saturating_sub(HALO);
            let right = (x + output.width).saturating_add(HALO).min(width);
            let bottom = (y + output.height).saturating_add(HALO).min(height);
            let input = Rect {
                x: left,
                y: top,
                width: right - left,
                height: bottom - top,
            };
            DenoiseTile { input, output }
        })
    }))
}

/// Uncompressed pixel payload only, exclusive of object headers and store indices.
pub fn artifact_bytes(width: u32, height: u32, has_coverage: bool) -> QResult<u64> {
    let bytes_per_pixel = if has_coverage { 16 } else { 12 };
    (pixel_count(width, height)? as u64)
        .checked_mul(bytes_per_pixel)
        .ok_or_else(|| invalid("Restoration artifact byte count exceeds the supported range"))
}

fn invalid(message: &'static str) -> Error {
    Error::new("invalid_restoration", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feathering_preserves_outside_pixels_and_original_alpha_bit_for_bit() {
        // A row stride larger than the patch distinguishes its local and frame grids.
        let original = [0.125, 0.5, 1.0, 0.25];
        let mut pixels = [original; 6];
        pixels[1][0] = -0.0;
        pixels[5] = [42.0, -0.0, 5.0, 0.0];
        let unedited = pixels;
        let patch = [[0.625, 1.5, 0.0]; 4];
        let region = Rect {
            x: 1,
            y: 0,
            width: 2,
            height: 2,
        };
        composite_patch(
            &mut pixels,
            3,
            2,
            region,
            &patch,
            Some(&[0.0, 0.5, 1.0, 1.0]),
            0.5,
        )
        .unwrap();
        let expected = [
            unedited[0],
            unedited[1],
            [0.25, 0.75, 0.75, 0.25],
            unedited[3],
            [0.375, 1.0, 0.5, 0.25],
            unedited[5],
        ];
        assert_eq!(crate::pack_pixels(&pixels), crate::pack_pixels(&expected));
        let before = pixels;
        composite_patch(&mut pixels, 3, 2, region, &patch, None, 0.0).unwrap();
        assert_eq!(crate::pack_pixels(&pixels), crate::pack_pixels(&before));
        composite_patch(&mut pixels, 3, 2, region, &patch, None, 1.0).unwrap();
        assert_eq!(pixels[1], [0.625, 1.5, 0.0, 0.25]);
        assert_eq!(
            crate::pack_pixels(&pixels[5..]),
            crate::pack_pixels(&before[5..])
        );
    }

    #[test]
    fn malformed_patch_fails_before_writing() {
        let original = [[1.0, 0.5, 0.0, 1.0]; 2];
        let mut pixels = original;
        let region = Rect {
            x: 0,
            y: 0,
            width: 2,
            height: 1,
        };
        assert!(
            composite_patch(
                &mut pixels,
                2,
                1,
                region,
                &[[0.0; 3]; 2],
                Some(&[1.0, f32::NAN]),
                1.0
            )
            .is_err()
        );
        assert!(
            composite_patch(
                &mut pixels,
                2,
                1,
                region,
                &[[0.0; 3]; 1],
                Some(&[1.0; 2]),
                1.0
            )
            .is_err()
        );
        assert_eq!(pixels, original);
    }

    #[test]
    fn repair_window_places_the_native_target_at_the_expected_offset() {
        let target = Rect {
            x: 0,
            y: 50,
            width: 5,
            height: 8,
        };
        let window = RepairWindow::new(target, 100, 80, 64, 12).unwrap();
        assert_eq!(
            window,
            RepairWindow {
                origin: [-29, 22],
                edge: 64,
                target_in_window: Rect {
                    x: 29,
                    y: 28,
                    width: 5,
                    height: 8
                },
            }
        );
        assert!(RepairWindow::new(target, 100, 80, 31, 12).is_err());
    }

    #[test]
    fn color_denoise_uses_disjoint_cores_and_aligned_halos() {
        let tiles: Vec<_> = denoise_tiles(131, 67, 64).unwrap().collect();
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles[0],
            DenoiseTile {
                input: Rect {
                    x: 0,
                    y: 0,
                    width: 88,
                    height: 67
                },
                output: Rect {
                    x: 0,
                    y: 0,
                    width: 64,
                    height: 64
                },
            }
        );
        assert_eq!(
            tiles[5],
            DenoiseTile {
                input: Rect {
                    x: 104,
                    y: 40,
                    width: 27,
                    height: 27
                },
                output: Rect {
                    x: 128,
                    y: 64,
                    width: 3,
                    height: 3
                },
            }
        );
        let mut coverage = [0; 131 * 67];
        for tile in tiles {
            assert_eq!([tile.input.x % 2, tile.input.y % 2], [0, 0]);
            let output = tile.output;
            for y in output.y..output.y + output.height {
                for x in output.x..output.x + output.width {
                    coverage[(y * 131 + x) as usize] += 1;
                }
            }
        }
        assert_eq!(coverage, [1; 131 * 67]);
        assert!(denoise_tiles(131, 67, 63).is_err());
        assert_eq!(artifact_bytes(6_000, 4_000, false).unwrap(), 288_000_000);
    }
}
