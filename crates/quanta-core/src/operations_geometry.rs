use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::operation::{choice, integer, number};
use crate::{Error, InputDomain, Node, OperationSchema, QResult, Stage, sha256};

pub(crate) const GEOMETRY_OPERATIONS: &[&str] = &[
    "crop",
    "rotate",
    "flip",
    "straighten",
    "perspective",
    "lens_distortion",
    "lens_vignette",
    "lens_chromatic_aberration",
    "defringe",
    "chroma_moire",
];

const DOMAINS: [InputDomain; 3] = [
    InputDomain::DisplayReferred,
    InputDomain::SceneLinear,
    InputDomain::Raw,
];
pub const DEFRINGE_MAX_RADIUS: usize = 4;
pub const CHROMA_MOIRE_MAX_RADIUS: usize = 8;

const DIMENSION_MAX: f64 = u32::MAX as f64;
const CALIBRATION_ID: &str = "canon-efs-17-55-17-f28-10m-v1";
const CALIBRATION: &[u8] = include_bytes!("../calibrations/canon-efs-17-55-17-f28-10m-v1.json");

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct LensCalibration {
    pub id: String,
    pub name: String,
    pub focal_length_mm: f64,
    pub aperture: f64,
    pub focus_distance_m: f64,
    pub crop_factor: f64,
    pub aspect: [u32; 2],
    pub ptlens: [f64; 3],
    pub tca_red: [f64; 3],
    pub tca_blue: [f64; 3],
    pub vignetting_pa: [f64; 3],
    pub credit: String,
    pub license: String,
    pub source: String,
    #[serde(default)]
    pub digest: String,
}

pub fn lens_calibration(id: &str) -> Option<LensCalibration> {
    if id != CALIBRATION_ID {
        return None;
    }
    let mut calibration: LensCalibration =
        serde_json::from_slice(CALIBRATION).expect("the checked-in lens calibration is valid");
    calibration.digest = sha256(CALIBRATION);
    Some(calibration)
}

pub fn available_lens_calibrations() -> Vec<LensCalibration> {
    lens_calibration(CALIBRATION_ID).into_iter().collect()
}

pub(crate) fn lens_calibration_digests() -> impl Iterator<Item = String> {
    std::iter::once(sha256(CALIBRATION))
        .chain(crate::lens_profiles::profile_digests().map(str::to_owned))
}

pub(crate) fn lens_calibration_pin_for(
    node: &Node,
    width: u32,
    height: u32,
) -> QResult<Option<(String, String)>> {
    if node.version == 1 {
        let calibration = lens_calibration_for(node, width, height)?;
        return Ok(Some((calibration.id, calibration.digest)));
    }
    let correction = crate::resolve_lens_correction(node, width, height)?;
    Ok(correction
        .pin
        .map(|profile| (profile.id.clone(), profile.digest.clone())))
}

pub fn lens_calibration_for(node: &Node, width: u32, height: u32) -> QResult<LensCalibration> {
    let error = |message| {
        Error::new("unsupported_calibration", message)
            .field("params.profile")
            .node(&node.id)
    };
    let id = node
        .params
        .get("profile")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| error("The correction needs an explicit lens calibration"))?;
    let calibration = lens_calibration(id)
        .ok_or_else(|| error("The specified lens calibration is unavailable"))?;
    let long = u64::from(width.max(height));
    let short = u64::from(width.min(height));
    let [numerator, denominator] = calibration.aspect.map(u64::from);
    if short < 2 || long * denominator != short * numerator {
        return Err(
            error("This calibration requires a full-sensor 3:2 image grid")
                .detail("profile", id)
                .detail("width", width)
                .detail("height", height),
        );
    }
    Ok(calibration)
}

pub(crate) fn is_lens_operation(kind: &str) -> bool {
    matches!(
        kind,
        "lens_distortion" | "lens_vignette" | "lens_chromatic_aberration"
    )
}

