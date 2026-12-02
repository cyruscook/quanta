use std::sync::{Arc, OnceLock};

use moxcms::{ColorProfile, Layout, RenderingIntent, TransformF32Executor, TransformOptions};
use quanta_core::{Error, QResult};

use crate::color::DISPLAY_P3_ICC;

pub const FOGRA39_COATED_ICC_DIGEST: &str =
    "e2c33bf52cb7e6698366f26dafd2d1ab00d1164f5be8e06c416591c234c390d2";
const FOGRA39_COATED_ICC: &[u8] = include_bytes!("../profiles/fogra39-coated-v1.icc");
const BATCH_PIXELS: usize = 4096;
// Retained transform tables and the RGB, CMYK and ICC intermediate batch buffers.
pub const PRINT_PROOF_SCRATCH_BYTES: u64 = 2 * 1024 * 1024;

type Transform = Arc<TransformF32Executor>;

/// Convert encoded Display P3 through the pinned coated offset ICC and back to encoded sRGB.
pub fn simulate_fogra39_coated(pixels: &mut [[f32; 4]]) -> QResult<()> {
    static TRANSFORMS: OnceLock<Result<(Transform, Transform), moxcms::CmsError>> = OnceLock::new();
    let (to_print, to_screen) = TRANSFORMS
        .get_or_init(transforms)
        .as_ref()
        .map_err(proof_error)?;
    for batch in pixels.chunks_mut(BATCH_PIXELS) {
        let mut rgb: Vec<f32> = batch
            .iter()
            .flat_map(|pixel| pixel[..3].iter().copied())
            .collect();
        let mut cmyk = vec![0.0; batch.len() * 4];
        // moxcms uses the four-channel layout to carry CMYK samples, with no alpha channel.
        to_print.transform(&rgb, &mut cmyk).map_err(proof_error)?;
        to_screen.transform(&cmyk, &mut rgb).map_err(proof_error)?;
        if rgb.iter().any(|value| !value.is_finite()) {
            return Err(proof_error("ICC transform returned nonfinite samples"));
        }
        for (pixel, rgb) in batch.iter_mut().zip(rgb.chunks_exact(3)) {
            pixel[..3].copy_from_slice(rgb);
        }
    }
    Ok(())
}

fn transforms() -> Result<(Transform, Transform), moxcms::CmsError> {
    let source = ColorProfile::new_from_slice(DISPLAY_P3_ICC)?;
    let print = ColorProfile::new_from_slice(FOGRA39_COATED_ICC)?;
    let screen = ColorProfile::new_srgb();
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        allow_use_cicp_transfer: false,
        prefer_fixed_point: false,
        ..Default::default()
    };
    Ok((
        source.create_transform_f32(Layout::Rgb, &print, Layout::Rgba, options)?,
        print.create_transform_f32(Layout::Rgba, &screen, Layout::Rgb, options)?,
    ))
}

fn proof_error(error: impl std::fmt::Display) -> Error {
    Error::new("proof_transform_failed", error.to_string()).field("proof")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_profiles_and_coated_proof_preserve_red_tonal_steps_and_alpha() {
        assert_eq!(
            quanta_core::sha256(FOGRA39_COATED_ICC),
            FOGRA39_COATED_ICC_DIGEST
        );
        assert_eq!(
            quanta_core::sha256(DISPLAY_P3_ICC),
            crate::DISPLAY_P3_ICC_DIGEST
        );
        let inputs: [[u8; 3]; 5] = [
            [166, 15, 26],
            [204, 15, 26],
            [255, 255, 255],
            [0, 0, 0],
            [199, 115, 78],
        ];
        let mut samples = inputs.map(|[r, g, b]| {
            [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                1.0,
            ]
        });
        samples[0][3] = 0.5;
        samples[1][3] = 0.0;
        let original = samples;
        simulate_fogra39_coated(&mut samples).unwrap();
        assert_eq!(
            samples.map(|pixel| pixel[3]),
            original.map(|pixel| pixel[3])
        );
        // Pillow ImageCms / Little CMS reference using two relative-colorimetric
        // transforms with an 8-bit CMYK intermediate. Allow for integer rounding.
        let reference = [
            [195, 34, 40],
            [227, 34, 38],
            [255, 255, 255],
            [26, 25, 26],
            [213, 111, 69],
        ];
        for (pixel, expected) in samples.into_iter().zip(reference) {
            for (sample, code) in pixel.iter().zip(expected) {
                assert!(
                    i16::abs_diff((sample * 255.0).round() as i16, code) <= 2,
                    "{samples:?}"
                );
            }
        }
    }
}
