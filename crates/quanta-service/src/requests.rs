use std::path::PathBuf;

use quanta_core::{Edit, MaskKind};
use quanta_io::ExportOptions;
use quanta_render::{MeasureSpec, RenderSpec};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    pub document: PathBuf,
    pub source: Option<PathBuf>,
    pub plane: Option<u32>,
    pub interpretation: Option<String>,
    #[serde(default)]
    pub relink: bool,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DescribeRequest {
    pub document: PathBuf,
    pub revision: Option<String>,
    pub operation: Option<String>,
    pub version: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotographicIntent {
    WarmHighlights,
    QuietGreens,
    MakeSilhouette,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiscoverRequest {
    /// Optionally limit discovery to the renderer of a retained document revision.
    pub document: Option<PathBuf>,
    /// Defaults to the document head. Requires a document.
    pub revision: Option<String>,
    /// Defaults to all available intent recipes.
    pub intent: Option<PhotographicIntent>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ApplyRequest {
    pub document: PathBuf,
    pub base_revision: String,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MigrateRequest {
    pub document: PathBuf,
    pub base_revision: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MaskRequest {
    pub document: PathBuf,
    pub frame: String,
    pub geometry: MaskKind,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentRequest {
    pub document: PathBuf,
    pub revision: String,
    pub frame: String,
    pub model: String,
    pub idempotency_key: String,
    #[schemars(length(min = 1))]
    pub positive_points: Vec<[f64; 2]>,
    #[serde(default)]
    pub negative_points: Vec<[f64; 2]>,
    pub seed: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct RenderRequest {
    pub document: PathBuf,
    pub revision: String,
    #[serde(flatten)]
    pub settings: RenderSpec,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct MeasureRequest {
    pub document: PathBuf,
    pub revision: String,
    #[serde(flatten)]
    pub settings: RenderSpec,
    #[serde(default)]
    pub measurement: MeasureSpec,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareMode {
    #[default]
    Difference,
    Aligned,
    Statistics,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct CompareRequest {
    pub document: PathBuf,
    pub revision: String,
    pub other_revision: String,
    pub frame: Option<String>,
    #[serde(flatten)]
    pub settings: RenderSpec,
    #[serde(default)]
    pub mode: CompareMode,
    #[serde(default = "unit_scale")]
    pub difference_scale: f32,
}

fn unit_scale() -> f32 {
    1.0
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SaveRequest {
    pub document: PathBuf,
    pub revision: String,
    pub expected_head: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ExportRequest {
    pub document: PathBuf,
    pub revision: String,
    pub destination: PathBuf,
    #[serde(flatten)]
    pub settings: RenderSpec,
    #[serde(flatten)]
    pub encoding: ExportOptions,
}
