mod common;

use std::{fs, io::Write, path::Path, process::Stdio};

use common::{CLI, ProcessEnvironment, Reply, Transport, fixture, open_chart, sha256};
use quanta_service::Command;
use serde_json::{Value, json};

const STUDIO: &str = "https://quantaedit.com/studio/local";

fn studio(command: Command, body: Value, source: Option<&Path>) -> Reply {
    let mut process = std::process::Command::new(CLI);
    process.args([command.name(), "--studio"]);
    if let Some(path) = source {
        process.arg("--linked-source").arg(path);
    }
    let mut child = process
        .args(["--json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&body).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    Reply {
        error: !output.status.success(),
        body: serde_json::from_slice(&output.stdout).unwrap(),
    }
}

fn verified_preview(directory: &Path, revision: &str) -> Value {
    let data = fs::read(directory.join(format!("preview-{revision}.json"))).unwrap();
    let receipt: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(receipt["revision"], revision);
    assert_eq!(receipt["profile"], "srgb-v1");
    let digest = receipt["digest"].as_str().unwrap();
    let png = fs::read(directory.join(format!("{digest}.png"))).unwrap();
    assert_eq!(sha256(&png), digest);
    receipt
}

#[tokio::test]
async fn studio_prepares_local_comparisons_without_changing_the_saved_edit() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("A & é.quanta");
    let config = ProcessEnvironment::default();
    let opened = open_chart(Transport::Cli, &document, &config).await;
    let head = opened["head"].as_str().unwrap();
    let candidate = Transport::Cli
        .call(
            Command::Apply,
            json!({
                "document": document,
                "base_revision": head,
                "edits": [{"action": "insert", "node": {
                    "id": "light", "type": "exposure", "version": 1, "params": {"ev": 0.4}
                }}]
            }),
            &config,
        )
        .await
        .success();
    let next = candidate["revision"]["id"].as_str().unwrap();
    let item = json!({"baseline_revision": head, "candidate_revision": next});
    let before = fs::read(document.join("manifest.json")).unwrap();
    let invalid = studio(
        Command::ReviewCreate,
        json!({
            "document": document,
            "items": [item, {"baseline_revision": head, "candidate_revision": "0".repeat(64)}]
        }),
        None,
    );
    assert!(invalid.error);
    assert_eq!(invalid.body["error"]["code"], "revision_not_found");
    assert_eq!(fs::read(document.join("manifest.json")).unwrap(), before);
    let created = studio(
        Command::ReviewCreate,
        json!({"document": document, "items": [item]}),
        None,
    )
    .success();
    let project = created["project_id"].as_str().unwrap();
    let review = created["review"]["id"].as_str().unwrap();
    let fragment = format!("#review?project={project}&name=A%20%26%20%C3%A9%2Equanta");
    assert_eq!(
        created["url"],
        format!("{STUDIO}{fragment}&review={review}")
    );
    let cache = document.join("cache");
    let backup = temp.path().join("portable.quanta");
    Transport::Cli
        .call(
            Command::Backup,
            json!({
                "document": document,
                "destination": backup,
                "review_revisions": [head, next]
            }),
            &config,
        )
        .await
        .success();
    for id in [head, next] {
        assert_eq!(
            verified_preview(&cache, id),
            verified_preview(&backup.join("review"), id)
        );
    }
    let live = json!({"document": document});
    let ordinary_head = Transport::Cli
        .call(Command::ReviewLink, live.clone(), &config)
        .await
        .success();
    let pinned = studio(Command::ReviewLink, live.clone(), None).success();
    assert_eq!(ordinary_head, pinned);
    assert_eq!(pinned["revision"], head);
    assert_eq!(pinned["url"], format!("{STUDIO}{fragment}&revision={head}"));
    let request = json!({"document": document, "revision": next});
    let exact = studio(Command::ReviewLink, request.clone(), None).success();
    assert_eq!(exact["url"], format!("{STUDIO}{fragment}&revision={next}"));
    let ordinary = Transport::Cli
        .call(Command::ReviewLink, request, &config)
        .await
        .success();
    assert_eq!(ordinary, exact);
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], head);
    Transport::Cli
        .call(
            Command::Save,
            json!({"document": document, "revision": next, "expected_head": head}),
            &config,
        )
        .await
        .success();
    assert_eq!(studio(Command::ReviewLink, live, None).success(), exact);
    let first = json!({"document": document, "revision": head});
    assert_eq!(studio(Command::ReviewLink, first, None).success(), pinned);
    let invalid = json!({"document": document, "revision": "bad"});
    let legacy = Transport::Cli
        .call(Command::ReviewLink, invalid.clone(), &config)
        .await;
    assert!(legacy.error);
    assert_eq!(studio(Command::ReviewLink, invalid, None), legacy);
}

#[tokio::test]
async fn studio_requires_explicit_source_and_never_takes_a_destination_from_input() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("linked.quanta");
    let source = temp.path().join("private-original.png");
    let original = fs::read(fixture("raster/asymmetric-rgba.png")).unwrap();
    fs::write(&source, &original).unwrap();
    let env = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source, "source_mode": "linked"}),
            &env,
        )
        .await
        .success();
    let head = opened["head"].as_str().unwrap();
    let link = json!({"document": document});
    let rejected = studio(
        Command::ReviewLink,
        json!({"document": document, "url": "https://other.invalid/"}),
        Some(&source),
    );
    assert!(rejected.error);
    assert_eq!(rejected.body["error"]["code"], "invalid_request");
    assert!(studio(Command::Open, link.clone(), None).error);
    let missing = studio(
        Command::ReviewCreate,
        json!({"document": document, "items": [{"baseline_revision": head, "candidate_revision": head}]}),
        None,
    );
    assert!(missing.error);
    assert_eq!(missing.body["error"]["code"], "source_unavailable");
    let history = Transport::Cli
        .call(Command::ReviewRead, link.clone(), &env)
        .await
        .success();
    assert_eq!(history["reviews"], json!([]));
    let mismatch = studio(
        Command::ReviewLink,
        link.clone(),
        Some(&fixture("orientation/portrait-6.jpg")),
    );
    assert!(mismatch.error);
    assert_eq!(mismatch.body["error"]["code"], "source_digest_mismatch");
    let ready = studio(Command::ReviewLink, link, Some(&source)).success();
    assert!(!ready["url"].as_str().unwrap().contains("private-original"));
    let denied = Transport::Mcp
        .call(Command::ReviewLink, json!({"document": document}), &env)
        .await;
    assert!(denied.error);
    assert_eq!(denied.body["error"]["code"], "source_unavailable");
    assert!(!denied.body.to_string().contains("private-original"));
    let request = json!({"document": document, "linked_source": source});
    assert!(studio(Command::ReviewLink, request.clone(), Some(&source)).error);
    let mcp = Transport::Mcp
        .call(Command::ReviewLink, request, &env)
        .await
        .success();
    assert_eq!(mcp, ready);
    verified_preview(&document.join("cache"), head);
    assert_eq!(fs::read(source).unwrap(), original);
}
