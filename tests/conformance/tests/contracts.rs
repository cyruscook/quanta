use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

use quanta_service::Command;
use serde::Deserialize;
use serde_json::{Value, json};

mod common;

use common::{
    DEADLINE, FakeWorker, McpProcess, ProcessEnvironment, Transport, fixture, open_chart, sha256,
    until,
};

#[derive(Deserialize)]
struct Workflow {
    source: String,
    source_sha256: String,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    id: String,
    command: String,
    request: Value,
    #[serde(default)]
    expect: BTreeMap<String, Value>,
    #[serde(default)]
    error: bool,
}

fn resolve(value: &Value, values: &HashMap<String, Value>) -> Value {
    match value {
        Value::String(value) if value.starts_with('$') => {
            let reference = &value[1..];
            let (name, pointer) = reference.split_once('/').unwrap_or((reference, ""));
            let pointer = if pointer.is_empty() {
                String::new()
            } else {
                format!("/{pointer}")
            };
            values[name]
                .pointer(&pointer)
                .unwrap_or_else(|| panic!("missing reference {value}"))
                .clone()
        }
        Value::Array(values_to_resolve) => Value::Array(
            values_to_resolve
                .iter()
                .map(|value| resolve(value, values))
                .collect(),
        ),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .map(|(name, value)| (name.clone(), resolve(value, values)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

#[tokio::test]
async fn describe_exposes_independent_curves_and_selective_color_on_cli_and_mcp() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("color.quanta");
    let config = ProcessEnvironment::default();
    open_chart(Transport::Service, &document, &config).await;

    let curves = Transport::Cli
        .call(
            Command::Describe,
            json!({"document": document, "operation": "rgb_curves", "version": 1}),
            &config,
        )
        .await
        .success();
    let schema = &curves["operation"];
    assert_eq!(schema["stage"], "light");
    assert_eq!(schema["supports_mask"], true);
    let parameters = schema["parameters"].as_array().unwrap();
    assert_eq!(parameters.len(), 3);
    for (parameter, channel) in parameters.iter().zip(["red", "green", "blue"]) {
        assert_eq!(parameter["name"], channel);
        assert_eq!(parameter["type"], "curve");
        assert_eq!(parameter["default"], json!([[0.0, 0.0], [1.0, 1.0]]));
    }

    let selective = Transport::Mcp
        .call(
            Command::Describe,
            json!({"document": document, "operation": "selective_color", "version": 1}),
            &config,
        )
        .await
        .success();
    let schema = &selective["operation"];
    assert_eq!(schema["supports_mask"], true);
    assert_eq!(schema["parameters"][0]["name"], "anchors");
    assert_eq!(schema["parameters"][0]["type"], "color_anchors");
    assert_eq!(schema["parameters"][0]["default"], json!([]));
    assert_eq!(schema["parameters"][1]["name"], "strength");
    assert_eq!(schema["parameters"][1]["default"], 1);
    let registry = selective["operations"].as_array().unwrap();
    assert!(registry.contains(schema));
    assert!(registry.contains(&curves["operation"]));
}

#[tokio::test]
async fn dehaze_discovery_and_atmospheric_light_replay_across_cli_and_mcp() {
    let temporary = tempfile::tempdir().unwrap();
    let document = temporary.path().join("haze.quanta");
    let config = ProcessEnvironment::default();
    let base = open_chart(Transport::Cli, &document, &config).await;
    let discovered = Transport::Mcp
        .call(
            Command::Discover,
            json!({
                "document": document, "intent": "reduce_atmospheric_haze"
            }),
            &config,
        )
        .await
        .success();
    let recipe = &discovered["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "dehaze");
    assert_eq!(recipe["operation"]["supports_mask"], true);
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base["head"].clone()),
        (
            "edge_region".into(),
            json!({"x": 1, "y": 1, "width": 2, "height": 2}),
        ),
    ]);
    for step in recipe["steps"].as_array().unwrap() {
        let transport = if step["command"] == "explain" {
            Transport::Mcp
        } else {
            Transport::Cli
        };
        run_discovered_step(transport, step, &mut bindings, &config).await;
    }
    let estimate = bindings["atmospheric_light"].as_array().unwrap();
    assert_eq!(estimate.len(), 3);
    assert!(
        estimate
            .iter()
            .all(|channel| channel.as_f64().unwrap() > 0.0)
    );
    let override_values = json!([0.58, 0.71, 0.86]);
    let applied = Transport::Mcp.call(Command::Apply, json!({
        "document": document, "base_revision": bindings["dehazed_revision"], "edits": [{
            "action": "set", "node_id": "haze_reduction", "params": {"atmospheric_light": override_values}
        }]
    }), &config).await.success();
    let described = Transport::Cli.call(Command::Explain, json!({
        "document": document, "revision": applied["revision"]["id"], "dehaze_node": "haze_reduction"
    }), &config).await.success();
    assert_eq!(described["dehaze"]["method"], "override");
    assert_eq!(described["dehaze"]["atmospheric_light"], override_values);
}

#[tokio::test]
async fn shared_fixture_across_service_cli_and_mcp() {
    let workflow: Workflow =
        serde_json::from_slice(&fs::read(fixture("raster/transport.json")).unwrap()).unwrap();
    let source = fixture(&workflow.source).canonicalize().unwrap();
    assert_eq!(sha256(&fs::read(&source).unwrap()), workflow.source_sha256);

    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("chart.quanta");
    let destination = temp.path().join("delivery.png");
    let mut baseline = Vec::new();
    for (index, transport) in [Transport::Service, Transport::Cli, Transport::Mcp]
        .into_iter()
        .enumerate()
    {
        let mut bindings = HashMap::from([
            ("document".into(), json!(document)),
            ("source".into(), json!(source)),
            ("destination".into(), json!(destination)),
        ]);
        for (step_index, step) in workflow.steps.iter().enumerate() {
            let request = resolve(&step.request, &bindings);
            bindings.insert(format!("{}_request", step.id), request.clone());
            let reply = transport
                .call(
                    step.command.parse().unwrap(),
                    request,
                    &ProcessEnvironment::default(),
                )
                .await;
            assert_eq!(reply.error, step.error, "step {}: {}", step.id, reply.body);
            assert!(
                bindings
                    .insert(step.id.clone(), reply.body.clone())
                    .is_none()
            );
            for (pointer, expected) in &step.expect {
                assert_eq!(
                    reply.body.pointer(pointer),
                    Some(&resolve(expected, &bindings)),
                    "step {} at {pointer}",
                    step.id
                );
            }
            if index == 0 {
                baseline.push(reply);
            } else {
                assert_eq!(
                    reply, baseline[step_index],
                    "step {} differs across transports",
                    step.id
                );
            }
        }
        let exported_bytes = fs::read(&destination).unwrap();
        assert_eq!(
            bindings["encoded"]["digest"],
            sha256(&exported_bytes),
            "export receipt disagrees with the published file"
        );
        let exported = image::load_from_memory(&exported_bytes).unwrap().to_rgba8();
        assert_eq!((8, 6), exported.dimensions());
        assert_eq!(exported.get_pixel(7, 5)[3], 0);
        assert_eq!(exported.get_pixel(7, 0)[3], 128);
        fs::remove_file(&destination).unwrap();
        fs::remove_dir_all(&document).unwrap();
    }
}

#[tokio::test]
async fn review_links_use_a_stable_local_project_identity_across_transports() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("Art & é.quanta");
    let config = ProcessEnvironment::default();
    let opened = open_chart(Transport::Service, &document, &config).await;
    let revision = opened["head"].as_str().unwrap();
    let path = document.join("manifest.json");
    let before = fs::read(&path).unwrap();

    let missing = Transport::Service
        .call(
            Command::ReviewLink,
            json!({"document": document, "revision": "0".repeat(64)}),
            &config,
        )
        .await;
    assert!(missing.error);
    assert_eq!(missing.body["error"]["code"], "revision_not_found");
    assert_eq!(fs::read(&path).unwrap(), before);

    let request = json!({"document": document, "revision": revision});
    let link = Transport::Cli
        .call(Command::ReviewLink, request.clone(), &config)
        .await
        .success();
    let stored = fs::read(&path).unwrap();
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], revision);
    assert!(document
        .join(format!("cache/preview-{revision}.json"))
        .is_file());
    let project_id = link["project_id"].as_str().unwrap();
    assert_eq!(project_id.len(), 64);
    let fragment = format!(
        "#review?project={project_id}&name=Art%20%26%20%C3%A9%2Equanta&revision={revision}"
    );
    assert_eq!(link["fragment"], fragment);
    assert_eq!(
        link["url"],
        format!("https://quantaedit.com/studio/local{fragment}")
    );
    assert_eq!(link["project_name"], "Art & é.quanta");
    assert_eq!(link["revision"], revision);
    for transport in [Transport::Service, Transport::Mcp] {
        assert_eq!(
            transport
                .call(Command::ReviewLink, request.clone(), &config)
                .await
                .success(),
            link,
        );
    }
    let project_link = Transport::Mcp
        .call(Command::ReviewLink, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(project_link, link);
    assert_eq!(fs::read(&path).unwrap(), stored);
}

