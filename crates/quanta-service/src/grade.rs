use std::path::PathBuf;

use quanta_core::{Edit, Error, Frame, InputDomain, Node, Result, Revision, digest_json, sha256};
use quanta_render::{OutputProfile, RenderSpec};
use quanta_store::{InferenceRecord, Manifest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const PACK_ID: &str = "quanta-adaptive-grade";
pub const PACK_REVISION: &str = "1";
pub(crate) const DEFAULT_STRENGTH: f64 = 0.45;
pub const PACK_MANIFEST: &str =
    include_str!("../../../packaging/model-packs/quanta-adaptive-grade/manifest.json");
const GRAPH_SHA256: &str = "33ffde405b9eba686a74bacc6b7113192fcd3fa7a67f54802b42befcca729b9f";
const PREPROCESSING: &str = "quanta-developed-srgb-thumbnail-v1";
const THUMBNAIL_SIZE: usize = 256;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GradeRequest {
    pub document: PathBuf,
    pub revision: String,
    /// ID of the editable adaptive_grade operation in the new candidate.
    pub id: String,
    #[serde(default = "default_strength")]
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    pub mask: Option<String>,
    pub idempotency_key: Option<String>,
}

fn default_strength() -> f64 {
    DEFAULT_STRENGTH
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GradeReceipt {
    pub version: u32,
    pub model: String,
    pub model_revision: String,
    pub pack_manifest_sha256: String,
    pub graph_sha256: String,
    pub runtime: String,
    pub preprocessing: String,
    pub source_fingerprint: String,
    pub input_revision: String,
    pub frame: String,
    pub input_sha256: String,
    pub lut_sha256: String,
    pub candidate: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GradeResult {
    pub document: PathBuf,
    pub revision: Revision,
    pub inference: GradeReceipt,
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GradePackStatus {
    Installed,
    Downloadable,
    Missing,
    Incompatible,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct GradePackAvailability {
    pub id: String,
    pub revision: String,
    pub status: GradePackStatus,
    pub bytes: u64,
    pub reason: Option<String>,
}

pub fn thumbnail_spec() -> RenderSpec {
    RenderSpec {
        width: Some(THUMBNAIL_SIZE as u32),
        height: Some(THUMBNAIL_SIZE as u32),
        profile: OutputProfile::Srgb,
        ..RenderSpec::default()
    }
}

pub struct GradeThumbnail {
    /// NCHW sRGB float32 in red, green, blue plane order.
    pub data: Vec<f32>,
    pub digest: String,
}

pub fn thumbnail(frame: &Frame, pixels: &[[f32; 4]]) -> Result<GradeThumbnail> {
    let count = THUMBNAIL_SIZE * THUMBNAIL_SIZE;
    if !valid_thumbnail_frame(frame) || pixels.len() != count {
        return Err(Error::new(
            "frame_mismatch",
            "Expected the full 256 by 256 grade thumbnail",
        )
        .field("frame"));
    }
    let mut data = Vec::with_capacity(count * 3);
    for channel in 0..3 {
        data.extend(pixels.iter().map(|pixel| {
            if pixel[3] == 0.0 {
                0.0
            } else {
                (pixel[channel].clamp(0.0, 1.0) * 255.0).round() / 255.0
            }
        }));
    }
    let encoded: Vec<u8> = data
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    Ok(GradeThumbnail {
        data,
        digest: sha256(&encoded),
    })
}

fn valid_thumbnail_frame(frame: &Frame) -> bool {
    let size = THUMBNAIL_SIZE as u32;
    (
        frame.width,
        frame.height,
        frame.full_width,
        frame.full_height,
    ) == (size, size, size, size)
}

pub fn validate_request(manifest: &Manifest, request: &GradeRequest) -> Result<()> {
    let revision = manifest.revision(&request.revision)?;
    revision.recipe.require_renderer()?;
    if revision.recipe.source.interpretation.domain != InputDomain::DisplayReferred {
        return Err(Error::new(
            "unsupported_operation",
            "Adaptive grade requires a display-referred source",
        )
        .field("revision"));
    }
    if !(0.0..=1.0).contains(&request.strength) {
        return Err(
            Error::new("invalid_parameter", "Strength must be in [0, 1]").field("strength"),
        );
    }
    if request
        .idempotency_key
        .as_ref()
        .is_some_and(|key| key.trim().is_empty() || key.len() > 128)
    {
        return Err(Error::new(
            "invalid_parameter",
            "Idempotency key must contain 1 to 128 bytes",
        )
        .field("idempotency_key"));
    }
    if let Some(mask) = &request.mask {
        manifest.mask(mask)?;
    }
    // Validate node ID and placement while the input frame and model are still unloaded.
    revision.recipe.patch(&[edit(request, "0".repeat(64))])?;
    Ok(())
}

fn edit(request: &GradeRequest, lut: String) -> Edit {
    Edit::Insert {
        node: Node {
            id: request.id.clone(),
            kind: "adaptive_grade".into(),
            version: 1,
            params: [
                ("lut".into(), json!(lut)),
                ("strength".into(), json!(request.strength)),
            ]
            .into_iter()
            .collect(),
            mask: request.mask.clone(),
        },
        after: None,
    }
}

fn request_digest(request: &GradeRequest) -> String {
    digest_json(&(
        "grade-v1",
        PACK_ID,
        PACK_REVISION,
        &request.revision,
        &request.id,
        request.strength,
        &request.mask,
    ))
}

fn retry_key(request: &GradeRequest) -> Option<String> {
    request
        .idempotency_key
        .as_ref()
        .map(|key| format!("grade:{}", sha256(key.as_bytes())))
}

pub fn existing_result(manifest: &Manifest, request: &GradeRequest) -> Result<Option<GradeResult>> {
    let Some(record) = retry_key(request).and_then(|key| manifest.inferences.get(&key)) else {
        return Ok(None);
    };
    if record.request_digest != request_digest(request) {
        return Err(Error::new(
            "idempotency_conflict",
            "This key already identifies a different grade request",
        )
        .field("idempotency_key"));
    }
    let inference: GradeReceipt = serde_json::from_value(record.metadata.clone())
        .map_err(|error| Error::new("invalid_manifest", error.to_string()))?;
    let revision = manifest.revision(&inference.candidate)?.clone();
    Ok(Some(GradeResult {
        document: request.document.clone(),
        revision,
        inference,
    }))
}

/// Stage the frame, LUT, typed receipt and child revision in one caller-owned transaction.
pub fn publish(
    manifest: &mut Manifest,
    request: &GradeRequest,
    frame: &Frame,
    input_digest: String,
    lut: Vec<u8>,
    runtime: String,
) -> Result<GradeResult> {
    if let Some(result) = existing_result(manifest, request)? {
        return Ok(result);
    }
    validate_request(manifest, request)?;
    if frame.revision != request.revision
        || frame.source_fingerprint != manifest.source.identity.fingerprint()
        || !valid_thumbnail_frame(frame)
    {
        return Err(Error::new(
            "frame_mismatch",
            "The grade thumbnail differs from the input revision",
        )
        .field("frame"));
    }

    if input_digest.len() != 64
        || !input_digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || runtime.is_empty()
        || runtime.len() > 128
    {
        return Err(Error::new(
            "invalid_artifact",
            "Adaptive grade inference provenance is incomplete",
        ));
    }

    let mut candidate = manifest.clone();
    let lut_digest = candidate.retain_grade_lut(lut)?;
    crate::portable::record_frame(&mut candidate, frame, &thumbnail_spec())?;
    let (revision, _) = candidate.apply_checked_with(
        &request.revision,
        &[edit(request, lut_digest.clone())],
        crate::portable::check_candidate,
    )?;
    let inference = GradeReceipt {
        version: 1,
        model: PACK_ID.into(),
        model_revision: PACK_REVISION.into(),
        pack_manifest_sha256: sha256(PACK_MANIFEST.as_bytes()),
        graph_sha256: GRAPH_SHA256.into(),
        runtime,
        preprocessing: PREPROCESSING.into(),
        source_fingerprint: frame.source_fingerprint.clone(),
        input_revision: request.revision.clone(),
        frame: frame.id.clone(),
        input_sha256: input_digest,
        lut_sha256: lut_digest,
        candidate: revision.id.clone(),
    };
    let key =
        retry_key(request).unwrap_or_else(|| format!("grade-receipt:{}", digest_json(&inference)));
    let record = InferenceRecord {
        request_digest: request_digest(request),
        mask_ids: request.mask.iter().cloned().collect(),
        metadata: crate::portable::to_json(&inference)?,
    };
    candidate.inferences.insert(key, record);
    *manifest = candidate;
    Ok(GradeResult {
        document: request.document.clone(),
        revision,
        inference,
    })
}
