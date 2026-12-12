use std::{fs, sync::Barrier, thread};

use quanta_core::{Alpha, sha256};
use quanta_io::{DecodedPixels, ExportFormat, ExportOptions, decode, encode, export};

const PIXELS: [[f32; 4]; 2] = [[0.0, 0.12345, 1.0, 0.5], [1.0, 0.0, 0.65, 0.0]];

#[test]
fn display_p3_exports_embed_the_pinned_profile_in_each_supported_format() {
    use quanta_io::{DISPLAY_P3_ICC_DIGEST, ExportColor, MetadataPolicy, PreparedExport};

    let pixels = [[1.0, 0.0, 0.0, 1.0]; 4];
    for (format, bit_depth) in [
        (ExportFormat::Jpeg, 8),
        (ExportFormat::Png, 8),
        (ExportFormat::Png, 16),
        (ExportFormat::Tiff, 8),
        (ExportFormat::Tiff, 16),
    ] {
        let options = ExportOptions {
            format,
            bit_depth,
            ..Default::default()
        };
        let encoded =
            PreparedExport::encode(2, 2, &pixels, &options, ExportColor::DisplayP3).unwrap();
        let image = decode(encoded.bytes(), None, None).unwrap();
        assert_eq!(
            image.info.icc_digest.as_deref(),
            Some(DISPLAY_P3_ICC_DIGEST)
        );
        assert_eq!(image.info.interpretation_basis, "embedded-display-p3-v1");
        let DecodedPixels::Raster(decoded) = image.pixels else {
            panic!("expected raster")
        };
        assert!(decoded[0][0] > 1.2 && decoded[0][1] < -0.04, "{decoded:?}");
        let options = ExportOptions {
            metadata: MetadataPolicy::Strip,
            ..options
        };
        let error = quanta_io::encode_with_color(2, 2, &pixels, &options, ExportColor::DisplayP3)
            .unwrap_err();
        assert_eq!(error.field.as_deref(), Some("metadata"));
    }
}

#[test]
fn validated_export_reports_quantization_and_keeps_prior_bytes_on_error() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.png");
    let options = ExportOptions {
        bit_depth: 16,
        ..Default::default()
    };
    let receipt = export(&source, &destination, 2, 1, &PIXELS, &options).unwrap();
    let bytes = fs::read(&destination).unwrap();
    assert_eq!(receipt.digest, sha256(&bytes));
    assert_eq!(
        (receipt.width, receipt.height, receipt.bit_depth),
        (2, 1, 16)
    );
    assert_eq!(receipt.alpha, Alpha::Straight);
    let image = decode(&bytes, None, None).unwrap();
    assert_eq!(image.info.interpretation_basis, "embedded-srgb-v1");
    let DecodedPixels::Raster(samples) = image.pixels else {
        panic!("expected PNG samples")
    };
    assert_eq!((samples[0][1] * 65535.0).round(), 8090.0);
    assert_eq!((samples[0][3] * 65535.0).round(), 32768.0);
    assert_eq!(samples[1][3], 0.0);

    let error = export(&source, &destination, 2, 1, &PIXELS, &options).unwrap_err();
    assert_eq!(error.code, "destination_conflict");
    let replace = ExportOptions {
        replace: true,
        ..options
    };
    let error = export(&source, &destination.join("."), 2, 1, &PIXELS, &replace).unwrap_err();
    assert_eq!(error.code, "invalid_destination");
    let error = export(
        &source,
        &directory.path().join("new.png/"),
        2,
        1,
        &PIXELS,
        &options,
    )
    .unwrap_err();
    assert_eq!(error.code, "invalid_destination");
    let error = export(&source, &destination, 2, 1, &PIXELS[..1], &replace).unwrap_err();
    assert_eq!(error.code, "invalid_pixels");
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);

    let changed = [[1., 1., 1., 1.]; 2];
    let valid = directory.path().join("./output.png");
    let replaced = export(&source, &valid, 2, 1, &changed, &replace).unwrap();
    assert_ne!(replaced.digest, receipt.digest);
    assert_eq!(replaced.digest, sha256(&fs::read(&destination).unwrap()));
}

