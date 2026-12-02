use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Edit, Error, Frame, Mask, OperationSchema, ResolvedPlan, Revision, Source};
#[cfg(feature = "native")]
use quanta_io::ExportReceipt;
#[cfg(feature = "native")]
pub type DescribeModel = quanta_ml::Model;
#[cfg(not(feature = "native"))]
pub type DescribeModel = Value;
use quanta_render::{Comparison, ExecutionGraph, Measurement, PhysicalPlan, RenderSettings};
use quanta_store::{InferenceRecord, Review, ReviewRecord};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CompareMode, PhotographicIntent, SourceMode};

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ReviewLinkResult {
    /// Link to the deployed review viewer.
    pub url: String,
    /// Append this URL fragment (including its #) to a locally served viewer URL.
    pub fragment: String,
    pub project_name: String,
    pub project_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ReviewCreateResult {
    pub review: Review,
    pub url: String,
    pub fragment: String,
    pub project_name: String,
    pub project_id: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ReviewReadResult {
    pub project_id: String,
    pub reviews: Vec<ReviewRecord>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct ErrorEnvelope {
    pub error: Error,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct DescribeResult {
    pub document: PathBuf,
    pub manifest_version: u32,
    pub source: Source,
    pub source_mode: SourceMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_locator: Option<PathBuf>,
    /// Saved head, which may differ from the selected revision.
    pub head: String,
    /// Selected revision and its recipe, including ordered editable operation nodes.
    pub revision: Revision,
    pub revisions: BTreeMap<String, Revision>,
    pub masks: BTreeMap<String, Mask>,
    pub inferences: BTreeMap<String, InferenceRecord>,
    pub renderer_version: String,
    pub renderer_available: bool,
    /// Full-resolution plan for revisions supported by a built-in renderer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_plan: Option<ResolvedPlan>,
    pub operations: Vec<OperationSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationSchema>,
    pub models: Vec<DescribeModel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_packs: Vec<crate::grade::GradePackAvailability>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_discovery_error: Option<quanta_core::Error>,
    pub codec_support: Value,
    pub lens_calibrations: Vec<quanta_core::LensCalibration>,
    pub lens_profiles: Vec<quanta_core::LensProfile>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct DocumentSnapshotResult {
    pub document: PathBuf,
    pub manifest_version: u32,
    pub head: String,
    pub source_mode: SourceMode,
}

#[cfg(feature = "native")]
#[derive(Debug, JsonSchema, Serialize)]
pub struct VerifyResult {
    pub document: PathBuf,
    #[serde(flatten)]
    pub verification: quanta_store::Verification,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct ExplainResult {
    pub frame: Frame,
    pub settings: RenderSettings,
    pub graph: ExecutionGraph,
    pub physical_plan: PhysicalPlan,
    pub action_key: String,
    pub memory_cache: bool,
    pub disk_cache: bool,
    pub reference_path: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dehaze: Option<quanta_render::DehazeInspection>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct DiscoverResult {
    pub renderer_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub recipes: Vec<IntentRecipe>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct IntentRecipe {
    pub intent: PhotographicIntent,
    pub title: &'static str,
    pub description: &'static str,
    pub operation: OperationSchema,
    /// Mask geometry used by the recipe, when it creates a mask.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_type: Option<&'static str>,
    /// Bindings supplied by the caller before running the steps.
    pub inputs: BTreeMap<&'static str, &'static str>,
    pub steps: Vec<IntentStep>,
    /// Optional steps that halve the adjustment while keeping the same selection.
    pub half_strength: Vec<IntentStep>,
    /// Optional alternative that branches from the base using the same selection.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_preserving: Vec<IntentStep>,
    /// Use after selecting a candidate. Supply that ID as `selected_revision`.
    pub save: IntentStep,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct IntentStep {
    pub command: &'static str,
    /// Pass as the command body after substituting entire strings starting with `$`.
    pub arguments: Value,
    /// Bind variable names to JSON Pointers in the result body.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub captures: BTreeMap<&'static str, &'static str>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct RevisionResult {
    pub document: PathBuf,
    pub revision: Revision,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct ApplyResult {
    pub document: PathBuf,
    pub revision: Revision,
    /// Advisory warnings about the candidate recipe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<ApplyWarning>,
}

#[derive(Debug, JsonSchema, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum ApplyWarning {
    CloneSampleGradeMismatch {
        node_id: String,
        field: &'static str,
        sample_revision: String,
        message: &'static str,
    },
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct MaskResult {
    pub document: PathBuf,
    pub mask: Mask,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct SegmentResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: String,
    pub mask_ids: Vec<String>,
    pub metadata: Value,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct PixelArtifact {
    pub path: PathBuf,
    pub digest: String,
    pub format: &'static str,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct PreviewArtifact {
    pub path: PathBuf,
    pub digest: String,
    pub mime_type: &'static str,
    pub width: u32,
    pub height: u32,
    pub profile: &'static str,
    pub frame: String,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct RenderResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub pixel_digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixels: Option<PixelArtifact>,
    pub preview: Option<PreviewArtifact>,
}

#[derive(Debug, Deserialize, JsonSchema, Serialize)]
pub struct MeasureResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub measurement: Measurement,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct NeutralPatchSample {
    /// Alpha- and mask-weighted mean in linear working sRGB.
    pub rgb: [f64; 3],
    pub luminance: f64,
    pub weight: f64,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct NeutralPatchResult {
    pub revision: String,
    pub mask: String,
    pub before: NeutralPatchSample,
    /// Measured from a temporary render with the proposed edit in its actual recipe position.
    pub after: NeutralPatchSample,
    /// Submit this edit to apply using revision as the base.
    pub edit: Edit,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct CompareResult {
    pub document: PathBuf,
    pub revision: String,
    pub other_revision: String,
    pub mode: CompareMode,
    pub comparison: Comparison,
    pub left_settings: RenderSettings,
    pub right_settings: RenderSettings,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<PreviewArtifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aligned_previews: Option<AlignedPreviews>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct AlignedPreviews {
    pub left: PreviewArtifact,
    pub right: PreviewArtifact,
}

#[cfg(feature = "native")]
#[derive(Debug, JsonSchema, Serialize)]
pub struct ExportResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub pixel_digest: String,
    #[serde(flatten)]
    pub output: ExportReceipt,
}
