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
    let [output] = run_cpu_f32_many(session, input_name, dimensions, input, [output_name])?;
    Ok(output)
}

pub fn run_cpu_f32_many<const N: usize>(
    session: &mut Session,
    input_name: &str,
    dimensions: &[usize],
    input: Vec<f32>,
    output_names: [&str; N],
) -> Result<[(Vec<i64>, Vec<f32>); N]> {
    run_cpu_f32_io(session, [(input_name, dimensions, input)], output_names)
}

pub fn run_cpu_f32_inputs<'a>(
    session: &mut Session,
    inputs: impl IntoIterator<Item = (&'a str, &'a [usize], Vec<f32>)>,
    output_name: &str,
) -> Result<(Vec<i64>, Vec<f32>)> {
    let [output] = run_cpu_f32_io(session, inputs, [output_name])?;
    Ok(output)
}

fn run_cpu_f32_io<'a, const N: usize>(
    session: &mut Session,
    inputs: impl IntoIterator<Item = (&'a str, &'a [usize], Vec<f32>)>,
    output_names: [&str; N],
) -> Result<[(Vec<i64>, Vec<f32>); N]> {
    let inference_error = |error: ort::Error| {
        Error::new("inference_failed", error.to_string()).detail("provider", "onnxruntime-cpu")
    };
    let inputs = inputs
        .into_iter()
        .map(|(name, dimensions, input)| {
            Tensor::from_array((dimensions, input))
                .map(|tensor| (name, tensor))
                .map_err(inference_error)
        })
        .collect::<Result<Vec<_>>>()?;
    let output = session.run(inputs).map_err(inference_error)?;
    let mut tensors = Vec::with_capacity(N);
    for name in output_names {
        let (shape, values) = output
            .get(name)
            .ok_or_else(|| {
                Error::new("inference_failed", "The graph omitted an expected tensor")
                    .detail("output_name", name)
            })?
            .try_extract_tensor::<f32>()
            .map_err(inference_error)?;
        if values.iter().any(|value| !value.is_finite()) {
            return Err(Error::new(
                "inference_failed",
                "The output tensor contains nonfinite values",
            )
            .detail("output_name", name));
        }
        tensors.push((shape.to_vec(), values.to_vec()));
    }
    Ok(tensors
        .try_into()
        .expect("one tensor for each supplied output name"))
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
