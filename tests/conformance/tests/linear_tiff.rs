use std::{fs, path::Path};

use quanta_core::sha256;
use quanta_service::{Command, Service};
use serde_json::{Value, json};

#[test]
fn linear_tiff_enters_scene_referred_development_before_the_view() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/linear-tiff");
    let fixture: Value =
        serde_json::from_slice(&fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
    let source = fixtures.join(fixture["cases"][0]["file"].as_str().unwrap());
    assert_eq!(
        sha256(&fs::read(&source).unwrap()),
        fixture["cases"][0]["sha256"]
    );
    let tmp = tempfile::tempdir().unwrap();
    let document = tmp.path().join("linear.quanta");
    let service = Service::new();
    let missing_interpretation = service
        .execute(
            Command::Open,
            json!({"document": document, "source": source}),
        )
        .unwrap_err();
    assert_eq!(missing_interpretation.code, "unsupported_interpretation");
    assert_eq!(
        missing_interpretation.field.as_deref(),
        Some("interpretation")
    );

    let opened = service
        .execute(
            Command::Open,
            json!({
                "document": document, "source": source, "plane": fixture["request"]["plane"],
                "interpretation": fixture["request"]["interpretation"],
            }),
        )
        .unwrap();
    let head = &opened["head"];
    let interpretation = &opened["source"]["identity"]["interpretation"];
    assert_eq!(interpretation["domain"], "scene_linear");
    assert_eq!(interpretation["transfer"], "linear");
    assert_eq!(
        interpretation["profile"],
        fixture["request"]["interpretation"]
    );
    assert_eq!(interpretation["bit_depth"], 16);
    assert_eq!(opened["source"]["metadata"]["format"], "tiff");
    assert!(
        !opened["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|operation| operation["type"] == "white_balance")
    );

    let unsupported = service.execute(Command::Apply, json!({
        "document": document, "base_revision": head, "edits": [
            {"action": "insert", "node": {"id": "balance", "type": "white_balance", "version": 1}}
        ]
    })).unwrap_err();
    assert_eq!(unsupported.code, "unsupported_operation");
    assert_eq!(unsupported.field.as_deref(), Some("type"));
    assert_eq!(unsupported.node_id.as_deref(), Some("balance"));

    let brighter = service.execute(Command::Apply, json!({
        "document": document, "base_revision": head, "edits": [
            {"action": "insert", "node": {"id": "lift", "type": "exposure", "version": 1, "params": {"ev": 1}}}
        ]
    })).unwrap();
    let sample = |revision: &Value| {
        let measured = service
            .execute(
                Command::Measure,
                json!({
                    "document": document, "revision": revision,
                    "measurement": {"stage": "working", "point": [1.5, 0.5]}
                }),
            )
            .unwrap();
        assert_eq!(measured["frame"]["width"], 2);
        assert_eq!(measured["frame"]["height"], 3);
        assert_eq!(measured["measurement"]["sample_count"], 1);
        measured["measurement"]["channels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|channel| channel["mean"].as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    let original = sample(head);
    let edited = sample(&brighter["revision"]["id"]);
    for channel in 0..3 {
        let expected = fixture["expected_rgb16"][0][channel].as_f64().unwrap() / 65_535.0;
        assert!((original[channel] - expected).abs() <= expected * 1e-6);
        assert!((edited[channel] - 2.0 * expected).abs() <= expected * 2e-6);
    }
}
