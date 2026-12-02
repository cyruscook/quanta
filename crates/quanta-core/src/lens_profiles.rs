use std::sync::LazyLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::operation::{ParameterSchema, choice, number, parameter_error};
use crate::{Error, Node, QResult, sha256};

macro_rules! profiles {
    ($($id:literal),+ $(,)?) => {
        const PROFILE_DATA: &[(&str, &[u8])] = &[
            $(($id, include_bytes!(concat!("../calibrations/profiles/", $id, ".json")))),+
        ];
    };
}

profiles!(
    "canon-efs-17-55-v1",
    "canon-ef-24-70-ii-v1",
    "nikon-dx-18-140-v1",
    "nikon-f-50-f14g-v1",
    "sony-fe-24-70-gm-v1",
    "fujifilm-xf-18-55-v1",
    "olympus-mzuiko-12-40-pro-v1",
);

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct LensProfile {
    pub id: String,
    pub maker: String,
    pub name: String,
    pub mount: String,
    pub crop_factor: f64,
    pub aspect: [u32; 2],
    pub credit: String,
    pub license: String,
    pub source: String,
    #[serde(default)]
    pub digest: String,
    /// Observed minima and maxima. Requests outside each sampled axis use the nearest endpoint.
    #[serde(default)]
    pub distortion_focal_mm: [f64; 2],
    #[serde(default)]
    pub lateral_ca_focal_mm: [f64; 2],
    #[serde(default)]
    pub vignetting_focal_mm: [f64; 2],
    #[serde(default)]
    pub vignetting_aperture: [f64; 2],
    #[serde(default)]
    pub vignetting_focus_distance_m: [f64; 2],
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DistortionModel {
    Ptlens,
    Poly3,
}

#[derive(Deserialize)]
struct ProfileData {
    #[serde(flatten)]
    summary: LensProfile,
    distortion_model: DistortionModel,
    distortion: Vec<[f64; 4]>,
    tca: Vec<[f64; 7]>,
    vignetting: Vec<[f64; 6]>,
}

static PROFILES: LazyLock<Vec<ProfileData>> = LazyLock::new(|| {
    fn span<const N: usize>(rows: &[[f64; N]], axis: usize) -> [f64; 2] {
        rows.iter().fold([f64::INFINITY, 0.0], |[lo, hi], row| {
            [lo.min(row[axis]), hi.max(row[axis])]
        })
    }
    PROFILE_DATA
        .iter()
        .map(|(id, bytes)| {
            let mut profile: ProfileData =
                serde_json::from_slice(bytes).expect("checked-in lens profile");
            assert_eq!(&profile.summary.id, id);
            profile.summary.digest = sha256(bytes);
            profile.summary.distortion_focal_mm = span(&profile.distortion, 0);
            profile.summary.lateral_ca_focal_mm = span(&profile.tca, 0);
            profile.summary.vignetting_focal_mm = span(&profile.vignetting, 0);
            profile.summary.vignetting_aperture = span(&profile.vignetting, 1);
            profile.summary.vignetting_focus_distance_m = span(&profile.vignetting, 2);
            profile
        })
        .collect()
});

pub fn available_lens_profiles() -> Vec<LensProfile> {
    PROFILES
        .iter()
        .map(|profile| profile.summary.clone())
        .collect()
}

pub(crate) fn profile_digests() -> impl Iterator<Item = &'static str> {
    PROFILES
        .iter()
        .map(|profile| profile.summary.digest.as_str())
}

const DISTORTION_COEFFICIENTS: [&str; 3] = ["k1", "k2", "k3"];
const VIGNETTE_COEFFICIENTS: [&str; 3] = ["k1", "k2", "k3"];
const RED_COEFFICIENTS: [&str; 3] = ["red_k0", "red_k1", "red_k2"];
const BLUE_COEFFICIENTS: [&str; 3] = ["blue_k0", "blue_k1", "blue_k2"];

