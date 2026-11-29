use super::*;

use std::os::unix::fs::PermissionsExt;

const FAKE_WORKER: &str = r#"#!/usr/bin/env python3
import hashlib
import json
import os
from pathlib import Path
import sys
count = 0
for line in sys.stdin:
    request = json.loads(line)
    payload = request["payload"]
    reply = {"protocol": 1, "id": request["id"]}
    if request["method"] == "hello":
        model = payload["model"]
        weights = hashlib.sha256(Path(payload["checkpoint"]).read_bytes()).hexdigest()
        reply["result"] = {"model": model, "capabilities": ["segment", "fresh-session", "ping"]}
    elif request["method"] == "ping":
        reply["result"] = {"status": "ready"}
    elif payload["seed"] == 2:
        Path(payload["output"]).write_bytes(b"\x7f")
        reply["result"] = {
            "model": model, "settings": {}, "preprocessing": {},
            "coverage": {"format": "coverage-u8", "width": 1, "height": 1},
        }
    else:
        count += 1
        Path(payload["output"]).write_bytes(bytes([255 if count % 2 else 0]))
        reply["result"] = {
            "model": model,
            "settings": {
                "pid": os.getpid(),
                "count": count,
                "weights": weights,
            },
            "preprocessing": {},
            "coverage": {"format": "coverage-u8", "width": 1, "height": 1},
        }
    print(json.dumps(reply), flush=True)
"#;

fn fake_worker(directory: &Path) -> Worker {
    let source = directory.join("external-weights");
    let bytes = b"stable";
    fs::write(&source, bytes).unwrap();
    let executable = directory.join("worker");
    fs::write(&executable, FAKE_WORKER).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    Worker {
        python: executable.into_os_string(),
        checkpoint: source,
        checkpoint_bytes: bytes.len() as u64,
        script: None,
        model: Model {
            id: MODEL_ID.into(),
            model_revision: "mock-worker".into(),
            weights_sha256: hex::encode(Sha256::digest(bytes)),
            worker_sha256: hex::encode(Sha256::digest(FAKE_WORKER)),
        },
    }
}

#[test]
fn worker_keeps_verified_weights_reinvokes_and_restarts_after_invalid_raster() {
    if Command::new("python3").arg("--version").output().is_err() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let worker = fake_worker(scratch.path());
    let pool = WorkerPool::default();
    let infer = |seed| pool.segment(&worker, 1, 1, &[17; 3], &[[0.0; 2]], &[], Some(seed));
    let first = infer(0).unwrap();
    fs::write(&worker.checkpoint, b"racing").unwrap();
    let again = infer(0).unwrap();
    assert_eq!(first.settings["pid"], again.settings["pid"]);
    assert_eq!(again.settings["count"], 2);
    assert_eq!(again.settings["weights"], worker.model.weights_sha256);
    assert_eq!(first.coverage, [255]);
    assert_eq!(again.coverage, [0]);

    assert_eq!(infer(2).unwrap_err().code, "inference_failed");
    assert_eq!(infer(0).unwrap_err().code, "model_unavailable");
    fs::write(&worker.checkpoint, b"stable").unwrap();
    let restarted = infer(0).unwrap();
    assert_ne!(first.settings["pid"], restarted.settings["pid"]);
    assert_eq!(restarted.settings["count"], 1);
}

#[test]
fn worker_protocol_times_out_and_rejects_oversized_messages() {
    let mut command = Command::new("sh");
    command.args(["-c", "read line; while :; do :; done"]);
    let process = Process::start(&mut command, false).unwrap();
    let error = process
        .exchange(&json!({}), Duration::from_millis(25))
        .unwrap_err();
    assert_eq!(error.code, "inference_failed");
    assert!(error.retryable);
    drop(process);

    let mut command = Command::new("sh");
    command.args(["-c", "read line; head -c 262145 /dev/zero"]);
    let process = Process::start(&mut command, false).unwrap();
    let error = process
        .exchange(&json!({}), Duration::from_secs(2))
        .unwrap_err();
    assert_eq!(error.code, "inference_failed");
    assert!(error.message.contains("size limit"));
}
