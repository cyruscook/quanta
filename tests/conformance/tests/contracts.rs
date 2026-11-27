use std::{
    collections::{BTreeMap, HashMap},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use quanta_service::{Command, Service};
use rmcp::{ServiceExt, model::CallToolRequestParams, transport::TokioChildProcess};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command as Process,
};

const CLI: &str = env!("CARGO_BIN_EXE_conformance-quanta");
const MCP: &str = env!("CARGO_BIN_EXE_conformance-quanta-mcp");
const WORKER_VARIABLES: [&str; 7] = [
    "QUANTA_SAM31_WORKER",
    "QUANTA_SAM31_CHECKPOINT",
    "QUANTA_SAM31_WEIGHTS_SHA256",
    "QUANTA_SAM31_PYTHON",
    "QUANTA_SAM31_TEST_CALLS",
    "QUANTA_SAM31_TEST_RELEASE",
    "QUANTA_DISABLE_INFERENCE",
];

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(path)
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[derive(Debug, PartialEq)]
struct Reply {
    body: Value,
    error: bool,
}

impl Reply {
    #[track_caller]
    fn success(self) -> Value {
        assert!(!self.error, "unexpected application failure: {}", self.body);
        self.body
    }
}

#[derive(Clone, Copy)]
enum Transport {
    Service,
    Cli,
    Mcp,
}

