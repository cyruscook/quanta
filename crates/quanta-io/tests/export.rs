use std::{fs, sync::Barrier, thread};

use quanta_core::{Alpha, sha256};
use quanta_io::{DecodedPixels, ExportFormat, ExportOptions, decode, encode, export};

const PIXELS: [[f32; 4]; 2] = [[0.0, 0.12345, 1.0, 0.5], [1.0, 0.0, 0.65, 0.0]];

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
    let error = export(&source, &destination, 2, 1, &PIXELS[..1], &replace).unwrap_err();
    assert_eq!(error.code, "invalid_pixels");
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);

    let changed = [[1., 1., 1., 1.]; 2];
    let replaced = export(&source, &destination, 2, 1, &changed, &replace).unwrap();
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
