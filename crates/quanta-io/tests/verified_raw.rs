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
