mod common;

use std::collections::BTreeMap;

use common::{ProcessEnvironment, Transport};
use quanta_service::Command;
use serde_json::{Value, json};

#[tokio::test]
async fn fine_repair_intent_restores_an_edge_and_preserves_alpha_and_unmarked_pixels() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("scan.png");
    let document = temp.path().join("scan.quanta");
    let good = |y| if y < 8 { [52, 74, 90] } else { [210, 190, 160] };
    image::RgbaImage::from_fn(24, 18, |x, y| {
        let [r, g, b] = if x == 10 && (2..15).contains(&y) {
            [250, 25, 240]
        } else {
            good(y)
        };
        image::Rgba([r, g, b, if [x, y] == [10, 8] { 128 } else { 255 }])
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
    let workflow = Transport::Mcp
        .call(
            Command::Discover,
            json!({"document":document, "intent":"repair_fine_defects"}),
            &config,
        )
        .await
        .success();
    let recipe = &workflow["recipes"][0];
    assert_eq!(recipe["operation"]["type"], "repair");
    let mut values = BTreeMap::from([
        ("document".to_owned(), json!(document)),
        ("base_revision".to_owned(), base.clone()),
        (
            "review_region".to_owned(),
            json!({"x":6,"y":1,"width":10,"height":16}),
        ),
        (
            "target_geometry".to_owned(),
            json!({"type":"brush","points":[[4.5,1.5],[4.5,13.5]],"radius":0.55}),
        ),
    ]);
    for (index, step) in recipe["steps"].as_array().unwrap().iter().enumerate() {
        let transport = if index % 2 == 0 {
            Transport::Cli
        } else {
            Transport::Mcp
        };
        let command = step["command"].as_str().unwrap().parse().unwrap();
        let response = transport
            .call(command, bind(&step["arguments"], &values), &config)
            .await
            .success();
        if let Some(captures) = step["captures"].as_object() {
            for (key, pointer) in captures {
                values.insert(
                    key.clone(),
                    response.pointer(pointer.as_str().unwrap()).unwrap().clone(),
                );
            }
        }
    }
    let revision = &values["retouched_revision"];
    let target = temp.path().join("fixed.png");
    let exported = Transport::Mcp
        .call(
            Command::Export,
            json!({"document":document,"revision":revision,"destination":target,"format":"png"}),
            &config,
        )
        .await
        .success();
    assert_eq!(exported["revision"], *revision);
    let fixed = image::open(target).unwrap().into_rgba8();
    let original = image::open(source).unwrap().into_rgba8();
    for (x, y, pixel) in fixed.enumerate_pixels() {
        assert_eq!(pixel[3], original[(x, y)][3]);
        if x == 10 && (2..15).contains(&y) {
            assert_eq!(pixel.0[..3], good(y), "edge sample at ({x}, {y})");
        } else {
            assert_eq!(*pixel, original[(x, y)]);
        }
    }
    let preview = Transport::Cli
        .call(
            Command::Render,
            json!({"document": document, "revision": revision}),
            &config,
        )
        .await
        .success();
    assert_eq!(preview["pixel_digest"], exported["pixel_digest"],);
    assert_eq!(preview_pixels(&preview), fixed);
    let region = Transport::Mcp
        .call(
            Command::Render,
            json!({"document":document, "revision":revision,
                   "region":{"x":9, "y":7, "width":3, "height":4}}),
            &config,
        )
        .await
        .success();
    assert_eq!(
        preview_pixels(&region),
        image::imageops::crop_imm(&fixed, 9, 7, 3, 4).to_image(),
    );
}

fn preview_pixels(reply: &Value) -> image::RgbaImage {
    image::open(reply["preview"]["path"].as_str().unwrap())
        .unwrap()
        .into_rgba8()
}

fn bind(template: &Value, bindings: &BTreeMap<String, Value>) -> Value {
    match template {
        Value::String(text) if text.starts_with('$') => bindings[&text[1..]].clone(),
        Value::Array(items) => {
            Value::Array(items.iter().map(|item| bind(item, bindings)).collect())
        }
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(key, item)| (key.clone(), bind(item, bindings)))
                .collect(),
        ),
        _ => template.clone(),
    }
}