pub(crate) fn lens_parameters(kind: &str) -> Vec<ParameterSchema> {
    fn optional(name: &str, units: &str, min: f64, max: f64) -> ParameterSchema {
        let mut parameter = number(name, units, min, max, None);
        parameter.required = false;
        parameter
    }
    let ids = std::iter::once("manual")
        .chain(PROFILE_DATA.iter().map(|&(id, _)| id))
        .collect::<Vec<_>>();
    let mut parameters = vec![
        choice(
            "profile",
            "full-sensor calibration ID or manual coefficients",
            &ids,
            Some("manual"),
        ),
        optional(
            "focal_length_mm",
            "millimeters, required with a profile",
            1.0,
            4_000.0,
        ),
        number(
            "strength",
            "correction fraction",
            0.0,
            1.0,
            Some(json!(1.0)),
        ),
    ];
    match kind {
        "lens_distortion" => parameters.extend(DISTORTION_COEFFICIENTS.map(|name| {
            optional(name, "radial scale coefficient in ascending powers of corner-normalized radius; manual, default 0", -2.0, 2.0)
        })),
        "lens_vignette" => {
            parameters.extend([
                optional("aperture", "f-number, required with a profile", 0.5, 128.0),
                optional("focus_distance_m", "meters; profile only, defaults to farthest calibrated focus", 0.01, 100_000.0),
            ]);
            parameters.extend(VIGNETTE_COEFFICIENTS.map(|name| {
                optional(name, "transmission coefficient in ascending powers of squared corner-normalized radius; manual, default 0", -4.0, 4.0)
            }));
        }
        "lens_chromatic_aberration" => parameters.extend(
            RED_COEFFICIENTS
                .into_iter()
                .chain(BLUE_COEFFICIENTS)
                .map(|name| optional(name, "channel scale offset coefficient in ascending powers of corner-normalized radius; manual, default 0", -0.25, 0.25)),
        ),
        _ => unreachable!("profile-capable lens operation"),
    }
    parameters
}

pub struct LensCorrection {
    pub coefficients: LensCoefficients,
    pub(crate) pin: Option<&'static LensProfile>,
}

/// Unblended coefficients, with the corner radius normalized to 1.
pub enum LensCoefficients {
    Distortion([f64; 3]),
    Vignette([f64; 3]),
    LateralCa { red: [f64; 3], blue: [f64; 3] },
}

