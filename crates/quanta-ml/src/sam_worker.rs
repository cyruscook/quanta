use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use quanta_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    Inference, MODEL_ID, MODEL_REVISION, Model, WEIGHTS_SHA256, failure, unavailable,
    validate_frame,
};

const WEIGHTS_BYTES: u64 = 3_502_755_717;
const BUILTIN_WORKER: &str = include_str!("sam31.py");
const PROTOCOL: u32 = 1;
const TIMEOUT: Duration = Duration::from_secs(600);
const IDLE: Duration = Duration::from_secs(120);
const MAX_MESSAGE: u64 = 256 * 1024;
const MAX_PIXELS: usize = 64 * 1024 * 1024;
const MAX_POINTS: usize = 4_096;
const MAX_ADMITTED: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    python: OsString,
    checkpoint: PathBuf,
    checkpoint_bytes: u64,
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
    coverage: Option<Coverage>,
}

#[derive(Deserialize)]
struct Coverage {
    format: String,
    width: u32,
    height: u32,
}

impl Worker {
    pub fn from_env() -> Result<Option<Self>> {
        let Some(checkpoint) = env::var_os("QUANTA_SAM31_CHECKPOINT") else {
            return Ok(None);
        };
        let checkpoint = fs::canonicalize(checkpoint).map_err(unavailable)?;
        let metadata = fs::metadata(&checkpoint).map_err(unavailable)?;
        if !metadata.is_file() || metadata.len() > WEIGHTS_BYTES {
            return Err(unavailable(
                "SAM 3.1 checkpoint must be a local file within the installation size limit",
            ));
        }

        let script = env::var_os("QUANTA_SAM31_WORKER")
            .map(|path| read_bounded(File::open(path)?, MAX_MESSAGE))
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
            checkpoint_bytes: metadata.len(),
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
        WorkerPool::default().segment(self, width, height, rgb8, positive, negative, seed)
    }

    fn verified_checkpoint(&self, directory: &Path) -> Result<PathBuf> {
        let mut source = File::open(&self.checkpoint)
            .map_err(unavailable)?
            .take(self.checkpoint_bytes + 1);
        let checkpoint = directory.join("verified-checkpoint");
        let mut snapshot = File::create_new(&checkpoint).map_err(unavailable)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0_u8; 1024 * 1024];
        let mut size = 0;
        loop {
            let read = source.read(&mut buffer).map_err(unavailable)?;
            if read == 0 {
                break;
            }
            size += read as u64;
            hash.update(&buffer[..read]);
            snapshot.write_all(&buffer[..read]).map_err(unavailable)?;
        }
        let actual = hex::encode(hash.finalize());
        if size != self.checkpoint_bytes || actual != self.model.weights_sha256 {
            return Err(
                unavailable("SAM 3.1 checkpoint differs from the pinned content")
                    .detail("expected_sha256", self.model.weights_sha256.as_str())
                    .detail("actual_sha256", actual),
            );
        }
        snapshot.flush().map_err(unavailable)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            snapshot
                .set_permissions(fs::Permissions::from_mode(0o400))
                .map_err(unavailable)?;
        }
        Ok(checkpoint)
    }
}

#[derive(Debug, Default)]
pub struct WorkerPool {
    state: Arc<Mutex<PoolState>>,
    admitted: AtomicUsize,
}

#[derive(Debug, Default)]
struct PoolState {
    worker: Option<Resident>,
    generation: u64,
}

struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

