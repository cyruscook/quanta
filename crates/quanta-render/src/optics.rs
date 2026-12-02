use quanta_core::{
    Error, Interpretation, LensCoefficients, Node, QResult, lens_calibration_for,
    resolve_lens_correction,
};

use crate::pixels::{PixelBounds, allocate_pixels, sample_bilinear};
use crate::{number, pixel_center};

/// Apply the photometric and channel alignment corrections in native source coordinates.
pub(crate) fn apply_optics(
    pixels: &mut Vec<[f32; 4]>,
    node: &Node,
    source: &Interpretation,
) -> QResult<()> {
    let center = [
        f64::from(source.width) / 2.0,
        f64::from(source.height) / 2.0,
    ];
    let legacy = (node.version == 1)
        .then(|| lens_calibration_for(node, source.width, source.height))
        .transpose()?;
    let coefficients = (node.version == 2)
        .then(|| resolve_lens_correction(node, source.width, source.height))
        .transpose()?
        .map(|correction| correction.coefficients);
    let strength = number(node, "strength")?;
    if strength == 0.0 {
        return Ok(());
    }
    if node.kind == "lens_vignette" {
        let [k1, k2, k3] = match coefficients {
            Some(LensCoefficients::Vignette(terms)) => terms,
            _ => legacy.expect("legacy vignette").vignetting_pa,
        };
        if [k1, k2, k3] == [0.0; 3] {
            return Ok(());
        }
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
        let (scale, red, blue) = match coefficients {
            Some(LensCoefficients::LateralCa { red, blue }) => {
                if red == [0.0; 3] && blue == [0.0; 3] {
                    return Ok(());
                }
                (libm::hypot(center[0], center[1]), red, blue)
            }
            _ => {
                let profile = legacy.expect("legacy lateral CA");
                (center[0].min(center[1]), profile.tca_red, profile.tca_blue)
            }
        };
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
            if node.version == 2 && output[3] <= 0.0 {
                continue;
            }
            for (channel, [v, c, b]) in [(0, red), (2, blue)] {
                if node.version == 2 && [v, c, b] == [0.0; 3] {
                    continue;
                }
                let radius = libm::sqrt(r2);
                let offset = if node.version == 1 {
                    v + c * radius + b * r2 - 1.0
                } else {
                    v + c * radius + b * r2
                };
                let magnification = 1.0 + strength * offset;
                let point = [
                    center[0] + dx * magnification,
                    center[1] + dy * magnification,
                ];
                let sample = sample_bilinear(pixels, source.width, bounds, point);
                if node.version == 1 || sample[3] > 0.0 {
                    output[channel] = sample[channel];
                }
            }
        }
        *pixels = adjusted;
    }
    Ok(())
}
