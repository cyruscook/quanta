use std::path::PathBuf;

use quanta_core::{Error, Frame, RelativeDepthMap, Result, digest_json, sha256};
use quanta_render::{OutputProfile, RenderSpec};
use quanta_store::{InferenceRecord, Manifest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PACK_ID: &str = "quanta-depth-anything-v2-small-fp32";
pub const PACK_REVISION: &str = "1";
pub const GRAPH_NAME: &str = "depth-anything-fp32.onnx";
pub const GRAPH_SHA256: &str = "afb6a5c28f3b6bf1618c6e43f02073ef9dfdc70e937502d51603e57b0a1df10c";
pub const PACK_MANIFEST: &str = include_str!(
    "../../../packaging/model-packs/quanta-depth-anything-v2-small-fp32/manifest.json"
);
pub const INPUT: &str = "pixel_values";
pub const OUTPUT: &str = "predicted_depth";
pub const WORKING_SET_BYTES: u64 = 768 * 1024 * 1024;
const PREPROCESSING: &str = "depth-developed-srgb-thumbnail-v1";
const PATCH: u32 = 14;
const MAX_PATCHES: u32 = 37;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DepthRequest {
    pub document: PathBuf,
    pub revision: String,
    /// Full developed sRGB observation frame.
    pub frame: String,
    /// Explicit installation ID for the experimental depth model.
    pub model: String,
    pub idempotency_key: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DepthResult {
    pub document: PathBuf,
    pub inference: DepthReceipt,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DepthReceipt {
    pub version: u32,
    pub model: String,
    pub model_revision: String,
    pub pack_manifest_sha256: String,
    pub graph_sha256: String,
    pub runtime: String,
    pub preprocessing: String,
    pub input_revision: String,
    pub frame: String,
    pub model_input_sha256: String,
    pub depth_map: String,
    pub size: [u32; 2],
    pub raw_extrema: [f32; 2],
}

fn request_digest(request: &DepthRequest) -> String {
    digest_json(&(
        "depth-v1",
        &request.model,
        PACK_REVISION,
        &request.revision,
        &request.frame,
    ))
}

fn retry_key(request: &DepthRequest) -> String {
    format!("depth:{}", sha256(request.idempotency_key.as_bytes()))
}

pub fn observation<'a>(manifest: &'a Manifest, request: &DepthRequest) -> Result<&'a Frame> {
    if request.idempotency_key.trim().is_empty() || request.idempotency_key.len() > 128 {
        return Err(Error::new(
            "invalid_parameter",
            "Idempotency key must contain 1 to 128 bytes",
        )
        .field("idempotency_key"));
    }
    if request.model != PACK_ID {
        return Err(
            Error::new("model_unavailable", "Unknown relative depth model")
                .field("model")
                .detail("model", request.model.as_str()),
        );
    }
    manifest
        .revision(&request.revision)?
        .recipe
        .require_renderer()?;
    let frame = manifest.frame(&request.frame)?;
    let frame_error = || {
        Error::new(
            "depth_frame_mismatch",
            "Choose the full developed sRGB observation for this revision",
        )
        .field("frame")
    };
    let settings: RenderSpec = manifest
        .frame_settings
        .get(&frame.id)
        .cloned()
        .ok_or_else(frame_error)
        .and_then(|value| serde_json::from_value(value).map_err(|_| frame_error()))?;
    if frame.revision != request.revision
        || settings.profile != OutputProfile::Srgb
        || settings.overlay.is_some()
        || settings.coverage.is_some()
        || frame.region.width != frame.full_width
        || frame.region.height != frame.full_height
    {
        return Err(frame_error());
    }
    Ok(frame)
}

pub fn existing(manifest: &Manifest, request: &DepthRequest) -> Result<Option<DepthResult>> {
    observation(manifest, request)?;
    let Some(record) = manifest.inferences.get(&retry_key(request)) else {
        return Ok(None);
    };
    if record.request_digest != request_digest(request) {
        return Err(Error::new(
            "idempotency_conflict",
            "This key already identifies a different depth request",
        )
        .field("idempotency_key"));
    }
    let inference: DepthReceipt = serde_json::from_value(record.metadata.clone())
        .map_err(|error| Error::new("invalid_manifest", error.to_string()))?;
    manifest.relative_depth_for_frame(&inference.depth_map, manifest.frame(&request.frame)?)?;
    Ok(Some(DepthResult {
        document: request.document.clone(),
        inference,
    }))
}

pub fn extent(frame: &Frame) -> [u32; 2] {
    let longest = u64::from(frame.width.max(frame.height).max(1));
    [frame.width, frame.height].map(|edge| {
        let patches = (u64::from(edge) * u64::from(MAX_PATCHES) + longest / 2) / longest;
        (patches.max(1) as u32) * PATCH
    })
}

pub fn render_spec(frame: &Frame) -> RenderSpec {
    let [width, height] = extent(frame);
    RenderSpec {
        width: Some(width),
        height: Some(height),
        profile: OutputProfile::Srgb,
        ..Default::default()
    }
}

pub fn tensor(size: [u32; 2], pixels: &[[f32; 4]]) -> Result<(Vec<f32>, String)> {
    let count = size[0] as usize * size[1] as usize;
    if !size
        .into_iter()
        .all(|edge| (PATCH..=PATCH * MAX_PATCHES).contains(&edge) && edge % PATCH == 0)
        || pixels.len() != count
    {
        return Err(Error::new(
            "depth_frame_mismatch",
            "The thumbnail differs from the required depth grid",
        ));
    }
    let mut values = Vec::with_capacity(count * 3);
    for (channel, (mean, std)) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)]
        .into_iter()
        .enumerate()
    {
        values.extend(pixels.iter().map(|pixel| {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let composite = pixel[channel].clamp(0.0, 1.0) * alpha + (1.0 - alpha);
            ((composite * 255.0).round() / 255.0 - mean) / std
        }));
    }
    let bytes: Vec<_> = values
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    Ok((values, sha256(&bytes)))
}

