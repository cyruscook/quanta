use std::borrow::Cow;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Error, GridSpace, InputDomain, Node, Parameters, RENDERER_VERSION, Result, SignalState,
    Transfer, adaptive_grade_lut,
    operations_geometry::{GEOMETRY_OPERATIONS, geometry_schema},
    recipe::{renderer_available, unavailable_renderer},
    repair_patch_digest,
};

#[path = "operations_adjustments.rs"]
mod adjustments;

pub use adjustments::normalize_remove_guides;
pub use adjustments::retouch_sample_revision;
pub(crate) use adjustments::validate_retouch_coordinates;
use adjustments::{
    ADJUSTMENT_OPERATIONS, adjustment_schema, normalize_adjustment, validate_adjustment,
};
pub use adjustments::{MAX_BLUR_SIGMA, MAX_REMOVE_DONOR_REGIONS, RemoveDonorRegion};

#[derive(
    Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Demosaic,
    Sensor,
    SensorRecovery,
    Optics,
    Light,
    Detail,
    Projection,
    Geometry,
    View,
    Output,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParameterType {
    Number,
    Integer,
    Enum,
    Point,
    Polylines,
    DonorRegions,
    ArtifactDigests,
    Curve,
    RgbMatrix,
    RgbGains,
    Text,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct ParameterSchema {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ParameterType,
    pub units: String,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple_of: Option<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct OperationSchema {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u32,
    pub description: String,
    pub domains: Vec<InputDomain>,
    pub stage: Stage,
    pub supports_mask: bool,
    pub neighborhood: String,
    pub parameters: Vec<ParameterSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signal_contracts: Vec<OperationSignalContract>,
}

/// Accepted state and resulting state for one source interpretation on the default sRGB route.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
pub struct OperationSignalContract {
    pub source_domain: InputDomain,
    pub input: SignalState,
    pub output: SignalState,
    pub grid: GridSpace,
}

const DOMAINS: [InputDomain; 3] = [
    InputDomain::DisplayReferred,
    InputDomain::SceneLinear,
    InputDomain::Raw,
];
const OPERATIONS: &[&str] = &[
    "demosaic",
    "white_balance",
    "exposure",
    "adaptive_grade",
    "generative_repair",
    "reference_style",
    "learned_denoise",
    "filmic_rgb",
    "sharpen",
];

pub fn available_operations(domain: InputDomain) -> Vec<OperationSchema> {
    available_operations_for_renderer(domain, RENDERER_VERSION)
        .expect("active renderer has an operation registry")
}

pub fn available_operations_for_renderer(
    domain: InputDomain,
    renderer_version: &str,
) -> Result<Vec<OperationSchema>> {
    if !renderer_available(renderer_version) {
        return Err(unavailable_renderer(renderer_version));
    }
    Ok(OPERATIONS
        .iter()
        .chain(ADJUSTMENT_OPERATIONS)
        .chain(GEOMETRY_OPERATIONS)
        .filter_map(|kind| operation_schema_for_renderer(kind, 1, renderer_version).ok())
        .chain(
            [
                "rotate",
                "remove",
                "hue_grade",
                "denoise",
                "highlight_reconstruction",
            ]
            .into_iter()
            .filter_map(|kind| operation_schema_for_renderer(kind, 2, renderer_version).ok()),
        )
        .filter(|schema| schema.domains.contains(&domain))
        .collect())
}

pub fn operation_schema(kind: &str, version: u32) -> Result<OperationSchema> {
    operation_schema_for_renderer(kind, version, RENDERER_VERSION)
}

/// The target and any auxiliary mask IDs referenced by an operation.
pub fn operation_masks(node: &Node) -> impl Iterator<Item = &str> {
    operation_mask_references(node).map(|(_, id)| id)
}

/// Mask references paired with their node field paths for dependency diagnostics.
pub fn operation_mask_references(node: &Node) -> impl Iterator<Item = (Cow<'static, str>, &str)> {
    node.mask
        .as_deref()
        .map(|id| (Cow::Borrowed("mask"), id))
        .into_iter()
        .chain(
            (node.kind == "remove")
                .then_some([
                    ("sampling_mask", "params.sampling_mask"),
                    ("protection_mask", "params.protection_mask"),
                ])
                .into_iter()
                .flatten()
                .filter_map(|(name, field)| {
                    Some((Cow::Borrowed(field), node.params.get(name)?.as_str()?))
                }),
        )
        .chain(
            (node.kind == "remove")
                .then(|| node.params.get("donor_regions")?.as_array())
                .flatten()
                .into_iter()
                .flatten()
                .enumerate()
                .flat_map(|(index, region)| {
                    ["target_mask", "sampling_mask"]
                        .into_iter()
                        .filter_map(move |name| {
                            Some((
                                Cow::Owned(format!("params.donor_regions[{index}].{name}")),
                                region.get(name)?.as_str()?,
                            ))
                        })
                }),
        )
}

pub fn operation_schema_for_renderer(
    kind: &str,
    version: u32,
    renderer_version: &str,
) -> Result<OperationSchema> {
    if !renderer_available(renderer_version) {
        return Err(unavailable_renderer(renderer_version));
    }
    let mut schema = schema_definition(kind, version)?;
    let requirement = match schema.kind.as_str() {
        "demosaic" | "white_balance" | "highlight_reconstruction" => SignalRequirement::Camera,
        "lens_vignette"
        | "lens_chromatic_aberration"
        | "exposure"
        | "adaptive_grade"
        | "reference_style"
        | "learned_denoise"
        | "generative_repair"
        | "black_white_points"
        | "tone_curve"
        | "tone_equalizer"
        | "contrast"
        | "saturation"
        | "hue"
        | "monochrome"
        | "denoise"
        | "texture"
        | "local_contrast"
        | "blur"
        | "clone"
        | "heal"
        | "remove"
        | "repair"
        | "rgb_matrix"
        | "hue_grade"
        | "luminance_curve" => SignalRequirement::WorkingRgb,
        "lens_distortion" | "crop" | "rotate" | "flip" | "straighten" | "perspective" => {
            SignalRequirement::GeometryRgb
        }
        "sharpen" => SignalRequirement::DisplayRgb,
        "filmic_rgb" => SignalRequirement::SceneToDisplay,
        _ => {
            return Err(
                Error::new("unsupported_operation", "Operation has no signal contract")
                    .field("type")
                    .detail("type", kind),
            );
        }
    };
    schema.signal_contracts = schema
        .domains
        .iter()
        .map(|&domain| requirement.contract(domain))
        .collect();
    schema.description = match kind {
        "exposure" => "Scale linear working RGB by 2 raised to EV and blend by mask coverage.",
        "sharpen" => "Apply an unsharp mask to the resized display-linear RGB image before delivery encoding.",
        _ => return Ok(schema),
    }.into();
    Ok(schema)
}

#[derive(Clone, Copy)]
enum SignalRequirement {
    Camera,
    WorkingRgb,
    GeometryRgb,
    DisplayRgb,
    SceneToDisplay,
}

impl SignalRequirement {
    fn contract(self, source_domain: InputDomain) -> OperationSignalContract {
        let (input, grid) = match self {
            Self::Camera => (SignalState::camera(), GridSpace::Source),
            Self::WorkingRgb => (SignalState::working(source_domain), GridSpace::Source),
            Self::GeometryRgb | Self::SceneToDisplay => {
                (SignalState::working(source_domain), GridSpace::Canvas)
            }
            Self::DisplayRgb => (SignalState::display(Transfer::Linear), GridSpace::Canvas),
        };
        OperationSignalContract {
            source_domain,
            input,
            output: match self {
                Self::SceneToDisplay => SignalState::display(Transfer::Linear),
                _ => input,
            },
            grid,
        }
    }
}

fn schema_definition(kind: &str, version: u32) -> Result<OperationSchema> {
    let unsupported = || {
        Error::new(
            "unsupported_operation",
            format!("Operation {kind} version {version} is unavailable"),
        )
        .field(
            if OPERATIONS.contains(&kind)
                || ADJUSTMENT_OPERATIONS.contains(&kind)
                || GEOMETRY_OPERATIONS.contains(&kind)
            {
                "version"
            } else {
                "type"
            },
        )
        .detail("type", kind)
        .detail("version", version)
    };
    if let Some(schema) = geometry_schema(kind, version) {
        return Ok(schema);
    }
    if let Some(schema) = adjustment_schema(kind, version) {
        return Ok(schema);
    }
    if version != 1 {
        return Err(unsupported());
    }
    let (description, stage, supports_mask, neighborhood, parameters) = match kind {
        "demosaic" => (
            "Develop Bayer samples with directionally interpolated green, luminance-guided color differences, and local false-color suppression.",
            Stage::Demosaic,
            false,
            "up to four full-resolution sensor pixels; one per Bayer recipe",
            vec![number(
                "false_color_suppression",
                "blend fraction",
                0.0,
                1.0,
                Some(json!(1.0)),
            )],
        ),
        "white_balance" => (
            "Multiply the calibrated channels relative to as-shot white balance.",
            Stage::Sensor,
            false,
            "point",
            ["red", "green", "blue"]
                .map(|name| number(name, "multiplier", 0.01, 16.0, Some(json!(1.0))))
                .into(),
        ),
        "exposure" => (
            "Scale RGB by 2 raised to EV in the working domain, then blend by mask coverage.",
            Stage::Light,
            true,
            "point",
            vec![number("ev", "EV", -16.0, 16.0, Some(json!(0.0)))],
        ),
        "adaptive_grade" => (
            "Apply a retained adaptive sRGB lookup table with editable strength and an optional mask.",
            Stage::Light,
            true,
            "point on the full-resolution source grid",
            vec![
                ParameterSchema {
                    name: "lut".into(),
                    kind: ParameterType::Text,
                    units: "SHA-256 digest of the retained grade LUT".into(),
                    required: true,
                    minimum: None,
                    maximum: None,
                    multiple_of: None,
                    values: Vec::new(),
                    default: None,
                },
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(0.65))),
            ],
        ),
        "reference_style" => (
            "Blend retained native-scale reference stylization into the matching developed source grid.",
            Stage::Detail,
            true,
            "point sample from source-bound, non-overlapping retained style patches",
            vec![
                ParameterSchema {
                    name: "patches".into(),
                    kind: ParameterType::ArtifactDigests,
                    units: "SHA-256 digests of retained style patches, left to right then top to bottom".into(),
                    required: true,
                    minimum: None,
                    maximum: None,
                    multiple_of: None,
                    values: Vec::new(),
                    default: None,
                },
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(0.7))),
            ],
        ),
        "learned_denoise" => (
            "Blend retained native-scale FFDNet denoising into its matching developed source grid.",
            Stage::Detail,
            true,
            "point sample from source-bound, non-overlapping retained denoising tiles",
            vec![
                ParameterSchema {
                    name: "patches".into(),
                    kind: ParameterType::ArtifactDigests,
                    units: "SHA-256 digests of retained denoising tiles in row-major order".into(),
                    required: true,
                    minimum: None,
                    maximum: None,
                    multiple_of: None,
                    values: Vec::new(),
                    default: None,
                },
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(0.125))),
            ],
        ),
        "generative_repair" => (
            "Apply a retained, frame-bound repair patch with editable strength.",
            Stage::Detail,
            false,
            "retained rectangle on the full-resolution source grid",
            vec![
                ParameterSchema {
                    name: "patch".into(),
                    kind: ParameterType::Text,
                    units: "SHA-256 digest of the retained repair patch".into(),
                    required: true,
                    minimum: None,
                    maximum: None,
                    multiple_of: None,
                    values: Vec::new(),
                    default: None,
                },
                number("strength", "blend fraction", 0.0, 1.0, Some(json!(1.0))),
            ],
        ),
        "filmic_rgb" => (
            "Map scene-linear RGB to SDR with a smooth toe and shoulder, preserving middle gray and fitting colors into the display gamut.",
            Stage::View,
            false,
            "point on the resized output grid; replaces the default view; one per recipe",
            vec![
                number(
                    "black_ev",
                    "EV relative to 18% scene gray",
                    -16.0,
                    -1.0,
                    Some(json!(-8.0)),
                ),
                number(
                    "white_ev",
                    "EV relative to 18% scene gray",
                    1.0,
                    16.0,
                    Some(json!(4.0)),
                ),
                number(
                    "contrast",
                    "slope multiplier at middle gray",
                    0.5,
                    2.0,
                    Some(json!(1.0)),
                ),
                number(
                    "highlight_desaturation",
                    "highlight chroma reduction fraction",
                    0.0,
                    1.0,
                    Some(json!(0.25)),
                ),
            ],
        ),
        "sharpen" => (
            "Sharpen the resized output using an unsharp mask.",
            Stage::Output,
            false,
            "radius in full-resolution pixels, scaled to the output grid",
            vec![
                number("amount", "multiplier", 0.0, 5.0, Some(json!(0.0))),
                integer("radius", "full-resolution pixels", 1.0, 20.0, Some(1)),
            ],
        ),
        _ => return Err(unsupported()),
    };
    let domains = match kind {
        "demosaic" | "white_balance" => vec![InputDomain::Raw],
        "filmic_rgb" => vec![InputDomain::SceneLinear, InputDomain::Raw],
        "adaptive_grade" | "reference_style" | "learned_denoise" => {
            vec![InputDomain::DisplayReferred]
        }
        _ => DOMAINS.into(),
    };
    Ok(OperationSchema {
        kind: kind.into(),
        version,
        description: description.into(),
        domains,
        stage,
        supports_mask,
        neighborhood: neighborhood.into(),
        parameters,
        signal_contracts: Vec::new(),
    })
}

