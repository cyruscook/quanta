use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Error, Frame, Mask, OperationSchema, ResolvedPlan, Revision, Source};
use quanta_io::ExportReceipt;
use quanta_ml::Model;
use quanta_render::{Comparison, Measurement, RenderSettings};
use quanta_store::InferenceRecord;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CompareMode, PhotographicIntent};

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

#[derive(Debug, JsonSchema, Serialize)]
pub struct ErrorEnvelope {
    pub error: Error,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct DescribeResult {
    pub document: PathBuf,
    pub manifest_version: u32,
    pub source: Source,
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
    pub models: Vec<Model>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_discovery_error: Option<quanta_core::Error>,
    pub codec_support: Value,
    pub lens_calibrations: Vec<quanta_core::LensCalibration>,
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
pub struct MigrateResult {
    pub document: PathBuf,
    pub revision: Revision,
    pub report: MigrationReport,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct MigrationReport {
    pub baseline_revision: String,
    pub baseline_renderer_version: String,
    pub candidate_renderer_version: String,
    pub baseline_pixel_digest: String,
    pub candidate_pixel_digest: String,
    pub pixel_identical: bool,
    pub comparison: Comparison,
    pub measurements: MigrationMeasurements,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct MigrationMeasurements {
    pub units: &'static str,
    pub stage: &'static str,
    pub threshold: f64,
    pub before_weight: f64,
    pub after_weight: f64,
    pub channels: [MigrationChannel; 3],
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct MigrationChannel {
    pub channel: &'static str,
    pub before_mean: Option<f64>,
    pub after_mean: Option<f64>,
    pub mean_difference: Option<f64>,
    pub before_clipped_weight: f64,
    pub after_clipped_weight: f64,
    pub clipped_weight_difference: f64,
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
    pub pixels: PixelArtifact,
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
