use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::STANDARD};
use quanta_core::{ADAPTIVE_GRADE_LUT_BYTES, Error, Frame, QResult, sha256};
use quanta_io::ExportOptions;
use quanta_ml::{SegmentPrompt, segment_rgb8};
use quanta_render::{OutputProfile, PIXEL_FORMAT, RenderSpec, write_packed_pixels};
use quanta_service::grade::{self, GradeRequest};
use quanta_service::{
    ApplyRequest, Command, DescribeRequest, DiscoverRequest, MaskRequest, MaskResult, OpenRequest,
    RenderRequest, RenderTarget, SaveRequest, SegmentRequest, SegmentResult, SourceMode, portable,
};
use quanta_store::{
    InferenceRecord, Manifest,
    portable::{prepare_publication, read_publication},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

use crate::{
    MAX_MANIFEST_BYTES, MAX_SOURCE_BYTES, Request, ViewerRenderer, js_error, memory_limit,
    parse_json,
};

const MAX_BINARY_CATALOG_BYTES: usize = 80 * 1024 * 1024;
const MAX_DEPTH_CATALOG_BYTES: usize = (64 * 1024 * 1024_usize).div_ceil(3) * 4 + 1024 * 1024;
const MAX_REPAIR_CATALOG_BYTES: usize = (32 * 1024 * 1024_usize).div_ceil(3) * 4 + 1024 * 1024;

#[derive(Serialize)]
pub(super) struct Publication {
    root: String,
    objects: BTreeMap<String, String>,
    blobs: BTreeMap<String, u64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    grade_luts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    repair_patches: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    relative_depth_maps: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ProjectObjects {
    metadata: BTreeMap<String, String>,
    grade_luts: BTreeMap<String, String>,
    #[serde(default)]
    repair_patches: BTreeMap<String, String>,
    #[serde(default)]
    relative_depth_maps: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Reply {
    result: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    publication: Option<Publication>,
    #[serde(skip_serializing_if = "Option::is_none")]
    coverage_digest: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    raster_files: BTreeMap<String, usize>,
}

#[wasm_bindgen]
pub struct BrowserReply {
    json: String,
    bytes: Vec<u8>,
    pixels: Vec<u8>,
    preview: Vec<u8>,
}

#[wasm_bindgen]
impl BrowserReply {
    #[wasm_bindgen(getter)]
    pub fn metadata(&self) -> String {
        self.json.clone()
    }

    #[wasm_bindgen(js_name = takeBytes)]
    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }

    #[wasm_bindgen(js_name = takePixels)]
    pub fn take_pixels(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pixels)
    }

    #[wasm_bindgen(js_name = takePreview)]
    pub fn take_preview(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.preview)
    }
}

pub(super) fn encode_reply(
    result: impl Serialize,
    publication: Option<Publication>,
    coverage: Option<(String, Vec<u8>)>,
) -> QResult<BrowserReply> {
    let (coverage_digest, bytes) = match coverage {
        Some((digest, bytes)) => (Some(digest), bytes),
        None => (None, Vec::new()),
    };
    reply_with_rasters(result, publication, coverage_digest, BTreeMap::new(), bytes)
}

pub(super) fn encode_preview_reply(
    result: impl Serialize,
    preview: Vec<u8>,
) -> QResult<BrowserReply> {
    let mut reply = encode_reply(result, None, None)?;
    reply.preview = preview;
    Ok(reply)
}

pub(super) fn encode_rasters_reply(
    result: impl Serialize,
    publication: Option<Publication>,
    rasters: BTreeMap<String, Vec<u8>>,
) -> QResult<BrowserReply> {
    let mut bytes = Vec::with_capacity(rasters.values().map(Vec::len).sum());
    let mut files = BTreeMap::new();
    for (digest, mut coverage) in rasters {
        files.insert(digest, coverage.len());
        bytes.append(&mut coverage);
    }
    reply_with_rasters(result, publication, None, files, bytes)
}