#[tokio::test]
async fn revision_labels_can_be_set_renamed_and_cleared_across_transports() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("labelled.quanta");
    let config = ProcessEnvironment::default();
    let opened = open_chart(Transport::Service, &document, &config).await;
    let head = &opened["head"];
    let candidate = Transport::Service
        .call(
            Command::Apply,
            json!({"document": document, "base_revision": head, "edits": []}),
            &config,
        )
        .await
        .success();
    let id = candidate["revision"]["id"].as_str().unwrap();
    let describe_request = json!({"document": document, "revision": id});

    for (transport, input, label) in [
        (Transport::Cli, "  Cálida  ", Some("Cálida")),
        (Transport::Mcp, "Warmer shadows", Some("Warmer shadows")),
        (Transport::Service, "", None),
    ] {
        let mut expected = candidate["revision"].clone();
        if let Some(label) = label {
            expected["label"] = json!(label);
        }
        let labelled = transport
            .call(
                Command::Label,
                json!({"document": document, "revision": id, "label": input}),
                &config,
            )
            .await
            .success();
        assert_eq!(labelled["revision"], expected);
        let described = Transport::Service
            .call(Command::Describe, describe_request.clone(), &config)
            .await
            .success();
        assert_eq!(&described["head"], head);
        assert_eq!(described["revision"], expected);
        assert_eq!(described["revisions"][id], expected);
    }

    let missing_label = Transport::Service
        .call(Command::Label, describe_request, &config)
        .await;
    assert!(missing_label.error);
    assert_eq!(missing_label.body["error"]["field"], "label");
}

#[tokio::test]
async fn discovered_highlight_recipe_replays_and_revises_across_transports() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("gray-ramp.quanta");
    let source = temp.path().join("gray-ramp.png");
    image::RgbImage::from_raw(3, 1, vec![96, 96, 96, 195, 195, 195, 220, 220, 220])
        .unwrap()
        .save(&source)
        .unwrap();
    let config = ProcessEnvironment::default();
    let request = json!({"intent": "warm_highlights"});
    let discovered = Transport::Cli
        .call(Command::Discover, request.clone(), &config)
        .await
        .success();
    assert_eq!(
        Transport::Mcp
            .call(Command::Discover, request, &config)
            .await
            .success(),
        discovered
    );
    let recipe = &discovered["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "rgb_matrix");
    assert_eq!(recipe["mask_type"], "luminance_range");

    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let scoped = Transport::Mcp
        .call(
            Command::Discover,
            json!({"document": document, "revision": base, "intent": "warm_highlights"}),
            &config,
        )
        .await
        .success();
    assert_eq!(&scoped["revision"], base);
    assert_eq!(scoped["recipes"], discovered["recipes"]);
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("expected_head".into(), base.clone()),
    ]);
    for step in recipe["steps"].as_array().unwrap() {
        run_discovered_step(Transport::Cli, step, &mut bindings, &config).await;
    }
    for step in recipe["half_strength"].as_array().unwrap() {
        run_discovered_step(Transport::Mcp, step, &mut bindings, &config).await;
    }
    let described = Transport::Mcp
        .call(Command::Describe, json!({
            "document": document, "revision": bindings["half_revision"], "operation": "rgb_matrix",
        }), &config)
        .await
        .success();
    assert_eq!(&described["head"], base);
    assert_eq!(described["revision"]["parent"], bindings["warm_revision"]);
    let mask = &bindings["mask"];
    let id = mask.as_str().unwrap();
    assert_eq!(&described["masks"][id]["kind"]["upstream_revision"], base);
    assert_eq!(
        &described["revision"]["recipe"]["operations"][0]["mask"],
        mask
    );
    let plan = &described["resolved_plan"];
    let matrix = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["node"]["id"] == "highlight_warmth")
        .expect("resolved matrix step");
    assert_eq!(
        matrix["node"]["params"]["matrix"],
        json!([[1.03, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.97]])
    );
    assert_eq!(&matrix["node"]["mask"], mask);
    assert_eq!(matrix["input"]["transfer"], "linear");
    assert_eq!(matrix["input"]["intent"], "display");
    assert!(plan["dependencies"].as_array().unwrap().contains(mask));
    assert!(matrix["dependencies"].as_array().unwrap().contains(base));

    let mut strips = Vec::new();
    for revision in [base, &bindings["warm_revision"], &bindings["half_revision"]] {
        let rendered = Transport::Cli
            .call(
                Command::Render,
                json!({
                    "document": document, "revision": revision, "profile": "working"
                }),
                &config,
            )
            .await
            .success();
        let bytes = fs::read(rendered["pixels"]["path"].as_str().unwrap()).unwrap();
        assert_eq!(bytes.len(), 3 * 4 * 4);
        let samples = bytes
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect::<Vec<_>>();
        strips.push(samples);
    }
    let [initial, warm, half] = strips.as_slice() else {
        unreachable!("three revisions rendered");
    };
    assert_eq!(initial[..4], warm[..4]);
    assert_eq!(initial[..4], half[..4]);
    let feathered_gain = warm[4] / initial[4] - 1.0;
    assert!(feathered_gain > 0.0 && feathered_gain < 0.06);
    assert!((warm[8] / initial[8] - 1.06).abs() < 1e-6);
    assert!((warm[10] / initial[10] - 0.94).abs() < 1e-6);
    for pixel in 1..3 {
        for channel in 0..4 {
            let at = pixel * 4 + channel;
            assert!((half[at] - (initial[at] + warm[at]) * 0.5).abs() < 1e-6);
        }
    }

    bindings.insert(
        "selected_revision".into(),
        bindings["half_revision"].clone(),
    );
    run_discovered_step(Transport::Mcp, &recipe["save"], &mut bindings, &config).await;
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], bindings["half_revision"]);
}

