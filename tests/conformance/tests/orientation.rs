use std::fs;
use std::path::{Path, PathBuf};

use image::{Rgba, RgbaImage};
use quanta_service::{Command, Service};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn call(command: &str, body: Value) -> Value {
    Service::new()
        .execute(command.parse::<Command>().unwrap(), body)
        .unwrap_or_else(|error| panic!("{command}: {error}"))
}

fn near(image: &RgbaImage, x: u32, y: u32, expected: [u8; 3]) {
    let Rgba(actual) = *image.get_pixel(x, y);
    for channel in 0..3 {
        assert!(
            actual[channel].abs_diff(expected[channel]) <= 2,
            "pixel {x},{y}: {actual:?} vs {expected:?}"
        );
    }
}

fn exported(doc: &Path, revision: &Value, dest: PathBuf) -> RgbaImage {
    call(
        "export",
        json!({"document":doc,"revision":revision,"destination":dest,"format":"png"}),
    );
    image::open(dest).unwrap().to_rgba8()
}

#[test]
fn marker_in_cropped_preview_tracks_source_across_all_exif_orientations() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/orientation");
    let manifest: Value =
        serde_json::from_slice(&fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
    for case in manifest["cases"].as_array().unwrap() {
        let tmp = tempfile::tempdir().unwrap();
        let doc = tmp.path().join("chart.quanta");
        let path = fixtures.join(case["file"].as_str().unwrap());
        assert_eq!(
            hex::encode(Sha256::digest(fs::read(&path).unwrap())),
            case["sha256"]
        );
        let opened = call("open", json!({"document":doc,"source":path}));
        let head = &opened["head"];
        let reference = exported(&doc, head, tmp.path().join("reference.png"));
        assert_eq!(
            json!([reference.width(), reference.height()]),
            json!([case["width"], case["height"]])
        );
        near(&reference, 8, 8, [150, 32, 32]);
        near(&reference, 24, 8, [40, 190, 40]);
        near(&reference, 8, 24, [40, 40, 190]);
        let cropped = call(
            "apply",
            json!({"document":doc,"base_revision":head,"edits":[
            {"action":"insert","node":{"type":"crop","id":"detail","version":1,
            "params":{"x":8,"y":0,"width":24,"height":24}}}]}),
        );
        let preview = call(
            "render",
            json!({"document":doc,"revision":cropped["revision"]["id"],"long_edge":12}),
        );
        let mask = call(
            "mask",
            json!({"document":doc,"frame":preview["frame"]["id"],
            "geometry":{"type":"rectangle","x":7,"y":3,"width":3,"height":3}}),
        );
        let edited = call(
            "apply",
            json!({"document":doc,"base_revision":head,"edits":[
            {"action":"insert","node":{"type":"exposure","id":"marker","version":1,
            "mask":mask["mask"]["id"],"params":{"ev":-2}}}]}),
        );
        let observed = exported(
            &doc,
            &edited["revision"]["id"],
            tmp.path().join("marked.png"),
        );
        assert_eq!(reference.get_pixel(8, 8), observed.get_pixel(8, 8));
        assert!(observed.get_pixel(24, 8)[1] < reference.get_pixel(24, 8)[1] - 40);
    }
}