pub(crate) fn geometry_schema(kind: &str, version: u32) -> Option<OperationSchema> {
    let profile = || choice("profile", "calibration ID", &[CALIBRATION_ID], None);
    let strength = || {
        number(
            "strength",
            "correction fraction",
            0.0,
            1.0,
            Some(json!(1.0)),
        )
    };
    let (description, stage, neighborhood, parameters) = match (kind, version) {
        ("crop", 1) => (
            "Select a rectangle on the incoming full-resolution pixel grid.",
            Stage::Geometry,
            "point",
            vec![
                integer("x", "pixels", 0.0, DIMENSION_MAX, Some(0)),
                integer("y", "pixels", 0.0, DIMENSION_MAX, Some(0)),
                integer("width", "pixels", 1.0, DIMENSION_MAX, None),
                integer("height", "pixels", 1.0, DIMENSION_MAX, None),
            ],
        ),
        ("rotate", 1) => {
            let mut degrees = integer("degrees", "clockwise degrees", -270.0, 270.0, Some(0));
            degrees.multiple_of = Some(90);
            (
                "Rotate by a multiple of 90 degrees while expanding the canvas to fit.",
                Stage::Geometry,
                "point",
                vec![degrees],
            )
        }
        ("rotate", 2) => (
            "Rotate clockwise about the canvas center. Expand to enclose the entire input, or keep the incoming dimensions. Uncovered pixels are transparent.",
            Stage::Geometry,
            "bilinear straight alpha",
            vec![
                number(
                    "degrees",
                    "clockwise degrees",
                    -360.0,
                    360.0,
                    Some(json!(0.0)),
                ),
                choice(
                    "canvas",
                    "canvas policy",
                    &["expand", "keep"],
                    Some("expand"),
                ),
            ],
        ),
        ("flip", 1) => (
            "Reflect the incoming canvas along the selected image direction.",
            Stage::Geometry,
            "point",
            vec![choice(
                "axis",
                "image direction",
                &["horizontal", "vertical"],
                Some("horizontal"),
            )],
        ),
        ("straighten", 1) => (
            "Rotate about the canvas center and keep the incoming dimensions. Uncovered pixels are transparent.",
            Stage::Geometry,
            "bilinear straight alpha",
            vec![number(
                "degrees",
                "clockwise degrees",
                -45.0,
                45.0,
                Some(json!(0.0)),
            )],
        ),
        ("perspective", 1) => (
            "Rectify four clockwise source corners in the incoming canvas to the entire output rectangle. By default keep the incoming dimensions.",
            Stage::Geometry,
            "bilinear straight alpha",
            [
                ("top_left_x", 0.0),
                ("top_left_y", 0.0),
                ("top_right_x", 1.0),
                ("top_right_y", 0.0),
                ("bottom_right_x", 1.0),
                ("bottom_right_y", 1.0),
                ("bottom_left_x", 0.0),
                ("bottom_left_y", 1.0),
            ]
            .into_iter()
            .map(|(name, value)| {
                number(
                    name,
                    "fraction of incoming canvas dimension",
                    0.0,
                    1.0,
                    Some(json!(value)),
                )
            })
            .chain([
                integer(
                    "width",
                    "output pixels, 0 keeps incoming width",
                    0.0,
                    DIMENSION_MAX,
                    Some(0),
                ),
                integer(
                    "height",
                    "output pixels, 0 keeps incoming height",
                    0.0,
                    DIMENSION_MAX,
                    Some(0),
                ),
            ])
            .collect(),
        ),
        ("lens_distortion", 1) => (
            "Correct radial lens distortion using the specified focal-length-preserving PTLens calibration. The full oriented canvas is retained and uncovered pixels are transparent.",
            Stage::Projection,
            "bilinear straight alpha",
            vec![profile(), strength()],
        ),
        ("lens_vignette", 1) => (
            "Undo radial light falloff before light edits using the specified full-sensor calibration.",
            Stage::Optics,
            "point",
            vec![profile(), strength()],
        ),
        ("lens_chromatic_aberration", 1) => (
            "Align red and blue to green on the full source grid, using the specified radial calibration and clamped RGB sampling at sensor edges.",
            Stage::Optics,
            "bilinear straight alpha, retain green geometry and alpha",
            vec![profile(), strength()],
        ),
        ("lens_distortion", 2) => (
            "Correct radial distortion with a pinned lens profile interpolated by focal length or manual coefficients. The corrected radius r samples the captured radius r*(1+strength*(k1*r+k2*r²+k3*r³)). The full oriented canvas is retained and uncovered pixels are transparent.",
            Stage::Projection,
            "bilinear straight alpha",
            crate::lens_profiles::lens_parameters(kind),
        ),
        ("lens_vignette", 2) => (
            "Undo radial light falloff with a pinned lens profile or manual transmission 1+k1*r²+k2*r⁴+k3*r⁶. Profiles interpolate focal length, f-number and reciprocal focus distance. Each axis clamps at its measured endpoints. Strength blends the reciprocal gain with unity.",
            Stage::Optics,
            "point",
            crate::lens_profiles::lens_parameters(kind),
        ),
        ("lens_chromatic_aberration", 2) => (
            "Align red and blue to green using a pinned profile interpolated by focal length or manual channel scales 1+strength*(k0+k1*r+k2*r²). Channel sampling clamps at sensor edges and retains the incoming alpha.",
            Stage::Optics,
            "bilinear straight alpha, retain green geometry and alpha",
            crate::lens_profiles::lens_parameters(kind),
        ),
        ("defringe", 1) => (
            "Reduce narrow purple or green chroma excursions at luminance edges. Preserve luminance, alpha and colors supported by the neighboring surfaces. Optionally restrict the change with a mask.",
            Stage::Optics,
            "up to 4 full-resolution source pixels in each direction",
            vec![
                strength(),
                choice(
                    "color",
                    "target fringe hues",
                    &["both", "purple", "green"],
                    Some("both"),
                ),
                integer(
                    "radius",
                    "full-resolution source pixels",
                    1.0,
                    DEFRINGE_MAX_RADIUS as f64,
                    Some(2),
                ),
                number(
                    "threshold",
                    "minimum relative chroma excursion",
                    0.0,
                    0.5,
                    Some(json!(0.05)),
                ),
            ],
        ),
        ("chroma_moire", 1) => (
            "Reduce oscillating chroma in fine fabric or repeated texture while retaining luminance, alpha and coherent colors. Assign a mask to constrain the correction to the affected region.",
            Stage::Optics,
            "up to 8 full-resolution source pixels in each direction",
            vec![
                strength(),
                integer(
                    "radius",
                    "full-resolution source pixels",
                    2.0,
                    CHROMA_MOIRE_MAX_RADIUS as f64,
                    Some(3),
                ),
                number(
                    "threshold",
                    "minimum relative chroma oscillation",
                    0.0,
                    0.5,
                    Some(json!(0.035)),
                ),
            ],
        ),
        _ => return None,
    };
    let domains = if (kind, version) == ("lens_vignette", 1) {
        vec![InputDomain::SceneLinear, InputDomain::Raw]
    } else {
        DOMAINS.into()
    };
    Some(OperationSchema {
        kind: kind.into(),
        version,
        description: description.into(),
        domains,
        stage,
        supports_mask: matches!(kind, "defringe" | "chroma_moire"),
        neighborhood: neighborhood.into(),
        parameters,
        signal_contracts: Vec::new(),
    })
}
