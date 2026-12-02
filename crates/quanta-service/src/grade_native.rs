use std::{path::PathBuf, sync::LazyLock};

use quanta_core::{Error, Result};
use quanta_ml::{ModelPackManifest, load_pack_files, open_cpu_session, run_cpu_f32};

use crate::{
    Service,
    evaluation::Work,
    grade::{self, GradePackAvailability, GradePackStatus, GradeRequest, GradeResult},
    segment::inference_disabled,
};

const GRAPH_NAME: &str = "grade.onnx";
const OUTPUT_SHAPE: [i64; 4] = [33, 33, 33, 3];

fn pack_manifest() -> &'static ModelPackManifest {
    static PACK: LazyLock<ModelPackManifest> = LazyLock::new(|| {
        let pack: ModelPackManifest =
            serde_json::from_str(grade::PACK_MANIFEST).expect("built-in grade manifest");
        pack.validate().expect("valid built-in grade manifest");
        pack
    });
    &PACK
}

pub(crate) struct Installation {
    pub(crate) pack_directory: PathBuf,
    pub(crate) runtime: PathBuf,
}

impl Installation {
    pub(crate) fn resolve(pack: &ModelPackManifest) -> Result<Self> {
        let unavailable = |message| {
            Error::new("model_unavailable", message)
                .field("model")
                .detail("model", pack.id.as_str())
                .retryable(true)
        };
        if inference_disabled() {
            return Err(unavailable("Inference is disabled"));
        }
        let directory = std::env::var_os("QUANTA_MODEL_PACKS_DIR")
            .map(PathBuf::from)
            .ok_or_else(|| {
                unavailable("Set QUANTA_MODEL_PACKS_DIR to the local model pack store")
            })?;
        let runtime = std::env::var_os("QUANTA_ONNXRUNTIME_LIBRARY")
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                unavailable("Set QUANTA_ONNXRUNTIME_LIBRARY to the local ONNX Runtime library")
            })?;
        Ok(Self {
            pack_directory: directory.join(&pack.id).join(&pack.revision),
            runtime,
        })
    }

    fn predict(&self, data: Vec<f32>) -> Result<Vec<u8>> {
        let pack = pack_manifest();
        let assets = load_pack_files(pack, &self.pack_directory)?;
        let mut session = open_cpu_session(&self.runtime, pack, &assets, GRAPH_NAME)?;
        let (shape, output) =
            run_cpu_f32(&mut session, "thumbnail", &[1, 3, 256, 256], data, "lut")?;
        if shape != OUTPUT_SHAPE {
            return Err(Error::new(
                "inference_failed",
                "Adaptive grade returned an unexpected LUT shape",
            )
            .detail("model", grade::PACK_ID));
        }
        Ok(output.into_iter().flat_map(f32::to_le_bytes).collect())
    }
}

pub(crate) fn grade_availability() -> GradePackAvailability {
    pack_availability(pack_manifest())
}

pub(crate) fn pack_availability(pack: &ModelPackManifest) -> GradePackAvailability {
    let availability = Installation::resolve(pack)
        .and_then(|installation| load_pack_files(pack, &installation.pack_directory));
    let (status, reason) = match availability {
        Ok(_) => (GradePackStatus::Installed, None),
        Err(error) if error.code == "model_pack_incompatible" => {
            (GradePackStatus::Incompatible, Some(error.message))
        }
        Err(error) => (GradePackStatus::Missing, Some(error.message)),
    };
    GradePackAvailability {
        id: pack.id.clone(),
        revision: pack.revision.clone(),
        status,
        bytes: pack.assets.iter().map(|asset| asset.bytes).sum(),
        reason,
    }
}

impl Service {
    pub(crate) fn grade(&self, mut request: GradeRequest) -> Result<GradeResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        request.document = store.root().to_path_buf();
        if let Some(cached) = grade::existing_result(&manifest, &request)? {
            return Ok(cached);
        }
        grade::validate_request(&manifest, &request)?;
        let installation = Installation::resolve(pack_manifest())?;
        let spec = grade::thumbnail_spec();
        let rendered = {
            let evaluation = self.evaluation_for(
                &store,
                &manifest,
                &[&request.revision],
                &spec,
                None,
                Work::Render { preview: false },
            )?;
            evaluation.render(&request.revision, &spec)?
        };
        let thumbnail = grade::thumbnail(&rendered.frame, &rendered.pixels)?;
        let lut = {
            let _reservation = self
                .engine
                .reserve_model(pack_manifest().limits.working_set_bytes, &self.cancellation)?;
            installation.predict(thumbnail.data)?
        };
        store.transact(|current| {
            if self.cancellation.is_cancelled() {
                return Err(Error::new(
                    "cancelled",
                    "Adaptive grade cancelled before publication",
                ));
            }
            if current.project_id != manifest.project_id {
                return Err(Error::new(
                    "document_changed",
                    "Document changed during adaptive grade",
                )
                .field("document")
                .retryable(true));
            }
            grade::publish(
                current,
                &request,
                &rendered.frame,
                thumbnail.digest,
                lut,
                "onnxruntime-cpu-api-23".into(),
            )
        })
    }
}
