mod common;

use std::fs;

use common::{ProcessEnvironment, Transport, fixture};
use quanta_service::Command;
use serde_json::json;

#[tokio::test]
async fn external_source_projects_require_an_earlier_release() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("legacy.quanta");
    fs::create_dir(&document).unwrap();
    let archive = fixture("historical/v1.0.1/portrait.quanta/manifest.json");
    let before = fs::read(archive).unwrap();
    let manifest = document.join("manifest.json");
    fs::write(&manifest, &before).unwrap();
    let config = ProcessEnvironment::default();
    for transport in [Transport::Service, Transport::Cli, Transport::Mcp] {
        for command in [Command::Open, Command::Describe] {
            let result = transport
                .call(command, json!({"document": document}), &config)
                .await;
            assert!(result.error);
            assert_eq!(result.body["error"]["code"], "unsupported_manifest");
            assert_eq!(result.body["error"]["details"]["manifest_version"], 1);
            assert_eq!(result.body["error"]["details"]["available_version"], 2);
        }
    }
    assert_eq!(fs::read(manifest).unwrap(), before);
}