#[test]
fn source_paths_and_aliases_are_protected() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let options = ExportOptions {
        replace: true,
        ..Default::default()
    };
    let hard_link = directory.path().join("hard_link");
    fs::hard_link(&source, &hard_link).unwrap();
    let paths = [source.clone(), hard_link];
    #[cfg(unix)]
    let paths = {
        let symbolic_link = directory.path().join("symlink");
        std::os::unix::fs::symlink(&source, &symbolic_link).unwrap();
        [paths[0].clone(), paths[1].clone(), symbolic_link]
    };
    for destination in paths {
        let error = export(&source, &destination, 2, 1, &PIXELS, &options).unwrap_err();
        assert_eq!(error.code, "source_overwrite");
        assert_eq!(fs::read(&destination).unwrap(), b"original");
    }
    assert_eq!(fs::read(&source).unwrap(), b"original");
}

#[test]
fn concurrent_exports_without_replace_have_one_winner() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.png");
    let gate = Barrier::new(2);
    let results = thread::scope(|scope| {
        let write = || {
            gate.wait();
            export(
                &source,
                &destination,
                2,
                1,
                &PIXELS,
                &ExportOptions::default(),
            )
        };
        let first = scope.spawn(write);
        let second = scope.spawn(write);
        [first.join().unwrap(), second.join().unwrap()]
    });
    let digest = sha256(&fs::read(&destination).unwrap());
    assert_eq!(
        results
            .iter()
            .filter(|result| result
                .as_ref()
                .is_ok_and(|receipt| receipt.digest == digest))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|result| result
                .as_ref()
                .is_err_and(|error| error.code == "destination_conflict"))
            .count(),
        1
    );
}