#[tokio::test]
async fn discovered_foliage_recipe_revises_strength_on_the_same_hue_range() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("swatches.quanta");
    let source = temp.path().join("swatches.png");
    image::RgbImage::from_raw(3, 1, vec![70, 145, 50, 25, 150, 185, 140, 140, 140])
        .unwrap()
        .save(&source)
        .unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let available = Transport::Cli
        .call(Command::Discover, json!({"document": document}), &config)
        .await
        .success();
    let recipes = available["recipes"].as_array().unwrap();
    assert!(
        recipes
            .iter()
            .any(|recipe| recipe["intent"] == "warm_highlights")
    );
    let discovered = Transport::Mcp
        .call(
            Command::Discover,
            json!({"intent": "quiet_greens"}),
            &config,
        )
        .await
        .success();
    assert_eq!(discovered["recipes"].as_array().unwrap().len(), 1);
    let recipe = &discovered["recipes"][0];
    assert!(recipes.contains(recipe));
    assert_eq!(recipe["operation"]["type"], "hue_grade");
    assert!(recipe.get("mask_type").is_none());

    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("expected_head".into(), base.clone()),
    ]);
    for step in recipe["steps"].as_array().unwrap() {
        run_discovered_step(Transport::Cli, step, &mut bindings, &config).await;
    }
    for step in recipe["half_strength"].as_array().unwrap() {
        run_discovered_step(Transport::Mcp, step, &mut bindings, &config).await;
    }
    let described = Transport::Mcp
        .call(Command::Describe, json!({
            "document": document, "revision": bindings["half_revision"], "operation": "hue_grade"
        }), &config)
        .await
        .success();
    assert_eq!(&described["head"], base);
    let original = &described["revisions"][bindings["quiet_revision"].as_str().unwrap()]["recipe"]
        ["operations"][0];
    let revised = &described["revision"]["recipe"]["operations"][0];
    assert_eq!(original["params"]["chroma_factor"], 0.8);
    let mut expected = original.clone();
    expected["params"]["chroma_factor"] = json!(0.9);
    assert_eq!(revised, &expected);

    bindings.insert(
        "selected_revision".into(),
        bindings["half_revision"].clone(),
    );
    run_discovered_step(Transport::Mcp, &recipe["save"], &mut bindings, &config).await;
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], bindings["half_revision"]);
}

#[tokio::test]
async fn discovered_grade_lifts_blue_sky_and_deepens_foliage() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("landscape.quanta");
    let source = temp.path().join("landscape.png");
    image::RgbImage::from_fn(30, 10, |x, _| {
        image::Rgb([[100, 165, 220], [83, 135, 52], [140; 3]][x as usize / 10])
    })
    .save(&source)
    .unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let discovered = Transport::Mcp
        .call(
            Command::Discover,
            json!({"intent": "pale_sky_deeper_foliage"}),
            &config,
        )
        .await
        .success();
    let recipe = &discovered["recipes"][0];
    assert_eq!(recipe["operation"]["version"], 2);
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
    ]);
    for step in recipe["steps"].as_array().unwrap() {
        run_discovered_step(Transport::Cli, step, &mut bindings, &config).await;
    }
    let graded = &bindings["graded_revision"];
    for (x, brighter) in [(5.5, Some(true)), (15.5, Some(false)), (25.5, None)] {
        let sample = |revision: &Value| {
            json!({"document": document, "revision": revision,
                "measurement": {"point": [x, 5.5], "stage": "working"}})
        };
        let before = Transport::Cli
            .call(Command::Measure, sample(base), &config)
            .await
            .success();
        let after = Transport::Mcp
            .call(Command::Measure, sample(graded), &config)
            .await
            .success();
        let before = working_rgb(&before);
        let after = working_rgb(&after);
        if let Some(brighter) = brighter {
            for (before, after) in before.into_iter().zip(after) {
                assert!(
                    if brighter {
                        after > before
                    } else {
                        after < before
                    },
                    "swatch {x} channel {before} vs {after}"
                );
            }
        } else {
            assert_eq!(before, after);
        }
    }
}

#[tokio::test]
async fn neutral_patch_previews_a_masked_correction_for_mixed_light() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("mixed-light.quanta");
    let source = temp.path().join("mixed-light.png");
    image::RgbImage::from_fn(40, 20, |x, _| {
        image::Rgb(if x < 20 {
            [166, 135, 103]
        } else {
            [105, 143, 172]
        })
    })
    .save(&source)
    .unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let discovered = Transport::Mcp
        .call(
            Command::Discover,
            json!({"intent": "correct_local_color_cast"}),
            &config,
        )
        .await
        .success();
    let recipe = &discovered["recipes"][0];
    let region = json!({"x": 100, "y": 170, "width": 40, "height": 60});
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("neutral_region".into(), region.clone()),
        (
            "correction_geometry".into(),
            json!({"type": "gradient", "start": [400, 200], "end": [300, 200]}),
        ),
    ]);
    let steps = recipe["steps"].as_array().unwrap();
    for step in &steps[..3] {
        run_discovered_step(Transport::Cli, step, &mut bindings, &config).await;
    }
    let pick = resolve(&steps[3]["arguments"], &bindings);
    let proposal = Transport::Cli
        .call(Command::NeutralPatch, pick.clone(), &config)
        .await
        .success();
    assert_eq!(
        proposal,
        Transport::Mcp
            .call(Command::NeutralPatch, pick, &config)
            .await
            .success()
    );
    assert_eq!(
        proposal["edit"]["node"]["mask"],
        bindings["correction_mask"]
    );
    let before = proposal["before"]["luminance"].as_f64().unwrap();
    let actual_after: [f64; 3] = serde_json::from_value(proposal["after"]["rgb"].clone()).unwrap();
    assert!(
        actual_after
            .iter()
            .all(|value| (value - before).abs() < 1e-6)
    );
    let retained = Transport::Cli
        .call(Command::Describe, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(retained["revisions"].as_object().unwrap().len(), 1);

    let pick_point = |point| {
        json!({"document": document, "revision": base,
        "mask": bindings["correction_mask"], "frame": bindings["frame"], "point": point})
    };
    let partial = Transport::Mcp
        .call(Command::NeutralPatch, pick_point([350.5, 200.5]), &config)
        .await
        .success();
    let cast_spread =
        |sample: &Value| sample["rgb"][0].as_f64().unwrap() - sample["rgb"][2].as_f64().unwrap();
    let remaining = cast_spread(&partial["after"]) / cast_spread(&partial["before"]);
    assert!((0.49..0.52).contains(&remaining));
    let outside = Transport::Mcp
        .call(Command::NeutralPatch, pick_point([600.5, 200.5]), &config)
        .await;
    assert!(outside.error);
    assert_eq!(outside.body["error"]["code"], "invalid_neutral_patch");

    for step in &steps[3..] {
        run_discovered_step(Transport::Mcp, step, &mut bindings, &config).await;
    }
    let corrected = &bindings["corrected_revision"];
    let measure = |revision: &Value, region: &Value| {
        json!({"document": document, "revision": revision, "long_edge": 800,
            "measurement": {"stage": "working", "region": region}})
    };
    let corrected_patch = Transport::Cli
        .call(Command::Measure, measure(corrected, &region), &config)
        .await
        .success();
    assert_eq!(working_rgb(&corrected_patch), actual_after);
    let other_light = json!({"x": 600, "y": 170, "width": 40, "height": 60});
    let other_before = Transport::Cli
        .call(Command::Measure, measure(base, &other_light), &config)
        .await
        .success();
    let other_after = Transport::Mcp
        .call(Command::Measure, measure(corrected, &other_light), &config)
        .await
        .success();
    assert_eq!(working_rgb(&other_before), working_rgb(&other_after));
}

