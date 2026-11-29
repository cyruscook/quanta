mod common;

use std::fs;

use common::{ProcessEnvironment, Transport, fixture};
use quanta_service::Command;
use serde_json::json;

#[tokio::test]
async fn explicit_linked_source_can_be_backed_up_and_restored_as_managed() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("linked.quanta");
    let backup = temp.path().join("backup.quanta");
    let restored = temp.path().join("restored.quanta");
    let source = temp.path().join("source.png");
    fs::copy(fixture("raster/asymmetric-rgba.png"), &source).unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({
                "document": document, "source": source, "source_mode": "linked",
            }),
            &config,
        )
        .await
        .success();
    assert_eq!(opened["source_mode"], "linked");
    let head = &opened["head"];

    let denied = Transport::Mcp
        .call(
            Command::Render,
            json!({
                "document": document, "revision": head,
            }),
            &config,
        )
        .await;
    assert!(denied.error);
    assert_eq!(denied.body["error"]["code"], "source_unavailable");
    let before = Transport::Mcp
        .call(
            Command::Render,
            json!({
                "document": document, "revision": head, "linked_source": source,
                "targets": ["receipt"],
            }),
            &config,
        )
        .await
        .success();
    assert!(before["pixels"].is_null());

    let backed_up = Transport::Cli
        .call(
            Command::Backup,
            json!({
                "document": document, "linked_source": source,
                "destination": backup, "bundle_source": true,
            }),
            &config,
        )
        .await
        .success();
    assert_eq!(backed_up["source_mode"], "managed");
    assert_eq!(&backed_up["head"], head);
    fs::remove_file(source).unwrap();
    let restored_result = Transport::Mcp
        .call(
            Command::Restore,
            json!({
                "document": backup, "destination": restored,
            }),
            &config,
        )
        .await
        .success();
    assert_eq!(&restored_result["head"], head);
    let verified = Transport::Cli
        .call(
            Command::Verify,
            json!({
                "document": restored,
            }),
            &config,
        )
        .await
        .success();
    assert_eq!(verified["source_verified"], true);
    assert_eq!(verified["frames"], 1);
    let after = Transport::Mcp
        .call(
            Command::Render,
            json!({
                "document": restored, "revision": head, "targets": ["receipt"],
            }),
            &config,
        )
        .await
        .success();
    assert_eq!(after["pixel_digest"], before["pixel_digest"]);
    assert_eq!(after["frame"], before["frame"]);
}

#[tokio::test]
async fn retired_manifest_formats_receive_a_structured_error() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("retired.quanta");
    fs::create_dir(&document).unwrap();
    let config = ProcessEnvironment::default();
    for version in [1, 2] {
        let manifest = json!({"version": version}).to_string();
        let path = document.join("manifest.json");
        fs::write(&path, &manifest).unwrap();
        let result = Transport::Cli
            .call(
                Command::Describe,
                json!({
                    "document": document,
                }),
                &config,
            )
            .await;
        assert!(result.error);
        assert_eq!(result.body["error"]["code"], "unsupported_manifest");
        assert_eq!(result.body["error"]["details"]["manifest_version"], version);
        assert_eq!(fs::read_to_string(path).unwrap(), manifest);
    }
}
