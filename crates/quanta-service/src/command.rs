#[cfg(feature = "native")]
use std::collections::BTreeMap;
use std::{fmt, str::FromStr, sync::LazyLock};

use quanta_core::{Error, Result};
#[cfg(feature = "native")]
use quanta_core::{InputDomain, available_operations};
#[cfg(feature = "native")]
use schemars::{JsonSchema, generate::SchemaSettings};
#[cfg(feature = "native")]
use serde_json::json;
use serde_json::{Map, Value};

#[cfg(feature = "native")]
use crate::{ReviewWaitRequest, ReviewWaitResult, requests::*, results::*};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Open,
    Describe,
    Discover,
    Apply,
    Mask,
    Segment,
    Grade,
    Depth,
    GenerativeRepair,
    Denoise,
    Style,
    StylePreview,
    Render,
    Measure,
    NeutralPatch,
    Compare,
    Save,
    Label,
    Export,
    ReviewLink,
    ReviewCreate,
    ReviewRead,
    ReviewWait,
    Verify,
    Backup,
    Restore,
    Explain,
}

impl Command {
    pub const ALL: [Self; 27] = [
        Self::Open,
        Self::Describe,
        Self::Discover,
        Self::Apply,
        Self::Mask,
        Self::Segment,
        Self::Grade,
        Self::Depth,
        Self::GenerativeRepair,
        Self::Denoise,
        Self::Style,
        Self::StylePreview,
        Self::Render,
        Self::Measure,
        Self::NeutralPatch,
        Self::Compare,
        Self::Save,
        Self::Label,
        Self::Export,
        Self::ReviewLink,
        Self::ReviewCreate,
        Self::ReviewRead,
        Self::ReviewWait,
        Self::Verify,
        Self::Backup,
        Self::Restore,
        Self::Explain,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Describe => "describe",
            Self::Discover => "discover",
            Self::Apply => "apply",
            Self::Mask => "mask",
            Self::Segment => "segment",
            Self::Grade => "grade",
            Self::Depth => "depth",
            Self::GenerativeRepair => "generative-repair",
            Self::Denoise => "learned-denoise",
            Self::Style => "style",
            Self::StylePreview => "style-preview",
            Self::Render => "render",
            Self::Measure => "measure",
            Self::NeutralPatch => "neutral-patch",
            Self::Compare => "compare",
            Self::Save => "save",
            Self::Label => "label",
            Self::Export => "export",
            Self::ReviewLink => "review-link",
            Self::ReviewCreate => "review-create",
            Self::ReviewRead => "review-read",
            Self::ReviewWait => "review-wait",
            Self::Verify => "verify",
            Self::Backup => "backup",
            Self::Restore => "restore",
            Self::Explain => "explain",
        }
    }

    pub fn mcp_name(self) -> String {
        format!("quanta_{}", self.name().replace('-', "_"))
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Open => {
                "Open a photograph project or create one with an embedded or linked source."
            }
            Self::Describe => {
                "Inspect a document or retained revision. Read revision.recipe.operations for editable node IDs and order. Supply an operation type and version to look up its parameters and stage."
            }
            Self::Discover => {
                "Find photographic workflows such as removing a distraction, making a silhouette, warming highlights, or quieting green foliage."
            }
            Self::Apply => {
                "Create a child of a retained base revision. Inspect its recipe with describe, then insert, set, set_mask, move, or remove nodes by ID. The saved head advances only with save."
            }
            Self::Mask => "Create or combine masks in a previously rendered frame.",
            Self::Segment => "Run an installed segmentation model with explicit prompts.",
            Self::GenerativeRepair => {
                "Repair a native-grid target with a local trained model or predictable texture samples, retaining an editable candidate."
            }
            Self::Denoise => {
                "Reduce photographed noise with a locally installed learned model and retain editable source-grid tiles."
            }
            Self::Depth => {
                "Predict and retain a relative inverse-depth map with the explicitly installed experimental model."
            }
            Self::Grade => {
                "Predict a color grade from a developed thumbnail and retain its LUT in an unsaved candidate."
            }
            Self::Style => {
                "Stylize a developed photo using a reference image and retain native-scale pixels in a candidate."
            }
            Self::StylePreview => "Preview a reference style in one reflected inference tile.",
            Self::Render => "Render a named revision and return pixels as a preview artifact.",
            Self::Measure => "Measure capture, working, or output samples of a named revision.",
            Self::NeutralPatch => {
                "Sample an expected neutral patch and preview a masked color-cast correction."
            }
            Self::Compare => {
                "Compare two revisions from one source and return aligned differences."
            }
            Self::Save => "Select a candidate as the editable head with an expected-head check.",
            Self::Label => "Set, rename, or clear a user-visible label on a retained revision.",
            Self::Export => "Encode and atomically publish a revision at a named destination.",
            Self::ReviewLink => {
                "Generate a local-project viewer link for a project or an exact retained revision."
            }
            Self::ReviewCreate => {
                "Create a review of candidate revisions, each paired with its baseline, and return its viewer link."
            }
            Self::ReviewRead => {
                "Retrieve a review and its submitted feedback, or list all reviews in a document."
            }
            Self::ReviewWait => {
                "Wait for a review submission and return its feedback. On timeout, submission is null."
            }
            Self::Verify => "Verify the committed project and its authoritative dependencies.",
            Self::Backup => "Save a verified project snapshot to a new directory.",
            Self::Restore => "Restore a verified project snapshot to a new directory.",
            Self::Explain => {
                "Inspect a render action's dependencies, region plan, and cache eligibility."
            }
        }
    }

    pub fn input_schema(self) -> Map<String, Value> {
        self.schema().clone()
    }

    #[cfg(feature = "native")]
    pub fn output_schema(self) -> Map<String, Value> {
        static SCHEMAS: LazyLock<[Map<String, Value>; Command::ALL.len()]> =
            LazyLock::new(|| Command::ALL.map(Command::build_output_schema));
        SCHEMAS[self as usize].clone()
    }

    #[cfg(feature = "native")]
    pub fn catalog() -> Value {
        let commands = Self::ALL
            .into_iter()
            .map(|command| {
                (
                    command.name().to_owned(),
                    json!({
                        "mcp_tool": command.mcp_name(),
                        "description": command.description(),
                        "input_schema": command.input_schema(),
                        "output_schema": command.output_schema(),
                    }),
                )
            })
            .collect::<Map<_, _>>();
        let operations = [
            InputDomain::Raw,
            InputDomain::SceneLinear,
            InputDomain::DisplayReferred,
        ]
        .into_iter()
        .flat_map(available_operations)
        .map(|schema| ((schema.kind.clone(), schema.version), schema))
        .collect::<BTreeMap<_, _>>();
        json!({
            "contract_version": 3,
            "commands": commands,
            "error_schema": serialized_schema::<ErrorEnvelope>(),
            "operations": operations.into_values().collect::<Vec<_>>(),
            "intent_recipes": crate::discover::intent_recipes(),
        })
    }

    #[cfg(not(feature = "native"))]
    pub fn output_schema(self) -> Map<String, Value> {
        catalog_snapshot()["commands"][self.name()]["output_schema"]
            .as_object()
            .expect("command output schema")
            .clone()
    }

    #[cfg(not(feature = "native"))]
    pub fn catalog() -> Value {
        catalog_snapshot().clone()
    }

    pub fn require_known_fields(self, request: &Value) -> Result<()> {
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

    #[cfg(feature = "native")]
    fn schema(self) -> &'static Map<String, Value> {
        static SCHEMAS: LazyLock<[Map<String, Value>; Command::ALL.len()]> =
            LazyLock::new(|| Command::ALL.map(Command::build_schema));
        &SCHEMAS[self as usize]
    }

    #[cfg(not(feature = "native"))]
    fn schema(self) -> &'static Map<String, Value> {
        catalog_snapshot()["commands"][self.name()]["input_schema"]
            .as_object()
            .expect("command request schema")
    }

    #[cfg(feature = "native")]
    fn build_output_schema(self) -> Map<String, Value> {
        match self {
            Self::Open | Self::Describe => serialized_schema::<DescribeResult>(),
            Self::Discover => serialized_schema::<DiscoverResult>(),
            Self::Apply => serialized_schema::<ApplyResult>(),
            Self::Save | Self::Label => serialized_schema::<RevisionResult>(),
            Self::Mask => serialized_schema::<MaskResult>(),
            Self::Segment => serialized_schema::<SegmentResult>(),
            Self::Grade => serialized_schema::<crate::grade::GradeResult>(),
            Self::Depth => serialized_schema::<crate::depth::DepthResult>(),
            Self::GenerativeRepair => serialized_schema::<crate::repair_candidate::RepairResult>(),
            Self::Denoise => serialized_schema::<crate::denoise::DenoiseResult>(),
            Self::Style => serialized_schema::<crate::style::StyleResult>(),
            Self::StylePreview => serialized_schema::<crate::style::StylePreviewResult>(),
            Self::Render => serialized_schema::<RenderResult>(),
            Self::Measure => serialized_schema::<MeasureResult>(),
            Self::NeutralPatch => serialized_schema::<NeutralPatchResult>(),
            Self::Compare => serialized_schema::<CompareResult>(),
            Self::Export => serialized_schema::<ExportResult>(),
            Self::ReviewLink => serialized_schema::<ReviewLinkResult>(),
            Self::ReviewCreate => serialized_schema::<ReviewCreateResult>(),
            Self::ReviewRead => serialized_schema::<ReviewReadResult>(),
            Self::ReviewWait => serialized_schema::<ReviewWaitResult>(),
            Self::Verify => serialized_schema::<VerifyResult>(),
            Self::Explain => serialized_schema::<ExplainResult>(),
            Self::Backup | Self::Restore => serialized_schema::<DocumentSnapshotResult>(),
        }
    }

    #[cfg(feature = "native")]
    fn build_schema(self) -> Map<String, Value> {
        let schema = match self {
            Self::Open => schemars::schema_for!(OpenRequest),
            Self::Describe => schemars::schema_for!(DescribeRequest),
            Self::Discover => schemars::schema_for!(DiscoverRequest),
            Self::Apply => schemars::schema_for!(ApplyRequest),
            Self::Mask => schemars::schema_for!(MaskRequest),
            Self::Segment => schemars::schema_for!(SegmentRequest),
            Self::Grade => schemars::schema_for!(crate::grade::GradeRequest),
            Self::Depth => schemars::schema_for!(crate::depth::DepthRequest),
            Self::GenerativeRepair => {
                schemars::schema_for!(crate::repair_model::GenerateRepairRequest)
            }
            Self::Denoise => schemars::schema_for!(crate::denoise::DenoiseRequest),
            Self::Style => schemars::schema_for!(crate::style::StyleRequest),
            Self::StylePreview => schemars::schema_for!(crate::style::StylePreviewRequest),
            Self::Render => schemars::schema_for!(RenderRequest),
            Self::Measure => schemars::schema_for!(MeasureRequest),
            Self::NeutralPatch => schemars::schema_for!(NeutralPatchRequest),
            Self::Compare => schemars::schema_for!(CompareRequest),
            Self::Save => schemars::schema_for!(SaveRequest),
            Self::Label => schemars::schema_for!(LabelRequest),
            Self::Export => schemars::schema_for!(ExportRequest),
            Self::ReviewLink => schemars::schema_for!(ReviewLinkRequest),
            Self::ReviewCreate => schemars::schema_for!(ReviewCreateRequest),
            Self::ReviewRead => schemars::schema_for!(ReviewReadRequest),
            Self::ReviewWait => schemars::schema_for!(ReviewWaitRequest),
            Self::Verify => schemars::schema_for!(VerifyRequest),
            Self::Explain => schemars::schema_for!(ExplainRequest),
            Self::Backup | Self::Restore => {
                schemars::schema_for!(DocumentSnapshotRequest)
            }
        };
        let Value::Object(mut schema) = schema.to_value() else {
            unreachable!("Every Quanta command has an object request schema");
        };
        schema.insert("additionalProperties".to_owned(), Value::Bool(false));
        if self.accepts_linked_source() {
            schema.get_mut("properties").expect("request properties")["linked_source"] = json!({
                "type": "string",
                "description": "Explicitly authorize an external file matching the linked source for this request."
            });
        }
        schema
    }

    #[cfg(feature = "native")]
    fn accepts_linked_source(self) -> bool {
        matches!(
            self,
            Self::Open
                | Self::Apply
                | Self::Mask
                | Self::Segment
                | Self::Render
                | Self::Measure
                | Self::NeutralPatch
                | Self::Compare
                | Self::Export
                | Self::Verify
                | Self::Backup
                | Self::Restore
                | Self::Explain
        )
    }
}

#[cfg(not(feature = "native"))]
fn catalog_snapshot() -> &'static Value {
    static CATALOG: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("../../../schemas/v3/commands.json"))
            .expect("generated command catalog")
    });
    &CATALOG
}

#[cfg(feature = "native")]
fn serialized_schema<T: JsonSchema>() -> Map<String, Value> {
    let schema = SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<T>()
        .to_value();
    let Value::Object(schema) = schema else {
        unreachable!("Every Quanta command has an object output schema");
    };
    schema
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
