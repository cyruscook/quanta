use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{Read, Write},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use quanta_core::{Error, Result, digest_json};
use quanta_ml::{
    CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2, Inference, MODEL_ID, Model, SegmentPrompt,
    Worker, WorkerPool, segment_rgb8,
};
use quanta_render::RenderSpec;
use quanta_store::{InferenceRecord, Store};

use crate::{SegmentRequest, SegmentResult, Service, schedule::Cancellation};

impl Service {
    pub fn segment(&self, request: SegmentRequest) -> Result<SegmentResult> {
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
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        if let Some(record) = manifest.inferences.get(&prompt.idempotency_key) {
            return inference_result(&store, &prompt, &request_digest, record);
        }

        let snapshot_project = manifest.project_id.clone();
        let _claim = InferenceClaim::acquire(
            store.root(),
            &snapshot_project,
            &prompt.idempotency_key,
            &request_digest,
            &self.cancellation,
        )?;
        let manifest = store.read()?;
        if manifest.project_id != snapshot_project {
            return Err(document_changed());
        }
        if let Some(record) = manifest.inferences.get(&prompt.idempotency_key) {
            return inference_result(&store, &prompt, &request_digest, record);
        }
        manifest.revision(&prompt.revision)?;
        let frame = manifest.frame(&prompt.frame)?;
        prompt.validate_points(frame)?;
        let settings: RenderSpec = manifest
            .frame_settings
            .get(&prompt.frame)
            .cloned()
            .ok_or_else(|| unreplayable_frame(&prompt.frame))
            .and_then(|settings| {
                serde_json::from_value(settings).map_err(|_| unreplayable_frame(&prompt.frame))
            })?;
        prompt.validate_settings(&settings)?;
        let store = self.authorize_source(store, &manifest)?;
        let predictor = Predictor::new(&prompt.model)?;
        let (input_pixel_digest, rgb8) = {
            let context =
                self.evaluation(&store, &manifest, &[&prompt.revision], &settings, None)?;
            let rendered = context.render(&prompt.revision, &settings)?;
            if &rendered.frame != frame {
                return Err(unreplayable_frame(&prompt.frame));
            }
            (
                rendered.pixel_digest.clone(),
                segment_rgb8(&rendered.pixels),
            )
        };
        // After dispatch, finish publication even if the client stops waiting: a retry
        // must reuse the accepted prediction rather than run inference twice.
        check_cancelled(&self.cancellation)?;
        let inference =
            predictor.segment(&self.inference, frame.width, frame.height, &rgb8, &prompt)?;
        let (mask, metadata) = prompt.materialize(frame, &input_pixel_digest, &rgb8, &inference)?;
        store.put_blob(&inference.coverage)?;
        let record = InferenceRecord {
            request_digest: request_digest.clone(),
            mask_ids: vec![mask.id.clone()],
            metadata,
        };
        store.transact(|current| {
            if current.project_id != snapshot_project {
                return Err(document_changed());
            }
            if let Some(record) = current.inferences.get(&prompt.idempotency_key) {
                return inference_result(&store, &prompt, &request_digest, record);
            }
            if current.frame(&prompt.frame)? != frame
                || current.frame_settings.get(&prompt.frame)
                    != manifest.frame_settings.get(&prompt.frame)
                || current.revision(&prompt.revision)?.recipe
                    != manifest.revision(&prompt.revision)?.recipe
            {
                return Err(unreplayable_frame(&prompt.frame));
            }
            let result = inference_result(&store, &prompt, &request_digest, &record)?;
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
                .insert(prompt.idempotency_key.clone(), record);
            Ok(result)
        })
    }
}

fn inference_result(
    store: &Store,
    prompt: &SegmentPrompt,
    request_digest: &str,
    record: &InferenceRecord,
) -> Result<SegmentResult> {
    if record.request_digest != request_digest {
        return Err(idempotency_conflict(&prompt.idempotency_key));
    }
    Ok(SegmentResult {
        document: store.root().to_path_buf(),
        revision: prompt.revision.clone(),
        frame: prompt.frame.clone(),
        mask_ids: record.mask_ids.clone(),
        metadata: record.metadata.clone(),
    })
}

const CLAIM_WAIT: Duration = Duration::from_secs(660);
const CLAIM_POLL: Duration = Duration::from_millis(40);

fn check_cancelled(cancellation: &Cancellation) -> Result<()> {
    if cancellation.is_cancelled() {
        return Err(Error::new("cancelled", "Segmentation was cancelled"));
    }
    Ok(())
}

struct InferenceClaim {
    _owner: File,
}

impl InferenceClaim {
    fn acquire(
        root: &Path,
        project: &str,
        key: &str,
        digest: &str,
        cancellation: &Cancellation,
    ) -> Result<Self> {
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
            check_cancelled(cancellation)?;
            if Instant::now() >= deadline {
                return Err(
                    Error::new("inference_in_progress", "Segmentation is still running")
                        .field("idempotency_key")
                        .retryable(true),
                );
            }
            // The gate covers only claim inspection and initialization. The per-key lock
            // is the owner token and is released by the OS if this process dies.
            match gate.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    thread::sleep(CLAIM_POLL);
                    continue;
                }
                Err(TryLockError::Error(error)) => return Err(claim_io(error)),
            }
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
    Cpu,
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
            CPU_MODEL_ID | CPU_V2_MODEL_ID => Ok(Self::Cpu),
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
        prompt: &SegmentPrompt,
    ) -> Result<Inference> {
        match self {
            Self::Cpu => prompt.infer_cpu(width, height, rgb8),
            Self::Sam(worker) => pool.segment(
                worker,
                width,
                height,
                rgb8,
                &prompt.positive_points,
                &prompt.negative_points,
                prompt.seed,
            ),
        }
    }
}

pub(crate) fn inference_disabled() -> bool {
    std::env::var_os("QUANTA_DISABLE_INFERENCE").is_some_and(|value| value == "1")
}
