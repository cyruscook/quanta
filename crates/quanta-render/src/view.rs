use quanta_core::ViewTransform;

use crate::pixels::linear_to_srgb;

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Map working RGB into linear display RGB. Delivery transfer is applied separately.
pub(crate) fn apply_view(pixels: &mut [[f32; 4]], view: ViewTransform) {
    for pixel in pixels {
        let rgb = [pixel[0], pixel[1], pixel[2]];
        let display = match view {
            ViewTransform::RawSdrV1 => raw_sdr_v1(rgb),
            ViewTransform::Srgb | ViewTransform::SceneClipV1 | ViewTransform::RawClipV1 => {
                rgb.map(|value| value.clamp(0.0, 1.0))
            }
        };
        pixel[..3].copy_from_slice(&display);
    }
}

fn raw_sdr_v1(rgb: [f32; 3]) -> [f32; 3] {
    const KNEE: f64 = 0.75;
    const SHOULDER: f64 = 1.0 - KNEE;

    let rgb = rgb.map(f64::from);
    let y = LUMA[0] * rgb[0] + LUMA[1] * rgb[1] + LUMA[2] * rgb[2];
    if y <= 0.0 {
        return [0.0; 3];
    }
    // The shoulder joins the linear segment with unit slope and approaches white.
    let display_y = if y <= KNEE {
        y
    } else {
        let excess = y - KNEE;
        KNEE + SHOULDER * (excess / (excess + SHOULDER))
    };

    // Fit along the line from a neutral of equal luminance to the mapped color.
    let chroma = rgb.map(|channel| (channel - y) * (display_y / y));
    let mut scale = 1.0_f64;
    for channel in chroma {
        if channel < 0.0 {
            scale = scale.min(-display_y / channel);
        } else if channel > 0.0 {
            scale = scale.min((1.0 - display_y) / channel);
        }
    }
    chroma.map(|channel| (display_y + channel * scale).clamp(0.0, 1.0) as f32)
}

pub(crate) fn encode_srgb(pixels: &mut [[f32; 4]]) {
    for pixel in pixels {
        for value in &mut pixel[..3] {
            if *value < 1.0 {
                *value = linear_to_srgb(*value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_negative_channels_fit_the_gamut_without_changing_luminance() {
        let input = [0.3, 0.6, -1.0];
        let output = raw_sdr_v1(input);
        let luminance = |rgb: [f32; 3]| {
            rgb.into_iter()
                .zip(LUMA)
                .map(|(channel, weight)| f64::from(channel) * weight)
                .sum::<f64>()
        };
        assert!((0.0..1e-7).contains(&output[2]));
        assert!(output[1] > output[0] && output[0] > 0.0);
        assert!((luminance(input) - luminance(output)).abs() < 1e-7);
        assert_eq!(raw_sdr_v1([-1.0, 0.0, 0.0]), [0.0; 3]);
    }
}
