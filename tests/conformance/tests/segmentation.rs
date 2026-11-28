mod common;

use std::fs;

use common::{ProcessEnvironment, Transport, fixture, sha256};
use quanta_service::Command;
use serde_json::{Value, json};

#[tokio::test]
async fn cpu_v2_publishes_provenance_and_replays_lossless_masks_with_inference_disabled() {
    let directory = tempfile::tempdir().unwrap();
    let document = directory.path().join("cpu-v2.quanta");
    let new_inference = ProcessEnvironment {
        clear_worker_env: true,
        ..Default::default()
    };
    let replay = ProcessEnvironment {
        clear_worker_env: true,
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
        ..Default::default()
    };
    let corpus: Value =
        serde_json::from_slice(&fs::read(fixture("segmentation-final/manifest.json")).unwrap())
            .unwrap();
    let case = &corpus["cases"][0];
    let source = fixture(&format!(
        "segmentation-final/{}",
        case["input"].as_str().unwrap()
    ));
    assert_eq!(sha256(&fs::read(&source).unwrap()), case["input_sha256"]);
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &new_inference,
        )
        .await
        .success();
    let baseline = &opened["head"];
    let models = opened["models"].as_array().unwrap();
    assert!(models.iter().any(|model| model["id"] == "cpu-point-v1"));
    let model = models
        .iter()
        .find(|model| model["id"] == "cpu-point-v2")
        .expect("discover the qualified CPU model");
    assert_eq!(model["model_revision"], corpus["model_revision"]);
    assert_eq!(model["weights_sha256"], corpus["weights_sha256"]);
    assert_eq!(model["worker_sha256"].as_str().unwrap().len(), 64);

    let observed = Transport::Cli
        .call(
            Command::Render,
            json!({"document": document, "revision": baseline}),
            &new_inference,
        )
        .await
        .success();
    let mut request = case["normalized_request"].clone();
    request["document"] = json!(document);
    request["revision"] = baseline.clone();
    request["frame"] = observed["frame"]["id"].clone();
    request["idempotency_key"] = json!("cpu-v2-face");
    request.as_object_mut().unwrap().remove("seed");
    let selection = Transport::Cli
        .call(Command::Segment, request.clone(), &new_inference)
        .await
        .success();
    let metadata = &selection["metadata"];
    assert_eq!(&metadata["model"], model);
    assert_eq!(metadata["source_revision"], *baseline);
    assert_eq!(metadata["source_frame"], observed["frame"]["id"]);
    assert_eq!(metadata["input_pixel_digest"], observed["pixel_digest"]);
    assert_eq!(metadata["seed"], 0);
    assert_eq!(
        metadata["settings"]["fitted_components_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        metadata["preprocessing"]["worker"]["output_mapping"]["frame"],
        "input raster"
    );
    let raster_sha = metadata["raster_digest"].as_str().unwrap();
    let saved_coverage = fs::read(document.join("blobs").join(raster_sha)).unwrap();
    assert_eq!(sha256(&saved_coverage), raster_sha);
    assert_eq!(saved_coverage.len(), 320 * 320);
    assert!(saved_coverage.iter().all(|byte| matches!(byte, 0 | 255)));
    assert!(saved_coverage.contains(&0) && saved_coverage.contains(&255));

    let mask = &selection["mask_ids"][0];
    let edit = Transport::Mcp
        .call(
            Command::Apply,
            json!({
                "document": document,
                "base_revision": baseline,
                "edits": [{"action": "insert", "node": {
                    "id": "lift-subject", "type": "exposure", "version": 1,
                    "params": {"ev": 0.25}, "mask": mask
                }}]
            }),
            &new_inference,
        )
        .await
        .success();
    let revision = &edit["revision"]["id"];
    Transport::Cli
        .call(
            Command::Save,
            json!({"document": document, "revision": revision, "expected_head": baseline}),
            &new_inference,
        )
        .await
        .success();
    let render = json!({"document": document, "revision": revision});
    let prior = Transport::Cli
        .call(Command::Render, render.clone(), &new_inference)
        .await
        .success();
    let before = fs::read(prior["pixels"]["path"].as_str().unwrap()).unwrap();
    fs::remove_dir_all(document.join("cache")).unwrap();

    let reopened = Transport::Mcp
        .call(Command::Open, json!({"document": document}), &replay)
        .await
        .success();
    assert_eq!(reopened["head"], *revision);
    assert!(reopened["models"].as_array().unwrap().is_empty());
    assert_eq!(
        reopened["masks"][mask.as_str().unwrap()]["kind"]["digest"],
        raster_sha
    );
    let after = Transport::Mcp
        .call(Command::Render, render, &replay)
        .await
        .success();
    assert_eq!(after["pixel_digest"], prior["pixel_digest"]);
    assert_eq!(
        fs::read(after["pixels"]["path"].as_str().unwrap()).unwrap(),
        before
    );

    request["seed"] = json!(0);
    let retried = Transport::Mcp
        .call(Command::Segment, request.clone(), &replay)
        .await
        .success();
    assert_eq!(retried, selection);
    request["negative_points"] = json!([[10.5, 10.5]]);
    let conflict = Transport::Mcp
        .call(Command::Segment, request.clone(), &replay)
        .await;
    assert!(conflict.error);
    assert_eq!(conflict.body["error"]["code"], "idempotency_conflict");
    request["idempotency_key"] = json!("cpu-v2-new-request");
    let disabled = Transport::Mcp
        .call(Command::Segment, request, &replay)
        .await;
    assert!(disabled.error);
    assert_eq!(disabled.body["error"]["code"], "model_unavailable");
}