fn reply_with_rasters(
    result: impl Serialize,
    publication: Option<Publication>,
    coverage_digest: Option<String>,
    raster_files: BTreeMap<String, usize>,
    bytes: Vec<u8>,
) -> QResult<BrowserReply> {
    let json = serde_json::to_string(&Reply {
        result: serde_json::to_value(result).map_err(metadata_error)?,
        publication,
        coverage_digest,
        raster_files,
    })
    .map_err(metadata_error)?;
    if json.len() > 2 * MAX_MANIFEST_BYTES {
        return Err(memory_limit(
            "The authoring reply exceeds the browser metadata limit",
        ));
    }
    Ok(BrowserReply {
        json,
        bytes,
        pixels: Vec::new(),
        preview: Vec::new(),
    })
}

pub(super) fn parse_request<T: serde::de::DeserializeOwned>(
    command: Command,
    text: &str,
) -> QResult<T> {
    let body = parse_json::<Value>(text, "request")?;
    command.require_known_fields(&body)?;
    if body
        .get("linked_source")
        .is_some_and(|value| !value.is_null())
    {
        return Err(
            Error::new("invalid_request", "Choose linked sources in the viewer")
                .field("linked_source"),
        );
    }
    portable::parse_request(body)
}

fn metadata_error(error: impl ToString) -> Error {
    Error::new("invalid_manifest", error.to_string()).field("manifest")
}

pub(super) fn publication(manifest: &Manifest, generation: u64) -> QResult<Publication> {
    publication_with_patches(manifest, generation, &[])
}

fn publication_with_grade(
    manifest: &Manifest,
    generation: u64,
    grade: Option<&str>,
) -> QResult<Publication> {
    publication_with_artifacts(manifest, generation, grade, &[])
}

pub(super) fn publication_with_depth(
    manifest: &Manifest,
    generation: u64,
    digest: &str,
) -> QResult<Publication> {
    let mut result = publication(manifest, generation)?;
    let bytes = manifest
        .relative_depth_map(digest)
        .ok_or_else(|| metadata_error("Missing staged relative depth map"))?;
    result
        .relative_depth_maps
        .insert(digest.to_owned(), STANDARD.encode(bytes));
    Ok(result)
}

pub(super) fn publication_with_patches(
    manifest: &Manifest,
    generation: u64,
    patch_digests: &[String],
) -> QResult<Publication> {
    publication_with_artifacts(manifest, generation, None, patch_digests)
}

fn publication_with_artifacts(
    manifest: &Manifest,
    generation: u64,
    grade: Option<&str>,
    patch_digests: &[String],
) -> QResult<Publication> {
    let generation = generation
        .checked_add(1)
        .filter(|&generation| generation <= (1_u64 << 53) - 1)
        .ok_or_else(|| metadata_error("The generation exceeds the browser limit"))?;
    let prepared = prepare_publication(manifest, generation)?;
    let is_metadata = |digest: &String| {
        manifest.grade_lut(digest).is_none()
            && manifest.repair_patch(digest).is_none()
            && manifest.relative_depth_map(digest).is_none()
    };
    if prepared
        .objects
        .iter()
        .filter(|(digest, _)| is_metadata(digest))
        .map(|(_, bytes)| bytes.len())
        .sum::<usize>()
        > MAX_MANIFEST_BYTES
    {
        return Err(memory_limit(
            "The project exceeds the browser metadata limit",
        ));
    }
    let root = String::from_utf8(prepared.root).map_err(metadata_error)?;
    let objects = prepared
        .objects
        .into_iter()
        .filter(|(digest, _)| is_metadata(digest))
        .map(|(id, bytes)| Ok((id, String::from_utf8(bytes).map_err(metadata_error)?)))
        .collect::<QResult<_>>()?;
    let grade_luts = grade
        .map(|digest| {
            let bytes = manifest
                .grade_lut(digest)
                .ok_or_else(|| metadata_error("Missing staged grade LUT"))?;
            Ok::<_, Error>((digest.to_owned(), STANDARD.encode(bytes)))
        })
        .transpose()?
        .into_iter()
        .collect();
    let repair_patches = patch_digests
        .iter()
        .map(|digest| {
            let bytes = manifest
                .repair_patch(digest)
                .ok_or_else(|| metadata_error("Missing staged repair patch"))?;
            Ok((digest.clone(), STANDARD.encode(bytes)))
        })
        .collect::<QResult<_>>()?;
    Ok(Publication {
        root,
        objects,
        blobs: prepared.blobs,
        grade_luts,
        repair_patches,
        relative_depth_maps: BTreeMap::new(),
    })
}

