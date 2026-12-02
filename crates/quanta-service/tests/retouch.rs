use std::fs;

use quanta_core::{Frame, MaskKind};
use quanta_service::{Command, Service};
use quanta_store::Store;
use serde_json::{Value, json};

fn pixels(result: &Value) -> Vec<u8> {
    fs::read(result["pixels"]["path"].as_str().unwrap()).unwrap()
}

#[test]
fn pinned_clone_keeps_donor_color_and_warns_when_a_grade_is_added() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("chart.png");
    let document = temp.path().join("chart.quanta");
    let samples = [
        [0.8, 0.3, 0.05, 1.0],
        [0.2, 0.4, 0.1, 0.5],
        [0.2, 0.1, 0.4, 1.0],
    ];
    fs::write(
        &source,
        quanta_io::encode(3, 1, &samples, &Default::default()).unwrap(),
    )
    .unwrap();
    let service = Service::new();
    let command = |name, body| service.execute(name, body).unwrap();
    let opened = command(
        Command::Open,
        json!({"document": document, "source": source}),
    );
    let baseline = opened["head"].as_str().unwrap();
    let apply = |base: &str, edit: Value| {
        command(
            Command::Apply,
            json!({"document": document, "base_revision": base, "edits": [edit]}),
        )
    };
    let render = |revision: &str| -> Vec<[f32; 4]> {
        pixels(&command(
            Command::Render,
            json!({"document": document, "revision": revision, "profile": "working"}),
        ))
        .chunks_exact(16)
        .map(|rgba| {
            std::array::from_fn(|channel| {
                let offset = channel * 4;
                f32::from_le_bytes(rgba[offset..offset + 4].try_into().unwrap())
            })
        })
        .collect()
    };

    let pinned = apply(
        baseline,
        json!({"action": "insert", "node": {"id": "repair", "type": "clone", "version": 1, "params": {
            "frame": "source", "source": [0.5, 0.5], "target": [1.5, 0.5],
            "sample_revision": baseline, "radius": 0.5
        }}}),
    );
    assert!(pinned.get("warnings").is_none());
    let grade = |id: &str| json!({"action": "insert", "node": {"id": id, "type": "monochrome", "version": 1}});
    let graded = apply(pinned["revision"]["id"].as_str().unwrap(), grade("mono"));
    let [warning] = graded["warnings"].as_array().unwrap().as_slice() else {
        panic!("Expected exactly one clone grade warning");
    };
    assert_eq!(warning["code"], "clone_sample_grade_mismatch");
    assert_eq!(warning["node_id"], "repair");
    assert_eq!(warning["field"], "params.sample_revision");
    assert_eq!(warning["sample_revision"], baseline);

    let graded_id = graded["revision"]["id"].as_str().unwrap();
    let original = render(baseline);
    let mismatched = render(graded_id);
    assert_eq!(mismatched[1][..3], original[0][..3]);
    assert_eq!(mismatched[1][3], original[1][3]);
    assert_ne!(mismatched[1][0], mismatched[1][1]);

    let resample = |sample: &str| {
        apply(
            graded_id,
            json!({"action": "set", "node_id": "repair", "params": {"sample_revision": sample}}),
        )
    };
    let upstream = resample("upstream");
    assert!(upstream.get("warnings").is_none());
    let corrected = render(upstream["revision"]["id"].as_str().unwrap());
    assert_eq!(corrected[1][..3], corrected[0][..3]);
    assert_eq!(corrected[1][..3], [corrected[1][0]; 3]);
    assert_eq!(corrected[1][3], original[1][3]);
    assert_eq!(corrected[0], mismatched[0]);
    assert_eq!(corrected[2], mismatched[2]);

    let matching_donor = apply(baseline, grade("donor-mono"));
    let matching_pin = resample(matching_donor["revision"]["id"].as_str().unwrap());
    assert!(matching_pin.get("warnings").is_none());
    assert_eq!(
        render(matching_pin["revision"]["id"].as_str().unwrap()),
        corrected
    );

    let without_grade = apply(
        matching_pin["revision"]["id"].as_str().unwrap(),
        json!({"action": "remove", "node_id": "mono"}),
    );
    assert_eq!(
        without_grade["warnings"][0]["code"],
        "clone_sample_grade_mismatch"
    );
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
fn frequency_heal_is_described_validated_and_replayed_with_a_pinned_donor() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("bands.png");
    let document = temp.path().join("bands.quanta");
    let samples: Vec<_> = (0..48 * 16)
        .map(|index| {
            if index % 48 < 24 {
                [0.6, 0.3, 0.4, 1.0]
            } else {
                [0.2, 0.3, 0.4, 0.75]
            }
        })
        .collect();
    fs::write(
        &source,
        quanta_io::encode(48, 16, &samples, &Default::default()).unwrap(),
    )
    .unwrap();
    let service = Service::new();
    let command = |command, request| service.execute(command, request).unwrap();
    let opened = command(
        Command::Open,
        json!({"document": document, "source": source}),
    );
    let baseline = &opened["head"];
    let describe = command(
        Command::Describe,
        json!({"document": document, "operation": "heal", "version": 2}),
    );
    let schema = &describe["operation"];
    assert_eq!(schema["stage"], "detail");
    assert_eq!(schema["supports_mask"], true);
    assert!(describe["operations"].as_array().unwrap().contains(schema));
    let field = |name| {
        schema["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|field| field["name"] == name)
            .unwrap()
    };
    assert_eq!(field("band")["values"], json!(["low", "high"]));
    assert_eq!(field("sigma")["minimum"], 0.5);

    let render = |revision: &Value| {
        command(
            Command::Render,
            json!({"document": document, "revision": revision, "profile": "working"}),
        )
    };
    let baseline_render = render(baseline);
    let frame = &baseline_render["frame"]["id"];
    let mask = command(
        Command::Mask,
        json!({"document": document, "frame": frame, "geometry": {"type": "rectangle", "x": 36, "y": 7, "width": 1, "height": 1}}),
    );
    let apply = |edit| json!({"document": document, "base_revision": baseline, "edits": [edit]});
    let donor = command(
        Command::Apply,
        apply(
            json!({"action": "insert", "node": {"id": "donor", "type": "exposure", "version": 1, "params": {"ev": -1}}}),
        ),
    );
    let edit = |version, band, sigma| {
        json!({"action": "insert", "node": {
            "id": "bands", "type": "heal", "version": version, "mask": mask["mask"]["id"],
            "params": {"frame": frame, "source": [3.75, 7.25], "target": [36.5, 7.5], "radius": 2,
                "sample_revision": donor["revision"]["id"], "band": band, "sigma": sigma}
        }})
    };
    for (version, band, sigma, field) in [
        (2, "whole", 1.5, "params.band"),
        (2, "low", 0.0, "params.sigma"),
        (2, "low", 33.0, "params.sigma"),
        (1, "low", 1.5, "params.band"),
    ] {
        let error = service
            .execute(Command::Apply, apply(edit(version, band, sigma)))
            .unwrap_err();
        assert_eq!(error.field.as_deref(), Some(field));
    }
    let revision = command(Command::Apply, apply(edit(2, "low", 1.5)));
    let revision = &revision["revision"]["id"];
    let explain = command(
        Command::Explain,
        json!({"document": document, "revision": revision}),
    );
    let heal = explain["graph"]["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|node| node["operation"] == "heal")
        .unwrap();
    assert_eq!(heal["kernel"], "nonlocal");
    assert!(
        heal["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input["role"] == "sample_revision")
    );
    let read_pixel = |bytes: &[u8], x: usize| -> [f32; 4] {
        std::array::from_fn(|channel| {
            let offset = (7 * 48 + x) * 16 + channel * 4;
            f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
        })
    };
    let before = pixels(&baseline_render);
    let after = pixels(&render(revision));
    let target = read_pixel(&after, 36);
    let original = read_pixel(&before, 36);
    let source = read_pixel(&before, 3);
    for channel in 0..3 {
        assert!((target[channel] - source[channel] * 0.5).abs() < 0.000_001);
    }
    assert_eq!(target[3], original[3]);
    assert_eq!(read_pixel(&after, 37), read_pixel(&before, 37));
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
