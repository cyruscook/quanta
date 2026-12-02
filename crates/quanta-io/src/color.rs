use moxcms::{ColorProfile, ProfileText, ToneReprCurve};
use quanta_core::Transfer;

#[cfg(feature = "tiff-input")]
use crate::{DISPLAY_LINEAR_SRGB, LINEAR_SRGB, SRGB};
#[cfg(feature = "tiff-input")]
use quanta_core::InputDomain;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Color intent and transfer written by the export encoder.
pub enum ExportColor {
    Srgb,
    SceneLinearSrgb,
    DisplayLinearSrgb,
}

impl ExportColor {
    pub(crate) fn transfer(self) -> Transfer {
        match self {
            Self::Srgb => Transfer::Srgb,
            Self::SceneLinearSrgb | Self::DisplayLinearSrgb => Transfer::Linear,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn domain(self) -> InputDomain {
        match self {
            Self::SceneLinearSrgb => InputDomain::SceneLinear,
            Self::Srgb | Self::DisplayLinearSrgb => InputDomain::DisplayReferred,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn profile(self) -> &'static str {
        match self {
            Self::Srgb => SRGB,
            Self::SceneLinearSrgb => LINEAR_SRGB,
            Self::DisplayLinearSrgb => DISPLAY_LINEAR_SRGB,
        }
    }

    #[cfg(feature = "tiff-input")]
    pub(crate) fn embedded_basis(self) -> &'static str {
        match self {
            Self::Srgb => "embedded-icc-v1",
            Self::SceneLinearSrgb => "embedded-linear-srgb-v1",
            Self::DisplayLinearSrgb => "embedded-display-linear-srgb-v1",
        }
    }
}

pub(crate) fn output_icc(color: ExportColor) -> Result<Vec<u8>, moxcms::CmsError> {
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
