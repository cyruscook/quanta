mod common;

use std::{fs, path::Path};

use common::{ProcessEnvironment, Transport};
use image::{Rgb, RgbImage};
use quanta_service::Command;
use serde_json::{Value, json};

async fn call(transport: Transport, command: Command, request: Value) -> Value {
    transport
        .call(command, request, &ProcessEnvironment::default())
        .await
        .success()
}

async fn open(transport: Transport, document: &Path, source: &Path) -> (Value, Value) {
    let opened = call(
        transport,
        Command::Open,
        json!({
            "document": document, "source": source, "interpretation": "scene-linear-srgb-v1"
        }),
    )
    .await;
    let head = opened["head"].clone();
    let observation = call(
        transport,
        Command::Render,
        json!({
            "document": document, "revision": head, "targets": ["receipt"]
        }),
    )
    .await;
    (head, observation["frame"]["id"].clone())
}

async fn mask(transport: Transport, document: &Path, frame: &Value, geometry: Value) -> Value {
    call(
        transport,
        Command::Mask,
        json!({
            "document": document, "frame": frame, "geometry": geometry
        }),
    )
    .await["mask"]["id"]
        .clone()
}

async fn coverage(
    transport: Transport,
    document: &Path,
    revision: &Value,
    mask: &Value,
) -> Vec<f32> {
    let render = call(
        transport,
        Command::Render,
        json!({
            "document": document, "revision": revision, "coverage": mask, "targets": ["pixels"]
        }),
    )
    .await;
    let bytes = fs::read(render["pixels"]["path"].as_str().unwrap()).unwrap();
    bytes
        .chunks_exact(16)
        .map(|rgba| f32::from_le_bytes(rgba[..4].try_into().unwrap()))
        .collect()
}

#[tokio::test]
async fn observed_color_selects_multiple_lawn_colors_feathers_and_excludes_hedge() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("lawn.png");
    let document = directory.path().join("lawn.quanta");
    let turf_colors = [
        [35, 90, 29],
        [89, 128, 43],
        [22, 72, 15],
        [46, 111, 39],
        [220, 190, 46],
    ];
    RgbImage::from_fn(10, 4, |x, _| Rgb(turf_colors[x as usize % 5]))
        .save(&source)
        .unwrap();
    let (head, frame) = open(Transport::Cli, &document, &source).await;
    let definition = json!({
        "type": "sampled_color", "version": 1, "upstream_revision": head,
        "include": [[0.5, 1.5], [1.5, 1.5]], "exclude": [[2.5, 1.5]],
        "tolerance": {"hue": 9.0, "lightness": 0.035, "chroma": 0.03, "feather": 1.0}
    });
    let sampled = mask(Transport::Cli, &document, &frame, definition.clone()).await;
    assert_eq!(
        sampled,
        mask(Transport::Mcp, &document, &frame, definition.clone()).await
    );
    let mut without_exclusion = definition.clone();
    without_exclusion["exclude"] = json!([]);
    let preliminary = mask(Transport::Mcp, &document, &frame, without_exclusion).await;
    let raw = coverage(Transport::Mcp, &document, &head, &sampled).await;
    assert!(raw[0] > 0.5, "shaded turf {}", raw[0]);
    assert_eq!(raw[1], 1.0, "sunlit turf");
    assert_eq!(raw[2], 0.0, "hedge");
    assert!(coverage(Transport::Cli, &document, &head, &preliminary).await[2] > 0.3);
    assert!(
        (0.5..1.0).contains(&raw[3]),
        "fractional color confidence {}",
        raw[3]
    );
    assert_eq!(raw[4], 0.0, "beach");
    assert_eq!(&raw[..5], &raw[5..10]);

    let region = mask(
        Transport::Cli,
        &document,
        &frame,
        json!({
            "type": "rectangle", "x": 0, "y": 0, "width": 5, "height": 4
        }),
    )
    .await;
    let intersection = mask(
        Transport::Mcp,
        &document,
        &frame,
        json!({
            "type": "combine", "operation": "intersection", "left": sampled, "right": region
        }),
    )
    .await;
    let local = coverage(Transport::Cli, &document, &head, &intersection).await;
    for row in local.chunks_exact(10) {
        assert_eq!(&row[..5], &raw[..5]);
        assert_eq!(&row[5..], &[0.0; 5]);
    }
    let changed = call(Transport::Mcp, Command::Apply, json!({
        "document": document, "base_revision": head,
        "edits": [{"action": "insert", "node": {
            "id": "lawn", "type": "exposure", "version": 1, "params": {"ev": -1}, "mask": intersection
        }}]
    })).await;
    let candidate = &changed["revision"]["id"];
    assert_eq!(
        coverage(Transport::Mcp, &document, candidate, &intersection).await,
        local
    );
    assert_ne!(
        call(
            Transport::Mcp,
            Command::Render,
            json!({
                "document": document, "revision": candidate, "targets": ["receipt"]
            })
        )
        .await["pixel_digest"],
        call(
            Transport::Cli,
            Command::Render,
            json!({
                "document": document, "revision": head, "targets": ["receipt"]
            })
        )
        .await["pixel_digest"]
    );

    for (field, value, code) in [
        ("version", json!(2), "invalid_parameter"),
        ("include", json!([[10.5, 0.5]]), "invalid_parameter"),
        ("upstream_revision", candidate.clone(), "frame_mismatch"),
    ] {
        let mut malformed = definition.clone();
        malformed[field] = value;
        let reply = Transport::Cli
            .call(
                Command::Mask,
                json!({
                    "document": document, "frame": frame, "geometry": malformed
                }),
                &ProcessEnvironment::default(),
            )
            .await;
        assert!(reply.error);
        assert_eq!(reply.body["error"]["code"], code);
    }
}