impl WorkerPool {
    pub fn segment(
        &self,
        worker: &Worker,
        width: u32,
        height: u32,
        rgb8: &[u8],
        positive: &[[f64; 2]],
        negative: &[[f64; 2]],
        seed: Option<u64>,
    ) -> Result<Inference> {
        let pixels = validate_frame(width, height, rgb8, positive, negative)?;
        if pixels > MAX_PIXELS || positive.len().saturating_add(negative.len()) > MAX_POINTS {
            return Err(Error::new(
                "invalid_request",
                "Segmentation input exceeds the SAM worker budget",
            )
            .field("model")
            .detail("maximum_pixels", MAX_PIXELS)
            .detail("maximum_points", MAX_POINTS));
        }
        self.admitted
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < MAX_ADMITTED).then_some(count + 1)
            })
            .map_err(|_| {
                Error::new("inference_busy", "The SAM worker queue is full").retryable(true)
            })?;
        let _slot = Slot(&self.admitted);
        let mut state = self.state.lock().map_err(failure)?;
        let scratch = tempfile::tempdir().map_err(failure)?;
        let image = scratch.path().join("frame.png");
        let output = scratch.path().join("coverage.bin");
        image::save_buffer_with_format(
            &image,
            rgb8,
            width,
            height,
            image::ExtendedColorType::Rgb8,
            image::ImageFormat::Png,
        )
        .map_err(failure)?;
        let mut request = Request {
            image: &image,
            output: &output,
            checkpoint: Path::new(""),
            width,
            height,
            positive_points: positive,
            negative_points: negative,
            seed,
        };
        let run = |resident: &mut Resident, response: Value| -> Result<Inference> {
            let response: Response = serde_json::from_value(response).map_err(failure)?;
            if !response.preprocessing.is_object() || !response.settings.is_object() {
                return Err(failure("Worker did not report settings and preprocessing"));
            }
            if worker.script.is_none()
                && !response.coverage.is_some_and(|coverage| {
                    coverage.format == "coverage-u8"
                        && coverage.width == width
                        && coverage.height == height
                })
            {
                return Err(failure(
                    "Worker reported an incompatible coverage descriptor",
                ));
            }
            let coverage = read_bounded(File::open(&output).map_err(failure)?, pixels as u64)
                .map_err(failure)?;
            if coverage.len() != pixels || coverage.iter().any(|byte| !matches!(byte, 0 | 255)) {
                return Err(failure(
                    "Worker returned invalid binary coverage for its input frame",
                ));
            }
            resident.last_used = Instant::now();
            Ok(Inference {
                model: worker.model.clone(),
                coverage,
                settings: response.settings,
                preprocessing: response.preprocessing,
            })
        };

        if worker.script.is_some() {
            let mut legacy = Resident::start(worker)?;
            request.checkpoint = &legacy.checkpoint;
            let payload = serde_json::to_value(request).map_err(failure)?;
            let response = legacy.process.one_shot(&payload)?;
            return run(&mut legacy, response);
        }

        if state
            .worker
            .as_mut()
            .is_some_and(|current| current.worker != *worker || !current.healthy())
        {
            state.worker = None;
        }
        if state.worker.is_none() {
            let resident = Resident::start(worker)?;
            state.generation = state.generation.wrapping_add(1);
            evict_when_idle(Arc::downgrade(&self.state), state.generation)?;
            state.worker = Some(resident);
        }
        let resident = state.worker.as_mut().expect("worker initialized");
        let payload = serde_json::to_value(request).map_err(failure)?;
        let result = resident
            .invoke(payload)
            .and_then(|response| run(resident, response));
        if let Err(error) = &result {
            if error.code != "no_segmentation" {
                state.worker = None;
            } else {
                resident.last_used = Instant::now();
            }
        }
        result
    }
}

fn evict_when_idle(state: Weak<Mutex<PoolState>>, generation: u64) -> Result<()> {
    thread::Builder::new()
        .name("quanta-sam-idle".to_owned())
        .spawn(move || {
            let mut wait = IDLE;
            loop {
                thread::sleep(wait);
                let Some(state) = state.upgrade() else {
                    return;
                };
                let Ok(mut state) = state.lock() else {
                    return;
                };
                if state.generation != generation {
                    return;
                }
                let Some(resident) = state.worker.as_ref() else {
                    return;
                };
                wait = IDLE.saturating_sub(resident.last_used.elapsed());
                if wait.is_zero() {
                    state.worker = None;
                    return;
                }
            }
        })
        .map_err(failure)?;
    Ok(())
}

#[derive(Debug)]
struct Resident {
    worker: Worker,
    process: Process,
    checkpoint: PathBuf,
    _installation: tempfile::TempDir,
    next_id: u64,
    last_used: Instant,
}

impl Resident {
    fn start(worker: &Worker) -> Result<Self> {
        let installation = tempfile::tempdir().map_err(unavailable)?;
        let checkpoint = worker.verified_checkpoint(installation.path())?;
        let mut command = Command::new(&worker.python);
        command.arg("-I");
        if let Some(code) = &worker.script {
            let script = installation.path().join("worker.py");
            fs::write(&script, code).map_err(failure)?;
            command.arg(script);
        } else {
            command.args(["-c", BUILTIN_WORKER]);
        }
        let process = Process::start(&mut command, worker.script.is_some())?;
        let mut resident = Self {
            worker: worker.clone(),
            process,
            checkpoint,
            _installation: installation,
            next_id: 1,
            last_used: Instant::now(),
        };
        if worker.script.is_none() {
            let hello = resident.exchange(
                "hello",
                json!({
                    "model": worker.model,
                    "checkpoint": resident.checkpoint,
                }),
                TIMEOUT,
            )?;
            if hello.get("model") != Some(&json!(worker.model))
                || hello.get("capabilities") != Some(&json!(["segment", "fresh-session", "ping"]))
            {
                return Err(failure(
                    "Worker handshake disagrees with the verified installation",
                ));
            }
            // The handshake finishes only once the pinned runtime has synchronously loaded
            // the model. The resident predictor does not use the checkpoint again.
            fs::remove_file(&resident.checkpoint).map_err(unavailable)?;
        }
        Ok(resident)
    }

