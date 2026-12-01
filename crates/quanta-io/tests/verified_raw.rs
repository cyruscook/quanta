use std::{fs, path::PathBuf};

use quanta_core::{InputDomain, sha256};
use quanta_io::{DecodedImage, DecodedPixels, RawLayout, decode};

fn plane_digest(samples: &[u16]) -> String {
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    sha256(&bytes)
}

#[test]
fn bayer_and_linear_dng_pin_raw_samples_and_layout() {
    let portrait = include_bytes!("../../../tests/fixtures/raw/portrait.dng");
    assert_eq!(
        sha256(portrait),
        "9c918056d0976865300a83cf668b8f8261e79ce83f42f06c60049e732ed175fb"
    );
    let DecodedImage {
        info,
        pixels: DecodedPixels::Raw(plane),
    } = decode(portrait, Some(0), None).unwrap()
    else {
        panic!("Expected a raw plane")
    };
    assert_eq!(info.interpretation.domain, InputDomain::Raw);
    assert_eq!(
        (
            info.interpretation.width,
            info.interpretation.height,
            info.interpretation.orientation
        ),
        (256, 320, 1)
    );
    assert_eq!((plane.width, plane.height), (258, 322));
    assert_eq!(plane.active_area, [1, 1, 257, 321]);
    assert_eq!(plane.layout, RawLayout::Bayer([2, 1, 1, 0]));
    assert_eq!(plane.bayer_black_levels, Some([67., 66., 65., 64.]));
    assert_eq!(plane.bayer_white_levels, Some([16383.; 4]));
    assert_eq!(plane.as_shot_wb, [2., 1., 1.5]);
    assert_eq!(
        plane_digest(&plane.samples),
        "b6b9b15c5e144784a1746057fd0c00141098769caaf605cad49f382d94579cc2"
    );

    let linear = include_bytes!("../../../tests/fixtures/raw/linear.dng");
    assert_eq!(
        sha256(linear),
        "b872bb8dc1b28eff9b69820d5fc734f7dd21f94e888bf019b6463318ac2e247a"
    );
    let DecodedImage {
        info,
        pixels: DecodedPixels::Raw(plane),
    } = decode(linear, None, None).unwrap()
    else {
        panic!("Expected a raw plane")
    };
    assert_eq!(info.interpretation.domain, InputDomain::Raw);
    assert_eq!(
        (
            info.interpretation.width,
            info.interpretation.height,
            info.interpretation.orientation
        ),
        (5, 3, 6)
    );
    assert_eq!(plane.layout, RawLayout::LinearRgb);
    assert_eq!(plane.active_area, [1, 1, 6, 4]);
    assert_eq!(plane.black_levels, [16., 32., 48.]);
    assert_eq!(plane.white_levels, [4095., 8191., 16383.]);
    assert_eq!(plane.bayer_black_levels, None);
    assert_eq!(plane.as_shot_wb, [2., 1., 1.5]);
    assert_eq!(
        plane_digest(&plane.samples),
        "bcfc93253745fb52304bcf28f19cdf06190db8d9392a9d8665221f661f90ed87"
    );
}

#[test]
#[ignore = "needs the checksum-verified raw.pixls.us camera corpus"]
fn canon_eos_7d_camera_corpus() {
    let cache = PathBuf::from(
        std::env::var_os("QUANTA_RAW_CACHE").expect("Set QUANTA_RAW_CACHE to the corpus directory"),
    );
    let full_raw = fs::read(cache.join("canon-7d.CR2")).unwrap();
    assert_eq!(
        sha256(&full_raw),
        "b5e47c5fcf7332ac03e0134926f17a338a42e68c1fd7f83e16f45f4b767544e8"
    );
    let DecodedImage {
        info,
        pixels: DecodedPixels::Raw(plane),
    } = decode(&full_raw, None, None).unwrap()
    else {
        panic!("Expected a raw plane")
    };
    assert_eq!(info.interpretation.bit_depth, 14);
    assert_eq!(info.interpretation.orientation, 1);
    assert_eq!((plane.width, plane.height), (5360, 3516));
    assert_eq!(plane.active_area, [158, 52, 5360, 3516]);
    assert_eq!(plane.layout, RawLayout::Bayer([1, 2, 0, 1]));
    assert_eq!(plane.bayer_black_levels, Some([2046., 2046., 2049., 2049.]));
    assert_eq!(plane.bayer_white_levels, Some([11222.; 4]));
    assert_eq!(plane.as_shot_wb, [2166. / 1024., 1., 1524. / 1024.]);
    assert_eq!(
        plane_digest(&plane.samples),
        "021193290ebe4ce067fdec35a697704c89bca4addd0c414c72398a08c309f75e"
    );

    let small_raw = fs::read(cache.join("canon-7d-sraw.CR2")).unwrap();
    assert_eq!(
        sha256(&small_raw),
        "3789b1ba5d880613104637c40a06619cd9f3b54b0cf62d2d95b9f9e885edcf6e"
    );
    let unsupported = decode(&small_raw, None, None).unwrap_err();
    assert_eq!(unsupported.code, "unsupported_recording_mode");
    assert_eq!(unsupported.field.as_deref(), Some("source"));
}