pub(crate) fn number(
    name: &str,
    units: &str,
    min: f64,
    max: f64,
    default: Option<Value>,
) -> ParameterSchema {
    ParameterSchema {
        name: name.into(),
        kind: ParameterType::Number,
        units: units.into(),
        required: default.is_none(),
        minimum: Some(min),
        maximum: Some(max),
        multiple_of: None,
        values: Vec::new(),
        default,
    }
}

pub(crate) fn integer(
    name: &str,
    units: &str,
    min: f64,
    max: f64,
    default: Option<i64>,
) -> ParameterSchema {
    let mut schema = number(name, units, min, max, default.map(Value::from));
    schema.kind = ParameterType::Integer;
    schema
}

pub(crate) fn choice(
    name: &str,
    units: &str,
    choices: &[&str],
    default: Option<&str>,
) -> ParameterSchema {
    ParameterSchema {
        name: name.into(),
        kind: ParameterType::Enum,
        units: units.into(),
        required: default.is_none(),
        minimum: None,
        maximum: None,
        multiple_of: None,
        values: choices.iter().map(|value| (*value).into()).collect(),
        default: default.map(Value::from),
    }
}

pub(crate) fn normalize(
    node: &mut Node,
    domain: InputDomain,
    renderer_version: &str,
) -> Result<(Stage, OperationSignalContract)> {
    let schema = operation_schema_for_renderer(&node.kind, node.version, renderer_version)
        .map_err(|error| error.node(&node.id))?;
    let signal_contract = schema
        .signal_contracts
        .iter()
        .find(|contract| contract.source_domain == domain)
        .ok_or_else(|| {
            Error::new(
                "unsupported_operation",
                format!("{} does not support the input domain", node.kind),
            )
            .field("type")
            .node(&node.id)
            .detail("input_domain", json!(domain))
        })?;
    if node.mask.is_some() && !schema.supports_mask {
        return Err(Error::new(
            "unsupported_operation",
            "This operation does not support a mask",
        )
        .field("mask")
        .node(&node.id));
    }
    if matches!(node.kind.as_str(), "remove" | "repair")
        && node
            .mask
            .as_deref()
            .is_none_or(|mask| mask.trim().is_empty())
    {
        return Err(Error::new(
            "invalid_parameter",
            if node.kind == "remove" {
                "Remove requires a target mask"
            } else {
                "Repair requires a target mask"
            },
        )
        .field("mask")
        .node(&node.id));
    }
    for key in node.params.keys() {
        if !schema
            .parameters
            .iter()
            .any(|parameter| &parameter.name == key)
        {
            return Err(parameter_error(
                &node.id,
                key,
                "Unknown operation parameter",
            ));
        }
    }
    normalize_adjustment(node)?;
    for parameter in &schema.parameters {
        let key = &parameter.name;
        let Some(value) = node.params.get(key).or(parameter.default.as_ref()) else {
            if parameter.required {
                return Err(parameter_error(&node.id, key, "Parameter is required"));
            }
            continue;
        };
        let value = normalize_value(parameter, value)
            .map_err(|message| parameter_error(&node.id, key, message))?;
        node.params.insert(key.clone(), value);
    }
    if let Some(lut) = adaptive_grade_lut(node)
        && (lut.len() != 64
            || !lut
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err(parameter_error(
            &node.id,
            "lut",
            "Expected a lowercase SHA-256 LUT digest",
        ));
    }
    if let Some(patch) = repair_patch_digest(node)
        && (patch.len() != 64
            || !patch
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    {
        return Err(parameter_error(
            &node.id,
            "patch",
            "Expected a lowercase SHA-256 repair patch digest",
        ));
    }
    validate_adjustment(node)?;
    Ok((schema.stage, *signal_contract))
}

pub(crate) fn set_parameters(node: &mut Node, params: &Parameters) {
    if node.kind == "rgb_matrix" && params.contains_key("gains") {
        node.params.remove("matrix");
    }
    node.params.extend(params.clone());
}

pub(crate) fn parameter_error(node: &str, key: &str, message: impl Into<String>) -> Error {
    Error::new("invalid_parameter", message)
        .field(format!("params.{key}"))
        .node(node)
}

fn normalize_value(
    parameter: &ParameterSchema,
    value: &Value,
) -> std::result::Result<Value, String> {
    match parameter.kind {
        ParameterType::Enum => {
            return value
                .as_str()
                .filter(|choice| parameter.values.iter().any(|candidate| candidate == choice))
                .map(Value::from)
                .ok_or_else(|| format!("Expected one of {}", parameter.values.join(", ")));
        }
        ParameterType::Point => {
            return adjustments::normalize_point(value, 0.0, f64::from(u32::MAX));
        }
        ParameterType::Polylines => return normalize_remove_guides(value),
        ParameterType::DonorRegions => return adjustments::normalize_remove_donor_regions(value),
        ParameterType::ArtifactDigests => {
            return crate::style_patch::normalize_patch_digests(value);
        }
        ParameterType::Curve => return adjustments::normalize_curve(value),
        ParameterType::RgbMatrix => return adjustments::normalize_rgb_matrix(value),
        ParameterType::RgbGains => unreachable!("RGB gains canonicalize to a matrix"),
        ParameterType::Text => {
            return value
                .as_str()
                .filter(|text| !text.trim().is_empty())
                .map(Value::from)
                .ok_or_else(|| "Expected a nonempty string".into());
        }
        ParameterType::Number | ParameterType::Integer => {}
    }
    let number = value.as_f64().ok_or("Expected a number")?;
    let min = parameter.minimum.expect("numeric range is declared");
    let max = parameter.maximum.expect("numeric range is declared");
    if !(min..=max).contains(&number) {
        return Err(format!("Expected a value in [{min}, {max}]"));
    }
    if parameter.kind == ParameterType::Integer {
        if number.fract() != 0.0 {
            return Err("Expected an integer".into());
        }
        let integer = number as i64;
        if let Some(multiple) = parameter.multiple_of
            && integer % multiple != 0
        {
            return Err(format!("Expected a multiple of {multiple}"));
        }
        return Ok(json!(integer));
    }
    Ok(json!(if number == 0.0 { 0.0 } else { number }))
}
