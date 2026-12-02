use std::path::PathBuf;

use quanta_core::{Edit, MaskKind, Rect};
use quanta_io::ExportOptions;
use quanta_render::{MeasureSpec, RenderSpec};
pub use quanta_store::ReviewItemRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewLinkRequest {
    pub document: PathBuf,
    /// When supplied, the viewer requires this full retained revision ID.
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewCreateRequest {
    pub document: PathBuf,
    pub title: Option<String>,
    /// Comparisons in the order the viewer should show them.
    #[schemars(length(min = 1, max = 100))]
    pub items: Vec<ReviewItemRequest>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewReadRequest {
    pub document: PathBuf,
    /// Full review ID. Omit to read the project's review history.
    pub review_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OpenRequest {
    pub document: PathBuf,
    /// Original photograph to import, explicitly authorize, or relink.
    pub source: Option<PathBuf>,
    /// Embed the original by default, or keep it external.
    #[serde(default)]
    pub source_mode: SourceMode,
    /// Update an existing linked source location after verifying its digest.
    #[serde(default)]
    pub relink: bool,
    pub plane: Option<u32>,
    pub interpretation: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceMode {
    #[default]
    Managed,
    Linked,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerifyRequest {
    pub document: PathBuf,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentSnapshotRequest {
    pub document: PathBuf,
    /// New project directory. Publication requires that it does not exist.
    pub destination: PathBuf,
    /// Embed a linked original in the new project.
    #[serde(default)]
    pub bundle_source: bool,
    /// Retained revision IDs whose verified native previews should travel with the snapshot.
    #[serde(default)]
    pub review_revisions: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DescribeRequest {
    pub document: PathBuf,
    /// Retained revision to inspect. Omit to inspect the saved head.
    pub revision: Option<String>,
    /// Operation type for parameter and stage information. Use the type from the node when editing it.
    pub operation: Option<String>,
    /// Operation version, defaulting to 1 when an operation type is supplied.
    pub version: Option<u32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PhotographicIntent {
    WarmHighlights,
    QuietGreens,
    MakeSilhouette,
    RemoveDistraction,
    RepairFineDefects,
    EvenBlemishTone,
    RollOffHighlights,
    PaleSkyDeeperFoliage,
    CorrectLocalColorCast,
    DodgeAndBurn,
    ReduceAtmosphericHaze,
    RefineDetail,
    ReduceColorFringes,
    ReduceFabricMoire,
    MatchFilmGrain,
    AdaptivePhotographicGrade,
    ExtractSubject,
    MatchDeliveryColor,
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
    /// Full ID of the retained revision whose recipe you want to edit. The candidate inherits its operations.
    pub base_revision: String,
    /// Ordered edits applied atomically. IDs may refer to nodes inserted by earlier edits in this request.
    pub edits: Vec<Edit>,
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderTarget {
    Pixels,
    Preview,
    Receipt,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct RenderRequest {
    pub document: PathBuf,
    pub revision: String,
    /// Retain only the requested artifacts. Omitting targets preserves the full render response.
    #[schemars(length(min = 1, max = 3))]
    pub targets: Option<Vec<RenderTarget>>,
    #[serde(flatten)]
    pub settings: RenderSpec,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ExplainRequest {
    pub document: PathBuf,
    pub revision: String,
    /// Inspect the effective atmospheric light at this dehaze node ID, developing its upstream pixels as needed.
    pub dehaze_node: Option<String>,
    #[serde(flatten)]
    pub settings: RenderSpec,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct MeasureRequest {
    pub document: PathBuf,
    pub revision: String,
    /// Reuse the exact settings of a retained observation of this revision.
    pub frame: Option<String>,
    #[serde(flatten)]
    pub settings: RenderSpec,
    #[serde(default)]
    pub measurement: MeasureSpec,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NeutralPatchRequest {
    pub document: PathBuf,
    pub revision: String,
    /// An observed frame of this revision. Coordinates default to the native canvas when omitted.
    pub frame: Option<String>,
    /// Retained mask delimiting the correction and weighting the sample.
    pub mask: String,
    /// A small rectangle around an expected neutral patch on the observed frame. Supply a region or a point.
    pub region: Option<Rect>,
    /// Coordinates of one expected neutral pixel on the observed frame. Supply a region or a point.
    pub point: Option<[f64; 2]>,
    /// Unique ID for the proposed operation. Defaults to local_color_cast.
    pub node_id: Option<String>,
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
#[serde(deny_unknown_fields)]
pub struct LabelRequest {
    pub document: PathBuf,
    pub revision: String,
    /// Display text with surrounding whitespace trimmed. Use an empty string to clear it.
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
pub struct ExportRequest {
    pub document: PathBuf,
    pub revision: String,
    pub destination: PathBuf,
    #[serde(flatten)]
    pub settings: RenderSpec,
    #[serde(flatten)]
    pub encoding: ExportOptions,
}
