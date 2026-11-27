use std::{fmt, str::FromStr, sync::LazyLock};

use quanta_core::{Error, Result};
use serde_json::{Map, Value};

use crate::requests::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Open,
    Describe,
    Apply,
    Migrate,
    Mask,
    Segment,
    Render,
    Measure,
    Compare,
    Save,
    Export,
}

impl Command {
    pub const ALL: [Self; 11] = [
        Self::Open,
        Self::Describe,
        Self::Apply,
        Self::Migrate,
        Self::Mask,
        Self::Segment,
        Self::Render,
        Self::Measure,
        Self::Compare,
        Self::Save,
        Self::Export,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Describe => "describe",
            Self::Apply => "apply",
            Self::Migrate => "migrate",
            Self::Mask => "mask",
            Self::Segment => "segment",
            Self::Render => "render",
            Self::Measure => "measure",
            Self::Compare => "compare",
            Self::Save => "save",
            Self::Export => "export",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Open => "Open, create, or relink a single-source photograph document.",
            Self::Describe => "Inspect a document, recipe, dependencies, and supported operations.",
            Self::Apply => "Apply ordered edits atomically to a retained base revision.",
            Self::Migrate => "Create a candidate pinned to the current renderer release.",
            Self::Mask => "Create or combine masks in a previously rendered frame.",
            Self::Segment => "Run an installed segmentation model with explicit prompts.",
            Self::Render => "Render a named revision and return pixels as a preview artifact.",
            Self::Measure => "Measure capture, working, or output samples of a named revision.",
            Self::Compare => {
                "Compare two revisions from one source and return aligned differences."
            }
            Self::Save => "Select a candidate as the editable head with an expected-head check.",
            Self::Export => "Encode and atomically publish a revision at a named destination.",
        }
    }

    pub fn input_schema(self) -> Map<String, Value> {
        self.schema().clone()
    }

    pub(crate) fn require_known_fields(self, request: &Value) -> Result<()> {
        if let Some(object) = request.as_object() {
            let fields = self.schema()["properties"]
                .as_object()
                .expect("command request properties");
            for field in object.keys() {
                if !fields.contains_key(field) {
                    return Err(Error::new(
                        "invalid_request",
                        format!("Unknown request field {field:?}"),
                    )
                    .field(field));
                }
            }
        }
        Ok(())
    }

    fn schema(self) -> &'static Map<String, Value> {
        static SCHEMAS: LazyLock<[Map<String, Value>; Command::ALL.len()]> =
            LazyLock::new(|| Command::ALL.map(Command::build_schema));
        &SCHEMAS[self as usize]
    }

    fn build_schema(self) -> Map<String, Value> {
        let schema = match self {
            Self::Open => schemars::schema_for!(OpenRequest),
            Self::Describe => schemars::schema_for!(DescribeRequest),
            Self::Apply => schemars::schema_for!(ApplyRequest),
            Self::Migrate => schemars::schema_for!(MigrateRequest),
            Self::Mask => schemars::schema_for!(MaskRequest),
            Self::Segment => schemars::schema_for!(SegmentRequest),
            Self::Render => schemars::schema_for!(RenderRequest),
            Self::Measure => schemars::schema_for!(MeasureRequest),
            Self::Compare => schemars::schema_for!(CompareRequest),
            Self::Save => schemars::schema_for!(SaveRequest),
            Self::Export => schemars::schema_for!(ExportRequest),
        };
        let Value::Object(mut schema) = schema.to_value() else {
            unreachable!("Every Quanta command has an object request schema");
        };
        schema.insert("additionalProperties".to_owned(), Value::Bool(false));
        schema
    }
}

impl FromStr for Command {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.name() == name)
            .ok_or_else(|| {
                Error::new("unknown_command", format!("Unknown command {name:?}")).field("command")
            })
    }
}

impl fmt::Display for Command {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}
