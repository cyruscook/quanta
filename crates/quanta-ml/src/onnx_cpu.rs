use std::{collections::BTreeMap, fs, fs::File, io::Read, path::Path};

use ort::{session::Session, value::Tensor};
use quanta_core::{Error, Result};

use crate::{ModelPackManifest, verify_pack};

pub fn load_pack_files(
    manifest: &ModelPackManifest,
    directory: &Path,
) -> Result<BTreeMap<String, Vec<u8>>> {
    manifest.validate()?;
    let mut assets = BTreeMap::new();
    for asset in &manifest.assets {
        let path = directory.join(&asset.name);
        let metadata =
            fs::metadata(&path).map_err(|error| pack_io(manifest, &asset.name, error))?;
        if !metadata.is_file() || metadata.len() != asset.bytes {
            return Err(Error::new(
                "model_pack_incompatible",
                "Incorrect model pack file length",
            )
            .detail("model", manifest.id.as_str())
            .detail("asset", asset.name.as_str()));
        }
        let file = File::open(path).map_err(|error| pack_io(manifest, &asset.name, error))?;
        let mut bytes = Vec::new();
        let length =
            usize::try_from(asset.bytes).map_err(|_| pack_memory(manifest, &asset.name))?;
        bytes
            .try_reserve_exact(length)
            .map_err(|_| pack_memory(manifest, &asset.name))?;
        file.take(asset.bytes.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| pack_io(manifest, &asset.name, error))?;
        assets.insert(asset.name.clone(), bytes);
    }
    verify_pack(manifest, &assets)?;
    Ok(assets)
}

pub fn open_cpu_session(
    runtime: &Path,
    manifest: &ModelPackManifest,
    assets: &BTreeMap<String, Vec<u8>>,
    graph: &str,
) -> Result<Session> {
    verify_pack(manifest, assets)?;
    let bytes = assets.get(graph).ok_or_else(|| {
        Error::new("model_unavailable", "Model graph is absent from the pack")
            .detail("model", manifest.id.as_str())
            .detail("asset", graph)
    })?;
    ort::init_from(runtime)
        .map_err(|error| onnx_error(manifest, "model_unavailable", error))?
        .commit();
    Session::builder()
        .and_then(|session| session.with_intra_threads(1))
        .and_then(|session| session.with_inter_threads(1))
        .and_then(|session| session.with_parallel_execution(false))
        .and_then(|session| session.commit_from_memory(bytes))
        .map_err(|error| onnx_error(manifest, "model_pack_incompatible", error))
}

pub fn run_cpu_f32(
    session: &mut Session,
    input_name: &str,
    dimensions: &[usize],
    input: Vec<f32>,
    output_name: &str,
) -> Result<(Vec<i64>, Vec<f32>)> {
    let inference_error = |error: ort::Error| {
        Error::new("inference_failed", error.to_string()).detail("provider", "onnxruntime-cpu")
    };
    let tensor = Tensor::from_array((dimensions, input)).map_err(inference_error)?;
    let output = session
        .run(ort::inputs![input_name => tensor])
        .map_err(inference_error)?;
    let (shape, values) = output
        .get(output_name)
        .ok_or_else(|| {
            Error::new("inference_failed", "The graph omitted an expected tensor")
                .detail("output_name", output_name)
        })?
        .try_extract_tensor::<f32>()
        .map_err(inference_error)?;
    if values.iter().any(|value| !value.is_finite()) {
        return Err(Error::new(
            "inference_failed",
            "The output tensor contains nonfinite values",
        )
        .detail("output_name", output_name));
    }
    Ok((shape.to_vec(), values.to_vec()))
}

fn pack_io(manifest: &ModelPackManifest, name: &str, error: std::io::Error) -> Error {
    Error::new("model_unavailable", error.to_string())
        .field("model")
        .detail("model", manifest.id.as_str())
        .detail("asset", name)
        .retryable(true)
}

fn pack_memory(manifest: &ModelPackManifest, name: &str) -> Error {
    Error::new(
        "resource_limit",
        "Model pack asset exceeds available memory",
    )
    .field("model")
    .detail("model", manifest.id.as_str())
    .detail("asset", name)
}

fn onnx_error(manifest: &ModelPackManifest, code: &str, error: ort::Error) -> Error {
    Error::new(code, error.to_string())
        .field("model")
        .detail("model", manifest.id.as_str())
        .detail("provider", "onnxruntime-cpu")
}
