//! Shared transaction for a host that has already evaluated and reviewed a repair model.

use quanta_core::{
    Edit, Error, Frame, Node, RepairPatch, Result, Revision, digest_json, repair_input_key, sha256,
};
use quanta_render::RenderSpec;
use quanta_store::{InferenceRecord, Manifest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRequest {
    pub revision: String,
    pub mask: String,
    pub id: String,
    pub strength: f64,
    pub idempotency_key: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairProvenance {
    pub model: String,
    pub graph_sha256: String,
    pub runtime: String,
    pub preprocessing: String,
    pub model_input_sha256: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairReceipt {
    pub version: u32,
    pub input_revision: String,
    pub frame: String,
    pub patch_sha256: String,
    pub input_key: String,
    pub provenance: RepairProvenance,
    pub candidate: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct RepairResult {
    pub revision: Revision,
    pub receipt: RepairReceipt,
}

fn retry_key(request: &RepairRequest) -> Option<String> {
    request
        .idempotency_key
        .as_ref()
        .map(|key| format!("repair:{}", sha256(key.as_bytes())))
}

fn request_digest(
    request: &RepairRequest,
    frame: &str,
    provenance: &RepairProvenance,
    preprocessing: &str,
) -> String {
    digest_json(&(
        "generative-repair-v1",
        request,
        &provenance.model,
        &provenance.graph_sha256,
        preprocessing,
        frame,
    ))
}

pub(crate) fn existing_result(
    manifest: &Manifest,
    request: &RepairRequest,
    frame: &str,
    preprocessing: &str,
    expected: Option<&RepairProvenance>,
) -> Result<Option<RepairResult>> {
    if !(0.0..=1.0).contains(&request.strength)
        || request
            .idempotency_key
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.len() > 128)
    {
        return Err(Error::new(
            "invalid_parameter",
            "Repair strength and retry key must be valid",
        ));
    }
    let Some(record) = retry_key(request).and_then(|key| manifest.inferences.get(&key)) else {
        return Ok(None);
    };
    let receipt: RepairReceipt = serde_json::from_value(record.metadata.clone())
        .map_err(|error| Error::new("invalid_manifest", error.to_string()))?;
    if record.request_digest
        != request_digest(
            request,
            frame,
            expected.unwrap_or(&receipt.provenance),
            preprocessing,
        )
    {
        return Err(Error::new(
            "idempotency_conflict",
            "This key already identifies a different repair request",
        )
        .field("idempotency_key"));
    }
    Ok(Some(RepairResult {
        revision: manifest.revision(&receipt.candidate)?.clone(),
        receipt,
    }))
}

pub fn publish(
    manifest: &mut Manifest,
    request: &RepairRequest,
    frame: &Frame,
    spec: &RenderSpec,
    bytes: Vec<u8>,
    provenance: RepairProvenance,
) -> Result<RepairResult> {
    if let Some(result) = existing_result(
        manifest,
        request,
        &frame.id,
        &provenance.preprocessing,
        Some(&provenance),
    )? {
        return Ok(result);
    }
    let request_digest = request_digest(request, &frame.id, &provenance, &provenance.preprocessing);
    let retry = retry_key(request);
    let recipe = &manifest.revision(&request.revision)?.recipe;
    let mask = manifest.mask(&request.mask)?;
    if frame.revision != request.revision
        || frame.source_fingerprint != recipe.source.fingerprint()
        || mask.source_fingerprint != frame.source_fingerprint
        || mask.frame != frame.id
        || manifest.frames.get(&frame.id) != Some(frame)
    {
        return Err(Error::new(
            "frame_mismatch",
            "Repair target differs from the supplied source frame",
        ));
    }
    for digest in [&provenance.graph_sha256, &provenance.model_input_sha256] {
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(Error::new(
                "invalid_artifact",
                "Repair inference requires valid content digests",
            ));
        }
    }
    if [
        &provenance.model,
        &provenance.runtime,
        &provenance.preprocessing,
    ]
    .into_iter()
    .any(|value| value.trim().is_empty() || value.len() > 128)
    {
        return Err(Error::new(
            "invalid_artifact",
            "Repair inference provenance is incomplete",
        ));
    }
    let patch = RepairPatch::parse(&bytes)?;
    if patch.input_key != repair_input_key(recipe, None)? {
        return Err(Error::new(
            "stale_repair_patch",
            "Upstream pixels changed; regenerate this repair candidate",
        ));
    }
    let input_key = patch.input_key.to_owned();
    let mut candidate = manifest.clone();
    let patch_sha256 = candidate.retain_repair_patch(bytes)?;
    crate::portable::record_frame(&mut candidate, frame, spec)?;
    let operation = Edit::Insert {
        node: Node {
            id: request.id.clone(),
            kind: "generative_repair".into(),
            version: 1,
            params: [
                ("patch".into(), json!(patch_sha256)),
                ("strength".into(), json!(request.strength)),
            ]
            .into_iter()
            .collect(),
            mask: None,
        },
        after: None,
    };
    let (revision, _) = candidate.apply_checked_with(
        &request.revision,
        &[operation],
        crate::portable::check_candidate,
    )?;
    let receipt = RepairReceipt {
        version: 1,
        input_revision: request.revision.clone(),
        frame: frame.id.clone(),
        patch_sha256,
        input_key,
        provenance,
        candidate: revision.id.clone(),
    };
    let key = retry.unwrap_or_else(|| format!("repair-receipt:{}", digest_json(&receipt)));
    candidate.inferences.insert(
        key,
        InferenceRecord {
            request_digest,
            mask_ids: vec![request.mask.clone()],
            metadata: crate::portable::to_json(&receipt)?,
        },
    );
    *manifest = candidate;
    Ok(RepairResult { revision, receipt })
}
