use std::{
    collections::VecDeque,
    fs::File,
    io::Read,
    path::Path,
    sync::{LazyLock, Mutex},
};

use quanta_core::{Error, Result, digest_json, sha256};
use quanta_ml::{
    ModelPackManifest, load_pack_files, open_cpu_session, run_cpu_f32, run_cpu_f32_inputs,
};
use quanta_render::{STYLE_TILE_EDGE, StyleTiles, blend_style_preview};

use crate::{
    Service, artifacts,
    evaluation::Work,
    grade::GradePackAvailability,
    grade_native::{Installation, pack_availability},
    style::{self, StylePreviewRequest, StylePreviewResult, StyleRequest, StyleResult},
};

const MAX_EMBEDDINGS: usize = 16;
const EMBEDDING_DIMS: [usize; 4] = [1, 1, 1, 100];
const CONTENT_DIMS: [usize; 4] = [1, STYLE_TILE_EDGE, STYLE_TILE_EDGE, 3];

#[derive(Debug, Default)]
pub(crate) struct EmbeddingCache(Mutex<VecDeque<(String, Vec<f32>)>>);

impl EmbeddingCache {
    fn lookup(&self, key: &str) -> Option<Vec<f32>> {
        self.0
            .lock()
            .ok()?
            .iter()
            .find(|(id, _)| id == key)
            .map(|(_, tensor)| tensor.clone())
    }

    fn insert(&self, key: String, tensor: &[f32]) {
        if let Ok(mut cache) = self.0.lock() {
            if cache.iter().any(|(id, _)| id == &key) {
                return;
            }
            if cache.len() == MAX_EMBEDDINGS {
                cache.pop_front();
            }
            cache.push_back((key, tensor.to_vec()));
        }
    }
}

fn manifest() -> &'static ModelPackManifest {
    static PACK: LazyLock<ModelPackManifest> = LazyLock::new(|| {
        let pack: ModelPackManifest =
            serde_json::from_str(style::PACK_MANIFEST).expect("built-in style manifest");
        pack.validate().expect("valid built-in style manifest");
        pack
    });
    &PACK
}

pub(crate) fn style_availability() -> GradePackAvailability {
    pack_availability(manifest())
}