#[derive(Default)]
struct ProcessEnvironment {
    clear_worker_env: bool,
    values: Vec<(&'static str, OsString)>,
}

impl ProcessEnvironment {
    fn command(&self, executable: &str) -> Process {
        let mut command = Process::new(executable);
        command.kill_on_drop(true);
        if self.clear_worker_env {
            for variable in WORKER_VARIABLES {
                command.env_remove(variable);
            }
        }
        for (variable, value) in &self.values {
            command.env(variable, value);
        }
        command
    }
}

impl Transport {
    async fn call(self, command: Command, request: Value, config: &ProcessEnvironment) -> Reply {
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
                        CallToolRequestParams::new(format!("quanta_{command}")).with_arguments(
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
                .filter(|preview| preview["mime_type"] == "image/png");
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

#[derive(Deserialize)]
struct Workflow {
    source: String,
    source_sha256: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    id: String,
    command: String,
    request: Value,
    #[serde(default)]
    expect: BTreeMap<String, Value>,
    #[serde(default)]
    error: bool,
}

fn resolve(value: &Value, values: &HashMap<String, Value>) -> Value {
    match value {
        Value::String(value) if value.starts_with('$') => {
            let reference = &value[1..];
            let (name, pointer) = reference.split_once('/').unwrap_or((reference, ""));
            let pointer = if pointer.is_empty() {
                String::new()
            } else {
                format!("/{pointer}")
            };
            values[name]
                .pointer(&pointer)
                .unwrap_or_else(|| panic!("missing reference {value}"))
                .clone()
        }
        Value::Array(values_to_resolve) => Value::Array(
            values_to_resolve
                .iter()
                .map(|value| resolve(value, values))
                .collect(),
        ),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(name, value)| (name.clone(), resolve(value, values)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

#[tokio::test]
async fn shared_fixture_across_service_cli_and_mcp() {
    let workflow: Workflow =
        serde_json::from_slice(&fs::read(fixture("raster/transport.json")).unwrap()).unwrap();
    let source = fixture(&workflow.source).canonicalize().unwrap();
    assert_eq!(sha256(&fs::read(&source).unwrap()), workflow.source_sha256);

    let mcp_client = ().serve(TokioChildProcess::new(Process::new(MCP)).unwrap()).await.unwrap();
    let tools = mcp_client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), Command::ALL.len());
    for command in Command::ALL {
        let name = format!("quanta_{command}");
        let tool = tools
            .iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("missing tool {name}"));
        assert_eq!(*tool.input_schema, command.input_schema());
        assert_eq!(tool.input_schema["type"], "object");
        assert!(tool.input_schema["properties"].get("document").is_some());
    }
    mcp_client.cancel().await.unwrap();

    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("chart.quanta");
    let destination = temp.path().join("delivery.png");
    let mut baseline = Vec::new();
    for (index, transport) in [Transport::Service, Transport::Cli, Transport::Mcp]
        .into_iter()
        .enumerate()
    {
        let mut bindings = HashMap::from([
            ("document".into(), json!(document)),
            ("source".into(), json!(source)),
            ("destination".into(), json!(destination)),
        ]);
        for (step_index, step) in workflow.steps.iter().enumerate() {
            let request = resolve(&step.request, &bindings);
            bindings.insert(format!("{}_request", step.id), request.clone());
            let reply = transport
                .call(
                    step.command.parse().unwrap(),
                    request,
                    &ProcessEnvironment::default(),
                )
                .await;
            assert_eq!(reply.error, step.error, "step {}: {}", step.id, reply.body);
            assert!(
                bindings
                    .insert(step.id.clone(), reply.body.clone())
                    .is_none()
            );
            for (pointer, expected) in &step.expect {
                assert_eq!(
                    reply.body.pointer(pointer),
                    Some(&resolve(expected, &bindings)),
                    "step {} at {pointer}",
                    step.id
                );
            }
            if index == 0 {
                baseline.push(reply);
            } else {
                assert_eq!(
                    reply, baseline[step_index],
                    "step {} differs across transports",
                    step.id
                );
            }
        }
        let exported_bytes = fs::read(&destination).unwrap();
        assert_eq!(
            bindings["encoded"]["digest"],
            sha256(&exported_bytes),
            "export receipt disagrees with the published file"
        );
        let exported = image::load_from_memory(&exported_bytes).unwrap().to_rgba8();
        assert_eq!((8, 6), exported.dimensions());
        assert_eq!(exported.get_pixel(7, 5)[3], 0);
        assert_eq!(exported.get_pixel(7, 0)[3], 128);
        fs::remove_file(&destination).unwrap();
        fs::remove_dir_all(&document).unwrap();
    }
}

async fn open_chart(document: &Path, config: &ProcessEnvironment) -> Value {
    Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": fixture("raster/asymmetric-rgba.png")}),
            config,
        )
        .await
        .success()
}

fn revision(reply: &Value) -> &str {
    reply["revision"]["id"]
        .as_str()
        .expect("missing revision ID")
}

fn apply_exposure(document: &Path, base: &str, ev: f64, mask: Option<&str>) -> Value {
    json!({
        "document": document,
        "base_revision": base,
        "edits": [{"action": "insert", "node": {
            "id": "face_light", "type": "exposure", "version": 1, "params": {"ev": ev}, "mask": mask
        }}]
    })
}

#[tokio::test]
async fn competing_saves_preserve_both_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("race.quanta");
    let config = ProcessEnvironment::default();
    let baseline = open_chart(&document, &config).await;
    let head = revision(&baseline);

    let (first, second) = tokio::join!(
        Transport::Cli.call(
            Command::Apply,
            apply_exposure(&document, head, 0.25, None),
            &config
        ),
        Transport::Mcp.call(
            Command::Apply,
            apply_exposure(&document, head, 0.5, None),
            &config
        )
    );
    let first = first.success();
    let second = second.success();
    let request_save =
        |id: &str| json!({"document": document, "revision": id, "expected_head": head});
    let (left, right) = tokio::join!(
        Transport::Mcp.call(Command::Save, request_save(revision(&first)), &config),
        Transport::Cli.call(Command::Save, request_save(revision(&second)), &config)
    );
    let (winner, loser) = if left.error {
        (right, left)
    } else {
        (left, right)
    };
    let winner = winner.success();
    assert!(loser.error);
    assert_eq!(loser.body["error"]["code"], "head_conflict");
    assert_eq!(
        loser.body["error"]["details"]["observed_head"],
        revision(&winner)
    );
    for reply in [&first, &second] {
        let reopened = Transport::Cli
            .call(
                Command::Describe,
                json!({"document": document, "revision": revision(reply)}),
                &config,
            )
            .await
            .success();
        assert_eq!(reopened["head"], revision(&winner));
        assert_eq!(revision(&reopened), revision(reply));
    }
}

async fn send_mcp(stdin: &mut tokio::process::ChildStdin, request: Value) {
    stdin
        .write_all(&serde_json::to_vec(&request).unwrap())
        .await
        .unwrap();
    stdin.write_all(b"\n").await.unwrap();
    stdin.flush().await.unwrap();
}

#[tokio::test]
async fn segmentation_survives_mcp_disconnect_and_cli_retry() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("inference.quanta");
    let checkpoint = temp.path().join("test-weights");
    let weights = b"quanta test worker checkpoint";
    fs::write(&checkpoint, weights).unwrap();
    let calls = temp.path().join("calls");
    let release = temp.path().join("release");
    let off = ProcessEnvironment {
        clear_worker_env: true,
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
    };
    let on = ProcessEnvironment {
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
    };
    let opened = open_chart(&document, &off).await;
    let baseline = revision(&opened);
    let rendered = Transport::Cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline
            }),
            &off,
        )
        .await
        .success();
    let request = json!({
        "document": document,
        "revision": baseline,
        "frame": rendered["frame"]["id"],
        "model": "sam3.1",
        "positive_points": [[1.5, 2.5]],
        "idempotency_key": "disconnect"
    });

    let mut child = on
        .command(MCP)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    send_mcp(
        &mut stdin,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                       "clientInfo": {"name": "disconnect-fixture", "version": "1"}}
        }),
    )
    .await;
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(10), stdout.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    let initialized: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(initialized["result"]["serverInfo"]["name"], "quanta-mcp");
    send_mcp(
        &mut stdin,
        json!({
            "jsonrpc": "2.0", "method": "notifications/initialized"
        }),
    )
    .await;
    send_mcp(
        &mut stdin,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "quanta_segment", "arguments": request}
        }),
    )
    .await;
    tokio::time::timeout(Duration::from_secs(10), async {
        while fs::metadata(&calls).map_or(true, |metadata| metadata.len() == 0) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("segmentation worker was not invoked");
    drop(stdout);
    drop(stdin);
    fs::write(release, []).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(10), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );

    let recovered = Transport::Cli
        .call(Command::Segment, request.clone(), &off)
        .await
        .success();
    let repeated = Transport::Mcp
        .call(Command::Segment, request.clone(), &on)
        .await
        .success();
    assert_eq!(recovered, repeated);
    assert_eq!(recovered["mask_ids"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(calls).unwrap().lines().count(), 1);
    let mut changed_prompt = request;
    changed_prompt["positive_points"] = json!([[3.5, 2.5]]);
    let conflict = Transport::Cli
        .call(Command::Segment, changed_prompt, &on)
        .await;
    assert!(conflict.error);
    assert_eq!(conflict.body["error"]["code"], "idempotency_conflict");
}

#[tokio::test]
async fn raw_portrait_real_worker_acceptance() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("portrait.quanta");
    let online = ProcessEnvironment {
        clear_worker_env: true,
        ..Default::default()
    };
    let offline = ProcessEnvironment {
        clear_worker_env: true,
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
    };
    let cli = Transport::Cli;
    let reference: Value = serde_json::from_slice(
        &fs::read(fixture("raw/portrait-replay.json"))
            .expect("RAW portrait replay reference manifest"),
    )
    .unwrap();
    let labeled_case: Value = serde_json::from_slice(
        &fs::read(fixture(
            reference["segmentation_reference"].as_str().unwrap(),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(reference["source_sha256"], labeled_case["source_sha256"]);
    let source = fixture(reference["source"].as_str().unwrap());
    assert!(
        source.is_file(),
        "missing required RAW portrait {}",
        source.display()
    );
    let opened = cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &online,
        )
        .await
        .success();
    assert_eq!(
        opened["source"]["identity"]["interpretation"]["domain"],
        "raw"
    );
    assert!(
        opened["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|model| { model["id"] == "cpu-point-v1" }),
        "CPU point-guided segmentation is unavailable: {}",
        opened["model_discovery_error"]
    );
    assert_eq!(
        opened["source"]["identity"]["digest"],
        reference["source_sha256"]
    );
    assert_eq!(opened["renderer_version"], reference["renderer_version"]);
    assert_eq!(opened["renderer_available"], true);
    let baseline = revision(&opened);

    let first_preview = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline
            }),
            &online,
        )
        .await
        .success();
    assert_eq!(first_preview["frame"]["width"], 256);
    assert_eq!(first_preview["frame"]["height"], 320);
    let mut segment_request = labeled_case["normalized_request"].clone();
    segment_request["document"] = json!(document);
    segment_request["revision"] = json!(baseline);
    segment_request["frame"] = first_preview["frame"]["id"].clone();
    segment_request["idempotency_key"] = json!("face-1");
    let segmented = cli
        .call(Command::Segment, segment_request.clone(), &online)
        .await
        .success();
    assert_eq!(
        segmented["metadata"]["model"]["weights_sha256"],
        labeled_case["weights_sha256"]
    );
    let mask = segmented["mask_ids"][0]
        .as_str()
        .expect("segmentation did not produce a mask");
    let with_mask = cli
        .call(Command::Describe, json!({"document": document}), &online)
        .await
        .success();
    let mask_digest = with_mask["masks"][mask]["kind"]["digest"]
        .as_str()
        .expect("missing materialized mask digest");
    assert_eq!(segmented["metadata"]["raster_digest"], mask_digest);

    let overlay = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline, "overlay": mask
            }),
            &online,
        )
        .await
        .success();
    assert_eq!(overlay["preview"]["mime_type"], "image/png");
    let coverage = cli
        .call(
            Command::Render,
            json!({"document": document, "revision": baseline, "coverage": mask}),
            &online,
        )
        .await
        .success();
    assert_labeled_coverage(&coverage, &labeled_case);
    let first = cli
        .call(
            Command::Apply,
            apply_exposure(
                &document,
                baseline,
                reference["edit"]["insert_ev"].as_f64().unwrap(),
                Some(mask),
            ),
            &online,
        )
        .await
        .success();
    let edited = cli
        .call(
            Command::Apply,
            json!({
                "document": document, "base_revision": revision(&first),
                "edits": [{"action": "set", "node_id": "face_light", "params": {"ev": reference["edit"]["final_ev"]}}]
            }),
            &online,
        )
        .await
        .success();
    let head = revision(&edited);
    assert_eq!(reference["expected"]["head"], head);
    assert_eq!(
        reference["expected"]["recipe_digest"],
        edited["revision"]["recipe_digest"]
    );
    assert_eq!(reference["expected"]["mask_digest"], mask_digest);
    cli.call(
        Command::Save,
        json!({
            "document": document, "revision": head, "expected_head": baseline
        }),
        &online,
    )
    .await
    .success();

    let full_request = json!({"document": document, "revision": head, "quality": "exact"});
    let full_original = cli
        .call(Command::Render, full_request.clone(), &online)
        .await
        .success();
    assert_eq!(full_original["pixels"]["format"], "rgba-f32-le");
    let reference_pixels = packed_pixels(&full_original);
    assert_eq!(full_original["pixel_digest"], sha256(&reference_pixels));
    assert_eq!(
        full_original["pixel_digest"],
        reference["expected"]["pixel_digest"]
    );
    assert_ne!(full_original["pixel_digest"], first_preview["pixel_digest"]);
    fs::remove_dir_all(document.join("cache")).unwrap();

    let reopened = cli
        .call(Command::Open, json!({"document": document}), &offline)
        .await
        .success();
    assert_eq!(reopened["head"], head);
    assert_eq!(reopened["models"], json!([]));
    assert_eq!(
        reopened["revision"]["recipe_digest"],
        edited["revision"]["recipe_digest"]
    );
    assert_eq!(reopened["masks"][mask]["kind"]["digest"], mask_digest);
    let replayed_segmentation = cli
        .call(Command::Segment, segment_request.clone(), &offline)
        .await
        .success();
    assert_eq!(segmented, replayed_segmentation);
    let mut new_request = segment_request;
    new_request["idempotency_key"] = json!("face-2");
    let rejected = cli.call(Command::Segment, new_request, &offline).await;
    assert!(rejected.error);
    assert_eq!(rejected.body["error"]["code"], "model_unavailable");
    let replayed = cli
        .call(Command::Render, full_request.clone(), &offline)
        .await
        .success();
    assert_eq!(replayed["pixel_digest"], full_original["pixel_digest"]);
    assert_eq!(packed_pixels(&replayed), reference_pixels);

    let region = &reference["exact_region"];
    let [x, y, width, height] =
        ["x", "y", "width", "height"].map(|key| region[key].as_u64().unwrap() as usize);
    let mut region_request = full_request;
    region_request["region"] = region.clone();
    let exact = cli
        .call(Command::Render, region_request, &offline)
        .await
        .success();
    let coverage = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": head, "region": region, "coverage": mask
            }),
            &offline,
        )
        .await
        .success();
    let mask_pixels = packed_pixels(&coverage);
    assert!(
        mask_pixels
            .chunks_exact(16)
            .any(|pixel| coverage_value(pixel) == 0.0)
    );
    assert!(
        mask_pixels
            .chunks_exact(16)
            .any(|pixel| coverage_value(pixel) > 0.0)
    );
    assert_eq!(exact["frame"]["width"], width);
    assert_eq!(exact["frame"]["height"], height);
    let mut crop = Vec::new();
    for row in y..y + height {
        let start = (row * 256 + x) * 16;
        crop.extend_from_slice(&reference_pixels[start..start + width * 16]);
    }
    let exact_pixels = packed_pixels(&exact);
    assert_eq!(exact["pixel_digest"], sha256(&exact_pixels));
    assert_region_pixels(width, height, &crop, &exact_pixels);

    let destination = temp.path().join("portrait.jpg");
    let exported = cli
        .call(
            Command::Export,
            json!({
                "document": document, "revision": head, "destination": destination, "format": "jpeg",
                "jpeg_quality": 85
            }),
            &offline,
        )
        .await
        .success();
    assert_eq!(exported["width"], 256);
    assert_eq!(exported["height"], 320);
    assert_eq!(exported["quality"], 85);
    assert_eq!(exported["digest"], sha256(&fs::read(&destination).unwrap()));
    assert_eq!(image::image_dimensions(&destination).unwrap(), (256, 320));
    eprintln!(
        "RAW portrait replay head {head}, mask {mask_digest}, pixels {}",
        full_original["pixel_digest"]
    );
}

