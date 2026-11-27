use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Frame, Mask, OperationSchema, Revision, Source};
use quanta_io::ExportReceipt;
use quanta_ml::Model;
use quanta_render::{Comparison, Measurement, RenderSettings};
use quanta_store::InferenceRecord;
use serde::Serialize;
use serde_json::Value;

use crate::CompareMode;

#[derive(Debug, Serialize)]
pub struct DescribeResult {
    pub document: PathBuf,
    pub source: Source,
    pub head: String,
    pub revision: Revision,
    pub revisions: BTreeMap<String, Revision>,
    pub masks: BTreeMap<String, Mask>,
    pub inferences: BTreeMap<String, InferenceRecord>,
    pub renderer_version: String,
    pub renderer_available: bool,
    pub operations: Vec<OperationSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<OperationSchema>,
    pub models: Vec<Model>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_discovery_error: Option<quanta_core::Error>,
    pub codec_support: Value,
}

#[derive(Debug, Serialize)]
pub struct RevisionResult {
    pub document: PathBuf,
    pub revision: Revision,
}

#[derive(Debug, Serialize)]
pub struct MaskResult {
    pub document: PathBuf,
    pub mask: Mask,
}

#[derive(Debug, Serialize)]
pub struct SegmentResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: String,
    pub mask_ids: Vec<String>,
    pub metadata: Value,
}

#[derive(Debug, Serialize)]
pub struct PixelArtifact {
    pub path: PathBuf,
    pub digest: String,
    pub format: &'static str,
}

#[derive(Debug, Serialize)]
pub struct PreviewArtifact {
    pub path: PathBuf,
    pub digest: String,
    pub mime_type: &'static str,
    pub width: u32,
    pub height: u32,
    pub profile: &'static str,
    pub frame: String,
}

#[derive(Debug, Serialize)]
pub struct RenderResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub pixel_digest: String,
    pub pixels: PixelArtifact,
    pub preview: Option<PreviewArtifact>,
}

#[derive(Debug, Serialize)]
pub struct MeasureResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub measurement: Measurement,
}

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
pub struct AlignedPreviews {
    pub left: PreviewArtifact,
    pub right: PreviewArtifact,
}

#[derive(Debug, Serialize)]
pub struct ExportResult {
    pub document: PathBuf,
    pub revision: String,
    pub frame: Frame,
    pub settings: RenderSettings,
    pub pixel_digest: String,
    #[serde(flatten)]
    pub output: ExportReceipt,
}