fn working_rgb(result: &Value) -> [f64; 3] {
    std::array::from_fn(|channel| {
        result["measurement"]["channels"][channel]["mean"]
            .as_f64()
            .unwrap()
    })
}

#[tokio::test]
async fn discovered_silhouette_covers_bright_openings_and_preserves_the_neighbor() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("ridge.quanta");
    let source = temp.path().join("ridge.png");
    let strip = [120, 235, 75, 155, 220, 202, 190, 215];
    image::RgbImage::from_fn(8, 4, |x, _| image::Rgb([strip[x as usize]; 3]))
        .save(&source)
        .unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let request = json!({"document": document, "revision": base, "intent": "make_silhouette"});
    let discovered = Transport::Mcp
        .call(Command::Discover, request.clone(), &config)
        .await
        .success();
    assert_eq!(
        Transport::Cli
            .call(Command::Discover, request, &config)
            .await
            .success(),
        discovered,
    );
    let recipe = &discovered["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "rgb_matrix");
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("expected_head".into(), base.clone()),
        (
            "subject_geometry".into(),
            json!({"type":"polygon", "points":[[0,0],[450,0],[450,399],[0,399]], "feather":75}),
        ),
        (
            "edge_region".into(),
            json!({"x":3,"y":1,"width":3,"height":2}),
        ),
        (
            "interior_region".into(),
            json!({"x":1,"y":1,"width":3,"height":2}),
        ),
        (
            "protected_region".into(),
            json!({"x":6,"y":1,"width":2,"height":2}),
        ),
    ]);
    for step in recipe["steps"].as_array().unwrap() {
        run_discovered_step(Transport::Cli, step, &mut bindings, &config).await;
    }
    for step in recipe["texture_preserving"].as_array().unwrap() {
        run_discovered_step(Transport::Mcp, step, &mut bindings, &config).await;
    }
    let solid = &bindings["silhouette_interior"]["black"];
    assert_eq!(solid["exact_fraction"], 1.0);
    assert_eq!(solid["near_fraction"], 1.0);
    let textured = &bindings["textured_interior"];
    assert_eq!(textured["black"]["exact_fraction"], 1.0 / 3.0);
    assert!(textured["channels"][0]["maximum"].as_f64().unwrap() > 0.0);
    for result in ["protected_after", "protected_textured"] {
        for field in ["channels", "black", "sample_count", "weight"] {
            assert_eq!(bindings[result][field], bindings["protected_before"][field]);
        }
    }

    let edge = Transport::Mcp
        .call(
            Command::Render,
            json!({
                "document": document, "revision": bindings["silhouette_revision"],
                "region": bindings["edge_region"], "profile": "working"
            }),
            &config,
        )
        .await
        .success();
    let bytes = fs::read(edge["pixels"]["path"].as_str().unwrap()).unwrap();
    let samples: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect();
    assert_eq!(
        (
            edge["frame"]["width"].as_u64(),
            edge["frame"]["full_width"].as_u64()
        ),
        (Some(3), Some(8))
    );
    assert_eq!(samples[..4], [0.0, 0.0, 0.0, 1.0]);
    assert!(samples[4] > 0.0 && samples[4] < samples[8]);
    assert_eq!(samples[7], 1.0);

    bindings.insert(
        "selected_revision".into(),
        bindings["silhouette_revision"].clone(),
    );
    run_discovered_step(Transport::Mcp, &recipe["save"], &mut bindings, &config).await;
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], bindings["silhouette_revision"]);
}

#[tokio::test]
async fn discovered_highlight_rolloff_compares_distinct_views() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("filmic.quanta");
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({
                "document": document,
                "source": fixture("linear-tiff/linear-rgb16-little.tiff"),
                "interpretation": "scene-linear-srgb-v1"
            }),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let discovered = Transport::Cli
        .call(
            Command::Discover,
            json!({"document": document, "revision": base, "intent": "roll_off_highlights"}),
            &config,
        )
        .await
        .success();
    let [apply, compare] = discovered["recipes"][0]["steps"]
        .as_array()
        .unwrap()
        .as_slice()
    else {
        panic!("expected apply and compare steps");
    };
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
    ]);
    run_discovered_step(Transport::Cli, apply, &mut bindings, &config).await;
    assert_eq!(compare["command"], "compare");
    let request = resolve(&compare["arguments"], &bindings);
    let aligned = Transport::Cli
        .call(Command::Compare, request.clone(), &config)
        .await
        .success();
    assert_eq!(
        Transport::Mcp
            .call(Command::Compare, request.clone(), &config)
            .await
            .success(),
        aligned
    );
    assert_eq!(aligned["left_settings"]["view"], "scene-clip-v1");
    assert_eq!(aligned["right_settings"]["view"], "filmic-rgb-v1");
    let previews = &aligned["aligned_previews"];
    assert_ne!(previews["left"]["digest"], previews["right"]["digest"]);
    for (side, revision) in [("left", base), ("right", &bindings["filmic_revision"])] {
        let render = Transport::Cli
            .call(
                Command::Render,
                json!({
                    "document": document, "revision": revision,
                    "long_edge": request["long_edge"], "targets": ["preview"]
                }),
                &config,
            )
            .await
            .success();
        assert_eq!(previews[side]["digest"], render["preview"]["digest"]);
        assert_eq!(previews[side]["profile"], "srgb-v1");
        assert_eq!(
            previews[side]["frame"],
            aligned["comparison"]["frame"]["id"]
        );
    }
    for mode in ["difference", "statistics"] {
        let mut request = request.clone();
        request["mode"] = json!(mode);
        let reply = Transport::Cli
            .call(Command::Compare, request, &config)
            .await;
        assert!(reply.error);
        assert_eq!(reply.body["error"]["code"], "invalid_parameter");
        assert_eq!(reply.body["error"]["field"], "profile");
    }
}