pub(super) fn read_project(root: &str, objects: &str) -> QResult<(Manifest, u64)> {
    if root.len() > 4096
        || objects.len()
            > 2 * MAX_MANIFEST_BYTES
                + MAX_BINARY_CATALOG_BYTES
                + MAX_REPAIR_CATALOG_BYTES
                + MAX_DEPTH_CATALOG_BYTES
    {
        return Err(memory_limit(
            "The project exceeds the browser metadata limit",
        ));
    }
    let objects: ProjectObjects = serde_json::from_str(objects).map_err(metadata_error)?;
    if objects.metadata.values().map(String::len).sum::<usize>() > MAX_MANIFEST_BYTES
        || objects.grade_luts.values().map(String::len).sum::<usize>() > MAX_BINARY_CATALOG_BYTES
        || objects
            .repair_patches
            .values()
            .map(String::len)
            .sum::<usize>()
            > MAX_REPAIR_CATALOG_BYTES
        || objects
            .relative_depth_maps
            .values()
            .map(String::len)
            .sum::<usize>()
            > MAX_DEPTH_CATALOG_BYTES
    {
        return Err(memory_limit(
            "The project exceeds the browser metadata limit",
        ));
    }
    read_publication(root.as_bytes(), |id, limit| {
        if let Some(raw) = objects.grade_luts.get(id) {
            if raw.len() != ADAPTIVE_GRADE_LUT_BYTES.div_ceil(3) * 4 {
                return Err(metadata_error("A portable grade LUT has an invalid length"));
            }
            return STANDARD.decode(raw).map_err(metadata_error);
        }
        if let Some(raw) = objects.repair_patches.get(id) {
            if raw.len() != (limit as usize).div_ceil(3) * 4 {
                return Err(metadata_error(
                    "A portable repair patch has an invalid length",
                ));
            }
            return STANDARD.decode(raw).map_err(metadata_error);
        }
        if let Some(raw) = objects.relative_depth_maps.get(id) {
            if raw.len() != (limit as usize).div_ceil(3) * 4 {
                return Err(metadata_error(
                    "A portable relative depth map has an invalid length",
                ));
            }
            return STANDARD.decode(raw).map_err(metadata_error);
        }
        let object = objects
            .metadata
            .get(id)
            .ok_or_else(|| metadata_error(format!("Missing portable object {id}")))?;
        if object.len() as u64 > limit {
            return Err(memory_limit(
                "A portable object exceeds the browser metadata limit",
            ));
        }
        Ok(object.as_bytes().to_vec())
    })
}

#[wasm_bindgen(js_name = openBrowserProject)]
pub fn open_browser_project(
    project_id: &str,
    request_json: &str,
    source_bytes: &[u8],
) -> Result<BrowserReply, JsError> {
    open_project(project_id, request_json, source_bytes).map_err(js_error)
}

fn open_project(
    project_id: &str,
    request_json: &str,
    source_bytes: &[u8],
) -> QResult<BrowserReply> {
    let request: OpenRequest = parse_request(Command::Open, request_json)?;
    if request.source.is_none() || request.relink || request.source_mode != SourceMode::Managed {
        return Err(Error::new(
            "invalid_request",
            "Browser authoring requires an embedded original",
        )
        .field("source"));
    }
    if source_bytes.len() > MAX_SOURCE_BYTES {
        return Err(memory_limit("Encoded source exceeds the browser byte limit").field("source"));
    }
    let manifest = portable::create_project(
        project_id.to_owned(),
        source_bytes,
        request.plane,
        request.interpretation.as_deref(),
    )?;
    let publication = publication(&manifest, 0)?;
    let result = describe(
        manifest,
        DescribeRequest {
            document: request.document,
            revision: None,
            operation: None,
            version: None,
        },
    )?;
    encode_reply(result, Some(publication), None)
}

#[wasm_bindgen(js_name = browserProjectCommand)]
pub fn browser_project_command(
    command: &str,
    request_json: &str,
    root: &str,
    objects: &str,
) -> Result<BrowserReply, JsError> {
    project_command(command, request_json, root, objects).map_err(js_error)
}

