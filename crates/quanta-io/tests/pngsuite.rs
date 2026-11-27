use std::fs;
use std::path::Path;

use quanta_io::{DecodedPixels, decode};
use serde_json::Value;

#[test]
fn pngsuite_tagged_samples_and_invalid_header() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pngsuite");
    let manifest: Value =
        serde_json::from_slice(&fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
    for case in manifest["cases"].as_array().unwrap() {
        let file = case["file"].as_str().unwrap();
        let bytes = fs::read(fixtures.join(file)).unwrap();
        assert_eq!(quanta_core::sha256(&bytes), case["sha256"]);
        let result = decode(&bytes, None, None);
        if case["invalid"] == true {
            assert!(result.is_err(), "accepted invalid {file}");
            continue;
        }
        let decoded = result.unwrap_or_else(|error| panic!("{file}: {error}"));
        let DecodedPixels::Raster(pixels) = decoded.pixels else {
            panic!("{file} is a raster")
        };
        assert_eq!(pixels.len(), 32 * 32);
        for sample in case["samples"].as_array().unwrap() {
            let index = sample["y"].as_u64().unwrap() as usize * 32
                + sample["x"].as_u64().unwrap() as usize;
            for (channel, value) in pixels[index].iter().enumerate() {
                let expected = sample["rgba8"][channel].as_u64().unwrap() as f32;
                assert!(
                    (value * 255.0 - expected).abs() <= 1.0,
                    "{file} at {index}, channel {channel}: {value} vs {expected}/255"
                );
            }
        }
    }
}
