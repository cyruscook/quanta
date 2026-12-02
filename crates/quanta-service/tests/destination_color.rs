use std::fs;

use quanta_io::{
    DISPLAY_P3_ICC_DIGEST, ExportColor, ExportOptions, FOGRA39_COATED_ICC_DIGEST, decode,
};
use quanta_service::{Command, Service};
use serde_json::{Value, json};

#[test]
fn wide_gamut_delivery_and_print_proof_have_distinct_render_contracts() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("chart.png");
    let document = temp.path().join("chart.quanta");
    let samples = [
        [1.0, 0.0, 0.0, 0.75],
        [0.90, 0.06, 0.10, 1.0],
        [0.65, 0.06, 0.10, 1.0],
        [0.72, 0.49, 0.37, 1.0],
        [0.41, 0.41, 0.41, 1.0],
    ];
    let bytes = quanta_io::encode_with_color(
        5,
        4,
        &samples.repeat(4),
        &ExportOptions {
            bit_depth: 16,
            ..Default::default()
        },
        ExportColor::DisplayP3,
    )
    .unwrap();
    fs::write(&source, bytes).unwrap();
    let service = Service::new();
    let opened = service
        .execute(
            Command::Open,
            json!({"document": document, "source": source}),
        )
        .unwrap();
    let revision = &opened["head"];
    let clean = service
        .execute(
            Command::Render,
            json!({
                "document": document, "revision": revision, "targets": ["preview"],
            }),
        )
        .unwrap();
    let render = |profile, gamut_mapping, proof: Value| {
        service.execute(Command::Render, json!({
            "document": document, "revision": revision, "profile": profile, "gamut_mapping": gamut_mapping,
            "proof": proof,
        })).unwrap()
    };
    let p3 = render("display_p3", "luminance_preserving", Value::Null);
    let srgb = render("srgb", "luminance_preserving", Value::Null);
    let clipped = render("srgb", "clip", Value::Null);
    let proof = render("srgb", "luminance_preserving", json!("fogra39_coated"));
    assert_eq!(p3["settings"]["profile_digest"], DISPLAY_P3_ICC_DIGEST);
    assert_eq!(p3["preview"]["profile"], "display-p3-v1");
    assert_eq!(
        proof["settings"]["proof"]["profile_digest"],
        FOGRA39_COATED_ICC_DIGEST
    );
    assert_eq!(proof["preview"]["profile"], "srgb-v1");
    assert_ne!(p3["pixel_digest"], srgb["pixel_digest"]);
    assert_ne!(srgb["pixel_digest"], clipped["pixel_digest"]);
    assert_ne!(srgb["pixel_digest"], proof["pixel_digest"]);
    assert_ne!(srgb["frame"]["id"], proof["frame"]["id"]);
    let index = document
        .join("cache")
        .join(format!("preview-{}.json", revision.as_str().unwrap()));
    let cached: Value = serde_json::from_slice(&fs::read(index).unwrap()).unwrap();
    assert_eq!(cached["digest"], clean["preview"]["digest"]);

    let pixel_at = |result: &Value, index: usize| {
        let packed = fs::read(result["pixels"]["path"].as_str().unwrap()).unwrap();
        let pixel = &packed[index * 16..][..16];
        [0, 4, 8].map(|start| f32::from_le_bytes(pixel[start..][..4].try_into().unwrap()))
    };
    let linear = |rgb: [f32; 3]| {
        rgb.map(|value| {
            let value = f64::from(value);
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        })
    };
    let skin_p3 = linear(pixel_at(&p3, 3));
    let skin_srgb = linear(pixel_at(&srgb, 3));
    for (converted, reference) in quanta_io::linear_p3_to_srgb(skin_p3)
        .into_iter()
        .zip(skin_srgb)
    {
        assert!((converted - reference).abs() < 2e-6);
    }

    let destination = temp.path().join("delivery.png");
    let mut request = json!({
        "document": document, "revision": revision, "destination": destination,
        "format": "png", "bit_depth": 16, "profile": "display_p3", "proof": "fogra39_coated",
    });
    let error = service
        .execute(Command::Export, request.clone())
        .unwrap_err();
    assert_eq!(error.field.as_deref(), Some("proof"));
    assert!(!destination.exists());
    request.as_object_mut().unwrap().remove("proof");
    let delivery = service.execute(Command::Export, request).unwrap();
    assert_eq!(delivery["pixel_digest"], p3["pixel_digest"]);
    assert_eq!(delivery["profile"], "display-p3-v1");
    assert_eq!(delivery["profile_digest"], DISPLAY_P3_ICC_DIGEST);

    let encoded = fs::read(destination).unwrap();
    let decoded = decode(&encoded, None, None).unwrap();
    assert_eq!(
        decoded.info.icc_digest.as_deref(),
        Some(DISPLAY_P3_ICC_DIGEST)
    );
    let quanta_io::DecodedPixels::Raster(decoded) = decoded.pixels else {
        panic!("expected raster")
    };
    assert!(decoded[0][0] > 1.0 && decoded[0][1] < 0.0);
    assert_eq!(
        (decoded[0][3] * 65535.0).round(),
        (0.75_f32 * 65535.0).round()
    );
}
