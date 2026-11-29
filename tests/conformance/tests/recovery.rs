#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

mod common;

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio};

use common::{
    CLI, DEADLINE, FakeWorker, McpProcess, ProcessEnvironment, Transport, fixture, open_chart,
    sha256, store_object, until,
};
use quanta_service::Command;
use serde_json::{Value, json};
use tokio::{io::AsyncWriteExt, process::Command as Process, time::timeout};

async fn masked_exposure(
    transport: Transport,
    document: &Path,
    base: &Value,
    mask: Option<&Value>,
    config: &ProcessEnvironment,
) -> Value {
    transport.call(
        Command::Apply,
        json!({"document": document, "base_revision": base, "edits":
            [{"action": "insert", "node": {
                "type": "exposure", "id": "recovery-lift", "version": 1, "params": {"ev": 0.5}, "mask": mask
            }}]
        }),
        config,
    ).await.success()
}

#[tokio::test]
async fn missing_and_corrupt_materialized_mask_fail_without_displacing_head() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("blob-recovery.quanta");
    let normal = ProcessEnvironment {
        clear_worker_env: true,
        ..Default::default()
    };
    let disabled = ProcessEnvironment {
        clear_worker_env: true,
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
        ..Default::default()
    };
    let source = fixture("sam31/orange-ball.png");
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &normal,
        )
        .await
        .success();
    let head = &opened["head"];
    let preview = Transport::Mcp
        .call(
            Command::Render,
            json!({"document": document, "revision": head}),
            &normal,
        )
        .await
        .success();
    let predicted = Transport::Cli.call(Command::Segment, json!({
        "document": document, "revision": head, "frame": preview["frame"]["id"], "model": "cpu-point-v1",
        "idempotency_key": "restore", "positive_points": [[88.5, 82.5]], "negative_points": [[193.5, 115.5], [23.5, 35.5]]
    }), &normal).await.success();

    let digest = predicted["metadata"]["raster_digest"].as_str().unwrap();
    let blob = store_object(&document, digest);
    let original = fs::read(&blob).unwrap();
    assert_eq!(sha256(&original), digest);

    let candidate = masked_exposure(
        Transport::Mcp,
        &document,
        head,
        Some(&predicted["mask_ids"][0]),
        &normal,
    )
    .await;
    let revised = &candidate["revision"]["id"];
    Transport::Cli
        .call(
            Command::Save,
            json!({"document": document, "revision": revised, "expected_head": head}),
            &normal,
        )
        .await
        .success();
    let render_request = json!({"document": document, "revision": revised});
    let before = Transport::Cli
        .call(Command::Render, render_request.clone(), &disabled)
        .await
        .success();

    let mut wrong_bytes = original.clone();
    wrong_bytes[0] ^= 1;
    fs::remove_file(&blob).unwrap();
    for (code, contents) in [
        ("blob_missing", None),
        ("invalid_mask", Some(b"invalid coverage".as_slice())),
        ("blob_digest_mismatch", Some(wrong_bytes.as_slice())),
    ] {
        if let Some(contents) = contents {
            fs::write(&blob, contents).unwrap();
        }
        for transport in [Transport::Cli, Transport::Mcp] {
            let broken = transport
                .call(Command::Render, render_request.clone(), &disabled)
                .await;
            assert!(broken.error);
            assert_eq!(broken.body["error"]["code"], code);
            assert_eq!(broken.body["error"]["details"]["digest"], digest);
            let described = transport
                .call(Command::Describe, json!({"document": document}), &disabled)
                .await
                .success();
            assert_eq!(&described["head"], revised);
        }
    }
    fs::write(blob, original).unwrap();
    let after = Transport::Mcp
        .call(Command::Render, render_request, &disabled)
        .await
        .success();
    assert_eq!(after, before);
}