#[tokio::test]
async fn discovered_dodge_lifts_a_backlit_cheek_without_changing_sky_or_texture() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("portrait.quanta");
    let source = temp.path().join("linear-portrait.png");
    let photograph = image::open(fixture("segmentation-held-out/camera-hair.png"))
        .unwrap()
        .to_luma8();
    image::ImageBuffer::from_fn(photograph.width(), photograph.height(), |x, y| {
        let code = f64::from(photograph.get_pixel(x, y)[0]) / 255.0;
        let linear = if code <= 0.04045 {
            code / 12.92
        } else {
            ((code + 0.055) / 1.055).powf(2.4)
        };
        image::Rgb([(linear * 65535.0).round() as u16; 3])
    })
    .save(&source)
    .unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({
                "document": document, "source": source, "interpretation": "scene-linear-srgb-v1"
            }),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let discovery = Transport::Mcp
        .call(
            Command::Discover,
            json!({"document": document, "intent": "dodge_and_burn"}),
            &config,
        )
        .await
        .success();
    let recipe = &discovery["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "tone_equalizer");
    assert_eq!(recipe["operation"]["stage"], "light");
    assert_eq!(recipe["operation"]["supports_mask"], true);
    assert_eq!(
        recipe["operation"]["domains"],
        json!(["scene_linear", "raw"])
    );
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("expected_head".into(), base.clone()),
        (
            "target_geometry".into(),
            json!({
                "type": "polygon",
                "points": [[287.5,167.5],[462.5,167.5],[462.5,312.5],[287.5,312.5]],
                "feather": 10
            }),
        ),
        (
            "edge_region".into(),
            json!({"x": 110, "y": 62, "width": 80, "height": 65}),
        ),
    ]);
    for original_step in recipe["steps"].as_array().unwrap() {
        let mut step = original_step.clone();
        if step["command"] == "apply" {
            step["arguments"]["edits"][0]["node"]["params"]["center_ev"] = json!(-0.3);
            step["arguments"]["edits"][0]["node"]["params"]["width_ev"] = json!(2.4);
            step["arguments"]["edits"][0]["node"]["params"]["radius"] = json!(16);
        }
        run_discovered_step(Transport::Cli, &step, &mut bindings, &config).await;
    }
    let candidate = &bindings["tone_revision"];
    let render_request = |revision: &Value, region: Value| json!({"document": document, "revision": revision, "profile": "working", "region": region});
    let plan = Transport::Cli
        .call(
            Command::Explain,
            render_request(candidate, bindings["edge_region"].clone()),
            &config,
        )
        .await
        .success();
    assert_eq!(plan["physical_plan"]["source_traversal"], "full_grid");
    let graph = plan["graph"]["nodes"].as_object().unwrap();
    let kernel = graph
        .values()
        .find(|node| node["operation"] == "tone_equalizer")
        .unwrap();
    assert_eq!(kernel["kernel"], "neighborhood");
    assert!(
        kernel["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|input| input["role"] == "mask")
    );

    let pixels = |reply: Value| {
        fs::read(reply["pixels"]["path"].as_str().unwrap())
            .unwrap()
            .chunks_exact(16)
            .map(|bytes| f32::from_le_bytes(bytes[..4].try_into().unwrap()))
            .collect::<Vec<_>>()
    };
    let before = pixels(
        Transport::Cli
            .call(Command::Render, render_request(base, Value::Null), &config)
            .await
            .success(),
    );
    let after = pixels(
        Transport::Mcp
            .call(
                Command::Render,
                render_request(candidate, Value::Null),
                &config,
            )
            .await
            .success(),
    );
    let lift = |index| (f64::from(after[index]) / f64::from(before[index])).log2();
    let at = |x, y| y * photograph.width() as usize + x;
    for y in 101..110 {
        for x in 130..134 {
            let p = at(x, y);
            assert!((lift(p) - 0.5).abs() < 1e-6, "cheek pixel ({x}, {y})");
            let q = at(x + 1, y);
            let texture_before = (f64::from(before[p]) / f64::from(before[q])).log2();
            let texture_after = (f64::from(after[p]) / f64::from(after[q])).log2();
            assert!((texture_after - texture_before).abs() < 1e-6);
        }
    }
    for y in 68..82 {
        for x in 169..181 {
            assert_eq!(after[at(x, y)], before[at(x, y)], "sky pixel ({x}, {y})");
        }
    }
    assert_eq!(after[at(98, 104)], before[at(98, 104)]);

    let edge = pixels(
        Transport::Cli
            .call(
                Command::Render,
                render_request(candidate, bindings["edge_region"].clone()),
                &config,
            )
            .await
            .success(),
    );
    let expected_edge = (62..127).flat_map(|y| after[at(110, y)..at(190, y)].iter().copied());
    assert!(edge.iter().copied().eq(expected_edge));
    bindings.insert("selected_revision".into(), candidate.clone());
    run_discovered_step(Transport::Mcp, &recipe["save"], &mut bindings, &config).await;
}