fn project_command(
    command: &str,
    request_json: &str,
    root: &str,
    objects: &str,
) -> QResult<BrowserReply> {
    if command == "discover" && root.is_empty() {
        let request: DiscoverRequest = parse_request(Command::Discover, request_json)?;
        return encode_reply(portable::discover(None, request)?, None, None);
    }
    let (mut manifest, generation) = read_project(root, objects)?;
    let result = match command {
        "describe" => {
            let request: DescribeRequest = parse_request(Command::Describe, request_json)?;
            let result = describe(manifest, request)?;
            return encode_reply(result, None, None);
        }
        "discover" => {
            let request: DiscoverRequest = parse_request(Command::Discover, request_json)?;
            return encode_reply(portable::discover(Some(&manifest), request)?, None, None);
        }
        "mask" => {
            let request: MaskRequest = parse_request(Command::Mask, request_json)?;
            let mask = portable::retain_mask(&mut manifest, &request.frame, request.geometry)?;
            serde_json::to_value(MaskResult {
                document: request.document,
                mask,
            })
        }
        "apply" => serde_json::to_value(portable::apply(
            &mut manifest,
            parse_request::<ApplyRequest>(Command::Apply, request_json)?,
        )?),
        "save" => serde_json::to_value(portable::save(
            &mut manifest,
            parse_request::<SaveRequest>(Command::Save, request_json)?,
        )?),
        _ => {
            return Err(
                Error::new("unsupported_command", "This browser command is unavailable")
                    .field("command"),
            );
        }
    }
    .map_err(metadata_error)?;
    encode_reply(result, Some(publication(&manifest, generation)?), None)
}

fn describe(
    manifest: Manifest,
    request: DescribeRequest,
) -> QResult<quanta_service::DescribeResult> {
    let model = serde_json::to_value(quanta_ml::CpuPointV2::model()).map_err(metadata_error)?;
    portable::describe(
        manifest,
        request,
        vec![serde_json::from_value(model).map_err(metadata_error)?],
        None,
        serde_json::from_str(&crate::renderer_capabilities()).map_err(metadata_error)?,
    )
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserRenderCommand)]
    pub fn browser_render_command(
        &mut self,
        command: &str,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<BrowserReply, JsError> {
        self.authoring_render(command, request_json, root, objects)
            .map_err(js_error)
    }
}

fn render_targets(request: &RenderRequest) -> QResult<(bool, bool)> {
    let profiled = request.settings.profile != OutputProfile::Working;
    let Some(targets) = &request.targets else {
        return Ok((true, profiled));
    };
    if targets.is_empty()
        || targets.len() > 3
        || targets
            .iter()
            .enumerate()
            .any(|(index, target)| targets[..index].contains(target))
    {
        return Err(Error::new(
            "invalid_request",
            "Choose one to three distinct render targets",
        )
        .field("targets"));
    }
    let want_preview = targets.contains(&RenderTarget::Preview);
    if want_preview && !profiled {
        return Err(
            Error::new("invalid_request", "Preview requires an output profile").field("profile"),
        );
    }
    Ok((targets.contains(&RenderTarget::Pixels), want_preview))
}

