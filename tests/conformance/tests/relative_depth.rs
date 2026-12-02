mod common;

use std::fs;

use common::{ProcessEnvironment, Transport, store_object};
use quanta_core::{Frame, RelativeDepthMap, sha256};
use quanta_service::Command;
use quanta_store::Store;
use serde_json::json;

#[tokio::test]
async fn stored_depth_range_can_be_edited_after_restore_without_inference() {
    let temporary = tempfile::tempdir().unwrap();
    let source = temporary.path().join("scene.png");
    let project = temporary.path().join("scene.quanta");
    let backup = temporary.path().join("backup.quanta");
    let restored = temporary.path().join("restored.quanta");
    image::RgbImage::from_pixel(16, 12, image::Rgb([64, 64, 64]))
        .save(&source)
        .unwrap();
    let config = ProcessEnvironment {
        clear_worker_env: true,
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
        ..Default::default()
    };
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": project, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let observed = Transport::Cli
        .call(
            Command::Render,
            json!({"document": project, "revision": base, "targets": ["receipt"]}),
            &config,
        )
        .await
        .success();
    let frame: Frame = serde_json::from_value(observed["frame"].clone()).unwrap();
    let samples = [0, 0, 255, 255];
    let bytes = RelativeDepthMap::encode(
        &frame,
        observed["pixel_digest"].as_str().unwrap(),
        &sha256(b"synthetic depth replay fixture"),
        [2, 1],
        [0.0, 1.0],
        &samples,
    )
    .unwrap();
    let store = Store::open(&project).unwrap();
    let digest = store
        .transact(|manifest| manifest.retain_relative_depth_map(bytes.clone()))
        .unwrap();

    let unrelated = Transport::Cli
        .call(Command::Render, json!({"document": project, "revision": base, "region": {"x": 0, "y": 0, "width": 8, "height": 8}, "targets": ["receipt"]}), &config)
        .await
        .success();
    let mismatched = Transport::Mcp
        .call(Command::Mask, json!({"document": project, "frame": unrelated["frame"]["id"], "geometry": {"type": "relative_depth_range", "digest": digest, "min": 0.8, "max": 1.0}}), &config)
        .await;
    assert!(mismatched.error);
    assert_eq!(mismatched.body["error"]["code"], "depth_frame_mismatch");

    let near = Transport::Mcp
        .call(Command::Mask, json!({"document": project, "frame": frame.id, "geometry": {"type": "relative_depth_range", "digest": digest, "min": 0.8, "max": 1.0, "feather": 0.1}}), &config)
        .await
        .success();
    let branch = Transport::Cli
        .call(Command::Apply, json!({"document": project, "base_revision": base, "edits": [
            {"action": "insert", "node": {"id": "depth_exposure", "type": "exposure", "version": 1, "mask": near["mask"]["id"], "params": {"ev": 1.0}}}
        ]}), &config)
        .await
        .success();
    let revision = &branch["revision"]["id"];
    let before = Transport::Cli
        .call(
            Command::Render,
            json!({"document": project, "revision": revision}),
            &config,
        )
        .await
        .success();
    Transport::Mcp
        .call(
            Command::Save,
            json!({"document": project, "revision": revision, "expected_head": base}),
            &config,
        )
        .await
        .success();
    Transport::Cli
        .call(
            Command::Backup,
            json!({"document": project, "destination": backup}),
            &config,
        )
        .await
        .success();
    Transport::Mcp
        .call(
            Command::Restore,
            json!({"document": backup, "destination": restored}),
            &config,
        )
        .await
        .success();

    assert_eq!(fs::read(store_object(&restored, &digest)).unwrap(), bytes);
    let after = Transport::Mcp
        .call(
            Command::Render,
            json!({"document": restored, "revision": revision}),
            &config,
        )
        .await
        .success();
    assert_eq!(before["pixel_digest"], after["pixel_digest"]);
    let before = image::open(after["preview"]["path"].as_str().unwrap())
        .unwrap()
        .into_rgb8();
    assert_eq!(before[(0, 6)].0, [64, 64, 64]);
    assert!(before[(15, 6)].0[0] > 64);

    let far = Transport::Cli
        .call(Command::Mask, json!({"document": restored, "frame": frame.id, "geometry": {"type": "relative_depth_range", "digest": digest, "min": 0.0, "max": 0.15, "feather": 0.05}}), &config)
        .await
        .success();
    assert_ne!(near["mask"]["id"], far["mask"]["id"]);
    assert_eq!(
        near["mask"]["kind"]["digest"],
        far["mask"]["kind"]["digest"]
    );
    let edited = Transport::Mcp
        .call(
            Command::Apply,
            json!({"document": restored, "base_revision": revision, "edits": [
                {"action": "set_mask", "node_id": "depth_exposure", "mask": far["mask"]["id"]}
            ]}),
            &config,
        )
        .await
        .success();
    let exported_path = temporary.path().join("far.png");
    let exported = Transport::Cli
        .call(Command::Export, json!({"document": restored, "revision": edited["revision"]["id"], "destination": exported_path, "format": "png"}), &config)
        .await
        .success();
    assert_ne!(exported["pixel_digest"], after["pixel_digest"]);
    let pixels = image::open(exported_path).unwrap().into_rgb8();
    assert!(pixels[(0, 6)].0[0] > 64);
    assert_eq!(pixels[(15, 6)].0, [64, 64, 64]);

    fs::write(store_object(&restored, &digest), vec![0; bytes.len()]).unwrap();
    let damaged = Transport::Cli
        .call(Command::Verify, json!({"document": restored}), &config)
        .await;
    assert!(damaged.error);
    assert_eq!(damaged.body["error"]["code"], "blob_digest_mismatch");
}
