use std::fs;

use quanta_core::Alpha;
use quanta_io::{DecodedPixels, decode, encode};
use quanta_service::{Command, Service};
use serde_json::json;

#[test]
fn retained_cutout_unmixes_edge_rgb_and_exports_fractional_straight_alpha() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("chart.png");
    let document = temp.path().join("chart.quanta");
    let row = [
        [1.0, 0.0, 0.0, 0.5],
        [1.0, 0.0, 0.0, 1.0],
        [0.735_357, 0.0, 0.735_357, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    ];
    fs::write(
        &source,
        encode(4, 3, &row.repeat(3), &Default::default()).unwrap(),
    )
    .unwrap();

    let service = Service::new();
    let run = |command, body| service.execute(command, body).unwrap();
    let opened = run(
        Command::Open,
        json!({"document": document, "source": source}),
    );
    let base = &opened["head"];
    let observed = run(
        Command::Render,
        json!({"document": document, "revision": base, "targets": ["receipt"]}),
    );
    let mask = run(
        Command::Mask,
        json!({
            "document": document, "frame": observed["frame"]["id"],
            "geometry": {"type": "rectangle", "x": 0, "y": 0, "width": 2.5, "height": 3, "feather": 1}
        }),
    );
    let apply = |decontaminate: f64| {
        run(
            Command::Apply,
            json!({
                "document": document, "base_revision": base,
                "edits": [{"action": "insert", "node": {
                    "id": "cutout", "type": "mask_to_alpha", "version": 1, "mask": mask["mask"]["id"],
                    "params": {"decontaminate": decontaminate}
                }}]
            }),
        )
    };
    let uncorrected = apply(0.0);
    let corrected = apply(1.0);
    let revision = &corrected["revision"]["id"];
    let read_pixels = |render: serde_json::Value| -> Vec<[f32; 4]> {
        fs::read(render["pixels"]["path"].as_str().unwrap())
            .unwrap()
            .chunks_exact(16)
            .map(|pixel| {
                std::array::from_fn(|channel| {
                    let start = 4 * channel;
                    f32::from_le_bytes(pixel[start..start + 4].try_into().unwrap())
                })
            })
            .collect()
    };
    let render_working = |revision: &serde_json::Value| {
        read_pixels(run(
            Command::Render,
            json!({
                "document": document, "revision": revision, "profile": "working", "targets": ["pixels"],
                "region": {"x": 0, "y": 1, "width": 4, "height": 1}
            }),
        ))
    };
    let clean = render_working(revision);
    let spill = render_working(&uncorrected["revision"]["id"]);
    assert!((clean[0][3] - (0.75 * 128.0 / 255.0)).abs() < 1e-6);
    assert_eq!(clean[1], [1.0, 0.0, 0.0, 1.0]);
    assert!(spill[2][2] > 0.49 && clean[2][2].abs() < 0.01);
    assert!((clean[2][0] - 1.0).abs() < 0.01);
    assert_eq!(clean[2][3], 0.5);
    assert_eq!(clean[2][3], spill[2][3]);
    assert_eq!(clean[3], [0.0; 4]);

    let reduced = read_pixels(run(
        Command::Render,
        json!({
            "document": document, "revision": revision, "profile": "working",
            "targets": ["pixels"], "width": 2, "height": 3
        }),
    ));
    assert!((reduced[3][0] - 1.0).abs() < 0.01);
    assert_eq!(reduced[3][3], 0.25);

    for (background, expected_edge) in [
        ([255_u8, 255, 255], [1.0, 0.5, 0.5]),
        ([0, 0, 0], [0.5, 0.0, 0.0]),
        ([0, 255, 0], [0.5, 0.5, 0.0]),
    ] {
        let reviewed = run(
            Command::Render,
            json!({
                "document": document, "revision": revision, "profile": "linear_srgb",
                "background": background, "targets": ["pixels", "preview"],
                "region": {"x": 0, "y": 1, "width": 4, "height": 1}
            }),
        );
        assert_eq!(reviewed["settings"]["background"], json!(background));
        let pixels = read_pixels(reviewed);
        for (sample, expected) in pixels[2].into_iter().zip(expected_edge) {
            assert!((sample - expected).abs() < 0.005, "{pixels:?}");
        }
        assert_eq!(pixels[2][3], 1.0);
        assert_eq!(
            pixels[3],
            [
                f32::from(background[0]) / 255.0,
                f32::from(background[1]) / 255.0,
                f32::from(background[2]) / 255.0,
                1.0,
            ]
        );
    }

    run(
        Command::Save,
        json!({"document": document, "revision": revision, "expected_head": base}),
    );
    let reopened = Service::new();
    for format in ["png", "tiff"] {
        let destination = temp.path().join(format!("cutout.{format}"));
        let exported = reopened
            .execute(
                Command::Export,
                json!({
                    "document": document, "revision": revision, "format": format, "bit_depth": 16,
                    "destination": destination, "alpha_handling": "straight"
                }),
            )
            .unwrap();
        assert_eq!(exported["alpha"], "straight");
        assert_eq!(exported["alpha_handling"], "straight");
        let decoded = decode(&fs::read(destination).unwrap(), None, None).unwrap();
        assert_eq!(decoded.info.interpretation.alpha, Alpha::Straight);
        let DecodedPixels::Raster(pixels) = decoded.pixels else {
            panic!("Expected a raster export")
        };
        assert!((pixels[6][3] - 0.5).abs() <= 1.0 / 65_535.0);
        assert!(pixels[6][0] > 0.99 && pixels[6][2] < 0.07);
        assert_eq!(pixels[7], [0.0; 4]);
    }
    let result = reopened.execute(
        Command::Export,
        json!({
            "document": document, "revision": revision, "format": "png",
            "destination": temp.path().join("review.png"), "background": [255, 255, 255]
        }),
    );
    assert_eq!(result.unwrap_err().field.as_deref(), Some("background"));
}