impl ViewerRenderer {
    fn authoring_render(
        &mut self,
        command: &str,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<BrowserReply> {
        let (mut manifest, generation) = read_project(root, objects)?;
        match command {
            "render" => {
                let request: RenderRequest = parse_request(Command::Render, request_json)?;
                let (want_pixels, want_preview) = render_targets(&request)?;
                let artifact_reserve = 64 * 1024 * 1024 * u64::from(want_pixels)
                    + 96 * 1024 * 1024 * u64::from(want_preview);
                let rendered = self.render_image_with_reserve(
                    Request {
                        revision: request.revision,
                        settings: request.settings.clone(),
                    },
                    None,
                    artifact_reserve,
                    false,
                )?;
                let was_retained = manifest.frames.contains_key(&rendered.frame.id)
                    && manifest.frame_settings.contains_key(&rendered.frame.id);
                portable::record_frame(&mut manifest, &rendered.frame, &request.settings)?;
                let mut result = json!({
                    "document": request.document,
                    "revision": rendered.frame.revision,
                    "frame": rendered.frame,
                    "settings": rendered.settings,
                    "pixel_digest": rendered.pixel_digest,
                    "preview": null,
                });
                let publication = (!was_retained)
                    .then(|| publication(&manifest, generation))
                    .transpose()?;
                let mut pixels = Vec::new();
                let cache = request.document.join("cache");
                if want_pixels {
                    pixels.reserve_exact(rendered.pixels.len() * 16);
                    write_packed_pixels(&rendered.pixels, &mut pixels)
                        .map_err(|error| Error::new("render_error", error.to_string()))?;
                    result["pixels"] = json!({
                        "path": cache.join(format!("{}.{PIXEL_FORMAT}", rendered.pixel_digest)),
                        "digest": rendered.pixel_digest, "format": PIXEL_FORMAT,
                    });
                }
                let mut preview = Vec::new();
                if want_preview {
                    let mut rgba = rendered.pixels;
                    if request.settings.profile == OutputProfile::LinearSrgb {
                        for pixel in &mut rgba {
                            for value in &mut pixel[..3] {
                                *value = if *value <= 0.003_130_8 {
                                    *value * 12.92
                                } else {
                                    1.055 * value.powf(1.0 / 2.4) - 0.055
                                };
                            }
                        }
                    }
                    let (width, height) = (rendered.frame.width, rendered.frame.height);
                    preview = quanta_io::encode(width, height, &rgba, &ExportOptions::default())?;
                    let digest = sha256(&preview);
                    result["preview"] = json!({
                        "path": cache.join(format!("{digest}.png")), "digest": digest,
                        "mime_type": "image/png", "width": width, "height": height,
                        "profile": "srgb-v1", "frame": rendered.frame.id,
                    });
                }
                let mut reply = encode_reply(result, publication, None)?;
                reply.pixels = pixels;
                reply.preview = preview;
                Ok(reply)
            }
            "segment" => self.authoring_segment(&mut manifest, generation, request_json),
            _ => Err(
                Error::new("unsupported_command", "This browser command is unavailable")
                    .field("command"),
            ),
        }
    }

    fn authoring_segment(
        &mut self,
        manifest: &mut Manifest,
        generation: u64,
        request_json: &str,
    ) -> QResult<BrowserReply> {
        let request: SegmentRequest = parse_request(Command::Segment, request_json)?;
        let document = request.document;
        let mut prompt = SegmentPrompt {
            revision: request.revision,
            frame: request.frame,
            model: request.model,
            idempotency_key: request.idempotency_key,
            positive_points: request.positive_points,
            negative_points: request.negative_points,
            seed: request.seed,
        };
        prompt.normalize()?;
        let request_digest = prompt.digest();
        if let Some(record) = manifest.inferences.get(&prompt.idempotency_key) {
            if record.request_digest != request_digest {
                return Err(Error::new(
                    "idempotency_conflict",
                    "The idempotency key already identifies a different segmentation request",
                )
                .field("idempotency_key")
                .detail("idempotency_key", prompt.idempotency_key));
            }
            return encode_reply(
                SegmentResult {
                    document,
                    revision: prompt.revision,
                    frame: prompt.frame,
                    mask_ids: record.mask_ids.clone(),
                    metadata: record.metadata.clone(),
                },
                None,
                None,
            );
        }
        manifest.revision(&prompt.revision)?;
        let frame = manifest.frame(&prompt.frame)?.clone();
        let frame_error = || {
            Error::new(
                "frame_mismatch",
                "The prompt frame cannot be reproduced by this renderer",
            )
            .field("frame")
            .detail("frame", prompt.frame.as_str())
        };
        let settings: RenderSpec = manifest
            .frame_settings
            .get(&prompt.frame)
            .cloned()
            .ok_or_else(frame_error)
            .and_then(|settings| serde_json::from_value(settings).map_err(|_| frame_error()))?;
        prompt.validate_frame(&frame, &settings)?;
        if prompt.model != quanta_ml::CPU_V2_MODEL_ID {
            return Err(Error::new(
                "model_unavailable",
                "The browser does not install this model",
            )
            .field("model")
            .detail("model", prompt.model)
            .retryable(true));
        }
        let segment_scratch =
            256 * 1024 * 1024 + 16 * u64::from(frame.width) * u64::from(frame.height);
        let rendered = self.render_image_with_reserve(
            Request {
                revision: prompt.revision.clone(),
                settings,
            },
            None,
            segment_scratch,
            false,
        )?;
        if rendered.frame != frame || rendered.settings.profile != OutputProfile::Srgb {
            return Err(frame_error());
        }
        let rgb8 = segment_rgb8(&rendered.pixels);
        let input_pixel_digest = rendered.pixel_digest;
        drop(rendered.pixels);
        let inference = prompt.infer_cpu(frame.width, frame.height, &rgb8)?;
        let (mask, metadata) =
            prompt.materialize(&frame, &input_pixel_digest, &rgb8, &inference)?;
        let mask_ids = vec![mask.id.clone()];
        if let Some(existing) = manifest.masks.get(&mask.id)
            && existing != &mask
        {
            return Err(Error::new(
                "invalid_mask",
                "Raster identity conflicts with an existing mask",
            )
            .detail("mask_id", mask.id));
        }
        manifest.masks.entry(mask.id.clone()).or_insert(mask);
        manifest.inferences.insert(
            prompt.idempotency_key,
            InferenceRecord {
                request_digest,
                mask_ids: mask_ids.clone(),
                metadata: metadata.clone(),
            },
        );
        let coverage = inference.coverage;
        encode_reply(
            SegmentResult {
                document,
                revision: prompt.revision,
                frame: prompt.frame,
                mask_ids,
                metadata,
            },
            Some(publication(manifest, generation)?),
            Some((sha256(&coverage), coverage)),
        )
    }
}

#[derive(Serialize, Deserialize)]
struct GradeObservation {
    frame: Frame,
    input_digest: String,
}

#[wasm_bindgen]
pub struct BrowserGradeInput {
    observation: String,
    previous_result: String,
    tensor: Vec<f32>,
}

#[wasm_bindgen]
impl BrowserGradeInput {
    #[wasm_bindgen(getter)]
    pub fn observation(&self) -> String {
        self.observation.clone()
    }