fn assert_labeled_coverage(render: &Value, labeled_case: &Value) {
    let label = labeled_case["reference"].as_str().unwrap();
    let label_bytes = fs::read(fixture(&format!("raw/{label}"))).unwrap();
    assert_eq!(labeled_case["reference_sha256"], sha256(&label_bytes));
    let label = image::load_from_memory(&label_bytes).unwrap().to_luma8();
    assert_eq!(render["frame"]["width"], label.width());
    assert_eq!(render["frame"]["height"], label.height());

    let actual = packed_pixels(render);
    assert_eq!(actual.len(), label.len() * 16);
    let mut intersection = 0;
    let mut union = 0;
    for (pixel, labeled) in actual.chunks_exact(16).zip(label.as_raw()) {
        let covered = coverage_value(pixel) > 0.5;
        let expected = *labeled > 127;
        intersection += usize::from(covered && expected);
        union += usize::from(covered || expected);
    }
    assert!(union > 0);
    let iou = intersection as f64 / union as f64;
    let minimum = labeled_case["minimum_iou"].as_f64().unwrap();
    assert!(
        iou >= minimum,
        "portrait mask IoU {iou:.3} is below {minimum:.3}"
    );
}

fn coverage_value(pixel: &[u8]) -> f32 {
    f32::from_le_bytes(pixel[..4].try_into().unwrap())
}

