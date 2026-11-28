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

#[test]
fn ciede2000_matches_sharma_wu_dalal_reference_pairs() {
    // Published supplementary numeric cases for the CIEDE2000 formula, including
    // zero chroma and opposite hue edge cases. Reference values have four decimals.
    // https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/dataNprograms/ciede2000testdata.txt
    let cases = [
        ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
        ([50.0, 3.1571, -77.2803], [50.0, 0.0, -82.7485], 2.8615),
        ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
        ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0009], 7.1792),
        ([50.0, 2.49, -0.001], [50.0, -2.49, 0.0011], 7.2195),
        ([50.0, -0.001, 2.49], [50.0, 0.0011, -2.49], 4.7461),
        ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
    ];
    for (left, right, expected) in cases {
        let actual = delta_e00(left, right);
        assert!(
            (actual - expected).abs() <= 0.00005,
            "{actual} != {expected}"
        );
        assert!((actual - delta_e00(right, left)).abs() <= 1e-12);
    }
    assert_eq!(delta_e00([50., 2.5, 0.], [50., 2.5, 0.]), 0.);
}

#[test]
fn icc_patch_error_stays_within_declared_delta_e00_bound() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/icc");
    let manifest: Value =
        serde_json::from_slice(&fs::read(root.join("de00.json")).unwrap()).unwrap();
    let source = fs::read(root.join(manifest["file"].as_str().unwrap())).unwrap();
    assert_eq!(quanta_core::sha256(&source), manifest["source_sha256"]);
    let decoded = decode(&source, None, None).unwrap();
    assert_eq!(
        decoded.info.icc_digest.unwrap(),
        manifest["source_profile_sha256"]
    );
    let DecodedPixels::Raster(pixels) = decoded.pixels else {
        panic!("Expected raster pixels")
    };
    let reference = manifest["expected_lab"].as_array().unwrap();
    let tolerance = manifest["max_delta_e00"].as_f64().unwrap();
    assert_eq!(pixels.len(), reference.len());
    for (index, (actual, expected)) in pixels.into_iter().zip(reference).enumerate() {
        let actual = lab_d50(actual);
        let expected = std::array::from_fn(|i| expected[i].as_f64().unwrap());
        let distance = delta_e00(actual, expected);
        assert!(
            distance <= tolerance,
            "patch {index} ΔE00 {distance} exceeds {tolerance}, {actual:?} vs {expected:?}"
        );
    }
}

fn lab_d50([r, g, b, _alpha]: [f32; 4]) -> [f64; 3] {
    let [r, g, b] = [r, g, b].map(|sample| {
        let sample = f64::from(sample);
        if sample <= 0.04045 {
            sample / 12.92
        } else {
            ((sample + 0.055) / 1.055).powf(2.4)
        }
    });
    let xyz = [
        (0.4360747 * r + 0.3850649 * g + 0.1430804 * b) / 0.96422,
        0.2225045 * r + 0.7168786 * g + 0.0606169 * b,
        (0.0139322 * r + 0.0971045 * g + 0.7141733 * b) / 0.82521,
    ];
    let threshold: f64 = 6.0 / 29.0;
    let [x, y, z] = xyz.map(|channel| {
        if channel > threshold.powi(3) {
            channel.cbrt()
        } else {
            channel / (3.0 * threshold.powi(2)) + 4.0 / 29.0
        }
    });
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn delta_e00([l1, a1, b1]: [f64; 3], [l2, a2, b2]: [f64; 3]) -> f64 {
    let medium_chroma = (a1.hypot(b1) + a2.hypot(b2)) / 2.0;
    let ratio = |chroma: f64| (chroma.powi(7) / (chroma.powi(7) + 25.0_f64.powi(7))).sqrt();
    let gain = 1.0 + 0.5 * (1.0 - ratio(medium_chroma));
    let [a1, a2] = [a1 * gain, a2 * gain];
    let [c1, c2] = [a1.hypot(b1), a2.hypot(b2)];
    let hue = |a: f64, b: f64| b.atan2(a).to_degrees().rem_euclid(360.0);
    let [h1, h2] = [hue(a1, b1), hue(a2, b2)];
    let difference = h2 - h1;
    let product = c1 * c2;
    let delta_hue = if product == 0.0 {
        0.0
    } else if difference > 180.0 {
        difference - 360.0
    } else if difference < -180.0 {
        difference + 360.0
    } else {
        difference
    };
    let mean_hue = if product == 0.0 {
        h1 + h2
    } else if difference.abs() <= 180.0 {
        (h1 + h2) / 2.0
    } else if h1 + h2 < 360.0 {
        (h1 + h2 + 360.0) / 2.0
    } else {
        (h1 + h2 - 360.0) / 2.0
    };
    let delta_h = 2.0 * product.sqrt() * (delta_hue / 2.0).to_radians().sin();
    let mean_l = (l1 + l2) / 2.0;
    let mean_c = (c1 + c2) / 2.0;
    let theta = 30.0 * (-((mean_hue - 275.0) / 25.0).powi(2)).exp();
    let cos = |degrees: f64| degrees.to_radians().cos();
    let weighting = 1.0 - 0.17 * cos(mean_hue - 30.0)
        + 0.24 * cos(2.0 * mean_hue)
        + 0.32 * cos(3.0 * mean_hue + 6.0)
        - 0.20 * cos(4.0 * mean_hue - 63.0);
    let l_square = (mean_l - 50.0).powi(2);
    let scale_l = 1.0 + 0.015 * l_square / (20.0 + l_square).sqrt();
    let scale_c = 1.0 + 0.045 * mean_c;
    let scale_h = 1.0 + 0.015 * mean_c * weighting;
    let rotate = -(2.0 * theta).to_radians().sin() * 2.0 * ratio(mean_c);
    let [lightness, chroma, hue] = [(l2 - l1) / scale_l, (c2 - c1) / scale_c, delta_h / scale_h];
    (lightness.powi(2) + chroma.powi(2) + hue.powi(2) + rotate * chroma * hue).sqrt()
}
