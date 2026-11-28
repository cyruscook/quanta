use quanta_core::{Error, MaskKind, Result, digest_json};
use quanta_ml::{
    CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2, Inference, MODEL_ID, Model, Worker,
};
use quanta_render::{OutputProfile, RenderSpec, create_mask, point_to_source};
use quanta_store::{InferenceRecord, Store};
use serde_json::json;

use crate::{RenderContext, SegmentRequest, SegmentResult, Service};

impl Service {
    pub fn segment(&self, mut request: SegmentRequest) -> Result<SegmentResult> {
        if request.idempotency_key.is_empty() {
            return Err(
                Error::new("invalid_request", "An idempotency key is required")
                    .field("idempotency_key"),
            );
        }
        request.seed = Some(request.seed.unwrap_or(0));
        for point in request
            .positive_points
            .iter_mut()
            .chain(&mut request.negative_points)
        {
            for coordinate in point {
                if *coordinate == 0.0 {
                    *coordinate = 0.0;
                }
            }
        }
        let request_digest = digest_json(&(
            1_u32,
            &request.revision,
            &request.frame,
            &request.model,
            &request.positive_points,
            &request.negative_points,
            request.seed,
        ));
        let store = Store::open(&request.document)?;
        let manifest = store.read()?;
        if let Some(record) = manifest.inferences.get(&request.idempotency_key) {
            return inference_result(&store, &request, &request_digest, record);
        }

        // Check the key again under the document lock. Hold the lock through inference
        // and commit the mask and key association together before the server replies.
        store.transact(|manifest| {
            if let Some(record) = manifest.inferences.get(&request.idempotency_key) {
                return inference_result(&store, &request, &request_digest, record);
            }
            manifest.revision(&request.revision)?;
            let frame = manifest.frame(&request.frame)?;
            if frame.revision != request.revision {
                return Err(Error::new(
                    "frame_mismatch",
                    "Prompt frame belongs to a different revision",
                )
                .field("frame")
                .detail("frame", request.frame.as_str())
                .detail("frame_revision", frame.revision.as_str())
                .detail("requested_revision", request.revision.as_str()));
            }
            if request.positive_points.is_empty() {
                return Err(Error::new(
                    "invalid_request",
                    "At least one positive point is required",
                )
                .field("positive_points"));
            }
            for (field, points) in [
                ("positive_points", &request.positive_points),
                ("negative_points", &request.negative_points),
            ] {
                for (index, point) in points.iter().enumerate() {
                    point_to_source(frame, *point)
                        .map_err(|error| error.field(format!("{field}[{index}]")))?;
                }
            }
            let settings: RenderSpec = manifest
                .frame_settings
                .get(&request.frame)
                .cloned()
                .ok_or_else(|| unreplayable_frame(&request.frame))
                .and_then(|settings| {
                    serde_json::from_value(settings).map_err(|_| unreplayable_frame(&request.frame))
                })?;
            if settings.profile != OutputProfile::Srgb
                || settings.overlay.is_some()
                || settings.coverage.is_some()
            {
                return Err(Error::new(
                    "frame_mismatch",
                    "Segmentation requires a developed sRGB frame with no mask visualization",
                )
                .field("frame")
                .detail("frame", request.frame.as_str()));
            }
            let predictor = Predictor::new(&request.model)?;
            let context =
                RenderContext::load(&store, manifest, &[&request.revision], &settings, None)?;
            let rendered = context.render(manifest, &request.revision, &settings)?;
            if &rendered.frame != frame {
                return Err(unreplayable_frame(&request.frame));
            }
            let rgb8: Vec<u8> = rendered
                .pixels
                .iter()
                .flat_map(|pixel| {
                    let alpha = pixel[3].clamp(0.0, 1.0);
                    std::array::from_fn::<_, 3, _>(|channel| {
                        let value = pixel[channel].clamp(0.0, 1.0) * alpha + (1.0 - alpha);
                        (value * 255.0).round() as u8
                    })
                })
                .collect();
            let inference = predictor.segment(frame.width, frame.height, &rgb8, &request)?;
            let raster_digest = store.put_blob(&inference.coverage)?;
            let mask = create_mask(
                frame,
                MaskKind::Raster {
                    digest: raster_digest.clone(),
                    width: frame.width,
                    height: frame.height,
                },
            )?;
            let record = InferenceRecord {
                request_digest: request_digest.clone(),
                mask_ids: vec![mask.id.clone()],
                metadata: json!({
                    "model": inference.model,
                    "idempotency_key": request.idempotency_key,
                    "source_revision": request.revision,
                    "source_frame": request.frame,
                    "input_pixel_digest": rendered.pixel_digest,
                    "raster_digest": raster_digest,
                    "raster_format": "coverage-u8",
                    "prompt": {
                        "positive_points": request.positive_points,
                        "negative_points": request.negative_points,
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
                    "seed": request.seed,
                    "mapping": if let Some(map) = &frame.geometry {
                        json!({"geometry": map, "raster_width": frame.width, "raster_height": frame.height})
                    } else {
                        json!({"source_to_frame": frame.source_to_frame, "raster_width": frame.width, "raster_height": frame.height})
                    },
                }),
            };
            let result = inference_result(&store, &request, &request_digest, &record)?;
            manifest.masks.insert(mask.id.clone(), mask);
            manifest
                .inferences
                .insert(request.idempotency_key.clone(), record);
            Ok(result)
        })
    }
}

fn inference_result(
    store: &Store,
    request: &SegmentRequest,
    request_digest: &str,
    record: &InferenceRecord,
) -> Result<SegmentResult> {
    if record.request_digest != request_digest {
        return Err(Error::new(
            "idempotency_conflict",
            "The idempotency key already identifies a different segmentation request",
        )
        .field("idempotency_key")
        .detail("idempotency_key", request.idempotency_key.as_str()));
    }
    Ok(SegmentResult {
        document: store.root().to_path_buf(),
        revision: request.revision.clone(),
        frame: request.frame.clone(),
        mask_ids: record.mask_ids.clone(),
        metadata: record.metadata.clone(),
    })
}

fn unreplayable_frame(frame: &str) -> Error {
    Error::new(
        "frame_mismatch",
        "The prompt frame cannot be reproduced by this renderer",
    )
    .field("frame")
    .detail("frame", frame)
}

pub(crate) fn discover_models() -> (Vec<Model>, Option<Error>) {
    if inference_disabled() {
        return (Vec::new(), None);
    }
    let mut models = vec![CpuPoint::model(), CpuPointV2::model()];
    match Worker::from_env() {
        Ok(Some(worker)) => {
            models.push(worker.model().clone());
            (models, None)
        }
        Ok(None) => (models, None),
        Err(error) => (models, Some(error)),
    }
}

enum Predictor {
    CpuV1,
    CpuV2,
    Sam(Worker),
}

impl Predictor {
    fn new(model: &str) -> Result<Self> {
        if inference_disabled() {
            return Err(Error::new("model_unavailable", "Inference is disabled")
                .field("model")
                .detail("model", model)
                .retryable(true));
        }
        match model {
            CPU_MODEL_ID => Ok(Self::CpuV1),
            CPU_V2_MODEL_ID => Ok(Self::CpuV2),
            MODEL_ID => Worker::from_env()?.map(Self::Sam).ok_or_else(|| {
                Error::new(
                    "model_unavailable",
                    "The requested segmentation model is not installed",
                )
                .field("model")
                .detail("model", model)
                .retryable(true)
            }),
            _ => Err(
                Error::new("unsupported_model", "Unknown segmentation model")
                    .field("model")
                    .detail("model", model),
            ),
        }
    }

    fn segment(
        &self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        request: &SegmentRequest,
    ) -> Result<Inference> {
        let positive = &request.positive_points;
        let negative = &request.negative_points;
        let seed = request.seed;
        match self {
            Self::CpuV1 => CpuPoint::segment(width, height, rgb8, positive, negative, seed),
            Self::CpuV2 => CpuPointV2::segment(width, height, rgb8, positive, negative, seed),
            Self::Sam(worker) => worker.segment(width, height, rgb8, positive, negative, seed),
        }
    }
}

fn inference_disabled() -> bool {
    std::env::var_os("QUANTA_DISABLE_INFERENCE").is_some_and(|value| value == "1")
}