#[tokio::test]
async fn discovered_remove_workflow_remains_editable_across_cli_and_mcp() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("remove.quanta");
    let source = temp.path().join("source.png");
    image::RgbImage::from_fn(32, 24, |x, y| {
        if (14..18).contains(&x) && (10..14).contains(&y) {
            image::Rgb([232, 38, 47])
        } else {
            let texture = ((x * 7 + y * 11) % 17) as u8;
            image::Rgb([70 + texture, 125 + texture, 163 + texture])
        }
    })
    .save(&source)
    .unwrap();
    let source_bytes = fs::read(&source).unwrap();
    let config = ProcessEnvironment::default();
    let opened = Transport::Cli
        .call(
            Command::Open,
            json!({"document": document, "source": source}),
            &config,
        )
        .await
        .success();
    let base = &opened["head"];
    let discovered = Transport::Mcp
        .call(
            Command::Discover,
            json!({"document": document, "revision": base, "intent": "remove_distraction"}),
            &config,
        )
        .await
        .success();
    let recipe = &discovered["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "remove");
    assert_eq!(recipe["operation"]["version"], 2);
    let mut bindings = HashMap::from([
        ("document".into(), json!(document)),
        ("base_revision".into(), base.clone()),
        ("expected_head".into(), base.clone()),
        (
            "target_geometry".into(),
            json!({"type":"polygon", "points":[[325,225],[475,225],[475,375],[325,375]]}),
        ),
        (
            "review_region".into(),
            json!({"x":12,"y":8,"width":8,"height":8}),
        ),
    ]);
    for (index, step) in recipe["steps"].as_array().unwrap().iter().enumerate() {
        let transport = if index % 2 == 0 {
            Transport::Cli
        } else {
            Transport::Mcp
        };
        run_discovered_step(transport, step, &mut bindings, &config).await;
    }
    let candidate = &bindings["removed_revision"];

    let preview = Transport::Mcp
        .call(
            Command::Render,
            json!({"document": document, "revision": candidate, "long_edge": 16}),
            &config,
        )
        .await
        .success();
    let frame = &preview["frame"]["id"];
    let sampling = Transport::Cli
        .call(
            Command::Mask,
            json!({"document": document, "frame": frame, "geometry": {
                "type":"polygon", "points":[[1,1],[14,1],[14,10],[1,10]]
            }}),
            &config,
        )
        .await
        .success();
    let protection = Transport::Mcp
        .call(
            Command::Mask,
            json!({"document": document, "frame": frame, "geometry": {
                "type":"polygon", "points":[[7,5],[7.75,5],[7.75,5.75],[7,5.75]]
            }}),
            &config,
        )
        .await
        .success();
    let set = |frame: &Value, guides: Value| {
        json!({
            "document": document, "base_revision": candidate, "edits": [{
                "action":"set", "node_id":"remove_distraction", "params":{
                    "frame": frame, "guides": guides, "grain": 0.5,
                    "sampling_mask": bindings["target_mask"], "protection_mask": protection["mask"]["id"],
                    "donor_regions": [{
                        "target_mask": bindings["target_mask"], "sampling_mask": sampling["mask"]["id"]
                    }]
                }
            }]
        })
    };
    let observed = Transport::Mcp
        .call(
            Command::Apply,
            set(frame, json!([[[5.0, 7.0], [10.0, 7.0]]])),
            &config,
        )
        .await
        .success();
    let canonical = Transport::Cli
        .call(
            Command::Apply,
            set(&json!("source"), json!([[[10.0, 14.0], [20.0, 14.0]]])),
            &config,
        )
        .await
        .success();
    assert_eq!(observed, canonical);
    let operation = &canonical["revision"]["recipe"]["operations"][0];
    assert_eq!(operation["mask"], bindings["target_mask"]);
    assert_eq!(operation["params"]["frame"], "source");
    assert_eq!(
        operation["params"]["guides"],
        json!([[[10.0, 14.0], [20.0, 14.0]]])
    );
    let invalid = Transport::Cli
        .call(
            Command::Apply,
            set(frame, json!([[[5.0, 7.0], [16.0, 7.0]]])),
            &config,
        )
        .await;
    assert!(invalid.error);
    assert_eq!(invalid.body["error"]["field"], "params.guides");
    assert_eq!(invalid.body["error"]["node_id"], "remove_distraction");

    let selected = &canonical["revision"]["id"];
    let native = Transport::Cli
        .call(
            Command::Render,
            json!({"document": document, "revision": selected}),
            &config,
        )
        .await
        .success();
    let output = temp.path().join("removed.png");
    let exported = Transport::Mcp
        .call(
            Command::Export,
            json!({"document": document, "revision": selected, "destination": output}),
            &config,
        )
        .await
        .success();
    assert_eq!(exported["frame"], native["frame"]);
    assert_eq!(exported["pixel_digest"], native["pixel_digest"]);
    let image = image::open(output).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (32, 24));
    assert!(image.get_pixel(16, 12)[0] < image.get_pixel(16, 12)[2]);
    assert!(image.get_pixel(14, 10)[0] > image.get_pixel(14, 10)[2]);

    bindings.insert("selected_revision".into(), selected.clone());
    run_discovered_step(Transport::Mcp, &recipe["save"], &mut bindings, &config).await;
    let reopened = Transport::Cli
        .call(Command::Open, json!({"document": document}), &config)
        .await
        .success();
    assert_eq!(reopened["head"], *selected);
    assert_eq!(reopened["revision"]["recipe"]["operations"][0], *operation);
    let remasked = Transport::Mcp
        .call(
            Command::Apply,
            json!({"document": document, "base_revision": selected, "edits": [{
                "action": "set_mask", "node_id": "remove_distraction", "mask": protection["mask"]["id"]
            }, {
                "action": "set", "node_id": "remove_distraction", "params": {
                    "sampling_mask": null, "protection_mask": null, "guides": [], "donor_regions": []
                }
            }]}),
            &config,
        )
        .await
        .success();
    let remasked_op = &remasked["revision"]["recipe"]["operations"][0];
    assert_eq!(remasked_op["mask"], protection["mask"]["id"]);
    assert_eq!(remasked_op["params"]["guides"], json!([]));
    assert!(remasked_op["params"].get("sampling_mask").is_none());
    assert!(remasked_op["params"].get("donor_regions").is_none());
    assert!(remasked_op["params"].get("protection_mask").is_none());
    let removed = Transport::Cli
        .call(
            Command::Apply,
            json!({"document": document, "base_revision": remasked["revision"]["id"], "edits": [{
                "action": "remove", "node_id": "remove_distraction"
            }]}),
            &config,
        )
        .await
        .success();
    assert_eq!(removed["revision"]["recipe"], opened["revision"]["recipe"]);
    assert_eq!(fs::read(source).unwrap(), source_bytes);
}

async fn run_discovered_step(
    transport: Transport,
    step: &Value,
    bindings: &mut HashMap<String, Value>,
    config: &ProcessEnvironment,
) {
    let command = step["command"].as_str().unwrap().parse().unwrap();
    let result = transport
        .call(command, resolve(&step["arguments"], bindings), config)
        .await
        .success();
    if let Some(captures) = step["captures"].as_object() {
        for (name, pointer) in captures {
            let value = result.pointer(pointer.as_str().unwrap()).unwrap();
            assert!(bindings.insert(name.clone(), value.clone()).is_none());
        }
    }
    if command == Command::Compare {
        assert!(result["aligned_previews"].is_object());
        assert!(
            result["comparison"]["channels"][0]["mean_absolute_difference"]
                .as_f64()
                .unwrap()
                > 0.0
        );
    }
}

fn revision(reply: &Value) -> &str {
    reply["revision"]["id"]
        .as_str()
        .expect("missing revision ID")
}

fn apply_exposure(document: &Path, base: &str, ev: f64, mask: Option<&str>) -> Value {
    json!({
        "document": document,
        "base_revision": base,
        "edits": [{"action": "insert", "node": {
            "id": "face_light", "type": "exposure", "version": 1, "params": {"ev": ev}, "mask": mask
        }}]
    })
}

#[tokio::test]
async fn competing_saves_preserve_both_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("race.quanta");
    let config = ProcessEnvironment::default();
    let baseline = open_chart(Transport::Cli, &document, &config).await;
    let head = revision(&baseline);

    let (first, second) = tokio::join!(
        Transport::Cli.call(
            Command::Apply,
            apply_exposure(&document, head, 0.25, None),
            &config
        ),
        Transport::Mcp.call(
            Command::Apply,
            apply_exposure(&document, head, 0.5, None),
            &config
        )
    );
    let first = first.success();
    let second = second.success();
    let request_save =
        |id: &str| json!({"document": document, "revision": id, "expected_head": head});
    let (left, right) = tokio::join!(
        Transport::Mcp.call(Command::Save, request_save(revision(&first)), &config),
        Transport::Cli.call(Command::Save, request_save(revision(&second)), &config)
    );
    let (winner, loser) = if left.error {
        (right, left)
    } else {
        (left, right)
    };
    let winner = winner.success();
    assert!(loser.error);
    assert_eq!(loser.body["error"]["code"], "head_conflict");
    assert_eq!(
        loser.body["error"]["details"]["observed_head"],
        revision(&winner)
    );
    for reply in [&first, &second] {
        let reopened = Transport::Cli
            .call(
                Command::Describe,
                json!({"document": document, "revision": revision(reply)}),
                &config,
            )
            .await
            .success();
        assert_eq!(reopened["head"], revision(&winner));
        assert_eq!(revision(&reopened), revision(reply));
    }
}

