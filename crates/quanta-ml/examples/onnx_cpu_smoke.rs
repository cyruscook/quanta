#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{env, fs, path::Path, time::Instant};

    use quanta_ml::{ModelPackManifest, load_pack_files, open_cpu_session, run_cpu_f32};
    use serde_json::json;

    let arguments: Vec<_> = env::args().skip(1).collect();
    let [
        runtime,
        manifest,
        pack,
        graph,
        input_name,
        shape,
        input,
        output_name,
        reference,
        tolerance,
    ] = &arguments[..]
    else {
        return Err(
            "usage: onnx_cpu_smoke RUNTIME MANIFEST PACK GRAPH INPUT_NAME DIM,DIM,... INPUT_F32_LE OUTPUT_NAME REFERENCE_F32_LE MAX_ABS_ERROR".into(),
        );
    };
    let manifest: ModelPackManifest = serde_json::from_slice(&fs::read(manifest)?)?;
    let dimensions: Vec<usize> = shape.split(',').map(str::parse).collect::<Result<_, _>>()?;
    let tolerance: f32 = tolerance.parse()?;
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err("MAX_ABS_ERROR must be a finite nonnegative number".into());
    }
    let read_f32 = |path| -> Result<Vec<f32>, Box<dyn std::error::Error>> {
        let bytes = fs::read(path)?;
        let (words, trailing) = bytes.as_chunks::<4>();
        if !trailing.is_empty() {
            return Err("Float32 vectors must contain complete little-endian words".into());
        }
        Ok(words.iter().copied().map(f32::from_le_bytes).collect())
    };
    let input = read_f32(input)?;
    let reference = read_f32(reference)?;

    let start = Instant::now();
    let assets = load_pack_files(&manifest, Path::new(pack))?;
    let verify_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let mut session = open_cpu_session(Path::new(runtime), &manifest, &assets, graph)?;
    let start_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let (output_shape, actual) =
        run_cpu_f32(&mut session, input_name, &dimensions, input, output_name)?;
    let inference_ms = start.elapsed().as_secs_f64() * 1000.0;
    if reference.is_empty()
        || actual.len() != reference.len()
        || actual
            .iter()
            .chain(&reference)
            .any(|value| !value.is_finite())
    {
        return Err("Invalid output or reference float32 vector".into());
    }
    let max_absolute_error = actual
        .iter()
        .zip(reference)
        .map(|(actual, expected)| (actual - expected).abs())
        .fold(0.0_f32, f32::max);
    println!(
        "{}",
        json!({
            "pack": manifest.digest(),
            "graph": graph,
            "provider": "CPUExecutionProvider",
            "output_shape": output_shape,
            "asset_verify_ms": verify_ms,
            "session_start_ms": start_ms,
            "first_inference_ms": inference_ms,
            "max_absolute_error": max_absolute_error,
            "tolerance": tolerance,
        })
    );
    if max_absolute_error > tolerance {
        return Err("Inference output exceeds the registered tolerance".into());
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
