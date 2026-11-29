use std::fs;

use quanta_core::{Frame, MaskKind};
use quanta_service::{Command, Service};
use quanta_store::Store;
use serde_json::{Value, json};

fn pixels(result: &Value) -> Vec<u8> {
    fs::read(result["pixels"]["path"].as_str().unwrap()).unwrap()
}

#[test]
fn retouch_samples_the_named_branch_after_reopen_and_crops_exactly() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("chart.png");
    let document = temp.path().join("chart.quanta");
    let samples: Vec<_> = (0..32)
        .map(|i| {
            let gray = 0.05 + 0.05 * (i % 8) as f32;
            [gray, gray, gray, 1.0]
        })
        .collect();
    fs::write(
        &source,
        quanta_io::encode(8, 4, &samples, &Default::default()).unwrap(),
    )
    .unwrap();
    let command = |name, input| Service::new().execute(name, input).unwrap();
    let created = command(
        Command::Open,
        json!({"document": document, "source": source}),
    );
    let baseline = created["head"].as_str().unwrap();
    let base_pixels = pixels(&command(
        Command::Render,
        json!({
            "document": document, "revision": baseline, "profile": "working"
        }),
    ));
    let preview = command(
        Command::Render,
        json!({
            "document": document, "revision": baseline, "long_edge": 4
        }),
    );
    let sample = command(
        Command::Apply,
        json!({
            "document": document, "base_revision": baseline, "edits": [
                {"action": "insert", "node": {"id": "darken", "type": "exposure", "version": 1, "params": {"ev": -1}}},
                {"action": "insert", "node": {"id": "crop", "type": "crop", "version": 1, "params": {"width": 3, "height": 3}}}
            ]
        }),
    );
    let upstream = sample["revision"]["id"].as_str().unwrap();
    let candidate = command(
        Command::Apply,
        json!({
            "document": document, "base_revision": baseline, "edits": [
                {"action": "insert", "node": {"id": "lighten", "type": "exposure", "version": 1, "params": {"ev": 1}}},
                {"action": "insert", "node": {"id": "repair", "type": "clone", "version": 1, "params": {
                    "frame": preview["frame"]["id"], "source":[3.25, 0.75], "target":[0.75, 0.75],
                    "sample_revision": upstream, "radius": 0.75
                }}},
                {"action": "insert", "node": {"id": "sharpen", "type": "sharpen", "version": 1, "params": {"amount": 0.5}}}
            ]
        }),
    );
    let recipe = &candidate["revision"]["recipe"];
    let clone = &recipe["operations"][1]["params"];
    assert_eq!(clone["frame"], "source");
    assert_eq!(clone["source"], json!([6.5, 1.5]));
    assert_eq!(clone["target"], json!([1.5, 1.5]));
    assert!(
        recipe["dependencies"]
            .as_array()
            .unwrap()
            .contains(&sample["revision"]["recipe_digest"])
    );
    let head = candidate["revision"]["id"].as_str().unwrap();
    command(
        Command::Save,
        json!({"document": document, "revision": head, "expected_head": baseline}),
    );
    fs::remove_dir_all(document.join("cache")).unwrap();
    let reopened = command(Command::Open, json!({"document": document}));
    assert_eq!(reopened["head"], head);
    let rejected = Service::new()
        .execute(
            Command::Apply,
            json!({
                "document": document, "base_revision": head, "edits": [
                    {"action": "set", "node_id": "lighten", "params": {"ev": 1.5}},
                    {"action": "set", "node_id": "repair", "params": {"sample_revision": "unknown"}}
                ]
            }),
        )
        .unwrap_err();
    assert_eq!(rejected.field.as_deref(), Some("params.sample_revision"));
    assert_eq!(rejected.node_id.as_deref(), Some("repair"));
    let unchanged = command(Command::Describe, json!({"document": document}));
    assert_eq!(unchanged["revisions"], reopened["revisions"]);

    let after = pixels(&command(
        Command::Render,
        json!({
            "document": document, "revision": head, "profile": "working"
        }),
    ));
    let first_channel = |data: &[u8], x: usize| {
        let byte = (8 + x) * 16;
        f32::from_le_bytes(data[byte..byte + 4].try_into().unwrap())
    };
    assert_eq!(
        first_channel(&after, 1),
        first_channel(&base_pixels, 6) * 0.5
    );
    assert_eq!(
        first_channel(&after, 2),
        first_channel(&base_pixels, 2) * 2.0
    );

    let full = pixels(&command(
        Command::Render,
        json!({"document": document, "revision": head}),
    ));
    let region = pixels(&command(
        Command::Render,
        json!({
            "document": document, "revision": head,
            "region": {"x": 0, "y": 1, "width": 3, "height": 2}
        }),
    ));
    let expected = [full[128..176].to_vec(), full[256..304].to_vec()].concat();
    assert_eq!(region, expected);
}

