#![allow(dead_code)]

use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quanta_service::{Command, Service};
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command as Process},
    time::{sleep, timeout},
};

pub const CLI: &str = env!("CARGO_BIN_EXE_conformance-quanta");
pub const MCP: &str = env!("CARGO_BIN_EXE_conformance-quanta-mcp");
pub const DEADLINE: Duration = Duration::from_secs(10);
const WORKER_VARIABLES: [&str; 7] = [
    "QUANTA_SAM31_WORKER",
    "QUANTA_SAM31_CHECKPOINT",
    "QUANTA_SAM31_WEIGHTS_SHA256",
    "QUANTA_SAM31_PYTHON",
    "QUANTA_SAM31_TEST_CALLS",
    "QUANTA_SAM31_TEST_RELEASE",
    "QUANTA_DISABLE_INFERENCE",
];

pub fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(path)
}

pub fn store_object(document: &Path, digest: &str) -> PathBuf {
    document
        .join("objects/sha256")
        .join(&digest[..2])
        .join(&digest[2..4])
        .join(digest)
}

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug, PartialEq)]
pub struct Reply {
    pub body: Value,
    pub error: bool,
}

impl Reply {
    #[track_caller]
    pub fn success(self) -> Value {
        assert!(!self.error, "unexpected application failure: {}", self.body);
        self.body
    }
}

#[derive(Clone, Copy)]
pub enum Transport {
    Service,
    Cli,
    Mcp,
}

#[derive(Default)]
pub struct ProcessEnvironment {
    pub clear_worker_env: bool,
    pub unset: Vec<&'static str>,
    pub values: Vec<(&'static str, OsString)>,
}

impl ProcessEnvironment {
    pub fn command(&self, executable: &str) -> Process {
        let mut command = Process::new(executable);
        command.kill_on_drop(true);
        if self.clear_worker_env {
            for variable in WORKER_VARIABLES {
                command.env_remove(variable);
            }
        }
        for variable in &self.unset {
            command.env_remove(variable);
        }
        for (variable, value) in &self.values {
            command.env(variable, value);
        }
        command
    }
}

impl Transport {
    pub async fn call(
        self,
        command: Command,
        request: Value,
        config: &ProcessEnvironment,
    ) -> Reply {
        match self {
            Self::Service => match Service::new().execute(command, request) {
                Ok(body) => Reply { body, error: false },
                Err(error) => Reply {
                    body: json!({"error": error}),
                    error: true,
                },
            },
            Self::Cli => {
                let mut child = config
                    .command(CLI)
                    .args([command.name(), "--json", "-"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("spawn CLI");
                let mut stdin = child.stdin.take().expect("CLI stdin");
                stdin
                    .write_all(&serde_json::to_vec(&request).unwrap())
                    .await
                    .unwrap();
                drop(stdin);
                let output = child.wait_with_output().await.expect("read CLI response");
                let body = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
                    panic!(
                        "{command} did not produce one JSON value: {error}; stderr: {}",
                        String::from_utf8_lossy(&output.stderr)
                    )
                });
                let error = !output.status.success();
                if error {
                    assert!(
                        !output.stderr.is_empty(),
                        "{command} omitted failure diagnostics"
                    );
                }
                Reply { body, error }
            }
            Self::Mcp => {
                let client =
                    ().serve(TokioChildProcess::new(config.command(MCP)).unwrap())
                        .await
                        .unwrap();
                let response = client
                    .call_tool(
                        CallToolRequestParams::new(command.mcp_name()).with_arguments(
                            request.as_object().expect("MCP requires an object").clone(),
                        ),
                    )
                    .await
                    .unwrap_or_else(|error| {
                        panic!("{command} failed at MCP protocol layer: {error}")
                    });
                client.cancel().await.unwrap();
                let body = response
                    .structured_content
                    .expect("MCP tool result includes structuredContent");
                let error = response.is_error.unwrap_or(false);
                let previews = [
                    "/preview",
                    "/aligned_previews/left",
                    "/aligned_previews/right",
                ]
                .into_iter()
                .filter_map(|path| body.pointer(path))
                .filter(|preview| {
                    preview["mime_type"] == "image/png"
                        && preview["path"]
                            .as_str()
                            .is_some_and(|path| fs::metadata(path).unwrap().len() <= 1024 * 1024)
                });
                let images = response.content.iter().filter_map(|block| block.as_image());
                let previews: Vec<_> = previews.collect();
                let images: Vec<_> = images.collect();
                assert_eq!(
                    previews.len(),
                    images.len(),
                    "{command} image preview count"
                );
                for (preview, image) in previews.into_iter().zip(images) {
                    assert_eq!(image.mime_type, "image/png");
                    assert_eq!(
                        preview["digest"],
                        sha256(&STANDARD.decode(&image.data).unwrap())
                    );
                }
                Reply { body, error }
            }
        }
    }
}

pub async fn until<T>(mut check: impl FnMut() -> Option<T>) -> T {
    timeout(DEADLINE, async {
        loop {
            if let Some(result) = check() {
                return result;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("recovery fixture deadline")
}

pub async fn open_chart(
    transport: Transport,
    document: &Path,
    config: &ProcessEnvironment,
) -> Value {
    transport
        .call(
            Command::Open,
            json!({"document": document, "source": fixture("raster/asymmetric-rgba.png")}),
            config,
        )
        .await
        .success()
}

pub struct McpProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl McpProcess {
    pub async fn start(config: &ProcessEnvironment) -> Self {
        let mut child = config
            .command(MCP)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let mut process = Self {
            child,
            stdin,
            stdout,
        };
        process
            .send(json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                           "clientInfo": {"name": "fault-fixture", "version": "1"}}
            }))
            .await;
        assert_eq!(
            process.read().await["result"]["serverInfo"]["name"],
            "quanta-mcp"
        );
        process
            .send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
            .await;
        process
    }

    pub async fn send(&mut self, request: Value) {
        self.stdin
            .write_all(&serde_json::to_vec(&request).unwrap())
            .await
            .unwrap();
        self.stdin.write_all(b"\n").await.unwrap();
        self.stdin.flush().await.unwrap();
    }

    pub async fn read(&mut self) -> Value {
        let mut line = String::new();
        timeout(DEADLINE, self.stdout.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("MCP reply: {error}: {line}"))
    }

    pub async fn call(&mut self, id: u32, command: Command, request: &Value) {
        self.send(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": command.mcp_name(), "arguments": request}
        }))
        .await;
    }
    pub fn disconnect(self) -> Child {
        self.child
    }