#[tokio::test]
async fn segmentation_survives_mcp_disconnect_and_cli_retry() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("inference.quanta");
    let fake = FakeWorker::new(temp.path());
    let opened = open_chart(Transport::Cli, &document, &fake.disabled).await;
    let baseline = revision(&opened);
    let rendered = Transport::Cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline
            }),
            &fake.disabled,
        )
        .await
        .success();
    let request = json!({
        "document": document,
        "revision": baseline,
        "frame": rendered["frame"]["id"],
        "model": "sam3.1",
        "positive_points": [[1.5, 2.5]],
        "idempotency_key": "disconnect"
    });

    let mut connection = McpProcess::start(&fake.enabled).await;
    connection.call(2, Command::Segment, &request).await;
    until(|| (!fake.pids().is_empty()).then_some(())).await;
    let mut child = connection.disconnect();
    fake.release();
    assert!(
        tokio::time::timeout(DEADLINE, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );

    let recovered = Transport::Cli
        .call(Command::Segment, request.clone(), &fake.disabled)
        .await
        .success();
    let repeated = Transport::Mcp
        .call(Command::Segment, request.clone(), &fake.enabled)
        .await
        .success();
    assert_eq!(recovered, repeated);
    assert_eq!(recovered["mask_ids"].as_array().unwrap().len(), 1);
    assert_eq!(fake.pids().len(), 1);
    let mut changed_prompt = request;
    changed_prompt["positive_points"] = json!([[3.5, 2.5]]);
    let conflict = Transport::Cli
        .call(Command::Segment, changed_prompt, &fake.enabled)
        .await;
    assert!(conflict.error);
    assert_eq!(conflict.body["error"]["code"], "idempotency_conflict");
}

#[tokio::test]
async fn raw_portrait_real_worker_acceptance() {
    let temp = tempfile::tempdir().unwrap();
    let document = temp.path().join("portrait.quanta");
    let online = ProcessEnvironment {
        clear_worker_env: true,
        ..Default::default()
    };
    let offline = ProcessEnvironment {
        clear_worker_env: true,
        unset: Vec::new(),
        values: vec![("QUANTA_DISABLE_INFERENCE", "1".into())],
    };
    let cli = Transport::Cli;
    let reference: Value = serde_json::from_slice(
        &fs::read(fixture("raw/portrait-v2-replay.json"))
            .expect("RAW portrait replay reference manifest"),
    )
    .unwrap();
    let labeled_case: Value = serde_json::from_slice(
        &fs::read(fixture(
            reference["segmentation_reference"].as_str().unwrap(),
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(reference["source_sha256"], labeled_case["source_sha256"]);
    let source = fixture(reference["source"].as_str().unwrap());
    assert!(
        source.is_file(),
        "missing required RAW portrait {}",
        source.display()
    );
    let newly_opened = cli
        .call(
            Command::Open,
            json!({"document": temp.path().join("new.quanta"), "source": source}),
            &online,
        )
        .await
        .success();
    let node = &newly_opened["revision"]["recipe"]["operations"][0];
    assert_eq!(node["type"], "demosaic");
    assert_eq!(node["version"], 1);
    assert_eq!(node["params"]["false_color_suppression"], 1.0);
    let provenance: quanta_core::Source =
        serde_json::from_value(newly_opened["source"].clone()).unwrap();
    let current: quanta_core::Recipe =
        serde_json::from_value(newly_opened["revision"]["recipe"].clone()).unwrap();
    // Start from the original root recipe so the published replay IDs and pixels stay pinned.
    let legacy = quanta_core::Recipe {
        operations: Vec::new(),
        ..current
    };
    quanta_store::Store::create(&document, provenance, &fs::read(source).unwrap(), legacy).unwrap();
    let opened = cli
        .call(Command::Open, json!({"document": document}), &online)
        .await
        .success();
    assert_eq!(opened["revision"]["recipe"]["operations"], json!([]));
    assert_eq!(
        opened["source"]["identity"]["interpretation"]["domain"],
        "raw"
    );
    assert!(
        opened["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|model| { model["id"] == "cpu-point-v1" }),
        "CPU point-guided segmentation is unavailable: {}",
        opened["model_discovery_error"]
    );
    assert_eq!(
        opened["source"]["identity"]["digest"],
        reference["source_sha256"]
    );
    assert_eq!(opened["renderer_version"], reference["renderer_version"]);
    assert_eq!(opened["renderer_available"], true);
    let baseline = revision(&opened);

    let first_preview = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline
            }),
            &online,
        )
        .await
        .success();
    assert_eq!(first_preview["frame"]["width"], 256);
    assert_eq!(first_preview["frame"]["height"], 320);
    let mut segment_request = labeled_case["normalized_request"].clone();
    segment_request["document"] = json!(document);
    segment_request["revision"] = json!(baseline);
    segment_request["frame"] = first_preview["frame"]["id"].clone();
    segment_request["idempotency_key"] = json!("face-1");
    let segmented = cli
        .call(Command::Segment, segment_request.clone(), &online)
        .await
        .success();
    assert_eq!(
        segmented["metadata"]["model"]["weights_sha256"],
        labeled_case["weights_sha256"]
    );
    let mask = segmented["mask_ids"][0]
        .as_str()
        .expect("segmentation did not produce a mask");
    assert_eq!(mask, reference["expected"]["mask_id"]);
    let with_mask = cli
        .call(Command::Describe, json!({"document": document}), &online)
        .await
        .success();
    let mask_digest = with_mask["masks"][mask]["kind"]["digest"]
        .as_str()
        .expect("missing materialized mask digest");
    assert_eq!(segmented["metadata"]["raster_digest"], mask_digest);

    let overlay = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": baseline, "overlay": mask
            }),
            &online,
        )
        .await
        .success();
    assert_eq!(overlay["preview"]["mime_type"], "image/png");
    let coverage = cli
        .call(
            Command::Render,
            json!({"document": document, "revision": baseline, "coverage": mask}),
            &online,
        )
        .await
        .success();
    assert_labeled_coverage(&coverage, &labeled_case);
    let first = cli
        .call(
            Command::Apply,
            apply_exposure(
                &document,
                baseline,
                reference["edit"]["insert_ev"].as_f64().unwrap(),
                Some(mask),
            ),
            &online,
        )
        .await
        .success();
    let edited = cli
        .call(
            Command::Apply,
            json!({
                "document": document, "base_revision": revision(&first),
                "edits": [{"action": "set", "node_id": "face_light", "params": {"ev": reference["edit"]["final_ev"]}}]
            }),
            &online,
        )
        .await
        .success();
    let head = revision(&edited);
    assert_eq!(reference["expected"]["head"], head);
    assert_eq!(
        reference["expected"]["recipe_digest"],
        edited["revision"]["recipe_digest"]
    );
    assert_eq!(reference["expected"]["mask_digest"], mask_digest);
    cli.call(
        Command::Save,
        json!({
            "document": document, "revision": head, "expected_head": baseline
        }),
        &online,
    )
    .await
    .success();

    let full_request = json!({"document": document, "revision": head, "quality": "exact"});
    let full_original = cli
        .call(Command::Render, full_request.clone(), &online)
        .await
        .success();
    assert_eq!(full_original["pixels"]["format"], "rgba-f32-le");
    let reference_pixels = packed_pixels(&full_original);
    assert_eq!(full_original["pixel_digest"], sha256(&reference_pixels));
    assert_eq!(
        full_original["pixel_digest"],
        reference["expected"]["pixel_digest"]
    );
    assert_ne!(full_original["pixel_digest"], first_preview["pixel_digest"]);
    fs::remove_dir_all(document.join("cache")).unwrap();

    let reopened = cli
        .call(Command::Open, json!({"document": document}), &offline)
        .await
        .success();
    assert_eq!(reopened["head"], head);
    assert_eq!(reopened["models"], json!([]));
    assert_eq!(
        reopened["revision"]["recipe_digest"],
        edited["revision"]["recipe_digest"]
    );
    assert_eq!(reopened["masks"][mask]["kind"]["digest"], mask_digest);
    let replayed_segmentation = cli
        .call(Command::Segment, segment_request.clone(), &offline)
        .await
        .success();
    assert_eq!(segmented, replayed_segmentation);
    let mut new_request = segment_request;
    new_request["idempotency_key"] = json!("face-2");
    let rejected = cli.call(Command::Segment, new_request, &offline).await;
    assert!(rejected.error);
    assert_eq!(rejected.body["error"]["code"], "model_unavailable");
    let replayed = cli
        .call(Command::Render, full_request.clone(), &offline)
        .await
        .success();
    assert_eq!(replayed["pixel_digest"], full_original["pixel_digest"]);
    assert_eq!(packed_pixels(&replayed), reference_pixels);

    let region = &reference["exact_region"];
    let [x, y, width, height] =
        ["x", "y", "width", "height"].map(|key| region[key].as_u64().unwrap() as usize);
    let mut region_request = full_request;
    region_request["region"] = region.clone();
    let exact = cli
        .call(Command::Render, region_request, &offline)
        .await
        .success();
    let coverage = cli
        .call(
            Command::Render,
            json!({
                "document": document, "revision": head, "region": region, "coverage": mask
            }),
            &offline,
        )
        .await
        .success();
    let mask_pixels = packed_pixels(&coverage);
    assert!(
        mask_pixels
            .chunks_exact(16)
            .any(|pixel| coverage_value(pixel) == 0.0)
    );
    assert!(
        mask_pixels
            .chunks_exact(16)
            .any(|pixel| coverage_value(pixel) > 0.0)
    );
    assert_eq!(exact["frame"]["width"], width);
    assert_eq!(exact["frame"]["height"], height);
    let mut crop = Vec::new();
    for row in y..y + height {
        let start = (row * 256 + x) * 16;
        crop.extend_from_slice(&reference_pixels[start..start + width * 16]);
    }
    let exact_pixels = packed_pixels(&exact);
    assert_eq!(exact["pixel_digest"], sha256(&exact_pixels));
    assert_region_pixels(width, height, &crop, &exact_pixels);

    let destination = temp.path().join("portrait.jpg");
    let exported = cli
        .call(
            Command::Export,
            json!({
                "document": document, "revision": head, "destination": destination, "format": "jpeg",
                "jpeg_quality": 85
            }),
            &offline,
        )
        .await
        .success();
    assert_eq!(exported["width"], 256);
    assert_eq!(exported["height"], 320);
    assert_eq!(exported["quality"], 85);
    assert_eq!(exported["digest"], sha256(&fs::read(&destination).unwrap()));
    assert_eq!(image::image_dimensions(&destination).unwrap(), (256, 320));
    eprintln!(
        "RAW portrait replay head {head}, mask {mask_digest}, pixels {}",
        full_original["pixel_digest"]
    );
}