fn read_reference(path: &Path) -> Result<Vec<u8>> {
    let io_error = |error: std::io::Error| {
        Error::new("source_unavailable", error.to_string()).field("reference")
    };
    let file = File::open(path).map_err(io_error)?;
    if !file.metadata().map_err(io_error)?.is_file() {
        return Err(Error::new(
            "source_unavailable",
            "Style reference must be a local image file",
        )
        .field("reference"));
    }
    let mut bytes = Vec::new();
    file.take(style::MAX_REFERENCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    Ok(bytes)
}

fn cancelled() -> Error {
    Error::new("cancelled", "Reference style cancelled before publication")
}

impl Service {
    pub(crate) fn style(&self, mut request: StyleRequest) -> Result<StyleResult> {
        let (store, project) = self.open_snapshot(&request.document)?;
        request.document = store.root().to_path_buf();
        style::validate_source(&project, &request)?;
        let pack = manifest();
        let installation = Installation::resolve(pack)?;
        let rendered = {
            let spec = style::source_spec();
            let evaluation = self.evaluation_for(
                &store,
                &project,
                &[&request.revision],
                &spec,
                None,
                Work::Render { preview: false },
            )?;
            evaluation.render(&request.revision, &spec)?
        };
        let frame = rendered.frame.clone();
        let source = StyleTiles::new(frame.width, frame.height, rendered.pixels.clone())?;
        let predicted = self.predict_style(source, &request.reference, &installation)?;
        store.transact(|current| {
            if self.cancellation.is_cancelled() {
                return Err(cancelled());
            }
            if current.project_id != project.project_id {
                return Err(Error::new(
                    "document_changed",
                    "Document changed during reference style",
                )
                .field("document")
                .retryable(true));
            }
            style::publish(
                current,
                &request,
                &frame,
                predicted.reference_digest,
                predicted.embedding_digest,
                predicted.linear_rgb,
                "onnxruntime-cpu-api-23".into(),
            )
        })
    }

    pub(crate) fn style_preview(&self, request: StylePreviewRequest) -> Result<StylePreviewResult> {
        let (store, project) = self.open_snapshot(&request.document)?;
        style::validate_preview(&project, &request)?;
        let installation = Installation::resolve(manifest())?;
        let spec = style::preview_spec();
        let (rendered, coverage) = {
            let evaluation = self.evaluation_for(
                &store,
                &project,
                &[&request.revision],
                &spec,
                request.mask.as_deref(),
                Work::Render { preview: true },
            )?;
            let rendered = evaluation.render(&request.revision, &spec)?;
            let coverage = request
                .mask
                .map(|mask| {
                    evaluation.render(
                        &request.revision,
                        &quanta_render::RenderSpec {
                            coverage: Some(mask),
                            ..spec.clone()
                        },
                    )
                })
                .transpose()?;
            (rendered, coverage)
        };
        let source = StyleTiles::preview(
            rendered.frame.width,
            rendered.frame.height,
            rendered.pixels.clone(),
        )?;
        let predicted = self.predict_style(source, &request.reference, &installation)?;
        if self.cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let pixels = blend_style_preview(
            &rendered.pixels,
            &predicted.linear_rgb,
            coverage.as_ref().map(|frame| frame.pixels.as_slice()),
            request.strength as f32,
        )?;
        let preview = artifacts::preview(&self.engine, store.root(), &rendered.frame, &pixels)?;
        Ok(StylePreviewResult {
            frame: rendered.frame.clone(),
            preview,
            reference_sha256: predicted.reference_digest,
            model: style::PACK_ID.into(),
            model_revision: style::PACK_REVISION.into(),
        })
    }

    fn predict_style(
        &self,
        mut tiles: StyleTiles,
        reference_path: &Path,
        installation: &Installation,
    ) -> Result<StylePrediction> {
        let pack = manifest();
        let _reservation = self
            .engine
            .reserve_model(pack.limits.working_set_bytes, &self.cancellation)?;
        let reference_bytes = read_reference(reference_path)?;
        let reference_digest = sha256(&reference_bytes);
        let embedding_key = digest_json(&(&reference_digest, pack.digest()));
        let assets = load_pack_files(pack, &installation.pack_directory)?;
        let embedding = if let Some(embedding) = self.style_embeddings.lookup(&embedding_key) {
            embedding
        } else {
            let reference = style::reference(&reference_bytes)?;
            let mut prediction = open_cpu_session(
                &installation.runtime,
                pack,
                &assets,
                style::PREDICTION_GRAPH,
            )?;
            let edge = style::REFERENCE_EDGE as usize;
            let (shape, embedding) = run_cpu_f32(
                &mut prediction,
                style::REFERENCE_INPUT,
                &[1, edge, edge, 3],
                reference.data,
                style::EMBEDDING,
            )?;
            if shape != [1, 1, 1, 100] {
                return Err(Error::new(
                    "inference_failed",
                    "Style prediction returned an invalid embedding",
                ));
            }
            self.style_embeddings.insert(embedding_key, &embedding);
            embedding
        };
        let encoded: Vec<u8> = embedding
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let embedding_digest = sha256(&encoded);
        let mut transfer =
            open_cpu_session(&installation.runtime, pack, &assets, style::TRANSFER_GRAPH)?;
        while let Some(data) = tiles.next_input() {
            if self.cancellation.is_cancelled() {
                return Err(cancelled());
            }
            let (shape, output) = run_cpu_f32_inputs(
                &mut transfer,
                [
                    (style::CONTENT_INPUT, CONTENT_DIMS.as_slice(), data),
                    (
                        style::EMBEDDING,
                        EMBEDDING_DIMS.as_slice(),
                        embedding.clone(),
                    ),
                ],
                style::TRANSFER_OUTPUT,
            )?;
            if shape != [1, STYLE_TILE_EDGE as i64, STYLE_TILE_EDGE as i64, 3] {
                return Err(Error::new(
                    "inference_failed",
                    "Style transfer returned an invalid output shape",
                ));
            }
            tiles.accept(&output)?;
        }
        Ok(StylePrediction {
            reference_digest,
            embedding_digest,
            linear_rgb: tiles.finish()?,
        })
    }
}

struct StylePrediction {
    reference_digest: String,
    embedding_digest: String,
    linear_rgb: Vec<[f32; 3]>,
}