pub fn resolve_lens_correction(node: &Node, width: u32, height: u32) -> QResult<LensCorrection> {
    use LensCoefficients::{Distortion, LateralCa, Vignette};
    let value = |key: &str| node.params.get(key).and_then(serde_json::Value::as_f64);
    let required = |key| {
        value(key).ok_or_else(|| parameter_error(&node.id, key, "Required for a lens profile"))
    };
    let id = node
        .params
        .get("profile")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("manual");
    let kind = node.kind.as_str();
    let mut pin = None;
    let coefficients = if id == "manual" {
        for key in ["focal_length_mm", "aperture", "focus_distance_m"] {
            if node.params.contains_key(key) {
                return Err(parameter_error(
                    &node.id,
                    key,
                    "This parameter requires a lens profile",
                ));
            }
        }
        let manual = |names: [&str; 3]| names.map(|name| value(name).unwrap_or(0.0));
        match kind {
            "lens_distortion" => Distortion(manual(DISTORTION_COEFFICIENTS)),
            "lens_vignette" => Vignette(manual(VIGNETTE_COEFFICIENTS)),
            "lens_chromatic_aberration" => LateralCa {
                red: manual(RED_COEFFICIENTS),
                blue: manual(BLUE_COEFFICIENTS),
            },
            _ => unreachable!("profile-capable lens operation"),
        }
    } else {
        let error = |message| {
            Error::new("unsupported_calibration", message)
                .field("params.profile")
                .node(&node.id)
                .detail("profile", id)
        };
        let profile = PROFILES
            .iter()
            .find(|p| p.summary.id == id)
            .ok_or_else(|| error("The specified lens profile is unavailable"))?;
        let [long, short] = profile.summary.aspect.map(f64::from);
        let expected_aspect = long / short;
        let actual_aspect = f64::from(width.max(height)) / f64::from(width.min(height));
        if width.min(height) < 2 || (actual_aspect / expected_aspect - 1.0).abs() > 0.01 {
            return Err(
                error("Lens profile requires the full calibrated sensor aspect ratio")
                    .detail("aspect", profile.summary.aspect)
                    .detail("width", width)
                    .detail("height", height),
            );
        }
        let manual_fields = match kind {
            "lens_distortion" => &DISTORTION_COEFFICIENTS[..],
            "lens_vignette" => &VIGNETTE_COEFFICIENTS[..],
            "lens_chromatic_aberration" => &[
                "red_k0", "red_k1", "red_k2", "blue_k0", "blue_k1", "blue_k2",
            ][..],
            _ => unreachable!("profile-capable lens operation"),
        };
        if let Some(key) = manual_fields
            .iter()
            .find(|key| node.params.contains_key(**key))
        {
            return Err(parameter_error(
                &node.id,
                key,
                "Manual coefficients require profile manual",
            ));
        }
        let focal = required("focal_length_mm")?;
        pin = Some(&profile.summary);
        let scale = libm::hypot(expected_aspect, 1.0);
        match kind {
            "lens_distortion" => {
                let [a, b, c] = interpolate(&profile.distortion, &[focal], 0, |row| {
                    [row[1], row[2], row[3]]
                });
                let d = 1.0 - a - b - c;
                let scale = scale / d;
                Distortion(match profile.distortion_model {
                    DistortionModel::Ptlens => [
                        c * scale / d,
                        b * scale * scale / d,
                        a * scale * scale * scale / d,
                    ],
                    DistortionModel::Poly3 => [0.0, b * scale * scale / d, 0.0],
                })
            }
            "lens_vignette" => {
                let aperture = required("aperture")?;
                let distance = value("focus_distance_m")
                    .unwrap_or(profile.summary.vignetting_focus_distance_m[1]);
                Vignette(interpolate(
                    &profile.vignetting,
                    &[focal, aperture, distance],
                    0,
                    |row| [row[3], row[4], row[5]],
                ))
            }
            "lens_chromatic_aberration" => {
                let [vr, cr, br, vb, cb, bb] = interpolate(&profile.tca, &[focal], 0, |row| {
                    [row[1], row[2], row[3], row[4], row[5], row[6]]
                });
                let scale_squared = scale * scale;
                LateralCa {
                    red: [vr - 1.0, cr * scale, br * scale_squared],
                    blue: [vb - 1.0, cb * scale, bb * scale_squared],
                }
            }
            _ => unreachable!("profile-capable lens operation"),
        }
    };
    let strength = value("strength").unwrap_or(1.0);
    let valid = match coefficients {
        Distortion([a, b, c]) => {
            radial_derivative_min([1.0, strength * a, strength * b, strength * c], 1.0) > 0.01
        }
        Vignette([a, b, c]) => polynomial_minimum([1.0, a, b, c], 1.0) >= 0.05,
        LateralCa { red, blue } => [red, blue].into_iter().all(|[a, b, c]| {
            radial_derivative_min([1.0 + strength * a, strength * b, strength * c, 0.0], 1.0) > 0.01
        }),
    };
    if !valid {
        return Err(Error::new(
            "invalid_parameter",
            if kind == "lens_vignette" {
                "Lens transmission needs to remain at or above 0.05 across the full frame"
            } else {
                "Lens correction needs a positive radial slope across the full frame"
            },
        )
        .field("params")
        .node(&node.id));
    }
    Ok(LensCorrection { coefficients, pin })
}

