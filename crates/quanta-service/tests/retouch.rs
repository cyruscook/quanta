use std::fs;

use quanta_service::{Command, Service};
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