fn assert_labeled_coverage(render: &Value, labeled_case: &Value) {
    let label = labeled_case["reference"].as_str().unwrap();
    let label_bytes = fs::read(fixture(&format!("raw/{label}"))).unwrap();
    assert_eq!(labeled_case["reference_sha256"], sha256(&label_bytes));
    let label = image::load_from_memory(&label_bytes).unwrap().to_luma8();
    assert_eq!(render["frame"]["width"], label.width());
    assert_eq!(render["frame"]["height"], label.height());

    let actual = packed_pixels(render);
    assert_eq!(actual.len(), label.len() * 16);
    let mut intersection = 0;
    let mut union = 0;
    for (pixel, labeled) in actual.chunks_exact(16).zip(label.as_raw()) {
        let covered = coverage_value(pixel) > 0.5;
        let expected = *labeled > 127;
        intersection += usize::from(covered && expected);
        union += usize::from(covered || expected);
    }
    assert!(union > 0);
    let iou = intersection as f64 / union as f64;
    let minimum = labeled_case["minimum_iou"].as_f64().unwrap();
    assert!(
        iou >= minimum,
        "portrait mask IoU {iou:.3} is below {minimum:.3}"
    );
}

fn coverage_value(pixel: &[u8]) -> f32 {
    f32::from_le_bytes(pixel[..4].try_into().unwrap())
}

fn packed_pixels(render: &Value) -> Vec<u8> {
    fs::read(
        render["pixels"]["path"]
            .as_str()
            .expect("pixel artifact path"),
    )
    .unwrap()
}

fn assert_region_pixels(width: usize, height: usize, expected: &[u8], actual: &[u8]) {
    assert_eq!(expected.len(), width * height * 16);
    assert_eq!(actual.len(), expected.len());
    if expected == actual {
        return;
    }

    let directory = tempfile::tempdir().unwrap().keep();
    let unpack = |bytes: &[u8]| -> Vec<f32> {
        bytes
            .chunks_exact(4)
            .map(|bits| f32::from_le_bytes(bits.try_into().unwrap()))
            .collect()
    };
    let expected = unpack(expected);
    let actual = unpack(actual);
    let difference: Vec<_> = expected
        .iter()
        .zip(&actual)
        .map(|(left, right)| (left - right).abs())
        .collect();
    let (worst, delta) = difference
        .iter()
        .copied()
        .enumerate()
        .max_by(|(_, left), (_, right)| left.total_cmp(right))
        .unwrap();
    for (name, source) in [
        ("reference", &expected),
        ("actual", &actual),
        ("difference", &difference),
    ] {
        let mut pixels = Vec::with_capacity(source.len());
        for sample in source {
            pixels.push((sample.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
        if name == "difference" {
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
        }
        let image = image::RgbaImage::from_raw(width as u32, height as u32, pixels).unwrap();
        image.save(directory.join(format!("{name}.png"))).unwrap();
    }
    panic!(
        "Region pixels differ. Largest absolute difference {delta} at ({}, {}), channel {}. Images saved in {}",
        worst / 4 % width,
        worst / 4 / width,
        worst % 4,
        directory.display()
    );
}

#[tokio::test]
async fn native_preview_receipt_keeps_the_last_clean_whole_image() {
    let temp = tempfile::tempdir().unwrap();
    let doc = temp.path().join("preview.quanta");
    let env = ProcessEnvironment::default();
    let project = open_chart(Transport::Cli, &doc, &env).await;
    let revision = project["head"].as_str().unwrap();
    let render = |settings: Value| {
        let mut args = json!({ "document": doc, "revision": revision });
        args.as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        Transport::Cli.call(Command::Render, args, &env)
    };
    let full = render(json!({})).await.success();
    let receipt = doc.join("cache").join(format!("preview-{revision}.json"));
    let original = fs::read(&receipt).unwrap();
    let index: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(index["version"], 1);
    assert_eq!(index["revision"], revision);
    assert_eq!(index["digest"], full["preview"]["digest"]);
    assert_eq!(
        index["renderer_version"],
        full["settings"]["renderer_version"]
    );
    assert_eq!(index["frame"], full["frame"]["id"]);
    assert_eq!(
        index["source_fingerprint"],
        full["frame"]["source_fingerprint"]
    );
    assert_eq!(
        index["digest"],
        sha256(&fs::read(full["preview"]["path"].as_str().unwrap()).unwrap())
    );
    render(json!({"region":{"x":0,"y":0,"width":1,"height":1}}))
        .await
        .success();
    assert_eq!(fs::read(receipt).unwrap(), original);
}
