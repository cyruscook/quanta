use moxcms::{ColorProfile, ProfileText, ToneReprCurve};
use quanta_core::Transfer;

pub(crate) fn output_icc(transfer: Transfer) -> Result<Vec<u8>, moxcms::CmsError> {
    let mut profile = ColorProfile::new_srgb();
    if transfer == Transfer::Linear {
        let linear = ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        profile.description = Some(ProfileText::PlainString("Quanta linear sRGB v1".into()));
    }
    let mut profile = profile.encode()?;
    // moxcms 0.8.1 inserts wall time in ICC header bytes 24 through 35 and leaves the ID unset.
    profile[24..36].copy_from_slice(&[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    Ok(profile)
}
