//! Seeded recipe JSON mutations exercise field validation and atomic publication.
use quanta_service::{Command, Service};
use serde_json::json;
use std::path::Path;

#[test]
fn mutated_patches_preserve_the_retained_revisions_on_error() {
    let tmp = tempfile::tempdir().unwrap();
    let doc = tmp.path().join("chart");
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/raster/asymmetric-rgba.png");
    let service = Service::new();
    let opened = service
        .execute(Command::Open, json!({"document":doc,"source":source}))
        .unwrap();
    let edits = json!({"document":doc,"base_revision":opened["head"],"edits":[
        {"action":"insert","node":{"id":"lift","type":"exposure","version":1,"params":{"ev":1}}},
        {"action":"set","node_id":"lift","params":{"ev":0.35}}
    ]});
    let mut state = 0x7265_6370_u32;
    for _ in 0..100 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut candidate = edits.clone();
        let last = &mut candidate["edits"][1];
        let value = match state % 6 {
            0 => json!(true),
            1 => json!("0.35"),
            2 => json!([state]),
            3 => json!({"unknown":state}),
            4 => json!(null),
            _ => json!(f64::from(state) + 17.),
        };
        last["params"]["ev"] = value;
        assert!(service.execute(Command::Apply, candidate).is_err());
    }
    let after = service
        .execute(Command::Describe, json!({"document":doc}))
        .unwrap();
    assert_eq!(after["head"], opened["head"]);
    assert_eq!(after["revisions"], opened["revisions"]);
}
