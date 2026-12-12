mod common;

use std::{fs, path::Path};

use common::{ProcessEnvironment, Transport, fixture, sha256};
use quanta_service::Command;
use serde_json::{Value, json};

fn asset(name: &str) -> std::path::PathBuf {
    fixture("brief-workflow").join(name)
}

async fn cli(command: Command, request: Value, env: &ProcessEnvironment) -> Value {
    Transport::Cli.call(command, request, env).await.success()
}

fn revision(result: &Value) -> &str {
    result["revision"]["id"].as_str().unwrap()
}

async fn render(document: &Path, revision: &str, env: &ProcessEnvironment) -> (Value, Vec<u8>) {
    let result = cli(
        Command::Render,
        json!({"document": document, "revision": revision, "profile": "working"}),
        env,
    )
    .await;
    assert_eq!(result["pixels"]["format"], "rgba-f32-le");
    let pixels = fs::read(result["pixels"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(sha256(&pixels), result["pixel_digest"]);
    (result, pixels)
}

fn check_working(actual: &[u8], reference: &Value, tolerance: f64) {
    let expected = fs::read(asset(reference["working"].as_str().unwrap())).unwrap();
    assert_eq!(actual.len() * 2, expected.len());
    for (sample, (actual, expected)) in actual
        .chunks_exact(4)
        .zip(expected.chunks_exact(8))
        .enumerate()
    {
        let actual = f64::from(f32::from_le_bytes(actual.try_into().unwrap()));
        let expected = f64::from_le_bytes(expected.try_into().unwrap());
        assert!(
            (actual - expected).abs() <= tolerance,
            "working pixel {}, channel {}: {actual} vs {expected}",
            sample / 4,
            sample % 4,
        );
    }
}

fn check_constraint(case: &Value, baseline: &[u8], actual: &[u8]) {
    let rect = |name: &str| -> [usize; 4] {
        std::array::from_fn(|i| case[name][i].as_u64().unwrap() as usize)
    };
    let [cx, cy, width, height] = rect("crop");
    let [mx, my, mw, mh] = rect("selection");
    assert_eq!(actual.len(), width * height * 16);
    assert_eq!(baseline.len(), actual.len());
    let mut changed = 0;
    let mut protected = 0;
    for (i, (before, after)) in baseline
        .chunks_exact(16)
        .zip(actual.chunks_exact(16))
        .enumerate()
    {
        let (x, y) = (cx + i % width, cy + i / width);
        assert_eq!(&before[12..], &after[12..], "alpha at ({x}, {y})");
        if (mx..mx + mw).contains(&x) && (my..my + mh).contains(&y) {
            changed += usize::from(before != after);
        } else {
            assert_eq!(before, after, "protected pixel ({x}, {y})");
            protected += 1;
        }
    }
    assert_eq!(changed, mw * mh, "the entire selected subject must change");
    assert!(
        protected > changed,
        "the chart must retain substantial protected surroundings"
    );
}

async fn export(
    document: &Path,
    revision: &str,
    destination: &Path,
    reference: &Value,
    max_error: u16,
    env: &ProcessEnvironment,
) -> Vec<u8> {
    let receipt = cli(
        Command::Export,
        json!({"document": document, "revision": revision, "destination": destination,
            "format": "png", "bit_depth": 16, "profile": "srgb", "alpha_handling": "straight"}),
        env,
    )
    .await;
    assert_eq!(receipt["revision"], revision);
    let bytes = fs::read(destination).unwrap();
    assert_eq!(receipt["digest"], sha256(&bytes));
    let actual = image::load_from_memory(&bytes).unwrap();
    assert_eq!(actual.color(), image::ColorType::Rgba16);
    let actual = actual.to_rgba16();
    let expected = image::open(asset(reference["png"].as_str().unwrap()))
        .unwrap()
        .to_rgba16();
    assert_eq!(actual.dimensions(), expected.dimensions());
    assert_eq!(receipt["width"], actual.width());
    assert_eq!(receipt["height"], actual.height());
    for (i, (actual, expected)) in actual.as_raw().iter().zip(expected.as_raw()).enumerate() {
        let tolerance = if i % 4 == 3 { 0 } else { max_error };
        assert!(
            actual.abs_diff(*expected) <= tolerance,
            "{}: exported pixel {}, channel {}: {actual} vs {expected}",
            destination.display(),
            i / 4,
            i % 4,
        );
    }
    bytes
}

#[tokio::test]
async fn brief_candidates_refine_locally_and_deliver_the_saved_pixels_after_relocation() {
    let corpus: Value = serde_json::from_slice(&fs::read(asset("cases.json")).unwrap()).unwrap();
    for (name, digest) in corpus["sha256"].as_object().unwrap() {
        assert_eq!(sha256(&fs::read(asset(name)).unwrap()), *digest, "{name}");
    }
    let tolerance = corpus["working_max_abs"].as_f64().unwrap();
    let max_error = corpus["png16_max_code_error"].as_u64().unwrap() as u16;
    for case in corpus["cases"].as_array().unwrap() {
        let temp = tempfile::tempdir().unwrap();
        let document = temp.path().join("edit.quanta");
        let source = temp.path().join("original.png");
        fs::copy(asset(case["source"].as_str().unwrap()), &source).unwrap();
        let cache = temp.path().join("action-cache");
        let env = ProcessEnvironment {
            clear_worker_env: true,
            values: vec![
                ("QUANTA_DISABLE_INFERENCE", "1".into()),
                ("QUANTA_CACHE_MODE", "enabled".into()),
                ("QUANTA_CACHE_DIR", cache.clone().into_os_string()),
            ],
            ..Default::default()
        };
        let opened = cli(
            Command::Open,
            json!({"document": document, "source": source,
            "interpretation": case["interpretation"]}),
            &env,
        )
        .await;
        assert_eq!(
            opened["source"]["identity"]["interpretation"]["orientation"],
            case["orientation"]
        );
        assert_eq!(opened["source_mode"], "managed");
        let initial = opened["head"].as_str().unwrap();
        let (frame, _) = render(&document, initial, &env).await;
        let selection = &case["selection"];
        let mask = cli(
            Command::Mask,
            json!({"document": document, "frame": frame["frame"]["id"],
            "geometry": {"type": "rectangle", "x": selection[0], "y": selection[1],
                "width": selection[2], "height": selection[3], "feather": 0}}),
            &env,
        )
        .await;
        let mask = &mask["mask"]["id"];
        let crop = &case["crop"];
        let cropped = cli(Command::Apply, json!({"document": document, "base_revision": initial,
            "edits": [{"action": "insert", "node": {"id": "composition", "type": "crop", "version": 1,
                "params": {"x": crop[0], "y": crop[1], "width": crop[2], "height": crop[3]}}}]}), &env).await;
        let (_, baseline) = render(&document, revision(&cropped), &env).await;
        let mut candidates = Vec::new();
        let mut candidate_pixels = Vec::new();
        for name in ["natural", "warm"] {
            let variant = &corpus["variants"][name];
            let request = json!({"document": document, "base_revision": revision(&cropped), "edits": [
                {"action": "insert", "node": {"id": "lift", "type": "exposure", "version": 1,
                    "mask": mask, "params": {"ev": variant["ev"]}}},
                {"action": "insert", "node": {"id": "color", "type": "rgb_matrix", "version": 1,
                    "mask": mask, "params": {"gains": variant["gains"]}}},
            ]});
            let candidate = cli(Command::Apply, request.clone(), &env).await;
            assert_eq!(candidate["revision"]["parent"], revision(&cropped));
            assert_eq!(
                revision(&cli(Command::Apply, request, &env).await),
                revision(&candidate)
            );
            let (_, pixels) = render(&document, revision(&candidate), &env).await;
            check_working(&pixels, &case["references"][name], tolerance);
            check_constraint(case, &baseline, &pixels);
            export(
                &document,
                revision(&candidate),
                &temp.path().join(format!("{name}.png")),
                &case["references"][name],
                max_error,
                &env,
            )
            .await;
            candidate_pixels.push(pixels);
            candidates.push(candidate);
        }
        assert_ne!(
            candidate_pixels[0], candidate_pixels[1],
            "the alternatives must be distinct"
        );
        let compared = cli(
            Command::Compare,
            json!({"document": document, "revision": revision(&candidates[0]),
            "other_revision": revision(&candidates[1]), "mode": "aligned"}),
            &env,
        )
        .await;
        assert_eq!(compared["revision"], revision(&candidates[0]));
        assert_eq!(compared["other_revision"], revision(&candidates[1]));

        let chosen = revision(&candidates[1]);
        let refined = &corpus["variants"]["refined"];
        let refine = json!({"document": document, "base_revision": chosen, "edits": [
            {"action": "set", "node_id": "lift", "params": {"ev": refined["ev"]}},
            {"action": "set", "node_id": "color", "params": {"gains": refined["gains"]}},
        ]});
        let refined = cli(Command::Apply, refine.clone(), &env).await;
        let selected = revision(&refined);
        assert_eq!(refined["revision"]["parent"], chosen);
        assert_eq!(revision(&cli(Command::Apply, refine, &env).await), selected);
        let (_, selected_pixels) = render(&document, selected, &env).await;
        check_working(&selected_pixels, &case["references"]["refined"], tolerance);
        check_constraint(case, &baseline, &selected_pixels);
        for operation in refined["revision"]["recipe"]["operations"]
            .as_array()
            .unwrap()
        {
            if operation["id"] == "lift" || operation["id"] == "color" {
                assert_eq!(
                    &operation["mask"], mask,
                    "refinement must retain the local constraint"
                );
            }
        }
        assert_ne!(selected_pixels, candidate_pixels[1]);
        assert_eq!(
            cli(Command::Open, json!({"document": document}), &env).await["head"],
            initial
        );
        cli(
            Command::Save,
            json!({"document": document, "revision": selected, "expected_head": initial}),
            &env,
        )
        .await;
        let first = export(
            &document,
            selected,
            &temp.path().join("saved.png"),
            &case["references"]["refined"],
            max_error,
            &env,
        )
        .await;

        // Keep a newer, unsaved alternative so replay cannot mistake "latest" for "saved".
        let distractor = cli(
            Command::Apply,
            json!({"document": document, "base_revision": revision(&candidates[0]),
            "edits": [{"action": "set", "node_id": "lift", "params": {"ev": 1}}]}),
            &env,
        )
        .await;
        assert_ne!(
            render(&document, revision(&distractor), &env).await.1,
            selected_pixels
        );
        fs::remove_file(source).unwrap();
        fs::remove_dir_all(document.join("cache")).unwrap();
        fs::remove_dir_all(&cache).unwrap();
        let moved = temp.path().join("moved project.quanta");
        fs::rename(&document, &moved).unwrap();
        let verified = cli(Command::Verify, json!({"document": moved}), &env).await;
        assert_eq!(verified["source_verified"], true);
        let reopened = cli(Command::Open, json!({"document": moved}), &env).await;
        assert_eq!(reopened["head"], selected);
        let saved = reopened["head"].as_str().unwrap();
        let (_, replay) = render(&moved, saved, &env).await;
        assert_eq!(
            replay, selected_pixels,
            "cold replay after deleting source and caches"
        );
        for round in 0..2 {
            render(&moved, revision(&distractor), &env).await;
            let delivered = export(
                &moved,
                saved,
                &temp.path().join(format!("delivered-{round}.png")),
                &case["references"]["refined"],
                max_error,
                &env,
            )
            .await;
            assert_eq!(
                delivered, first,
                "export must be repeatable and use the saved revision"
            );
            assert_eq!(
                cli(Command::Open, json!({"document": moved}), &env).await["head"],
                saved
            );
        }
    }
}
