use std::{fs, io::Cursor, path::Path};

use quanta_core::{Alpha, InputDomain, Transfer, sha256};
use quanta_io::{DecodedPixels, RawLayout, decode};
use serde_json::Value;
use tiff::{
    encoder::{Compression, TiffEncoder, colortype},
    tags::Tag,
};

const LINEAR: &str = "scene-linear-srgb-v1";

#[test]
fn both_tiff_byte_orders_give_identical_unoriented_linear_samples() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/linear-tiff");
    let manifest: Value =
        serde_json::from_slice(&fs::read(fixtures.join("cases.json")).unwrap()).unwrap();
    let expected = manifest["expected_rgb16"].as_array().unwrap();
    for case in manifest["cases"].as_array().unwrap() {
        let bytes = fs::read(fixtures.join(case["file"].as_str().unwrap())).unwrap();
        assert_eq!(sha256(&bytes), case["sha256"]);
        assert_eq!(
            decode(&bytes, None, None).unwrap_err().code,
            "unsupported_interpretation"
        );
        assert_eq!(
            decode(&bytes, Some(1), Some(LINEAR)).unwrap_err().code,
            "unsupported_plane"
        );
        assert_eq!(
            decode(&bytes, None, Some("srgb-v1"))
                .unwrap()
                .info
                .interpretation
                .domain,
            InputDomain::DisplayReferred
        );

        let decoded = decode(&bytes, Some(0), Some(LINEAR)).unwrap();
        assert_eq!(decoded.info.format, "tiff");
        assert!(decoded.info.raw.is_none());
        assert!(decoded.info.icc_digest.is_none());
        let interpretation = decoded.info.interpretation;
        assert_eq!(interpretation.domain, InputDomain::SceneLinear);
        assert_eq!(interpretation.transfer, Transfer::Linear);
        assert_eq!(interpretation.alpha, Alpha::None);
        assert_eq!(interpretation.profile, LINEAR);
        assert_eq!(interpretation.bit_depth, 16);
        assert_eq!(
            interpretation.width,
            manifest["width"].as_u64().unwrap() as u32
        );
        assert_eq!(
            interpretation.height,
            manifest["height"].as_u64().unwrap() as u32
        );
        assert_eq!(
            interpretation.orientation,
            manifest["orientation"].as_u64().unwrap() as u8
        );
        let DecodedPixels::Raster(pixels) = decoded.pixels else {
            panic!("Expected raster pixels")
        };
        assert_eq!(pixels.len(), expected.len());
        for (actual, expected) in pixels.into_iter().zip(expected) {
            for channel in 0..3 {
                let code = expected[channel].as_u64().unwrap() as u16;
                assert_eq!(actual[channel], f32::from(code) / f32::from(u16::MAX));
            }
            assert_eq!(actual[3], 1.0);
        }
    }
}

#[test]
fn tiff_rejects_multi_plane_and_untested_layouts() {
    let mut multiple = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut multiple).unwrap();
    encoder
        .write_image::<colortype::RGB16>(1, 1, &[1, 2, 3])
        .unwrap();
    encoder
        .write_image::<colortype::RGB16>(1, 1, &[7, 8, 9])
        .unwrap();
    let error = decode(multiple.get_ref(), Some(0), Some(LINEAR)).unwrap_err();
    assert_eq!(error.code, "unsupported_plane");
    assert_eq!(error.field.as_deref(), Some("plane"));

    let mut unsupported_channels = Cursor::new(Vec::new());
    TiffEncoder::new(&mut unsupported_channels)
        .unwrap()
        .write_image::<colortype::RGBA16>(1, 1, &[1, 2, 3, 4])
        .unwrap();
    let error = decode(unsupported_channels.get_ref(), None, Some(LINEAR)).unwrap_err();
    assert_eq!(error.code, "unsupported_source");

    let mut compressed = Cursor::new(Vec::new());
    TiffEncoder::new(&mut compressed)
        .unwrap()
        .with_compression(Compression::Packbits)
        .write_image::<colortype::RGB16>(1, 1, &[1, 2, 3])
        .unwrap();
    let error = decode(compressed.get_ref(), None, Some(LINEAR)).unwrap_err();
    assert_eq!(error.code, "unsupported_source");

    let mut profiled = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut profiled).unwrap();
    let mut image = encoder.new_image::<colortype::RGB16>(1, 1).unwrap();
    image
        .encoder()
        .write_tag(Tag::IccProfile, &[1_u8, 2, 3][..])
        .unwrap();
    image.write_data(&[1, 2, 3]).unwrap();
    let error = decode(profiled.get_ref(), None, Some(LINEAR)).unwrap_err();
    assert_eq!(error.code, "invalid_profile");
    assert_eq!(error.field.as_deref(), Some("interpretation.profile"));
}

#[test]
fn camera_linear_dng_cannot_be_reinterpreted_as_scene_linear_tiff() {
    let mut dng = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut dng).unwrap();
    let mut image = encoder.new_image::<colortype::RGB16>(1, 1).unwrap();
    image
        .encoder()
        .write_tag(Tag::Unknown(50706), &[1_u8, 4, 0, 0][..])
        .unwrap();
    image.write_data(&[1, 2, 3]).unwrap();
    assert!(decode(dng.get_ref(), None, Some(LINEAR)).is_err());

    let accepted = include_bytes!("../../../tests/fixtures/raw/linear.dng");
    assert!(decode(accepted, None, Some(LINEAR)).is_err());
    let decoded = decode(accepted, None, None).unwrap();
    assert_eq!(decoded.info.format, "dng");
    assert_eq!(decoded.info.interpretation.domain, InputDomain::Raw);
    let DecodedPixels::Raw(plane) = decoded.pixels else {
        panic!("Expected a RAW plane")
    };
    assert_eq!(plane.layout, RawLayout::LinearRgb);
}

#[test]
fn deflate_rgb8_horizontal_predictor_and_icc_match_the_png_oracle() {
    use tiff::encoder::{DeflateLevel, Predictor};

    let source = include_bytes!("../../../tests/fixtures/icc/linear-rgb.png");
    let expected = decode(source, None, None).unwrap();
    let mut png = png::Decoder::new(Cursor::new(source)).read_info().unwrap();
    let profile = png.info().icc_profile.clone().unwrap();
    let mut samples = vec![0u8; png.output_buffer_size().unwrap()];
    png.next_frame(&mut samples).unwrap();

    let mut tiff = Cursor::new(Vec::new());
    let mut encoder = TiffEncoder::new(&mut tiff)
        .unwrap()
        .with_compression(Compression::Deflate(DeflateLevel::Balanced))
        .with_predictor(Predictor::Horizontal);
    let mut image = encoder.new_image::<colortype::RGB8>(6, 1).unwrap();
    image
        .encoder()
        .write_tag(Tag::IccProfile, profile.as_ref())
        .unwrap();
    image.write_data(&samples).unwrap();
    let actual = decode(tiff.get_ref(), None, None).unwrap();
    assert_eq!(actual.info.icc_digest, expected.info.icc_digest);
    assert_eq!(
        actual.info.interpretation.domain,
        InputDomain::DisplayReferred
    );
    let (DecodedPixels::Raster(actual), DecodedPixels::Raster(expected)) =
        (actual.pixels, expected.pixels)
    else {
        panic!("Expected raster pixels")
    };
    assert_eq!(actual, expected);
}