#[tokio::test]
async fn interrupted_save_and_export_keep_the_previous_publication() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("interrupted.quanta");
    let destination = temp.path().join("published.tiff");
    let config = ProcessEnvironment::default();
    let opened = open_chart(Transport::Cli, &document, &config).await;
    let initial = &opened["head"];
    let edited = masked_exposure(Transport::Cli, &document, initial, None, &config).await;
    let candidate = &edited["revision"]["id"];

    Transport::Cli
        .call(
            Command::Label,
            json!({
                "document": document, "revision": candidate,
                "label": "durability-contract".repeat(100),
            }),
            &config,
        )
        .await
        .success();
    let save = json!({"document": document, "revision": candidate, "expected_head": initial});
    let manifest = document.join("manifest.json");
    let original_manifest = fs::read(&manifest).unwrap();
    let catalog_digest = read_json(&manifest)["root"].as_str().unwrap().to_owned();
    assert!(
        fs::metadata(store_object(&document, &catalog_digest))
            .unwrap()
            .len()
            > 1024
    );
    fail_during_write(Command::Save, &save).await;
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
    let before = Transport::Mcp
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(&before["head"], initial);

    let initial_export = json!({
        "document": document, "revision": initial, "destination": destination, "format": "tiff",
        "bit_depth": 16, "compression": "none"
    });
    let receipt = Transport::Mcp
        .call(Command::Export, initial_export.clone(), &config)
        .await
        .success();
    let published = fs::read(&destination).unwrap();
    assert_eq!(receipt["digest"], sha256(&published));

    let mut replace = initial_export;
    replace["replace"] = json!(true);
    replace["revision"] = candidate.clone();
    replace["long_edge"] = json!(256);
    fail_during_write(Command::Export, &replace).await;
    assert_eq!(fs::read(&destination).unwrap(), published);
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);

    let injector = temp.path().join("enospc.so");
    let compile = Process::new("cc")
        .args(["-shared", "-fPIC", "-O2", "-o"])
        .arg(&injector)
        .arg(fixture("faults/enospc.c"))
        .output()
        .await
        .unwrap();
    assert!(
        compile.status.success(),
        "compile write fault fixture: {:?}",
        compile.stderr
    );
    let disk_full = |directory: &Path| ProcessEnvironment {
        values: vec![
            ("LD_PRELOAD", injector.clone().into_os_string()),
            (
                "QUANTA_TEST_ENOSPC_DIR",
                directory.canonicalize().unwrap().into_os_string(),
            ),
        ],
        ..Default::default()
    };
    let failed_save = Transport::Cli
        .call(Command::Save, save.clone(), &disk_full(&document))
        .await;
    assert!(failed_save.error);
    assert_eq!(failed_save.body["error"]["code"], "store_io");
    assert_eq!(fs::read(&manifest).unwrap(), original_manifest);
    let failed_export = Transport::Mcp
        .call(Command::Export, replace.clone(), &disk_full(temp.path()))
        .await;
    assert!(failed_export.error);
    assert_eq!(failed_export.body["error"]["code"], "export_io");
    assert_eq!(failed_export.body["error"]["field"], "destination");
    assert_eq!(fs::read(&destination).unwrap(), published);

    let recovered = Transport::Cli
        .call(Command::Export, replace, &config)
        .await
        .success();
    let recovered_bytes = fs::read(&destination).unwrap();
    assert_ne!(recovered_bytes, published);
    assert_eq!(recovered["digest"], sha256(&recovered_bytes));
    let save = Transport::Mcp
        .call(Command::Save, save, &config)
        .await
        .success();
    assert_eq!(&save["revision"]["id"], candidate);
}

async fn fail_during_write(command: Command, request: &Value) {
    // The Linux kernel interrupts the writer after a partial sibling-file write.
    let mut child = Process::new("prlimit")
        .args([
            "--fsize=1024:1024",
            "--",
            CLI,
            command.name(),
            "--json",
            "-",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start Linux file-size-limited CLI");
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(&serde_json::to_vec(request).unwrap())
        .await
        .unwrap();
    drop(stdin);
    let output = timeout(DEADLINE, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        output.status.signal(),
        Some(25),
        "writer did not receive SIGXFSZ: {output:?}"
    );
}

#[tokio::test]
async fn denied_export_permissions_and_embedded_source_alias_preserve_the_source() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("exports.quanta");
    let source = temp.path().join("source.png");
    let source_bytes = fs::read(fixture("raster/asymmetric-rgba.png")).unwrap();
    fs::write(&source, &source_bytes).unwrap();
    let alias = temp.path().join("alias.png");
    let denied = temp.path().join("denied");
    fs::create_dir(&denied).unwrap();
    let working_perms = fs::metadata(&denied).unwrap().permissions();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o555)).unwrap();
    let destination = denied.join("delivery.png");
    let bypasses_permissions = fs::File::create(&destination).is_ok();
    if bypasses_permissions {
        fs::remove_file(&destination).unwrap();
    }

    let config = ProcessEnvironment::default();
    let open = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let digest = open["source"]["identity"]["digest"].as_str().unwrap();
    let embedded = store_object(&document, digest);
    assert_eq!(fs::read(&embedded).unwrap(), source_bytes);
    fs::hard_link(&embedded, &alias).unwrap();
    fs::remove_file(&source).unwrap();
    for transport in [Transport::Cli, Transport::Mcp] {
        let failure = transport.call(Command::Export, json!({
            "document": document, "revision": open["head"], "destination": alias, "replace": true
        }), &config).await;
        assert!(failure.error);
        assert_eq!(failure.body["error"]["code"], "source_overwrite");
        assert_eq!(fs::read(&embedded).unwrap(), source_bytes);
        if !bypasses_permissions {
            let failure = transport
                .call(
                    Command::Export,
                    json!({
                        "document": document, "revision": open["head"], "destination": destination
                    }),
                    &config,
                )
                .await;
            assert!(failure.error);
            assert_eq!(failure.body["error"]["code"], "export_io");
            assert_eq!(failure.body["error"]["field"], "destination");
            assert!(!destination.exists());
        }
    }
    fs::set_permissions(&denied, working_perms).unwrap();
}