    #[wasm_bindgen(getter, js_name = previousResult)]
    pub fn previous_result(&self) -> String {
        self.previous_result.clone()
    }

    #[wasm_bindgen(js_name = takeTensor)]
    pub fn take_tensor(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.tensor)
    }
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserGradeInput)]
    pub fn browser_grade_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<BrowserGradeInput, JsError> {
        self.prepare_grade(request_json, root, objects)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn prepare_grade(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<BrowserGradeInput> {
        let request: GradeRequest = parse_request(Command::Grade, request_json)?;
        let (manifest, _) = read_project(root, objects)?;
        if let Some(result) = grade::existing_result(&manifest, &request)? {
            return Ok(BrowserGradeInput {
                observation: String::new(),
                previous_result: serde_json::to_string(&result).map_err(metadata_error)?,
                tensor: Vec::new(),
            });
        }
        grade::validate_request(&manifest, &request)?;
        drop(manifest);
        let rendered = self.render_image_with_reserve(
            Request {
                revision: request.revision,
                settings: grade::thumbnail_spec(),
            },
            None,
            128 * 1024 * 1024,
            false,
        )?;
        let thumbnail = grade::thumbnail(&rendered.frame, &rendered.pixels)?;
        Ok(BrowserGradeInput {
            observation: serde_json::to_string(&GradeObservation {
                frame: rendered.frame,
                input_digest: thumbnail.digest,
            })
            .map_err(metadata_error)?,
            previous_result: String::new(),
            tensor: thumbnail.data,
        })
    }
}

#[wasm_bindgen(js_name = publishBrowserGrade)]
pub fn publish_browser_grade(
    request_json: &str,
    root: &str,
    objects: &str,
    observation_json: &str,
    lut_bytes: Vec<u8>,
    runtime: &str,
) -> Result<BrowserReply, JsError> {
    publish_grade(
        request_json,
        root,
        objects,
        observation_json,
        lut_bytes,
        runtime,
    )
    .map_err(js_error)
}

fn publish_grade(
    request_json: &str,
    root: &str,
    objects: &str,
    observation_json: &str,
    lut_bytes: Vec<u8>,
    runtime: &str,
) -> QResult<BrowserReply> {
    let request: GradeRequest = parse_request(Command::Grade, request_json)?;
    let (mut manifest, generation) = read_project(root, objects)?;
    let GradeObservation {
        frame,
        input_digest,
    } = parse_json(observation_json, "frame")?;
    let result = grade::publish(
        &mut manifest,
        &request,
        &frame,
        input_digest,
        lut_bytes,
        runtime.to_owned(),
    )?;
    let publication =
        publication_with_grade(&manifest, generation, Some(&result.inference.lut_sha256))?;
    encode_reply(result, Some(publication), None)
}