    fn healthy(&mut self) -> bool {
        if self.process.exited() {
            return false;
        }
        self.exchange("ping", Value::Null, Duration::from_secs(5))
            .is_ok_and(|result| result.get("status") == Some(&json!("ready")))
    }

    fn invoke(&mut self, payload: Value) -> Result<Value> {
        self.exchange("segment", payload, TIMEOUT)
    }

    fn exchange(&mut self, method: &str, payload: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let response = self.process.exchange(
            &json!({
                "protocol": PROTOCOL,
                "id": id,
                "method": method,
                "payload": payload,
            }),
            timeout,
        )?;
        if response.get("protocol").and_then(Value::as_u64) != Some(u64::from(PROTOCOL))
            || response.get("id").and_then(Value::as_u64) != Some(id)
        {
            return Err(failure(
                "Worker reply has an unexpected protocol or request identifier",
            ));
        }
        if let Some(result) = response.get("result") {
            if method == "segment" && result.get("model") != Some(&json!(self.worker.model)) {
                return Err(failure("Worker result has unexpected model provenance"));
            }
            return Ok(result.clone());
        }
        let message = response["message"]
            .as_str()
            .unwrap_or("Worker returned an invalid reply");
        Err(match response["error"].as_str() {
            Some("model_unavailable") => unavailable(message).retryable(true),
            Some("no_segmentation") => {
                Error::new("no_segmentation", message).field("positive_points")
            }
            _ => failure(message).retryable(true),
        })
    }
}

#[derive(Debug)]
struct Process {
    child: Child,
    input: SyncSender<Vec<u8>>,
    output: Receiver<io::Result<Vec<u8>>>,
}

impl Process {
    fn start(command: &mut Command, one_shot: bool) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(unavailable)?;
        let mut stdin = child.stdin.take().expect("worker stdin piped");
        let stdout = child.stdout.take().expect("worker stdout piped");
        let (input, requests) = mpsc::sync_channel::<Vec<u8>>(1);
        let (responses, output) = mpsc::sync_channel(1);
        let process = Self {
            child,
            input,
            output,
        };
        thread::Builder::new()
            .name("quanta-sam-input".to_owned())
            .spawn(move || {
                while let Ok(bytes) = requests.recv() {
                    if stdin.write_all(&bytes).is_err() || one_shot {
                        return;
                    }
                }
            })
            .map_err(failure)?;
        thread::Builder::new()
            .name("quanta-sam-output".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = Vec::new();
                    let result = if one_shot {
                        read_bounded(&mut reader, MAX_MESSAGE)
                    } else {
                        (&mut reader)
                            .take(MAX_MESSAGE + 1)
                            .read_until(b'\n', &mut line)
                            .and_then(|size| {
                                if size == 0 {
                                    Err(io::Error::new(
                                        io::ErrorKind::UnexpectedEof,
                                        "Worker closed its output",
                                    ))
                                } else if size as u64 > MAX_MESSAGE {
                                    Err(io::Error::new(
                                        io::ErrorKind::InvalidData,
                                        "Worker reply exceeds its size limit",
                                    ))
                                } else {
                                    Ok(line)
                                }
                            })
                    };
                    let done = one_shot || result.is_err();
                    if responses.send(result).is_err() || done {
                        return;
                    }
                }
            })
            .map_err(failure)?;
        Ok(process)
    }

    fn send(&self, request: &Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(request).map_err(failure)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_MESSAGE {
            return Err(failure("Worker request exceeds its size limit"));
        }
        self.input.try_send(bytes).map_err(failure)
    }

    fn receive(&self, deadline: Instant) -> Result<Vec<u8>> {
        self.output
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|error| failure(error).retryable(true))?
            .map_err(|error| failure(error).retryable(true))
    }

    fn exchange(&self, request: &Value, timeout: Duration) -> Result<Value> {
        let deadline = Instant::now() + timeout;
        self.send(request)?;
        serde_json::from_slice(&self.receive(deadline)?).map_err(failure)
    }

    fn one_shot(&mut self, request: &Value) -> Result<Value> {
        let deadline = Instant::now() + TIMEOUT;
        self.send(request)?;
        let bytes = self.receive(deadline);
        let status = self.wait(deadline)?;
        match status.code() {
            Some(0) => serde_json::from_slice(&bytes?).map_err(failure),
            Some(3) => Err(unavailable("Worker runtime is unavailable")),
            Some(4) => Err(
                Error::new("no_segmentation", "Worker did not select an object")
                    .field("positive_points"),
            ),
            _ => Err(failure(status).retryable(true)),
        }
    }

    fn wait(&mut self, deadline: Instant) -> Result<ExitStatus> {
        loop {
            if let Some(status) = self.child.try_wait().map_err(failure)? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(failure("Worker exceeded its deadline").retryable(true));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_bounded(reader: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Worker data exceeds its size limit",
        ));
    }
    Ok(bytes)
}

#[cfg(all(test, unix))]
mod tests;