pub fn publish(
    manifest: &mut Manifest,
    request: &DepthRequest,
    input_digest: &str,
    size: [u32; 2],
    predicted: &[f32],
    runtime: &str,
) -> Result<DepthResult> {
    if let Some(result) = existing(manifest, request)? {
        return Ok(result);
    }
    let frame = observation(manifest, request)?;
    if extent(frame) != size
        || predicted.len() != size[0] as usize * size[1] as usize
        || !predicted.iter().all(|value| value.is_finite())
    {
        return Err(Error::new(
            "inference_failed",
            "Depth model returned an invalid prediction grid",
        ));
    }
    let min = predicted.iter().copied().fold(f32::INFINITY, f32::min);
    let max = predicted.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = f64::from(max) - f64::from(min);
    let samples: Vec<u8> = predicted
        .iter()
        .flat_map(|&value| {
            let code = if span == 0.0 {
                32768
            } else {
                (((f64::from(value) - f64::from(min)) / span) * 65535.0).round() as u16
            };
            code.to_le_bytes()
        })
        .collect();
    let bytes = RelativeDepthMap::encode(
        frame,
        input_digest,
        GRAPH_SHA256,
        size,
        [min, max],
        &samples,
    )?;
    let depth_map = manifest.retain_relative_depth_map(bytes)?;
    let inference = DepthReceipt {
        version: 1,
        model: PACK_ID.into(),
        model_revision: PACK_REVISION.into(),
        pack_manifest_sha256: sha256(PACK_MANIFEST.as_bytes()),
        graph_sha256: GRAPH_SHA256.into(),
        runtime: runtime.into(),
        preprocessing: PREPROCESSING.into(),
        input_revision: request.revision.clone(),
        frame: request.frame.clone(),
        model_input_sha256: input_digest.into(),
        depth_map,
        size,
        raw_extrema: [min, max],
    };
    manifest.inferences.insert(
        retry_key(request),
        InferenceRecord {
            request_digest: request_digest(request),
            mask_ids: Vec::new(),
            metadata: serde_json::to_value(&inference)
                .map_err(|error| Error::new("invalid_artifact", error.to_string()))?,
        },
    );
    Ok(DepthResult {
        document: request.document.clone(),
        inference,
    })
}