#[test]
#[ignore = "needs the checksum-verified real DNG camera corpus"]
fn camera_dng_corpus() {
    let cache = PathBuf::from(
        std::env::var_os("QUANTA_RAW_CACHE").expect("Set QUANTA_RAW_CACHE to the corpus directory"),
    );
    let mosaic = fs::read(cache.join("raspberry-pi-hq-pydng.dng")).unwrap();
    assert_eq!(
        sha256(&mosaic),
        "840c21e7bed51328225d53a6917c1c4da0b82c45355e21ef7ea605676b3fcc7c"
    );
    let DecodedImage {
        info,
        pixels: DecodedPixels::Raw(plane),
    } = decode(&mosaic, Some(0), None).unwrap()
    else {
        panic!("Expected RAW DNG plane")
    };
    assert_eq!(info.interpretation.bit_depth, 12);
    assert_eq!(info.interpretation.orientation, 1);
    assert_eq!((plane.width, plane.height), (4056, 3040));
    assert_eq!(plane.active_area, [0, 0, 4056, 3040]);
    assert_eq!(plane.layout, RawLayout::Bayer([2, 1, 1, 0]));
    assert_eq!(plane.bayer_black_levels, Some([256.; 4]));
    assert_eq!(plane.bayer_white_levels, Some([4095.; 4]));
    assert_eq!(plane.as_shot_wb, [2.5, 1.0, 2.5]);
    assert_eq!(
        plane_digest(&plane.samples),
        "d38bc3af061301fa483cf0f32879cfa0a616c87ff5793b18cf2c63a3fb6cc1a3"
    );
    assert_profile(
        &plane.camera_to_xyz,
        [
            [0.6220755, 0.2597117, 0.0686828],
            [0.1813806, 1.0584074, -0.239788],
            [-0.0615453, -0.1401877, 1.290563],
        ],
    );
    assert_eq!(
        decode(&mosaic, Some(1), None).unwrap_err().code,
        "unsupported_plane"
    );

    let linear = fs::read(cache.join("canon-5d3-adobe-linear.dng")).unwrap();
    assert_eq!(
        sha256(&linear),
        "357e664b2a59da2bfa1e6d729be7314e5efdb4ea8610b9c4fa37546437540686"
    );
    let DecodedImage {
        info,
        pixels: DecodedPixels::Raw(plane),
    } = decode(&linear, None, None).unwrap()
    else {
        panic!("Expected RAW DNG plane")
    };
    assert_eq!(info.interpretation.bit_depth, 16);
    assert_eq!(info.interpretation.orientation, 1);
    assert_eq!((plane.width, plane.height), (3960, 2640));
    assert_eq!(plane.active_area, [0, 0, 3960, 2640]);
    assert_eq!(plane.layout, RawLayout::LinearRgb);
    assert_eq!(plane.black_levels, [0.; 3]);
    assert_eq!(plane.white_levels, [13000.; 3]);
    for (actual, expected) in plane.as_shot_wb.into_iter().zip([1.1652981, 1., 0.820688]) {
        assert!(
            (actual - expected).abs() < 2e-6,
            "white balance {actual} != {expected}"
        );
    }
    assert_eq!(
        plane_digest(&plane.samples),
        "36d9c8c6ad5c5cc2a9c9e3d2388582586636f3809b3792b017d9d56f0b3752e4"
    );
    assert_profile(
        &plane.camera_to_xyz,
        [
            [0.7244831, 0.0402602, 0.1857267],
            [0.2462178, 0.9195927, -0.1658105],
            [0.0221889, -0.3444831, 1.4111242],
        ],
    );

    let unsupported = fs::read(cache.join("canon-5d3-adobe-linear-ljpeg.dng")).unwrap();
    assert_eq!(
        sha256(&unsupported),
        "0608c9f277307b745530e61b589c465540611df22f9a1fe2d01237c5b2b4c13b"
    );
    let error = decode(&unsupported, None, None).unwrap_err();
    assert_eq!(error.code, "unsupported_recording_mode");
    assert_eq!(error.field.as_deref(), Some("source"));
}