fn interpolate<const N: usize, const C: usize>(
    rows: &[[f64; N]],
    axes: &[f64],
    axis: usize,
    coefficients: impl Fn(&[f64; N]) -> [f64; C] + Copy,
) -> [f64; C] {
    let Some(&value) = axes.get(axis) else {
        return coefficients(&rows[0]);
    };
    let group = |sample| {
        let lo = rows.partition_point(|row| row[axis] < sample);
        let hi = rows.partition_point(|row| row[axis] <= sample);
        interpolate(&rows[lo..hi], axes, axis + 1, coefficients)
    };
    let split = rows.partition_point(|row| row[axis] < value);
    let lo = rows[split.saturating_sub(1)][axis];
    let hi = rows[split.min(rows.len() - 1)][axis];
    if value >= hi || lo == hi {
        return group(hi);
    }
    let lower = group(lo);
    let upper = group(hi);
    let fraction = if axis == 2 {
        // Equal focus steps are more meaningful in diopters than in meters.
        (value.recip() - lo.recip()) / (hi.recip() - lo.recip())
    } else {
        (value - lo) / (hi - lo)
    };
    std::array::from_fn(|i| lower[i] + fraction * (upper[i] - lower[i]))
}

pub(crate) fn radial_derivative_min([d, c, b, a]: [f64; 4], radius: f64) -> f64 {
    polynomial_minimum([d, 2.0 * c, 3.0 * b, 4.0 * a], radius)
}

