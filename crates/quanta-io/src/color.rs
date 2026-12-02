#[cfg(feature = "encoding")]
use moxcms::{ColorProfile, ProfileText, ToneReprCurve};
#[cfg(feature = "encoding")]
use quanta_core::Transfer;

#[cfg(feature = "tiff-input")]
use crate::{DISPLAY_LINEAR_SRGB, LINEAR_SRGB, SRGB};
#[cfg(feature = "tiff-input")]
use quanta_core::InputDomain;

pub const DISPLAY_P3: &str = "display-p3-v1";
pub const DISPLAY_P3_ICC_DIGEST: &str =
    "cb51de38e482ee974c0c76b9689e16aad04bad16e226fed2f30c842d15ff3a3d";
pub(crate) const DISPLAY_P3_ICC: &[u8] = include_bytes!("../profiles/display-p3-v1.icc");
pub(crate) const DISPLAY_P3_INPUT_BASIS: &str = "embedded-display-p3-v1";

// These matrices share D65 and follow the Rec.709 and Display P3 primaries.
pub fn linear_srgb_to_p3(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb;
    [
        0.822_461_968_714_362_3 * r + 0.177_538_031_285_637_7 * g,
        0.033_194_198_850_961_6 * r + 0.966_805_801_149_038_4 * g,
        0.017_082_630_721_120_1 * r + 0.072_397_440_663_963_4 * g + 0.910_519_928_614_916_5 * b,
    ]
}

pub fn linear_p3_to_srgb(rgb: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = rgb;
    [
        1.224_940_176_280_559_6 * r - 0.224_940_176_280_559_6 * g,
        -0.042_056_954_709_688_2 * r + 1.042_056_954_709_688_2 * g,
        -0.019_637_554_590_334_4 * r - 0.078_636_045_550_631_9 * g + 1.098_273_600_140_966_3 * b,
    ]
}

pub(crate) fn decode_display_p3(pixels: &mut [[f32; 4]]) {
    for pixel in pixels {
        let rgb = [pixel[0], pixel[1], pixel[2]];
        let linear = rgb.map(|sample| f64::from(crate::raster::from_srgb(sample)));
        pixel[..3].copy_from_slice(&linear_p3_to_srgb(linear).map(|sample| sample as f32));
    }
}

#[cfg(feature = "encoding")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Color intent and transfer written by the export encoder.
pub enum ExportColor {
    Srgb,
    DisplayP3,
    SceneLinearSrgb,
    DisplayLinearSrgb,
}

#[cfg(feature = "encoding")]
impl ExportColor {
    pub(crate) fn transfer(self) -> Transfer {
        match self {
            Self::Srgb | Self::DisplayP3 => Transfer::Srgb,
            Self::SceneLinearSrgb | Self::DisplayLinearSrgb => Transfer::Linear,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn domain(self) -> InputDomain {
        match self {
            Self::SceneLinearSrgb => InputDomain::SceneLinear,
            Self::Srgb | Self::DisplayP3 | Self::DisplayLinearSrgb => InputDomain::DisplayReferred,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn profile(self) -> &'static str {
        match self {
            Self::Srgb => SRGB,
            Self::DisplayP3 => DISPLAY_P3,
            Self::SceneLinearSrgb => LINEAR_SRGB,
            Self::DisplayLinearSrgb => DISPLAY_LINEAR_SRGB,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn embedded_basis(self) -> &'static str {
        match self {
            Self::Srgb => "embedded-icc-v1",
            Self::DisplayP3 => DISPLAY_P3_INPUT_BASIS,
            Self::SceneLinearSrgb => "embedded-linear-srgb-v1",
            Self::DisplayLinearSrgb => "embedded-display-linear-srgb-v1",
        }
    }
}

#[cfg(feature = "encoding")]
pub(crate) fn output_icc(color: ExportColor) -> Result<Vec<u8>, moxcms::CmsError> {
    if color == ExportColor::DisplayP3 {
        return Ok(DISPLAY_P3_ICC.to_vec());
    }
    let mut profile = ColorProfile::new_srgb();
    if color.transfer() == Transfer::Linear {
        let linear = ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        let description = if color == ExportColor::DisplayLinearSrgb {
            "Quanta display-linear sRGB v1"
        } else {
            "Quanta linear sRGB v1"
        };
        profile.description = Some(ProfileText::PlainString(description.into()));
    }
    let mut profile = profile.encode()?;
    // moxcms 0.8.1 inserts wall time in ICC header bytes 24 through 35 and leaves the ID unset.
    profile[24..36].copy_from_slice(&[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    Ok(profile)
}