fn packed_pixels(render: &Value) -> Vec<u8> {
    fs::read(
        render["pixels"]["path"]
            .as_str()
            .expect("pixel artifact path"),
    )
    .unwrap()
}

fn assert_region_pixels(width: usize, height: usize, expected: &[u8], actual: &[u8]) {
    assert_eq!(expected.len(), width * height * 16);
    assert_eq!(actual.len(), expected.len());
    if expected == actual {
        return;
    }

    let directory = tempfile::tempdir().unwrap().keep();
    let unpack = |bytes: &[u8]| -> Vec<f32> {
        bytes
            .chunks_exact(4)
            .map(|bits| f32::from_le_bytes(bits.try_into().unwrap()))
            .collect()
    };
    let expected = unpack(expected);
    let actual = unpack(actual);
    let difference: Vec<_> = expected
        .iter()
        .zip(&actual)
        .map(|(left, right)| (left - right).abs())
        .collect();
    let (worst, delta) = difference
        .iter()
        .copied()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .unwrap();
    for (name, source) in [
        ("reference", &expected),
        ("actual", &actual),
        ("difference", &difference),
    ] {
        let mut pixels = Vec::with_capacity(source.len());
        for sample in source {
            pixels.push((sample.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        if name == "difference" {
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels).unwrap();
        image.save(directory.join(format!("{name}.png"))).unwrap();
    }
    panic!(
        "Region pixels differ. Largest absolute difference {delta} at ({}, {}), channel {}. Images saved in {}",
        worst / 4 % width,
        worst / 4 / width,
        worst % 4,
        directory.display()
    );
}