#[test]
fn jpeg_export_has_deterministic_metadata_and_composites_transparency() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.jpg");
    let options = ExportOptions {
        format: ExportFormat::Jpeg,
        quality: 100,
        ..Default::default()
    };
    let transparent = [[0.0, 0.0, 0.0, 0.0]; 64];
    let receipt = export(&source, &destination, 8, 8, &transparent, &options).unwrap();
    let bytes = fs::read(&destination).unwrap();
    assert_eq!(bytes, encode(8, 8, &transparent, &options).unwrap());
    let mut jpeg = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
    let profile = image::ImageDecoder::icc_profile(&mut jpeg)
        .unwrap()
        .unwrap();
    assert_eq!(
        &profile[24..36],
        &[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(receipt.digest, sha256(&bytes));
    assert_eq!(receipt.alpha, Alpha::None);
    assert_eq!(receipt.quality, Some(100));
    let decoded = decode(&bytes, None, None).unwrap();
    assert_eq!(decoded.info.interpretation.orientation, 1);
    assert_eq!(decoded.info.interpretation_basis, "embedded-icc-v1");
    let DecodedPixels::Raster(pixels) = decoded.pixels else {
        panic!("Expected raster pixels")
    };
    assert!(
        pixels
            .iter()
            .flatten()
            .all(|&sample| (sample - 1.0).abs() < 0.01)
    );
}

#[test]
fn tiff_deflate_rgba16_preserves_linear_quantization_and_profile() {
    use quanta_core::{InputDomain, Transfer};
    use quanta_io::{ExportCompression, export_with_transfer};
    use tiff::{decoder::Decoder, tags::Tag};

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.tiff");
    let options = ExportOptions {
        format: ExportFormat::Tiff,
        bit_depth: 16,
        compression: ExportCompression::Deflate,
        ..Default::default()
    };
    let receipt = export_with_transfer(
        &source,
        &destination,
        2,
        1,
        &PIXELS,
        &options,
        Transfer::Linear,
    )
    .unwrap();
    assert_eq!(receipt.compression, "tiff_deflate_balanced");
    let bytes = fs::read(destination).unwrap();
    let mut tiff = Decoder::new(std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(tiff.get_tag_u16_vec(Tag::ExtraSamples).unwrap(), vec![2]);
    assert_eq!(tiff.get_tag_u32(Tag::Compression).unwrap(), 8);
    assert_eq!(tiff.get_tag_u32(Tag::Orientation).unwrap(), 1);
    let decoded = decode(&bytes, None, None).unwrap();
    assert_eq!(receipt.profile_digest, decoded.info.icc_digest);
    assert_eq!(decoded.info.interpretation.domain, InputDomain::SceneLinear);
    assert_eq!(receipt.profile, "scene-linear-srgb-v1");
    assert_eq!(receipt.encoder_version, "tiff-0.11.3/rgb-strip-v1");
    assert_eq!(
        decode(&bytes, None, Some("display-linear-srgb-v1"))
            .unwrap_err()
            .code,
        "unsupported_interpretation"
    );
    assert_eq!(decoded.info.interpretation.alpha, Alpha::Straight);
    let DecodedPixels::Raster(samples) = decoded.pixels else {
        panic!("Expected TIFF pixels")
    };
    assert_eq!((samples[0][1] * 65535.).round(), 8090.);
    assert_eq!((samples[0][3] * 65535.).round(), 32768.);
    assert_eq!(samples[1][3], 0.);
}

#[test]
fn tiff_display_linear_icc_binds_the_display_intent_and_linear_transfer() {
    use quanta_core::{InputDomain, Transfer};
    use quanta_io::{ExportColor, export_with_color};

    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.tiff");
    let options = ExportOptions {
        format: ExportFormat::Tiff,
        bit_depth: 16,
        ..Default::default()
    };
    let receipt = export_with_color(
        &source,
        &destination,
        2,
        1,
        &PIXELS,
        &options,
        ExportColor::DisplayLinearSrgb,
    )
    .unwrap();
    let bytes = fs::read(destination).unwrap();
    for selector in [None, Some("display-linear-srgb-v1")] {
        let decoded = decode(&bytes, None, selector).unwrap();
        assert_eq!(decoded.info.icc_digest, receipt.profile_digest);
        let info = decoded.info.interpretation;
        assert_eq!(info.domain, InputDomain::DisplayReferred);
        assert_eq!(info.transfer, Transfer::Linear);
        assert_eq!(info.profile, receipt.profile);
    }
    for selector in ["srgb-v1", "scene-linear-srgb-v1"] {
        assert_eq!(
            decode(&bytes, None, Some(selector)).unwrap_err().code,
            "unsupported_interpretation"
        );
    }
}

#[test]
fn tiff_strip_rgb8_composites_white_and_requires_explicit_color() {
    use quanta_io::{AlphaHandling, MetadataPolicy};
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::write(&source, b"original").unwrap();
    let destination = directory.path().join("output.tif");
    let options = ExportOptions {
        format: ExportFormat::Tiff,
        alpha_handling: AlphaHandling::CompositeWhite,
        metadata: MetadataPolicy::Strip,
        ..Default::default()
    };
    let receipt = export(&source, &destination, 2, 1, &PIXELS, &options).unwrap();
    assert_eq!(receipt.metadata, "strip_v1");
    assert_eq!(receipt.alpha, Alpha::None);
    let bytes = fs::read(destination).unwrap();
    assert_eq!(
        decode(&bytes, None, None).unwrap_err().code,
        "unsupported_interpretation"
    );
    let decoded = decode(&bytes, None, Some("srgb-v1")).unwrap();
    assert_eq!(decoded.info.icc_digest, None);
    let DecodedPixels::Raster(samples) = decoded.pixels else {
        panic!("Expected TIFF pixels")
    };
    assert_eq!(samples[1], [1.; 4]);
}
