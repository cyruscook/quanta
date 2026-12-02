use std::path::PathBuf;

use quanta_core::{
    CanvasGeometry, Edit, Error, Frame, InputDomain, Node, RepairPatch, Result, Revision, Stage,
    digest_json, repair_input_key, sha256, style_patch_regions,
};
use quanta_store::{InferenceRecord, Manifest};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const PACK_ID: &str = "quanta-ffdnet-color";
pub const PACK_MANIFEST: &str =
    include_str!("../../../packaging/model-packs/quanta-ffdnet-color/manifest.json");
pub const GRAPH_SHA256: &str = "5ca116bff02f57a029861e70b5bf766088e3af4b5fd69f91abe24606c74c542f";

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DenoiseRequest {
    pub document: PathBuf,
    pub revision: String,
    pub id: String,
    /// Estimated noise standard deviation in 8-bit sRGB code values.
    #[schemars(range(min = 0, max = 75))]
    pub sigma: f32,
    #[serde(default = "default_strength")]
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    pub mask: Option<String>,
}

fn default_strength() -> f64 {
    0.125
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DenoiseReceipt {
    pub version: u32,
    pub model: String,
    pub model_revision: String,
    pub pack_manifest_sha256: String,
    pub graph_sha256: String,
    pub runtime: String,
    pub preprocessing: String,
    pub sigma_srgb_codes: f32,
    pub source_fingerprint: String,
    pub input_revision: String,
    pub frame: String,
    pub input_key: String,
    pub input_pixel_digest: String,
    pub patches: Vec<String>,
    pub candidate: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DenoiseResult {
    pub document: PathBuf,
    pub revision: Revision,
    pub inference: DenoiseReceipt,
}

pub fn source_spec() -> quanta_render::RenderSpec {
    crate::style::source_spec()
}

pub fn validate_source(manifest: &Manifest, request: &DenoiseRequest) -> Result<()> {
    let base = manifest.revision(&request.revision)?;
    base.recipe.require_renderer()?;
    let source = &base.recipe.source.interpretation;
    if source.domain != InputDomain::DisplayReferred {
        return Err(Error::new(
            "unsupported_operation",
            "Open a developed display-referred photograph for learned denoise.",
        )
        .field("revision"));
    }
    style_patch_regions(source.width, source.height).map_err(|error| error.field("revision"))?;
    if !(0.0..=75.0).contains(&request.sigma) {
        return Err(Error::new(
            "invalid_parameter",
            "Use a noise estimate from 0 to 75 sRGB code values",
        )
        .field("sigma"));
    }
    for node in &base.recipe.operations {
        if quanta_core::operation_schema(&node.kind, node.version)?.stage >= Stage::Projection {
            return Err(Error::new(
                "unsupported_operation",
                "Choose the revision before geometry and output edits for denoising.",
            )
            .field("revision")
            .node(&node.id));
        }
    }
    if let Some(id) = &request.mask {
        manifest.mask(id)?;
    }
    base.recipe.patch(&[edit(request, &["0".repeat(64)])])?;
    Ok(())
}

fn identity(request: &DenoiseRequest) -> String {
    digest_json(&(
        "learned-denoise-v1",
        &request.revision,
        &request.id,
        request.sigma,
        request.strength,
        &request.mask,
    ))
}

pub fn retained_result(
    manifest: &Manifest,
    request: &DenoiseRequest,
) -> Result<Option<DenoiseResult>> {
    manifest
        .inferences
        .get(&format!("denoise:{}", identity(request)))
        .map(|record| {
            let inference: DenoiseReceipt = serde_json::from_value(record.metadata.clone())
                .map_err(|error| Error::new("invalid_manifest", error.to_string()))?;
            Ok(DenoiseResult {
                document: request.document.clone(),
                revision: manifest.revision(&inference.candidate)?.clone(),
                inference,
            })
        })
        .transpose()
}

pub fn publish(
    manifest: &mut Manifest,
    request: &DenoiseRequest,
    frame: &Frame,
    input_pixel_digest: &str,
    srgb: &[[f32; 3]],
    runtime: &str,
) -> Result<DenoiseResult> {
    validate_source(manifest, request)?;
    if let Some(retained) = retained_result(manifest, request)? {
        return Ok(retained);
    }
    let base = manifest.revision(&request.revision)?;
    let source = &base.recipe.source.interpretation;
    let geometry = CanvasGeometry::oriented(source.width, source.height, source.orientation)?;
    if frame.revision != request.revision
        || frame.source_fingerprint != base.recipe.source.fingerprint()
        || (
            frame.width,
            frame.height,
            frame.full_width,
            frame.full_height,
        ) != (
            geometry.width,
            geometry.height,
            geometry.width,
            geometry.height,
        )
        || frame.source_to_frame != Some(geometry.source_to_canvas.0)
        || srgb.len() != geometry.width as usize * geometry.height as usize
    {
        return Err(Error::new(
            "frame_mismatch",
            "Denoising requires the native developed grid",
        )
        .field("frame"));
    }
    let input_key = repair_input_key(&base.recipe, None)?;
    let mut candidate = manifest.clone();
    let mut patches = Vec::new();
    for region in style_patch_regions(source.width, source.height)? {
        let oriented = |x, y| {
            let [u, v] = geometry
                .source_to_canvas
                .point([f64::from(x) + 0.5, f64::from(y) + 0.5]);
            let value = srgb[v as usize * geometry.width as usize + u as usize];
            (value.map(quanta_render::decode_srgb_sample), 1.0)
        };
        let values = (region.y..region.y + region.height)
            .flat_map(|y| (region.x..region.x + region.width).map(move |x| oriented(x, y)));
        patches
            .push(candidate.retain_repair_patch(RepairPatch::encode(region, &input_key, values)?)?);
    }
    crate::portable::record_frame(&mut candidate, frame, &source_spec())?;
    let (revision, _) = candidate.apply_checked_with(
        &request.revision,
        &[edit(request, &patches)],
        crate::portable::check_candidate,
    )?;
    let inference = DenoiseReceipt {
        version: 1,
        model: PACK_ID.into(),
        model_revision: "1".into(),
        pack_manifest_sha256: sha256(PACK_MANIFEST.as_bytes()),
        graph_sha256: GRAPH_SHA256.into(),
        runtime: runtime.into(),
        preprocessing: "quanta-ffdnet-srgb-phases-tiled-v1".into(),
        sigma_srgb_codes: request.sigma,
        source_fingerprint: frame.source_fingerprint.clone(),
        input_revision: request.revision.clone(),
        frame: frame.id.clone(),
        input_key,
        input_pixel_digest: input_pixel_digest.into(),
        patches,
        candidate: revision.id.clone(),
    };
    let request_digest = identity(request);
    candidate.inferences.insert(
        format!("denoise:{request_digest}"),
        InferenceRecord {
            request_digest,
            mask_ids: request.mask.iter().cloned().collect(),
            metadata: crate::portable::to_json(&inference)?,
        },
    );
    *manifest = candidate;
    Ok(DenoiseResult {
        document: request.document.clone(),
        revision,
        inference,
    })
}

fn edit(request: &DenoiseRequest, patches: &[String]) -> Edit {
    Edit::Insert {
        node: Node {
            id: request.id.clone(),
            kind: "learned_denoise".into(),
            version: 1,
            params: [
                ("patches".into(), serde_json::json!(patches)),
                ("strength".into(), serde_json::json!(request.strength)),
            ]
            .into_iter()
            .collect(),
            mask: request.mask.clone(),
        },
        after: None,
    }
}