#[test]
fn remove_loads_auxiliary_rasters_and_resolves_guides_on_insert() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("chart.png");
    let document = temp.path().join("chart.quanta");
    let samples: Vec<_> = (0..96)
        .map(|i| {
            if (4..8).contains(&(i % 12)) && (2..6).contains(&(i / 12)) {
                [0.9, 0.1, 0.0, 1.0]
            } else {
                [0.12, 0.2, 0.35, 1.0]
            }
        })
        .collect();
    fs::write(
        &source,
        quanta_io::encode(12, 8, &samples, &Default::default()).unwrap(),
    )
    .unwrap();
    let command = |name, input| Service::new().execute(name, input).unwrap();
    let opened = command(
        Command::Open,
        json!({"document": document, "source": source}),
    );
    let base = &opened["head"];
    let original = command(
        Command::Render,
        json!({"document": document, "revision": base}),
    );
    let frame: Frame = serde_json::from_value(original["frame"].clone()).unwrap();
    let preview = command(
        Command::Render,
        json!({"document": document, "revision": base, "long_edge": 6}),
    );
    let target = command(
        Command::Mask,
        json!({"document": document, "frame": frame.id, "geometry": {
            "type": "rectangle", "x": 4, "y": 2, "width": 4, "height": 4
        }}),
    );
    let store = Store::open(&document).unwrap();
    let raster = |coverage: &[u8]| {
        let digest = store.put_blob(coverage).unwrap();
        let mask = quanta_render::create_mask(
            &frame,
            MaskKind::Raster {
                digest,
                width: frame.width,
                height: frame.height,
            },
        )
        .unwrap();
        store
            .transact(|manifest| {
                manifest.masks.insert(mask.id.clone(), mask.clone());
                Ok(())
            })
            .unwrap();
        mask.id
    };
    let sampling = raster(&[255; 96]);
    let mut protection = [0; 96];
    let protected = 3 * 12 + 5;
    protection[protected] = 255;
    let protection = raster(&protection);
    let candidate = command(
        Command::Apply,
        json!({"document": document, "base_revision": base, "edits": [{
            "action":"insert", "node":{"id":"repair", "type":"remove", "version":1,
                "mask": target["mask"]["id"], "params":{
                    "frame": preview["frame"]["id"], "guides": [[[1.0, 3.0], [5.0, 3.0]]],
                    "sampling_mask": sampling, "protection_mask": protection, "grain": 0
                }
            }
        }]}),
    );
    let params = &candidate["revision"]["recipe"]["operations"][0]["params"];
    assert_eq!(params["frame"], "source");
    assert_eq!(params["guides"], json!([[[2.0, 6.0], [10.0, 6.0]]]));
    let repaired = command(
        Command::Render,
        json!({"document": document, "revision": candidate["revision"]["id"]}),
    );
    let expected = pixels(&original);
    let actual = pixels(&repaired);
    let range = |i: usize| i * 16..(i + 1) * 16;
    assert_eq!(actual[range(protected)], expected[range(protected)]);
    assert_ne!(actual[range(protected + 1)], expected[range(protected + 1)]);
}
