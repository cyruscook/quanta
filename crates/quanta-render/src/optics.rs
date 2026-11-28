use quanta_core::{Error, QResult, Recipe, lens_calibration_for};

use crate::pixels::{PixelBounds, allocate_pixels, sample_bilinear};
use crate::{number, pixel_center};

/// Apply the photometric and channel alignment corrections in native source coordinates.
pub(crate) fn apply_optics(pixels: &mut Vec<[f32; 4]>, recipe: &Recipe) -> QResult<()> {
    let source = &recipe.source.interpretation;
    let center = [
        f64::from(source.width) / 2.0,
        f64::from(source.height) / 2.0,
    ];
    for node in &recipe.operations {
        if !matches!(
            node.kind.as_str(),
            "lens_vignette" | "lens_chromatic_aberration"
        ) {
            continue;
        }
        let profile = lens_calibration_for(node, source.width, source.height)?;
        let strength = number(node, "strength")?;
        if strength == 0.0 {
            continue;
        }
        if node.kind == "lens_vignette" {
            let [k1, k2, k3] = profile.vignetting_pa;
            let corner_radius_squared = center[0] * center[0] + center[1] * center[1];
            for (index, pixel) in pixels.iter_mut().enumerate() {
                let [x, y] = pixel_center(index, source.width);
                let r2 = ((x - center[0]) * (x - center[0]) + (y - center[1]) * (y - center[1]))
                    / corner_radius_squared;
                let attenuation = 1.0 + r2 * (k1 + r2 * (k2 + r2 * k3));
                let gain = 1.0 + strength * (attenuation.recip() - 1.0);
                for value in &mut pixel[..3] {
                    *value = (f64::from(*value) * gain) as f32;
                    if !value.is_finite() {
                        return Err(Error::new(
                            "render_error",
                            "Lens correction produced a nonfinite working sample",
                        )
                        .node(&node.id));
                    }
                }
            }
        } else {
            let scale = center[0].min(center[1]);
            let bounds = PixelBounds {
                left: 0,
                top: 0,
                right: source.width,
                bottom: source.height,
            };
            let mut adjusted = allocate_pixels(pixels.len())?;
            for (index, output) in adjusted.iter_mut().enumerate() {
                let [x, y] = pixel_center(index, source.width);
                let (dx, dy) = (x - center[0], y - center[1]);
                let r2 = (dx * dx + dy * dy) / (scale * scale);
                *output = pixels[index];
                for (channel, [v, c, b]) in [(0, profile.tca_red), (2, profile.tca_blue)] {
                    let magnification = 1.0 + strength * (v + c * libm::sqrt(r2) + b * r2 - 1.0);
                    let point = [
                        center[0] + dx * magnification,
                        center[1] + dy * magnification,
                    ];
                    output[channel] = sample_bilinear(pixels, source.width, bounds, point)[channel];
                }
            }
            *pixels = adjusted;
        }
    }
    Ok(())
}
