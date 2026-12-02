use quanta_core::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod cpu_point;
pub mod ffdnet;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-onnx"))]
mod onnx_cpu;
mod pack;
pub mod portrait;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-onnx"))]
pub mod portrait_native;
#[cfg(not(target_arch = "wasm32"))]
mod sam_worker;
mod segment;
pub use cpu_point::{CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2};
#[cfg(all(not(target_arch = "wasm32"), feature = "native-onnx"))]
pub use onnx_cpu::{
    load_pack_files, open_cpu_session, run_cpu_f32, run_cpu_f32_inputs, run_cpu_f32_many,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "native-onnx"))]
pub use ort::session::Session as CpuSession;
pub use pack::{
    ModelPackAsset, ModelPackLimits, ModelPackManifest, ModelPackStatus, ModelPackUpstream,
    verify_pack,
};
#[cfg(not(target_arch = "wasm32"))]
pub use sam_worker::{Worker, WorkerPool};
pub use segment::{SegmentPrompt, segment_rgb8};

pub const MODEL_ID: &str = "sam3.1";
pub const MODEL_REVISION: &str = "daa63191845a41281374e725f4c9e51c7a824460";
pub const WEIGHTS_SHA256: &str = "0567debeec80ba4ac6369540c6c248025283cb3ff2b92827509e57e2b3541cb6";

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Eq, Serialize)]
pub struct Model {
    pub id: String,
    pub model_revision: String,
    pub weights_sha256: String,
    pub worker_sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Inference {
    pub model: Model,
    /// Packed u8 coverage in input-frame row order, with 0 or 255 per pixel.
    pub coverage: Vec<u8>,
    pub preprocessing: Value,
    pub settings: Value,
}

fn validate_frame(
    width: u32,
    height: u32,
    rgb8: &[u8],
    positive: &[[f64; 2]],
    negative: &[[f64; 2]],
) -> Result<usize> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .filter(|count| *count != 0)
        .ok_or_else(|| Error::new("invalid_request", "invalid segmentation frame dimensions"))?;
    if pixels.checked_mul(3) != Some(rgb8.len()) {
        return Err(Error::new(
            "invalid_request",
            "invalid segmentation RGB buffer length",
        ));
    }
    if positive.is_empty() {
        return Err(
            Error::new("invalid_request", "at least one positive point is required")
                .field("positive_points"),
        );
    }
    for (field, points) in [("positive_points", positive), ("negative_points", negative)] {
        for (index, &[x, y]) in points.iter().enumerate() {
            if !(0.0..f64::from(width)).contains(&x) || !(0.0..f64::from(height)).contains(&y) {
                return Err(
                    Error::new("frame_mismatch", "prompt point is outside its frame")
                        .field(format!("{field}[{index}]")),
                );
            }
        }
    }
    Ok(pixels)
}

#[cfg(not(target_arch = "wasm32"))]
fn unavailable(error: impl ToString) -> Error {
    Error::new("model_unavailable", error.to_string())
        .field("model")
        .detail("model", MODEL_ID)
}

#[cfg(not(target_arch = "wasm32"))]
fn failure(error: impl ToString) -> Error {
    Error::new("inference_failed", error.to_string()).detail("model", MODEL_ID)
}
