use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use quanta_core::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

mod cpu_point;
pub use cpu_point::{CPU_MODEL_ID, CPU_V2_MODEL_ID, CpuPoint, CpuPointV2};

pub const MODEL_ID: &str = "sam3.1";
pub const MODEL_REVISION: &str = "daa63191845a41281374e725f4c9e51c7a824460";
pub const WEIGHTS_SHA256: &str = "0567debeec80ba4ac6369540c6c248025283cb3ff2b92827509e57e2b3541cb6";
const WEIGHTS_BYTES: u64 = 3_502_755_717;
const BUILTIN_WORKER: &str = include_str!("sam31.py");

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

#[derive(Clone, Debug)]
pub struct Worker {
    python: OsString,
    checkpoint: PathBuf,
    script: Option<Vec<u8>>,
    model: Model,
}

#[derive(Serialize)]
struct Request<'a> {
    image: &'a Path,
    output: &'a Path,
    checkpoint: &'a Path,
    width: u32,
    height: u32,
    positive_points: &'a [[f64; 2]],
    negative_points: &'a [[f64; 2]],
    seed: Option<u64>,
}

#[derive(Deserialize)]
struct Response {
    preprocessing: Value,
    settings: Value,
}

impl Worker {
    pub fn from_env() -> Result<Option<Self>> {
        let Some(checkpoint) = env::var_os("QUANTA_SAM31_CHECKPOINT") else {
            return Ok(None);
        };
        let checkpoint = fs::canonicalize(checkpoint).map_err(unavailable)?;
        let metadata = fs::metadata(&checkpoint).map_err(unavailable)?;
        if !metadata.is_file() {
            return Err(unavailable("SAM 3.1 checkpoint must be a local file"));
        }

        // The alternate script exists for testing the process and persistence contract.
        let script = env::var_os("QUANTA_SAM31_WORKER")
            .map(fs::read)
            .transpose()
            .map_err(unavailable)?;
        let weights_sha256 = if script.is_some() {
            let digest = env::var("QUANTA_SAM31_WEIGHTS_SHA256").map_err(unavailable)?;
            if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(unavailable("test worker checkpoint needs a SHA-256 digest"));
            }
            digest.to_ascii_lowercase()
        } else {
            if metadata.len() != WEIGHTS_BYTES {
                return Err(unavailable(
                    "SAM 3.1 checkpoint has an unexpected file size",
                ));
            }
            WEIGHTS_SHA256.to_owned()
        };
        let code = script.as_deref().unwrap_or(BUILTIN_WORKER.as_bytes());
        let model = Model {
            id: MODEL_ID.to_owned(),
            model_revision: if script.is_some() {
                "test-worker".to_owned()
            } else {
                MODEL_REVISION.to_owned()
            },
            weights_sha256,
            worker_sha256: hex::encode(Sha256::digest(code)),
        };

        Ok(Some(Self {
            python: env::var_os("QUANTA_SAM31_PYTHON").unwrap_or_else(|| "python3".into()),
            checkpoint,
            script,
            model,
        }))
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn segment(
        &self,
        width: u32,
        height: u32,
        rgb8: &[u8],
        positive: &[[f64; 2]],
        negative: &[[f64; 2]],
        seed: Option<u64>,
    ) -> Result<Inference> {
        let pixels = validate_frame(width, height, rgb8, positive, negative)?;

        let mut checkpoint = File::open(&self.checkpoint).map_err(unavailable)?;
        let mut hash = Sha256::new();
        io::copy(&mut checkpoint, &mut hash).map_err(unavailable)?;
        let actual_digest = hex::encode(hash.finalize());
        if actual_digest != self.model.weights_sha256 {
            return Err(
                unavailable("SAM 3.1 checkpoint digest differs from the pinned digest")
                    .detail("expected_sha256", self.model.weights_sha256.clone())
                    .detail("actual_sha256", actual_digest),
            );
        }

        let scratch = tempfile::tempdir().map_err(failure)?;
        let image_path = scratch.path().join("frame.png");
        let mask_path = scratch.path().join("coverage.bin");
        image::save_buffer_with_format(
            &image_path,
            rgb8,
            width,
            height,
            image::ExtendedColorType::Rgb8,
            image::ImageFormat::Png,
        )
        .map_err(failure)?;
        let request = serde_json::to_vec(&Request {
            image: &image_path,
            output: &mask_path,
            checkpoint: &self.checkpoint,
            width,
            height,
            positive_points: positive,
            negative_points: negative,
            seed,
        })
        .map_err(failure)?;

        let mut command = Command::new(&self.python);
        command.arg("-I");
        if let Some(code) = &self.script {
            let script = scratch.path().join("worker.py");
            fs::write(&script, code).map_err(failure)?;
            command.arg(script);
        } else {
            command.args(["-c", BUILTIN_WORKER]);
        }
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(unavailable)?;
        let write_result = process
            .stdin
            .take()
            .expect("worker stdin piped")
            .write_all(&request);
        let output = process.wait_with_output().map_err(failure)?;
        if !output.status.success() {
            let diagnostics = String::from_utf8_lossy(&output.stderr);
            let message = diagnostics.trim();
            let message = if message.is_empty() {
                output.status.to_string()
            } else {
                message.chars().take(4_000).collect()
            };
            return Err(match output.status.code() {
                Some(3) => unavailable(message),
                Some(4) => Error::new("no_segmentation", message).field("positive_points"),
                _ => failure(message),
            });
        }
        write_result.map_err(failure)?;
        let response: Response = serde_json::from_slice(&output.stdout).map_err(failure)?;
        if !response.preprocessing.is_object() || !response.settings.is_object() {
            return Err(failure(
                "worker did not report inference settings and preprocessing",
            ));
        }
        let mut coverage = Vec::with_capacity(pixels);
        File::open(mask_path)
            .map_err(failure)?
            .take(pixels as u64 + 1)
            .read_to_end(&mut coverage)
            .map_err(failure)?;
        if coverage.len() != pixels || coverage.iter().any(|byte| !matches!(byte, 0 | 255)) {
            return Err(failure(
                "worker returned invalid binary coverage for its input frame",
            ));
        }

        Ok(Inference {
            model: self.model.clone(),
            coverage,
            settings: response.settings,
            preprocessing: response.preprocessing,
        })
    }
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

fn unavailable(error: impl ToString) -> Error {
    Error::new("model_unavailable", error.to_string())
        .field("model")
        .detail("model", MODEL_ID)
}

fn failure(error: impl ToString) -> Error {
    Error::new("inference_failed", error.to_string()).detail("model", MODEL_ID)
}