#[tokio::test]
async fn refinement_offsets_in_source_pixels_and_recovers_fractional_translucent_edges() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("translucent.png");
    let document = directory.path().join("translucent.quanta");
    let foreground = [200, 172, 120];
    let background = [40, 52, 40];
    // Three known foreground contributions approximate fine hair, veil and tint in glass.
    let expected = [0.25, 0.5, 0.75];
    RgbImage::from_fn(10, 3, |x, y| {
        Rgb(match x {
            0..=3 => foreground,
            4 => std::array::from_fn(|i| {
                let t = expected[y as usize];
                (f32::from(foreground[i]) * t + f32::from(background[i]) * (1.0 - t)).round() as u8
            }),
            _ => background,
        })
    })
    .save(&source)
    .unwrap();
    let (head, frame) = open(Transport::Cli, &document, &source).await;
    let seed = mask(
        Transport::Cli,
        &document,
        &frame,
        json!({
            "type": "rectangle", "x": 0, "y": 0, "width": 5, "height": 3
        }),
    )
    .await;
    for (offset, expected_area) in [(1, 18.0), (-1, 12.0)] {
        let adjusted = mask(Transport::Cli, &document, &frame, json!({
            "type": "refine", "version": 1, "mask": seed, "upstream_revision": head, "offset": offset
        })).await;
        let weights = coverage(Transport::Mcp, &document, &head, &adjusted).await;
        assert_eq!(weights.iter().sum::<f32>(), expected_area);
        assert!(weights.iter().all(|&v| v == 0.0 || v == 1.0));
    }
    let traced = mask(Transport::Mcp, &document, &frame, json!({
        "type": "refine", "version": 1, "mask": seed, "upstream_revision": head, "edge_radius": 3
    })).await;
    let weights = coverage(Transport::Cli, &document, &head, &traced).await;
    for (row, t) in weights.chunks_exact(10).zip(expected) {
        assert_eq!(&row[..4], &[1.0; 4]);
        assert!(
            (row[4] - t).abs() < 0.005,
            "expected coverage {t}, got {}",
            row[4]
        );
        assert_eq!(&row[5..], &[0.0; 5]);
    }
    assert_eq!(
        coverage(Transport::Mcp, &document, &head, &traced).await,
        weights
    );
}
