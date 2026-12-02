use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Error, InputDomain, MAX_STYLE_EDGE, Recipe, Result, Revision, Stage, sha256};
use quanta_render::{MaskResources, OutputProfile, RenderSpec};
use quanta_store::Manifest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const REFERENCE_EDGE: u32 = 256;
pub(crate) const MAX_REFERENCE_BYTES: usize = 32 * 1024 * 1024;
const MAX_REFERENCE_PIXELS: u64 = 4_000_000;

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StyleRequest {
    pub document: PathBuf,
    pub revision: String,
    pub id: String,
    /// Local JPEG or PNG reference image.
    pub reference: PathBuf,
    #[serde(default = "default_strength")]
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    pub mask: Option<String>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StylePreviewRequest {
    pub document: PathBuf,
    pub revision: String,
    pub reference: PathBuf,
    #[serde(default = "default_strength")]
    #[schemars(range(min = 0, max = 1))]
    pub strength: f64,
    pub mask: Option<String>,
}

#[derive(Debug, JsonSchema, Serialize)]
pub struct StylePreviewResult {
    pub frame: quanta_core::Frame,
    pub preview: crate::PreviewArtifact,
    pub reference_sha256: String,
    pub model: String,
    pub model_revision: String,
}

pub fn preview_spec() -> RenderSpec {
    RenderSpec {
        long_edge: Some(quanta_render::STYLE_TILE_EDGE as u32),
        profile: OutputProfile::Srgb,
        ..RenderSpec::default()
    }
}

pub fn validate_preview(manifest: &Manifest, request: &StylePreviewRequest) -> Result<()> {
    let recipe = &manifest.revision(&request.revision)?.recipe;
    recipe.require_renderer()?;
    validate_strength_and_mask(manifest, request.strength, request.mask.as_deref())
}

fn default_strength() -> f64 {
    0.7
}

pub fn source_spec() -> RenderSpec {
    RenderSpec {
        profile: OutputProfile::Srgb,
        ..RenderSpec::default()
    }
}

pub fn validate_source(manifest: &Manifest, request: &StyleRequest) -> Result<()> {
    let recipe = &manifest.revision(&request.revision)?.recipe;
    validate_source_recipe(recipe)?;
    validate_strength_and_mask(manifest, request.strength, request.mask.as_deref())?;
    recipe.patch(&[edit(request, &["0".repeat(64)])])?;
    Ok(())
}

fn validate_strength_and_mask(
    manifest: &Manifest,
    strength: f64,
    mask: Option<&str>,
) -> Result<()> {
    if !(0.0..=1.0).contains(&strength) {
        return Err(
            Error::new("invalid_parameter", "Style strength must be in [0, 1]").field("strength"),
        );
    }
    if let Some(mask) = mask {
        manifest.mask(mask)?;
    }
    Ok(())
}

pub(crate) fn validate_source_recipe(recipe: &Recipe) -> Result<()> {
    recipe.require_renderer()?;
    let source = &recipe.source.interpretation;
    if source.domain != InputDomain::DisplayReferred {
        return Err(Error::new(
            "unsupported_operation",
            "Style requires a display-referred source",
        )
        .field("revision"));
    }
    if source.width > MAX_STYLE_EDGE || source.height > MAX_STYLE_EDGE {
        return Err(Error::new(
            "resource_limit",
            "Current style export supports source grids up to 1024 pixels per axis",
        )
        .field("revision")
        .detail("max_edge", MAX_STYLE_EDGE));
    }
    for node in &recipe.operations {
        let stage = quanta_core::operation_schema(&node.kind, node.version)?.stage;
        if stage >= Stage::Projection {
            return Err(Error::new(
                "unsupported_operation",
                "Choose the retained revision before geometry and output edits for style inference",
            )
            .field("revision")
            .node(&node.id));
        }
    }
    Ok(())
}

pub struct StyleReference {
    pub digest: String,
    /// Nonlinear sRGB in NHWC float32 order.
    pub data: Vec<f32>,
}

pub fn reference(bytes: &[u8]) -> Result<StyleReference> {
    if bytes.len() > MAX_REFERENCE_BYTES {
        return Err(Error::new(
            "source_size_limit",
            "Style reference exceeds the reference byte limit",
        )
        .field("reference")
        .detail("max_bytes", MAX_REFERENCE_BYTES as u64));
    }
    let decoded = quanta_io::decode_raster(bytes, None, None, MAX_REFERENCE_PIXELS)
        .map_err(|error| error.field("reference"))?;
    let digest = sha256(bytes);
    let (_, recipe) = crate::portable::initial_recipe(digest.clone(), &decoded.info, None)?;
    let revision = Revision::new(None, recipe);
    let spec = RenderSpec {
        width: Some(REFERENCE_EDGE),
        height: Some(REFERENCE_EDGE),
        profile: OutputProfile::Srgb,
        ..RenderSpec::default()
    };
    let rendered = quanta_render::render(
        &decoded,
        &revision.recipe,
        &revision.id,
        &spec,
        MaskResources {
            masks: &BTreeMap::new(),
            rasters: &BTreeMap::new(),
            recipes: &BTreeMap::new(),
        },
    )?;
    let mut data = Vec::with_capacity(rendered.pixels.len() * 3);
    for [red, green, blue, alpha] in rendered.pixels {
        data.extend(if alpha == 0.0 {
            [0.0; 3]
        } else {
            [red, green, blue].map(|value| value.clamp(0.0, 1.0))
        });
    }
    Ok(StyleReference { digest, data })
}

pub const PACK_ID: &str = "quanta-magenta-style-onnx";
pub const PACK_REVISION: &str = "1";
pub const PACK_MANIFEST: &str =
    include_str!("../../../packaging/model-packs/quanta-magenta-style-onnx/manifest.json");
pub const PREDICTION_GRAPH: &str = "style-prediction.onnx";
pub const TRANSFER_GRAPH: &str = "style-transfer.onnx";
pub const REFERENCE_INPUT: &str = "style_image";
pub const EMBEDDING: &str = "mobilenet_conv/Conv/BiasAdd";
pub const CONTENT_INPUT: &str = "content_image";
pub const TRANSFER_OUTPUT: &str = "transformer/expand/conv3/conv/Sigmoid";

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StyleReceipt {
    pub version: u32,
    pub model: String,
    pub model_revision: String,
    pub pack_manifest_sha256: String,
    pub runtime: String,
    pub preprocessing: String,
    pub source_fingerprint: String,
    pub input_revision: String,
    pub frame: String,
    pub upstream_key: String,
    pub reference_sha256: String,
    pub embedding_sha256: String,
    pub patches: Vec<String>,
    pub candidate: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StyleResult {
    pub document: PathBuf,
    pub revision: Revision,
    pub inference: StyleReceipt,
}

/// Materialize a complete style result on the native source grid before updating the document.
pub fn publish(
    manifest: &mut Manifest,
    request: &StyleRequest,
    frame: &quanta_core::Frame,
    reference_digest: String,
    embedding_digest: String,
    linear_rgb: Vec<[f32; 3]>,
    runtime: String,
) -> Result<StyleResult> {
    use quanta_core::{
        CanvasGeometry, RepairPatch, digest_json, repair_input_key, style_patch_regions,
    };
    use quanta_store::InferenceRecord;

    validate_source(manifest, request)?;
    let base = manifest.revision(&request.revision)?;
    let source = &base.recipe.source.interpretation;
    let (width, height) = (source.width, source.height);
    let geometry = CanvasGeometry::oriented(width, height, source.orientation)?;
    let (view_width, view_height) = (geometry.width, geometry.height);
    if frame.revision != request.revision
        || frame.source_fingerprint != base.recipe.source.fingerprint()
        || (
            frame.width,
            frame.height,
            frame.full_width,
            frame.full_height,
        ) != (view_width, view_height, view_width, view_height)
        || frame.source_to_frame != Some(geometry.source_to_canvas.0)
    {
        return Err(Error::new(
            "frame_mismatch",
            "Style output must cover the native developed source grid",
        )
        .field("frame"));
    }
    let length = (width * height) as usize;
    let is_digest = |digest: &str| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    if linear_rgb.len() != length
        || !is_digest(&reference_digest)
        || !is_digest(&embedding_digest)
        || runtime.is_empty()
        || runtime.len() > 128
    {
        return Err(Error::new(
            "invalid_artifact",
            "Style result or its inference provenance is incomplete",
        ));
    }
    let input_key = repair_input_key(&base.recipe, None)?;
    let mut candidate = manifest.clone();
    let mut patch_digests = Vec::new();
    for region in style_patch_regions(width, height)? {
        let oriented = |x, y| {
            let [u, v] = geometry
                .source_to_canvas
                .point([f64::from(x) + 0.5, f64::from(y) + 0.5]);
            (
                linear_rgb[v as usize * view_width as usize + u as usize],
                1.0,
            )
        };
        let samples = (region.y..region.y + region.height)
            .flat_map(|y| (region.x..region.x + region.width).map(move |x| oriented(x, y)));
        let bytes = RepairPatch::encode(region, &input_key, samples)?;
        patch_digests.push(candidate.retain_repair_patch(bytes)?);
    }
    crate::portable::record_frame(&mut candidate, frame, &source_spec())?;
    let (revision, _) = candidate.apply_checked_with(
        &request.revision,
        &[edit(request, &patch_digests)],
        crate::portable::check_candidate,
    )?;
    let inference = StyleReceipt {
        version: 1,
        model: PACK_ID.into(),
        model_revision: PACK_REVISION.into(),
        pack_manifest_sha256: sha256(PACK_MANIFEST.as_bytes()),
        runtime,
        preprocessing: "quanta-reference-style-384-overlap-v1".into(),
        source_fingerprint: frame.source_fingerprint.clone(),
        input_revision: request.revision.clone(),
        frame: frame.id.clone(),
        upstream_key: input_key,
        reference_sha256: reference_digest,
        embedding_sha256: embedding_digest,
        patches: patch_digests,
        candidate: revision.id.clone(),
    };
    candidate.inferences.insert(
        format!("style-receipt:{}", digest_json(&inference)),
        InferenceRecord {
            request_digest: digest_json(&(
                "reference-style-v1",
                &request.revision,
                &request.id,
                &request.mask,
                request.strength,
                &inference.reference_sha256,
            )),
            mask_ids: request.mask.iter().cloned().collect(),
            metadata: crate::portable::to_json(&inference)?,
        },
    );
    *manifest = candidate;
    Ok(StyleResult {
        document: request.document.clone(),
        revision,
        inference,
    })
}

fn edit(request: &StyleRequest, patches: &[String]) -> quanta_core::Edit {
    quanta_core::Edit::Insert {
        node: quanta_core::Node {
            id: request.id.clone(),
            kind: "reference_style".into(),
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