fn assert_profile(actual: &[[f32; 3]; 3], expected: [[f32; 3]; 3]) {
    for (actual, expected) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!(
            (actual - expected).abs() < 2e-5,
            "camera profile {actual} != {expected}"
        );
    }
}

#[test]
fn raf_rejects_truncated_container_and_invalid_requests() {
    let signature = b"FUJIFILMCCD-RAW ";
    assert_eq!(
        decode(signature, None, None).unwrap_err().code,
        "decode_failed"
    );
    assert_eq!(
        decode(signature, Some(1), None).unwrap_err().code,
        "unsupported_plane"
    );
    assert_eq!(
        decode(signature, None, Some("srgb")).unwrap_err().code,
        "unsupported_interpretation"
    );
}

#[test]
#[ignore = "needs the checksum-verified raw.pixls.us X-Trans corpus"]
fn fujifilm_xtrans_camera_corpus() {
    let cache = PathBuf::from(
        std::env::var_os("QUANTA_RAW_CACHE").expect("Set QUANTA_RAW_CACHE to the corpus directory"),
    );
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../../../tests/fixtures/raw/manifest.json")).unwrap();
    let cases = manifest["cases"].as_array().unwrap();
    let mut count = 0;
    for case in cases {
        let Some(name) = case["file"].as_str().filter(|name| name.ends_with(".RAF")) else {
            continue;
        };
        count += 1;
        let bytes = fs::read(cache.join(name)).unwrap_or_else(|err| panic!("{name}: {err}"));
        assert_eq!(sha256(&bytes), case["sha256"], "{name}");
        let decoded = decode(&bytes, Some(0), None);
        if let Some(expected_error) = case["expected_error"]["code"].as_str() {
            assert_eq!(decoded.unwrap_err().code, expected_error, "{name}");
            continue;
        }
        let expected = &case["expected"];
        let expected_value = |key: &str| expected[key].clone();
        let DecodedImage {
            info,
            pixels: DecodedPixels::Raw(plane),
        } = decoded.unwrap_or_else(|err| panic!("{name}: {err:?}"))
        else {
            panic!("{name}: Expected an X-Trans RAW plane")
        };
        let metadata = info.raw.unwrap();
        let RawLayout::XTrans(pattern) = plane.layout else {
            panic!("{name}: Expected a 6×6 X-Trans mosaic")
        };
        assert_eq!(info.format, "raf", "{name}");
        assert_eq!(info.interpretation.domain, InputDomain::Raw, "{name}");
        assert_eq!(metadata.model, expected["model"], "{name}");
        assert_eq!(metadata.mode, expected["mode"], "{name}");
        assert_eq!(
            serde_json::json!([plane.width, plane.height]),
            expected["dimensions"],
            "{name}"
        );
        assert_eq!(
            serde_json::json!(plane.active_area),
            expected["active_area"],
            "{name}"
        );
        assert_eq!(
            serde_json::json!(info.interpretation.orientation),
            expected["orientation"],
            "{name}"
        );
        assert_eq!(
            serde_json::json!(info.interpretation.bit_depth),
            expected["bit_depth"],
            "{name}"
        );
        assert_eq!(
            serde_json::json!(pattern.into_iter().flatten().collect::<Vec<_>>()),
            expected["pattern"],
            "{name}"
        );
        let black: [f32; 3] = serde_json::from_value(expected_value("black")).unwrap();
        for (actual, reference) in plane.black_levels.into_iter().zip(black) {
            assert!(
                (actual - reference).abs() <= 1.0,
                "{name}: black level {actual} != {reference}"
            );
        }
        let white: f32 = serde_json::from_value(expected_value("white")).unwrap();
        assert!(
            (plane.white_levels[0] - white).abs() <= 1.0,
            "{name}: white level"
        );
        let gain: [f32; 3] = serde_json::from_value(expected_value("as_shot_gain")).unwrap();
        for (actual, expected) in plane.as_shot_wb.into_iter().zip(gain) {
            assert!(
                (actual - expected).abs() < 2e-6,
                "{name}: white balance {actual} != {expected}"
            );
        }
        assert_eq!(
            plane_digest(&plane.samples),
            case["sample_sha256"],
            "{name}"
        );
    }
    assert!(
        count >= 8,
        "Expected the generation and recording-mode matrix"
    );
}