fn polynomial_minimum([d, c, b, a]: [f64; 4], upper: f64) -> f64 {
    let evaluate = |x| ((a * x + b) * x + c) * x + d;
    let mut minimum = d.min(evaluate(upper));
    let mut include = |x| {
        if (0.0..upper).contains(&x) {
            minimum = minimum.min(evaluate(x));
        }
    };
    if a == 0.0 {
        include(-c / (2.0 * b));
    } else {
        let discriminant = b * b - 3.0 * a * c;
        if discriminant >= 0.0 {
            let q = -b - libm::sqrt(discriminant).copysign(b);
            include(q / (3.0 * a));
            include(c / q);
        }
    }
    minimum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Alpha, Edit, InputDomain, Interpretation, Recipe, SourceIdentity, Transfer};

    fn source(width: u32, height: u32) -> Recipe {
        Recipe::new(SourceIdentity {
            digest: "0".repeat(64),
            plane: 0,
            interpretation: Interpretation {
                domain: InputDomain::SceneLinear,
                width,
                height,
                orientation: 6,
                bit_depth: 16,
                profile: "linear-srgb".into(),
                transfer: Transfer::Linear,
                alpha: Alpha::None,
                decoder: "test".into(),
            },
        })
    }

    fn node(id: &str, kind: &str, params: serde_json::Value) -> Node {
        Node {
            id: id.into(),
            kind: kind.into(),
            version: 2,
            params: serde_json::from_value(params).unwrap(),
            mask: None,
        }
    }

    #[test]
    fn profile_interpolation_uses_exact_samples_and_interpolates_all_axes() {
        let rows = [
            [20.0, 2.0, 1.0, 0.0],
            [20.0, 2.0, 3.0, 2.0],
            [20.0, 4.0, 1.0, 4.0],
            [20.0, 4.0, 3.0, 6.0],
            [40.0, 2.0, 1.0, 8.0],
            [40.0, 2.0, 3.0, 10.0],
            [40.0, 4.0, 1.0, 12.0],
            [40.0, 4.0, 3.0, 14.0],
        ];
        let sample = |axes: [f64; 3]| interpolate(&rows, &axes, 0, |row| [row[3]])[0];
        assert_eq!(sample([20.0, 4.0, 1.0]), 4.0);
        assert_eq!(sample([2.0, 2.0, 0.5]), 0.0);
        assert_eq!(sample([70.0, 8.0, 1000.0]), 14.0);
        assert_eq!(sample([30.0, 3.0, 1.5]), 7.0);
    }

    #[test]
    fn bundled_measurements_resolve_for_each_operation() {
        for profile in PROFILES.iter() {
            let [width, height] = profile.summary.aspect.map(|v| v * 100);
            for [focal, _, _, _] in &profile.distortion {
                let node = node(
                    "test",
                    "lens_distortion",
                    json!({
                        "profile": profile.summary.id, "focal_length_mm": focal
                    }),
                );
                assert!(
                    resolve_lens_correction(&node, width, height).is_ok(),
                    "{node:?}"
                );
            }
            for row in &profile.tca {
                let node = node(
                    "test",
                    "lens_chromatic_aberration",
                    json!({
                        "profile": profile.summary.id, "focal_length_mm": row[0]
                    }),
                );
                assert!(
                    resolve_lens_correction(&node, width, height).is_ok(),
                    "{node:?}"
                );
            }
            for [focal, aperture, focus, ..] in &profile.vignetting {
                let node = node(
                    "test",
                    "lens_vignette",
                    json!({
                        "profile": profile.summary.id, "focal_length_mm": focal,
                        "aperture": aperture, "focus_distance_m": focus
                    }),
                );
                assert!(
                    resolve_lens_correction(&node, width, height).is_ok(),
                    "{node:?}"
                );
            }
        }
    }

    #[test]
    fn mixed_profile_pins_are_per_node_and_removed_with_their_nodes() {
        let insert = |node| Edit::Insert { node, after: None };
        let a = &PROFILES[0].summary;
        let b = &PROFILES[1].summary;
        let base = source(120, 80);
        let recipe = base
            .patch(&[
                insert(node(
                    "falloff",
                    "lens_vignette",
                    json!({
                        "profile": a.id, "focal_length_mm": 19.0, "aperture": 3.5
                    }),
                )),
                insert(node(
                    "distort",
                    "lens_distortion",
                    json!({
                        "profile": b.id, "focal_length_mm": 42.0
                    }),
                )),
            ])
            .unwrap();
        assert!(recipe.dependencies.contains(&a.digest));
        assert!(recipe.dependencies.contains(&b.digest));
        let mut modified = recipe.clone();
        modified.dependencies.remove(&a.digest);
        assert_eq!(
            modified.resolve_plan().unwrap_err().code,
            "calibration_mismatch"
        );
        let reduced = recipe
            .patch(&[Edit::Remove {
                node_id: "falloff".into(),
            }])
            .unwrap();
        assert!(!reduced.dependencies.contains(&a.digest));
        assert!(reduced.dependencies.contains(&b.digest));
        assert_eq!(reduced.resolve_plan().unwrap().geometry.width, 80);
    }

    #[test]
    fn manual_validation_protects_transmission_and_radial_invertibility() {
        let base = source(160, 40);
        let apply = |kind, params| {
            base.patch(&[Edit::Insert {
                node: node("test", kind, params),
                after: None,
            }])
        };
        let distortion =
            apply("lens_distortion", json!({"k1": 0.3, "k2": -0.5, "k3": 0.2})).unwrap();
        assert!(distortion.dependencies.is_empty());
        assert!(distortion.resolve_plan().unwrap().geometry.explicit_map);
        assert_eq!(
            apply("lens_distortion", json!({"k1": -1.0}))
                .unwrap_err()
                .code,
            "invalid_parameter"
        );
        assert_eq!(
            apply("lens_vignette", json!({"k1": -3.0, "k2": 2.0}))
                .unwrap_err()
                .code,
            "invalid_parameter"
        );
        assert_eq!(
            apply(
                "lens_chromatic_aberration",
                json!({"red_k0": -0.25, "red_k1": -0.25, "red_k2": -0.25})
            )
            .unwrap_err()
            .code,
            "invalid_parameter"
        );
        assert_eq!(
            apply(
                "lens_vignette",
                json!({"profile": "canon-efs-17-55-v1", "focal_length_mm": 20.0, "aperture": 4.0})
            )
            .unwrap_err()
            .code,
            "unsupported_calibration"
        );
        assert_eq!(
            apply("lens_vignette", json!({"focus_distance_m": 2.0}))
                .unwrap_err()
                .code,
            "invalid_parameter"
        );
    }
}
