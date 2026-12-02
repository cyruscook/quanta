use quanta_core::ViewTransform;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::pixels::linear_to_srgb;

const LUMA: [f64; 3] = [0.2126, 0.7152, 0.0722];
const P3_LUMA: [f64; 3] = [
    0.228_974_564_069_748_8,
    0.691_738_521_836_506_4,
    0.079_286_914_093_744_8,
];
const MIDDLE_GRAY: f64 = 0.18;

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GamutMapping {
    /// Lower chroma toward a neutral with the same luminance until the color fits.
    LuminancePreserving,
    /// Clip each destination channel independently.
    Clip,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintProof {
    Fogra39Coated,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
pub struct ProofSettings {
    pub profile: PrintProof,
    pub profile_digest: String,
    pub source_profile_digest: String,
    pub rendering_intent: String,
    pub transform: String,
}

impl PrintProof {
    pub(crate) fn settings(self) -> ProofSettings {
        ProofSettings {
            profile: self,
            profile_digest: quanta_io::FOGRA39_COATED_ICC_DIGEST.into(),
            source_profile_digest: quanta_io::DISPLAY_P3_ICC_DIGEST.into(),
            rendering_intent: "relative-colorimetric".into(),
            transform: "moxcms-0.8.1/fogra39-cmyk-roundtrip-v1".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
pub struct FilmicRgbSettings {
    pub black_ev: f64,
    pub white_ev: f64,
    pub contrast: f64,
    pub highlight_desaturation: f64,
}

/// Map working RGB into linear display RGB. Delivery transfer is applied separately.
pub(crate) fn apply_view(
    pixels: &mut [[f32; 4]],
    view: ViewTransform,
    filmic_rgb: Option<FilmicRgbSettings>,
    p3: bool,
    mapping: Option<GamutMapping>,
) {
    for pixel in pixels {
        let rgb = [pixel[0], pixel[1], pixel[2]];
        let display = match view {
            ViewTransform::RawSdrV1 => raw_sdr_v1(rgb, p3, mapping),
            ViewTransform::FilmicRgbV1 => filmic_rgb
                .expect("resolved Filmic RGB parameters")
                .map(rgb, p3, mapping),
            ViewTransform::Srgb | ViewTransform::SceneClipV1 => match (p3, mapping) {
                (false, None | Some(GamutMapping::Clip)) => rgb.map(|value| value.clamp(0.0, 1.0)),
                _ => {
                    let rgb = rgb.map(f64::from);
                    let y = luminance(rgb, LUMA);
                    map_target(rgb.map(|channel| channel - y), y, p3, mapping)
                }
            },
        };
        pixel[..3].copy_from_slice(&display);
    }
}

fn raw_sdr_v1(rgb: [f32; 3], p3: bool, mapping: Option<GamutMapping>) -> [f32; 3] {
    const KNEE: f64 = 0.75;
    const SHOULDER: f64 = 1.0 - KNEE;

    let rgb = rgb.map(f64::from);
    let y = luminance(rgb, LUMA);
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
    map_target(chroma, display_y, p3, mapping)
}

impl FilmicRgbSettings {
    fn map(self, rgb: [f32; 3], p3: bool, mapping: Option<GamutMapping>) -> [f32; 3] {
        let rgb = rgb.map(f64::from);
        let y = luminance(rgb, LUMA);
        if y <= 0.0 {
            return [0.0; 3];
        }
        let ev = libm::log2(y / MIDDLE_GRAY);
        if ev <= self.black_ev {
            return [0.0; 3];
        }
        if ev >= self.white_ev {
            return [1.0; 3];
        }
        let slope = MIDDLE_GRAY * std::f64::consts::LN_2 * self.contrast;
        let display_y = if ev < 0.0 {
            let remaining = 1.0 - filmic_progress(-ev, -self.black_ev, MIDDLE_GRAY, slope);
            MIDDLE_GRAY * remaining * remaining
        } else {
            let progress = filmic_progress(ev, self.white_ev, 1.0 - MIDDLE_GRAY, slope);
            MIDDLE_GRAY + (1.0 - MIDDLE_GRAY) * progress * (2.0 - progress)
        };
        let highlight = (2.0 * display_y - 1.0).max(0.0);
        let desaturation =
            self.highlight_desaturation * highlight * highlight * (3.0 - 2.0 * highlight);
        let scale = (display_y / y) * (1.0 - desaturation);
        map_target(
            rgb.map(|channel| (channel - y) * scale),
            display_y,
            p3,
            mapping,
        )
    }
}

fn luminance(rgb: [f64; 3], weights: [f64; 3]) -> f64 {
    weights[0] * rgb[0] + weights[1] * rgb[1] + weights[2] * rgb[2]
}

fn map_target(
    chroma: [f64; 3],
    display_y: f64,
    p3: bool,
    mapping: Option<GamutMapping>,
) -> [f32; 3] {
    let (chroma, display_y) = if p3 {
        let converted = quanta_io::linear_srgb_to_p3(chroma);
        // The historical tone curve uses rounded Rec.709 weights. Recenter the
        // transformed chroma with exact P3 weights without changing the actual RGB color.
        let offset = luminance(converted, P3_LUMA);
        (
            converted.map(|channel| channel - offset),
            display_y + offset,
        )
    } else {
        (chroma, display_y)
    };
    if mapping == Some(GamutMapping::Clip) {
        return chroma.map(|channel| (display_y + channel).clamp(0.0, 1.0) as f32);
    }
    fit_chroma(chroma, display_y.clamp(0.0, 1.0))
}

fn filmic_progress(ev: f64, span: f64, range: f64, slope: f64) -> f64 {
    // Each half starts with the same slope at gray and flattens at its outer endpoint.
    let remaining = 1.0 - ev / span;
    let scaled = ev * slope / (2.0 * range);
    scaled / (remaining + scaled)
}

fn fit_chroma(chroma: [f64; 3], display_y: f64) -> [f32; 3] {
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

    fn legacy_filmic(settings: FilmicRgbSettings, rgb: [f32; 3]) -> [f32; 3] {
        settings.map(rgb, false, None)
    }

    fn legacy_raw(rgb: [f32; 3]) -> [f32; 3] {
        raw_sdr_v1(rgb, false, None)
    }

    #[test]
    fn filmic_gray_ramp_is_monotonic_and_anchors_gray_and_endpoints() {
        for (black_ev, white_ev, contrast) in
            [(-8.0, 4.0, 1.0), (-16.0, 1.0, 2.0), (-1.0, 16.0, 0.5)]
        {
            let settings = FilmicRgbSettings {
                black_ev,
                white_ev,
                contrast,
                highlight_desaturation: 0.25,
            };
            let gray_at = |ev| legacy_filmic(settings, [(MIDDLE_GRAY * libm::exp2(ev)) as f32; 3]);
            assert_eq!(gray_at(black_ev - 1.0), [0.0; 3]);
            // Converting the scene value to f32 can put it just above the cutoff.
            assert!(gray_at(black_ev)[0] < 1e-13);
            assert_eq!(gray_at(0.0), [0.18; 3]);
            assert_eq!(gray_at(white_ev), [1.0; 3]);
            let mut previous = gray_at(black_ev)[0];
            for step in 1..=1024 {
                let ev = black_ev + (white_ev - black_ev) * f64::from(step) / 1024.0;
                let [r, g, b] = gray_at(ev);
                assert!(r >= previous && r <= 1.0);
                assert_eq!([r, g], [g, b]);
                previous = r;
            }
            let delta = 0.001;
            let slope = MIDDLE_GRAY * std::f64::consts::LN_2 * contrast;
            for measured in [
                f64::from(gray_at(0.0)[0] - gray_at(-delta)[0]) / delta,
                f64::from(gray_at(delta)[0] - gray_at(0.0)[0]) / delta,
            ] {
                assert!((measured - slope).abs() < 0.001);
            }
        }
    }

    #[test]
    fn filmic_chroma_fit_keeps_luminance_and_hue_direction() {
        let mut settings = FilmicRgbSettings {
            black_ev: -8.0,
            white_ev: 4.0,
            contrast: 1.0,
            highlight_desaturation: 0.0,
        };
        let luminance = |rgb: [f32; 3]| {
            rgb.into_iter()
                .zip(LUMA)
                .map(|(value, weight)| f64::from(value) * weight)
                .sum::<f64>()
        };
        for rgb in [[1.5, 0.9, -0.4], [-0.02, 0.01, 2.0], [1.3, 1.0, 0.7]] {
            let original = legacy_filmic(settings, rgb);
            settings.highlight_desaturation = 1.0;
            let bleached = legacy_filmic(settings, rgb);
            settings.highlight_desaturation = 0.0;
            let gray = legacy_filmic(settings, [luminance(rgb) as f32; 3])[0];
            for out in [original, bleached] {
                assert!(out.iter().all(|value| (0.0..=1.0).contains(value)));
                assert!((luminance(out) - f64::from(gray)).abs() < 1e-7);
                let skew = |[r, g, b]: [f32; 3]| (r - g) / (r - b);
                assert!((skew(out) - skew(rgb)).abs() < 1e-6);
            }
            assert!((bleached[0] - bleached[2]).abs() <= (original[0] - original[2]).abs());
        }
        let bright = [1.3, 1.0, 0.7];
        let original = legacy_filmic(settings, bright);
        settings.highlight_desaturation = 1.0;
        let bleached = legacy_filmic(settings, bright);
        assert!(bleached[0] - bleached[2] < original[0] - original[2]);
        assert_eq!(legacy_filmic(settings, [-1.0, -1.0, 1.0]), [0.0; 3]);
        assert_eq!(legacy_filmic(settings, [f32::MAX, 0.0, -1.0]), [1.0; 3]);
    }

    #[test]
    fn raw_negative_channels_fit_the_gamut_without_changing_luminance() {
        let input = [0.3, 0.6, -1.0];
        let output = legacy_raw(input);
        let luminance = |rgb: [f32; 3]| {
            rgb.into_iter()
                .zip(LUMA)
                .map(|(channel, weight)| f64::from(channel) * weight)
                .sum::<f64>()
        };
        assert!((0.0..1e-7).contains(&output[2]));
        assert!(output[1] > output[0] && output[0] > 0.0);
        assert!((luminance(input) - luminance(output)).abs() < 1e-7);
        assert_eq!(legacy_raw([-1.0, 0.0, 0.0]), [0.0; 3]);
    }
}
