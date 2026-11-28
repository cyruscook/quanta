use quanta_io::{DecodedPixels, decode};
use serde_json::Value;
use std::{fs, path::Path};

#[test]
fn transform_linear_profile_matches_little_cms_patches() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/icc");
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("cases.json")).unwrap()).unwrap();
    for case in manifest["cases"].as_array().unwrap() {
        let name = case["file"].as_str().unwrap();
        let bytes = fs::read(root.join(name)).unwrap();
        assert_eq!(quanta_core::sha256(&bytes), case["sha256"]);
        let decoded = decode(&bytes, None, None);
        if name == "invalid-rgb.png" {
            assert!(decoded.is_err(), "malformed embedded ICC accepted as sRGB");
            continue;
        }
        let image = decoded.unwrap();
        assert!(image.info.icc_digest.is_some());
        let DecodedPixels::Raster(pixels) = image.pixels else {
            panic!("expected RGB")
        };
        for (rgb, expected) in pixels
            .iter()
            .zip(manifest["expected_rgb8"].as_array().unwrap())
        {
            for i in 0..3 {
                let code = (rgb[i] * 255.).round() as i32;
                assert!(
                    (code - expected[i].as_i64().unwrap() as i32).abs() <= 1,
                    "{rgb:?} differs from Little CMS {expected}"
                );
            }
        }
    }
}
