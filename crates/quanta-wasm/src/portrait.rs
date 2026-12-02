use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Error, Frame, QResult, sha256};
use quanta_ml::{
    SegmentPrompt,
    portrait::{
        PORTRAIT_MODEL_ID, PortraitCrop, PortraitInputs, PortraitLandmarks, portrait_coverage,
        portrait_crops, portrait_detail_input, portrait_has_support, portrait_inputs,
        portrait_pack_manifest,
    },
    segment_rgb8,
};
use quanta_render::{OutputProfile, RenderSpec};
use quanta_service::{Command, SegmentRequest, SegmentResult};
use quanta_store::{InferenceRecord, Manifest};
use wasm_bindgen::prelude::*;

use crate::{
    Request, ViewerRenderer,
    author::{BrowserReply, encode_rasters_reply, parse_request, publication, read_project},
    js_error,
};

#[wasm_bindgen]
pub struct BrowserPortraitInput {
    previous_result: String,
    pending: Option<PendingPortrait>,
}

struct PendingPortrait {
    document: PathBuf,
    prompt: SegmentPrompt,
    frame: Frame,
    rgb8: Vec<u8>,
    pixel_digest: String,
    inputs: PortraitInputs,
    crops: Vec<PortraitCrop>,
    landmarks: Vec<PortraitLandmarks>,
}

#[wasm_bindgen]
impl BrowserPortraitInput {
    #[wasm_bindgen(getter, js_name = previousResult)]
    pub fn previous_result(&self) -> String {
        self.previous_result.clone()
    }

    #[wasm_bindgen(js_name = takeSegmenter)]
    pub fn take_segmenter(&mut self) -> Vec<f32> {
        self.pending
            .as_mut()
            .map(|pending| std::mem::take(&mut pending.inputs.segmenter))
            .unwrap_or_default()
    }

    #[wasm_bindgen(js_name = takePerson)]
    pub fn take_person(&mut self) -> Vec<f32> {
        self.pending
            .as_mut()
            .map(|pending| std::mem::take(&mut pending.inputs.person))
            .unwrap_or_default()
    }

    #[wasm_bindgen(js_name = takeDetector)]
    pub fn take_detector(&mut self) -> Vec<f32> {
        self.pending
            .as_mut()
            .map(|pending| std::mem::take(&mut pending.inputs.detector))
            .unwrap_or_default()
    }

    #[wasm_bindgen(js_name = detailDetector)]
    pub fn detail_detector(&self, logits: Vec<f32>) -> Result<Vec<f32>, JsError> {
        let pending = self
            .pending
            .as_ref()
            .ok_or_else(|| js_error(invalid_session()))?;
        if !pending.crops.is_empty() || !portrait_has_support(&logits).map_err(js_error)? {
            return Ok(Vec::new());
        }
        portrait_detail_input(
            pending.frame.width,
            pending.frame.height,
            &pending.rgb8,
            pending.prompt.positive_points[0],
        )
        .map_err(js_error)
    }

    #[wasm_bindgen(js_name = prepareCrops)]
    pub fn prepare_crops(
        &mut self,
        regressors: Vec<f32>,
        scores: Vec<f32>,
        detail: bool,
    ) -> Result<usize, JsError> {
        let pending = self
            .pending
            .as_mut()
            .ok_or_else(|| js_error(invalid_session()))?;
        pending.crops = portrait_crops(
            pending.frame.width,
            pending.frame.height,
            &pending.rgb8,
            &regressors,
            &scores,
            detail.then_some(pending.prompt.positive_points[0]),
        )
        .map_err(js_error)?;
        pending.landmarks.clear();
        Ok(pending.crops.len())
    }

    #[wasm_bindgen(js_name = takeCrop)]
    pub fn take_crop(&mut self, index: usize) -> Result<Vec<f32>, JsError> {
        let crop = self
            .pending
            .as_mut()
            .and_then(|pending| pending.crops.get_mut(index))
            .ok_or_else(|| js_error(invalid_session()))?;
        Ok(std::mem::take(&mut crop.pixels))
    }

    #[wasm_bindgen(js_name = recordLandmarks)]
    pub fn record_landmarks(
        &mut self,
        index: usize,
        coordinates: Vec<f32>,
        presence_logit: f32,
    ) -> Result<(), JsError> {
        let pending = self
            .pending
            .as_mut()
            .ok_or_else(|| js_error(invalid_session()))?;
        let crop = pending
            .crops
            .get(index)
            .ok_or_else(|| js_error(invalid_session()))?;
        if pending.landmarks.len() != index {
            return Err(js_error(invalid_session()));
        }
        pending.landmarks.push(PortraitLandmarks {
            roi: crop.roi,
            coordinates,
            presence_logit,
        });
        Ok(())
    }

