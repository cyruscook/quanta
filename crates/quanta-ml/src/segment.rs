use std::collections::BTreeMap;

use quanta_core::{Error, Frame, Mask, MaskKind, Result, digest_json, sha256};
use quanta_render::{OutputProfile, RenderSpec, create_mask, point_to_source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::portrait::{
    PORTRAIT_MODEL_ID, PortraitInference, portrait_model, portrait_pack_manifest,
    validate_portrait_frame,
};
use crate::{CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2, Inference, MODEL_ID};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentPrompt {
    pub revision: String,
    pub frame: String,
    pub model: String,
    pub idempotency_key: String,
    pub positive_points: Vec<[f64; 2]>,
    #[serde(default)]
    pub negative_points: Vec<[f64; 2]>,
    pub seed: Option<u64>,
}

impl SegmentPrompt {
    pub fn normalize(&mut self) -> Result<()> {
        if self.idempotency_key.is_empty() {
            return Err(
                Error::new("invalid_request", "An idempotency key is required")
                    .field("idempotency_key"),
            );
        }
        self.seed = Some(self.seed.unwrap_or_default());
        for coordinate in self
            .positive_points
            .iter_mut()
            .chain(&mut self.negative_points)
            .flatten()
        {
            if *coordinate == 0.0 {
                *coordinate = 0.0;
            }
        }
        Ok(())
    }

    pub fn digest(&self) -> String {
        digest_json(&(
            1_u32,
            &self.revision,
            &self.frame,
            &self.model,
            &self.positive_points,
            &self.negative_points,
            self.seed,
        ))
    }

    pub fn validate_points(&self, frame: &Frame) -> Result<()> {
        if frame.id != self.frame || frame.revision != self.revision {
            return Err(Error::new(
                "frame_mismatch",
                "Prompt frame belongs to a different revision",
            )
            .field("frame")
            .detail("frame", self.frame.as_str())
            .detail("frame_revision", frame.revision.as_str())
            .detail("requested_revision", self.revision.as_str()));
        }
        if self.positive_points.is_empty() {
            return Err(
                Error::new("invalid_request", "At least one positive point is required")
                    .field("positive_points"),
            );
        }
        for (field, points) in [
            ("positive_points", &self.positive_points),
            ("negative_points", &self.negative_points),
        ] {
            for (index, point) in points.iter().enumerate() {
                point_to_source(frame, *point)
                    .map_err(|error| error.field(format!("{field}[{index}]")))?;
            }
        }
        Ok(())
    }

    pub fn validate_settings(&self, settings: &RenderSpec) -> Result<()> {
        if settings.profile != OutputProfile::Srgb
            || settings.overlay.is_some()
            || settings.coverage.is_some()
        {
            return Err(Error::new(
                "frame_mismatch",
                "Segmentation requires a developed sRGB frame with no mask visualization",
            )
            .field("frame")
            .detail("frame", self.frame.as_str()));
        }
        Ok(())
    }

    pub fn validate_frame(&self, frame: &Frame, settings: &RenderSpec) -> Result<()> {
        self.validate_points(frame)?;
        self.validate_settings(settings)
    }

    pub fn infer_cpu(&self, width: u32, height: u32, rgb8: &[u8]) -> Result<Inference> {
        match self.model.as_str() {
            CPU_MODEL_ID => CpuPoint::segment(
                width,
                height,
                rgb8,
                &self.positive_points,
                &self.negative_points,
                self.seed,
            ),
            CPU_V2_MODEL_ID => CpuPointV2::segment(
                width,
                height,
                rgb8,
                &self.positive_points,
                &self.negative_points,
                self.seed,
            ),
            MODEL_ID | PORTRAIT_MODEL_ID => Err(Error::new(
                "model_unavailable",
                "The requested segmentation model is not installed",
            )
            .field("model")
            .detail("model", self.model.as_str())
            .retryable(true)),
            _ => Err(
                Error::new("unsupported_model", "Unknown segmentation model")
                    .field("model")
                    .detail("model", self.model.as_str()),
            ),
        }
    }

    pub fn validate_portrait(&self, frame: &Frame) -> Result<()> {
        validate_portrait_frame(frame.width, frame.height)?;
        if self.positive_points.len() != 1 {
            return Err(Error::new(
                "invalid_request",
                "Portrait selection requires one face point",
            )
            .field("positive_points"));
        }
        if !self.negative_points.is_empty() {
            return Err(Error::new(
                "invalid_request",
                "Portrait selection uses a single face point",
            )
            .field("negative_points"));
        }
        Ok(())
    }

    pub fn materialize_portrait(
        &self,
        frame: &Frame,
        input_pixel_digest: &str,
        rgb8: &[u8],
        inference: PortraitInference,
        provider: &str,
    ) -> Result<(Vec<(Mask, Vec<u8>)>, Value)> {
        self.validate_portrait(frame)?;
        let mut masks = Vec::with_capacity(inference.masks.len());
        let mut names = BTreeMap::new();
        let mut rasters = BTreeMap::new();
        for coverage in inference.masks {
            let (mask, digest) = raster_mask(frame, &coverage.bytes)?;
            names.insert(coverage.name, mask.id.clone());
            rasters.insert(coverage.name, digest);
            masks.push((mask, coverage.bytes));
        }
        let pack = portrait_pack_manifest();
        let metadata = json!({
            "model": portrait_model(),
            "model_pack_digest": pack.digest(),
            "graph_digests": pack.assets.iter().map(|asset| (&asset.name, &asset.sha256)).collect::<BTreeMap<_, _>>(),
            "runtime": {"provider": provider, "version": "1.23.2", "threads": 1},
            "source_revision": self.revision,
            "source_frame": self.frame,
            "input_pixel_digest": input_pixel_digest,
            "input_rgb8_digest": sha256(rgb8),
            "input_preprocessing_version": 1,
            "idempotency_key": self.idempotency_key,
            "request_digest": self.digest(),
            "raster_format": "coverage-u8",
            "named_masks": names,
            "raster_digests": rasters,
            "faces": inference.faces,
            "person_detected": inference.person_detected,
            "selected_face": inference.selected_face,
            "prompt": {"positive_points": self.positive_points, "negative_points": self.negative_points},
            "seed": self.seed,
            "mapping": frame_mapping(frame),
        });
        Ok((masks, metadata))
    }

    pub fn materialize(
        &self,
        frame: &Frame,
        input_pixel_digest: &str,
        rgb8: &[u8],
        inference: &Inference,
    ) -> Result<(Mask, Value)> {
        let (mask, raster_digest) = raster_mask(frame, &inference.coverage)?;
        let metadata = json!({
            "model": inference.model,
            "idempotency_key": self.idempotency_key,
            "source_revision": self.revision,
            "source_frame": self.frame,
            "input_pixel_digest": input_pixel_digest,
            "input_rgb8_digest": sha256(rgb8),
            "input_preprocessing_version": 1,
            "request_digest": self.digest(),
            "raster_digest": raster_digest,
            "raster_format": "coverage-u8",
            "prompt": {
                "positive_points": self.positive_points,
                "negative_points": self.negative_points,
            },
            "settings": inference.settings,
            "preprocessing": {
                "engine": {
                    "input": "srgb-rgb8",
                    "alpha": "composite-over-white",
                    "quantization": "nearest-u8",
                },
                "worker": inference.preprocessing,
            },
            "seed": self.seed,
            "mapping": frame_mapping(frame),
        });
        Ok((mask, metadata))
    }
}

fn raster_mask(frame: &Frame, coverage: &[u8]) -> Result<(Mask, String)> {
    if (frame.width as usize).checked_mul(frame.height as usize) != Some(coverage.len()) {
        return Err(Error::new(
            "inference_failed",
            "Invalid segmentation coverage buffer length",
        ));
    }
    let digest = sha256(coverage);
    let mask = create_mask(
        frame,
        MaskKind::Raster {
            digest: digest.clone(),
            width: frame.width,
            height: frame.height,
        },
    )?;
    Ok((mask, digest))
}

fn frame_mapping(frame: &Frame) -> Value {
    if let Some(map) = &frame.geometry {
        json!({"geometry": map, "raster_width": frame.width, "raster_height": frame.height})
    } else {
        json!({"source_to_frame": frame.source_to_frame, "raster_width": frame.width, "raster_height": frame.height})
    }
}

pub fn segment_rgb8(pixels: &[[f32; 4]]) -> Vec<u8> {
    pixels
        .iter()
        .flat_map(|pixel| {
            let alpha = pixel[3].clamp(0.0, 1.0);
            std::array::from_fn::<_, 3, _>(|channel| {
                let value = pixel[channel].clamp(0.0, 1.0) * alpha + (1.0 - alpha);
                (value * 255.0).round() as u8
            })
        })
        .collect()
}
