use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{Read, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use quanta_core::{Error, MaskKind, Result, digest_json, sha256};
use quanta_ml::{
    CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2, Inference, MODEL_ID, Model, Worker,
    WorkerPool,
};
use quanta_render::{OutputProfile, RenderSpec, create_mask, point_to_source};
use quanta_store::{InferenceRecord, Store};
use serde_json::json;

use crate::{SegmentRequest, SegmentResult, Service};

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
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        if let Some(record) = manifest.inferences.get(&request.idempotency_key) {
            return inference_result(&store, &request, &request_digest, record);
        }

        let snapshot_project = manifest.project_id.clone();
        let _claim = InferenceClaim::acquire(
            store.root(),
            &snapshot_project,
            &request.idempotency_key,
            &request_digest,
        )?;
        let manifest = store.read()?;
        if manifest.project_id != snapshot_project {
            return Err(document_changed());
        }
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
            return Err(
                Error::new("invalid_request", "At least one positive point is required")
                    .field("positive_points"),
            );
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
        let store = self.authorize_source(store, &manifest)?;
        let predictor = Predictor::new(&request.model)?;
        let (input_pixel_digest, rgb8) = {
            let context =
                self.evaluation(&store, &manifest, &[&request.revision], &settings, None)?;
            let rendered = context.render(&request.revision, &settings)?;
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
            (rendered.pixel_digest.clone(), rgb8)
        };
        let inference =
            predictor.segment(&self.inference, frame.width, frame.height, &rgb8, &request)?;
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
                "input_pixel_digest": input_pixel_digest,
                "input_rgb8_digest": sha256(&rgb8),
                "input_preprocessing_version": 1,
                "request_digest": request_digest,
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
        store.transact(|current| {
            if current.project_id != snapshot_project {
                return Err(document_changed());
            }
            if let Some(record) = current.inferences.get(&request.idempotency_key) {
                return inference_result(&store, &request, &request_digest, record);
            }
            if current.frame(&request.frame)? != frame
                || current.frame_settings.get(&request.frame)
                    != manifest.frame_settings.get(&request.frame)
                || current.revision(&request.revision)?.recipe
                    != manifest.revision(&request.revision)?.recipe
            {
                return Err(unreplayable_frame(&request.frame));
            }
            let result = inference_result(&store, &request, &request_digest, &record)?;
            if let Some(existing) = current.masks.get(&mask.id)
                && existing != &mask
            {
                return Err(Error::new(
                    "invalid_mask",
                    "Raster identity conflicts with an existing mask",
                )
                .detail("mask_id", mask.id.as_str()));
            }
            current.masks.entry(mask.id.clone()).or_insert(mask);
            current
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
        return Err(idempotency_conflict(&request.idempotency_key));
    }
    Ok(SegmentResult {
        document: store.root().to_path_buf(),
        revision: request.revision.clone(),
        frame: request.frame.clone(),
        mask_ids: record.mask_ids.clone(),
        metadata: record.metadata.clone(),
    })
}

const CLAIM_WAIT: Duration = Duration::from_secs(660);
const CLAIM_POLL: Duration = Duration::from_millis(40);

struct InferenceClaim {
    _owner: File,
}

impl InferenceClaim {
    fn acquire(root: &Path, project: &str, key: &str, digest: &str) -> Result<Self> {
        let directory = root.join(".inference");
        if let Err(error) = fs::create_dir(&directory)
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(claim_io(error));
        }
        if !fs::symlink_metadata(&directory).map_err(claim_io)?.is_dir() {
            return Err(claim_io("The inference claim directory must be local"));
        }

        let gate = open_claim_file(&directory.join("gate"))?;
        let claim_name = digest_json(&(project, key));
        let owner = open_claim_file(&directory.join(&claim_name))?;
        let pending_path = directory.join(format!("{claim_name}.request"));
        let deadline = Instant::now() + CLAIM_WAIT;
        loop {
            // The gate covers only claim inspection and initialization. The per-key lock
            // is the owner token and is released by the OS if this process dies.
            gate.lock().map_err(claim_io)?;
            match owner.try_lock() {
                Ok(()) => {
                    let mut pending =
                        tempfile::NamedTempFile::new_in(&directory).map_err(claim_io)?;
                    pending.write_all(digest.as_bytes()).map_err(claim_io)?;
                    pending.as_file().sync_data().map_err(claim_io)?;
                    pending.persist(&pending_path).map_err(claim_io)?;
                    return Ok(Self { _owner: owner });
                }
                Err(TryLockError::WouldBlock) => {
                    let mut pending = [0; 64];
                    if !fs::symlink_metadata(&pending_path)
                        .map_err(claim_io)?
                        .is_file()
                    {
                        return Err(claim_io("Inference claim receipts must be local files"));
                    }
                    File::open(&pending_path)
                        .map_err(claim_io)?
                        .read_exact(&mut pending)
                        .map_err(claim_io)?;
                    if pending != digest.as_bytes() {
                        return Err(idempotency_conflict(key));
                    }
                }
                Err(TryLockError::Error(error)) => return Err(claim_io(error)),
            }
            gate.unlock().map_err(claim_io)?;
            if Instant::now() >= deadline {
                return Err(
                    Error::new("inference_in_progress", "Segmentation is still running")
                        .field("idempotency_key")
                        .retryable(true),
                );
            }
            thread::sleep(CLAIM_POLL);
        }
    }
}

fn open_claim_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    match options.create_new(true).open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(path).map_err(claim_io)?.is_file() {
                return Err(claim_io("Inference claim files must be local files"));
            }
            options.create_new(false).open(path).map_err(claim_io)
        }
        Err(error) => Err(claim_io(error)),
    }
}

fn claim_io(error: impl ToString) -> Error {
    Error::new("io_error", error.to_string())
        .field("idempotency_key")
        .retryable(true)
}

fn idempotency_conflict(key: &str) -> Error {
    Error::new(
        "idempotency_conflict",
        "The idempotency key already identifies a different segmentation request",
    )
    .field("idempotency_key")
    .detail("idempotency_key", key)
}

fn document_changed() -> Error {
    Error::new(
        "document_changed",
        "The document changed during segmentation",
    )
    .field("document")
    .retryable(true)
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
        pool: &WorkerPool,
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
            Self::Sam(worker) => {
                pool.segment(worker, width, height, rgb8, positive, negative, seed)
            }
        }
    }
}

fn inference_disabled() -> bool {
    std::env::var_os("QUANTA_DISABLE_INFERENCE").is_some_and(|value| value == "1")
}