    #[wasm_bindgen(js_name = publish)]
    pub fn commit_portrait(
        &mut self,
        root: &str,
        objects: &str,
        logits: Vec<f32>,
        alphas: Vec<f32>,
    ) -> Result<BrowserReply, JsError> {
        let pending = self
            .pending
            .take()
            .ok_or_else(|| js_error(invalid_session()))?;
        pending
            .publish(root, objects, logits, alphas)
            .map_err(js_error)
    }
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserPortraitInput)]
    pub fn browser_portrait_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<BrowserPortraitInput, JsError> {
        self.prepare_portrait(request_json, root, objects)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn prepare_portrait(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<BrowserPortraitInput> {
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
        if prompt.model != PORTRAIT_MODEL_ID {
            return Err(invalid_session());
        }
        prompt.normalize()?;
        let (manifest, _) = read_project(root, objects)?;
        if let Some(result) = retained_result(&manifest, &document, &prompt)? {
            return Ok(BrowserPortraitInput {
                previous_result: serde_json::to_string(&result)
                    .map_err(|error| Error::new("invalid_metadata", error.to_string()))?,
                pending: None,
            });
        }
        manifest.revision(&prompt.revision)?;
        let frame = manifest.frame(&prompt.frame)?.clone();
        let settings = read_frame_settings(&manifest, &prompt)?;
        prompt.validate_frame(&frame, &settings)?;
        prompt.validate_portrait(&frame)?;
        let reserve = portrait_pack_manifest().limits.working_set_bytes
            + 11 * u64::from(frame.width) * u64::from(frame.height);
        let rendered = self.render_image_with_reserve(
            Request {
                revision: prompt.revision.clone(),
                settings,
            },
            None,
            reserve,
            false,
        )?;
        if frame != rendered.frame || rendered.settings.profile != OutputProfile::Srgb {
            return Err(frame_error(&prompt));
        }
        let rgb8 = segment_rgb8(&rendered.pixels);
        drop(rendered.pixels);
        let inputs = portrait_inputs(frame.width, frame.height, &rgb8)?;
        Ok(BrowserPortraitInput {
            previous_result: String::new(),
            pending: Some(PendingPortrait {
                document,
                prompt,
                frame,
                rgb8,
                pixel_digest: rendered.pixel_digest,
                inputs,
                crops: Vec::new(),
                landmarks: Vec::new(),
            }),
        })
    }
}

impl PendingPortrait {
    fn publish(
        self,
        root: &str,
        objects: &str,
        logits: Vec<f32>,
        alphas: Vec<f32>,
    ) -> QResult<BrowserReply> {
        let (mut manifest, generation) = read_project(root, objects)?;
        if let Some(result) = retained_result(&manifest, &self.document, &self.prompt)? {
            return encode_rasters_reply(result, None, BTreeMap::new());
        }
        if manifest.frame(&self.prompt.frame)? != &self.frame
            || self.landmarks.len() != self.crops.len()
        {
            return Err(frame_error(&self.prompt));
        }
        let inference = portrait_coverage(
            self.frame.width,
            self.frame.height,
            &logits,
            &alphas,
            &self.landmarks,
            self.prompt.positive_points[0],
        )?;
        let (masks, metadata) = self.prompt.materialize_portrait(
            &self.frame,
            &self.pixel_digest,
            &self.rgb8,
            inference,
            "onnxruntime-web-wasm",
        )?;
        let mut rasters = BTreeMap::new();
        let mut mask_ids = Vec::with_capacity(masks.len());
        for (mask, bytes) in masks {
            if let Some(existing) = manifest.masks.get(&mask.id)
                && existing != &mask
            {
                return Err(Error::new(
                    "invalid_mask",
                    "Raster identity conflicts with an existing mask",
                )
                .detail("mask_id", mask.id));
            }
            if !mask_ids.contains(&mask.id) {
                mask_ids.push(mask.id.clone());
            }
            manifest.masks.entry(mask.id.clone()).or_insert(mask);
            rasters.entry(sha256(&bytes)).or_insert(bytes);
        }
        manifest.inferences.insert(
            self.prompt.idempotency_key.clone(),
            InferenceRecord {
                request_digest: self.prompt.digest(),
                mask_ids: mask_ids.clone(),
                metadata: metadata.clone(),
            },
        );
        let result = SegmentResult {
            document: self.document,
            revision: self.prompt.revision,
            frame: self.prompt.frame,
            mask_ids,
            metadata,
        };
        encode_rasters_reply(result, Some(publication(&manifest, generation)?), rasters)
    }
}

fn retained_result(
    manifest: &Manifest,
    document: &std::path::Path,
    prompt: &SegmentPrompt,
) -> QResult<Option<SegmentResult>> {
    let Some(record) = manifest.inferences.get(&prompt.idempotency_key) else {
        return Ok(None);
    };
    if record.request_digest != prompt.digest() {
        return Err(Error::new(
            "idempotency_conflict",
            "The idempotency key already identifies a different segmentation request",
        )
        .field("idempotency_key")
        .detail("idempotency_key", prompt.idempotency_key.as_str()));
    }
    Ok(Some(SegmentResult {
        document: document.to_path_buf(),
        revision: prompt.revision.clone(),
        frame: prompt.frame.clone(),
        mask_ids: record.mask_ids.clone(),
        metadata: record.metadata.clone(),
    }))
}

fn read_frame_settings(manifest: &Manifest, prompt: &SegmentPrompt) -> QResult<RenderSpec> {
    manifest
        .frame_settings
        .get(&prompt.frame)
        .cloned()
        .ok_or_else(|| frame_error(prompt))
        .and_then(|settings| serde_json::from_value(settings).map_err(|_| frame_error(prompt)))
}

fn invalid_session() -> Error {
    Error::new("inference_failed", "Invalid portrait inference state")
}

fn frame_error(prompt: &SegmentPrompt) -> Error {
    Error::new(
        "frame_mismatch",
        "The prompt frame cannot be reproduced by this renderer",
    )
    .field("frame")
    .detail("frame", prompt.frame.as_str())
}
