use std::{path::PathBuf, sync::LazyLock};

use quanta_core::{Error, Result};
use quanta_ml::{ModelPackManifest, load_pack_files, open_cpu_session, run_cpu_f32};

use crate::{
    Service,
    evaluation::Work,
    grade::{GradePackAvailability, GradePackStatus},
    repair_candidate::RepairResult,
    repair_model::{self, GenerateRepairRequest},
    segment::inference_disabled,
};

fn pack() -> &'static ModelPackManifest {
    static PACK: LazyLock<ModelPackManifest> = LazyLock::new(|| {
        let manifest: ModelPackManifest =
            serde_json::from_str(repair_model::MANIFEST).expect("built-in repair manifest");
        manifest.validate().expect("valid built-in repair manifest");
        manifest
    });
    &PACK
}

fn installation() -> Result<(PathBuf, PathBuf)> {
    let unavailable = |message| {
        Error::new("model_unavailable", message)
            .field("model")
            .detail("model", repair_model::MODEL)
            .retryable(true)
    };
    if inference_disabled() {
        return Err(unavailable("Inference is disabled"));
    }
    let directory = std::env::var_os("QUANTA_MODEL_PACKS_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| unavailable("Set QUANTA_MODEL_PACKS_DIR to the local model pack store"))?;
    let library = std::env::var_os("QUANTA_ONNXRUNTIME_LIBRARY")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .ok_or_else(|| {
            unavailable("Set QUANTA_ONNXRUNTIME_LIBRARY to the local ONNX Runtime library")
        })?;
    Ok((
        directory
            .join(repair_model::MODEL)
            .join(repair_model::REVISION),
        library,
    ))
}

pub(crate) fn availability() -> GradePackAvailability {
    let (status, reason) =
        match installation().and_then(|(directory, _)| load_pack_files(pack(), &directory)) {
            Ok(_) => (GradePackStatus::Installed, None),
            Err(error) if error.code == "model_pack_incompatible" => {
                (GradePackStatus::Incompatible, Some(error.message))
            }
            Err(error) => (GradePackStatus::Missing, Some(error.message)),
        };
    GradePackAvailability {
        id: pack().id.clone(),
        revision: pack().revision.clone(),
        status,
        bytes: pack().assets.iter().map(|asset| asset.bytes).sum(),
        reason,
    }
}

impl Service {
    pub(crate) fn generative_repair(&self, request: GenerateRepairRequest) -> Result<RepairResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        if let Some(result) = repair_model::existing_result(&manifest, &request)? {
            return Ok(result);
        }
        let plan = repair_model::plan(&manifest, &request)?;
        let render = |spec| {
            self.evaluation_for(
                &store,
                &manifest,
                &[&request.revision],
                spec,
                None,
                Work::Render { preview: false },
            )?
            .render(&request.revision, spec)
        };
        let image = render(&plan.image_spec)?;
        let coverage = render(&plan.mask_spec)?;
        let mut prepared = repair_model::prepare(plan, &image, &coverage)?;
        let sampled = prepared.period.is_some();
        let generated = if sampled {
            None
        } else {
            let (directory, library) = installation()?;
            let assets = load_pack_files(pack(), &directory)?;
            let _reservation = self
                .engine
                .reserve_model(pack().limits.working_set_bytes, &self.cancellation)?;
            let mut session = open_cpu_session(&library, pack(), &assets, repair_model::GRAPH)?;
            let (shape, values) = run_cpu_f32(
                &mut session,
                "image_and_known",
                &[1, 4, 256, 256],
                std::mem::take(&mut prepared.tensor),
                "generated_rgb",
            )?;
            if shape != [1, 3, 256, 256] {
                return Err(Error::new(
                    "inference_failed",
                    "MI-GAN returned an unexpected shape",
                ));
            }
            Some(values)
        };
        store.transact(|current| {
            if self.cancellation.is_cancelled() {
                return Err(Error::new(
                    "cancelled",
                    "Repair cancelled before publication",
                ));
            }
            if current.project_id != manifest.project_id {
                return Err(
                    Error::new("document_changed", "Document changed during repair")
                        .field("document")
                        .retryable(true),
                );
            }
            prepared.publish(
                current,
                &request,
                generated.as_deref(),
                if sampled {
                    "quanta-periodic-sampler-v1"
                } else {
                    "onnxruntime-cpu-api-23"
                }
                .into(),
            )
        })
    }
}
