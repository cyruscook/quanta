use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Error, InputDomain, Node, Result,
    operations_geometry::{GEOMETRY_OPERATIONS, geometry_schema},
};

#[path = "operations_adjustments.rs"]
mod adjustments;

pub use adjustments::retouch_sample_revision;
pub(crate) use adjustments::validate_retouch_coordinates;
use adjustments::{ADJUSTMENT_OPERATIONS, adjustment_schema, validate_adjustment};

#[derive(
    Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Sensor,
    SensorRecovery,
    Optics,
    Light,
    Detail,
    Projection,
    Geometry,
    Output,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ParameterType {
    Number,
    Integer,
    Enum,
    Point,
    Curve,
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
}

const DOMAINS: [InputDomain; 3] = [
    InputDomain::DisplayReferred,
    InputDomain::SceneLinear,
    InputDomain::Raw,
];
const OPERATIONS: &[&str] = &["white_balance", "exposure", "sharpen"];

pub fn available_operations(domain: InputDomain) -> Vec<OperationSchema> {
    OPERATIONS
        .iter()
        .chain(ADJUSTMENT_OPERATIONS)
        .chain(GEOMETRY_OPERATIONS)
        .filter_map(|kind| operation_schema(kind, 1).ok())
        .chain(operation_schema("rotate", 2).ok())
        .filter(|schema| schema.domains.contains(&domain))
        .collect()
}

pub fn operation_schema(kind: &str, version: u32) -> Result<OperationSchema> {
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
    if version != 1 {
        return Err(unsupported());
    }
    if let Some(schema) = adjustment_schema(kind) {
        return Ok(schema);
    }
    let (description, stage, supports_mask, neighborhood, parameters) = match kind {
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
    let domains = if kind == "white_balance" {
        vec![InputDomain::Raw]
    } else {
        DOMAINS.into()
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

pub(crate) fn normalize(node: &mut Node, domain: InputDomain) -> Result<Stage> {
    let schema =
        operation_schema(&node.kind, node.version).map_err(|error| error.node(&node.id))?;
    if !schema.domains.contains(&domain) {
        return Err(Error::new(
            "unsupported_operation",
            format!("{} does not support the input domain", node.kind),
        )
        .field("type")
        .node(&node.id)
        .detail("input_domain", json!(domain)));
    }
    if node.mask.is_some() && !schema.supports_mask {
        return Err(Error::new(
            "unsupported_operation",
            "This operation does not support a mask",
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
    for parameter in &schema.parameters {
        let key = &parameter.name;
        let value = node
            .params
            .get(key)
            .or(parameter.default.as_ref())
            .ok_or_else(|| parameter_error(&node.id, key, "Parameter is required"))?;
        let value = normalize_value(parameter, value)
            .map_err(|message| parameter_error(&node.id, key, message))?;
        node.params.insert(key.clone(), value);
    }
    validate_adjustment(node)?;
    Ok(schema.stage)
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
        ParameterType::Curve => return adjustments::normalize_curve(value),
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