#[tokio::test]
async fn worker_death_and_client_cancellation_recover_one_published_result() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("inference-recovery.quanta");
    let fake = FakeWorker::new(temp.path());
    let opened = open_chart(Transport::Cli, &document, &fake.disabled).await;
    let head = &opened["head"];
    let rendered = Transport::Mcp
        .call(
            Command::Render,
            json!({"document": document, "revision": head}),
            &fake.disabled,
        )
        .await
        .success();
    let request = json!({
        "document": document, "revision": head, "frame": rendered["frame"]["id"], "model": "sam3.1",
        "positive_points": [[1.5, 2.5]], "idempotency_key": "kill-and-recover"
    });
    let manifest_path = document.join("manifest.json");
    let inferences = || {
        let root = read_json(&manifest_path);
        let catalog = read_json(&store_object(&document, root["root"].as_str().unwrap()));
        assert_eq!(catalog["type"], "catalog");
        catalog["value"]["idempotency_index"].clone()
    };

    let mut connection = McpProcess::start(&fake.enabled).await;
    connection.call(2, Command::Segment, &request).await;
    let pid = until(|| fake.pids().first().copied()).await;
    assert!(
        Process::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status()
            .await
            .unwrap()
            .success()
    );
    let rejected = connection.read().await;
    assert_eq!(rejected["id"], 2);
    assert_eq!(
        rejected["result"]["structuredContent"]["error"]["code"],
        "inference_failed"
    );
    assert!(inferences().as_object().unwrap().is_empty());

    connection.call(3, Command::Segment, &request).await;
    until(|| (fake.pids().len() == 2).then_some(())).await;
    connection
        .send(json!({
            "jsonrpc": "2.0", "method": "notifications/cancelled",
            "params": {"requestId": 3, "reason": "the calling agent stopped waiting"}
        }))
        .await;
    connection
        .send(json!({"jsonrpc": "2.0", "method": "ping", "id": 4}))
        .await;
    assert_eq!(connection.read().await["id"], 4);
    fake.release();

    let committed = until(|| {
        let index = inferences();
        index["kill-and-recover"].as_str().map(|digest| {
            let object = read_json(&store_object(&document, digest));
            assert_eq!(object["type"], "inference");
            object["value"].clone()
        })
    })
    .await;
    assert_eq!(committed["mask_ids"].as_array().unwrap().len(), 1);
    // The cancellation removes the blocked reply even though the accepted write finished.
    connection
        .send(json!({"jsonrpc": "2.0", "method": "ping", "id": 5}))
        .await;
    assert_eq!(connection.read().await["id"], 5);
    connection.kill().await;

    let replay = Transport::Cli
        .call(Command::Segment, request.clone(), &fake.disabled)
        .await
        .success();
    let replay_mcp = Transport::Mcp
        .call(Command::Segment, request.clone(), &fake.disabled)
        .await
        .success();
    assert_eq!(replay, replay_mcp);
    assert_eq!(replay["mask_ids"], committed["mask_ids"]);
    assert_eq!(inferences().as_object().unwrap().len(), 1);
    assert_eq!(fake.pids().len(), 2);
    let mut changed = request;
    changed["positive_points"] = json!([[3.5, 2.5]]);
    let conflict = Transport::Cli
        .call(Command::Segment, changed, &fake.disabled)
        .await;
    assert!(conflict.error);
    assert_eq!(conflict.body["error"]["code"], "idempotency_conflict");
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}