    pub async fn kill(mut self) {
        self.child.kill().await.unwrap();
    }
}

pub struct FakeWorker {
    pub enabled: ProcessEnvironment,
    pub disabled: ProcessEnvironment,
    calls: PathBuf,
    release: PathBuf,
}

impl FakeWorker {
    pub fn new(directory: &Path) -> Self {
        let checkpoint = directory.join("fake-worker-checkpoint");
        let calls = directory.join("fake-worker-pids");
        let release = directory.join("fake-worker-release");
        let weights = b"Quanta conformance test worker";
        fs::write(&checkpoint, weights).unwrap();
        let disabled = ProcessEnvironment {
            clear_worker_env: true,
            values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
            ..Default::default()
        };
        let enabled = ProcessEnvironment {
            clear_worker_env: true,
            values: vec![
                (
                    "QUANTA_SAM31_WORKER",
                    fixture("sam31/fake_worker.py").into_os_string(),
                ),
                ("QUANTA_SAM31_CHECKPOINT", checkpoint.into_os_string()),
                ("QUANTA_SAM31_WEIGHTS_SHA256", sha256(weights).into()),
                ("QUANTA_SAM31_TEST_CALLS", calls.clone().into_os_string()),
                (
                    "QUANTA_SAM31_TEST_RELEASE",
                    release.clone().into_os_string(),
                ),
            ],
            ..Default::default()
        };
        Self {
            enabled,
            disabled,
            calls,
            release,
        }
    }

    pub fn pids(&self) -> Vec<u32> {
        fs::read_to_string(&self.calls)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.parse().ok())
            .collect()
    }

    pub fn release(&self) {
        fs::write(&self.release, []).unwrap();
    }
}
