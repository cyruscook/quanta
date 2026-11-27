use quanta_io::{ExportFormat, ExportOptions, decode, encode};

#[test]
fn jpeg_multipicture_marker_requires_a_verified_plane() {
    let options = ExportOptions {
        format: ExportFormat::Jpeg,
        ..Default::default()
    };
    let mut jpeg = encode(1, 1, &[[1.0; 4]], &options).unwrap();
    // APP2 MPF marker with TIFF byte order and first-directory offset.
    jpeg.splice(2..2, *b"\xff\xe2\x00\x0eMPF\x00II\x2a\x00\x08\x00\x00\x00");
    let error = decode(&jpeg, None, None).unwrap_err();
    assert_eq!(error.code, "unsupported_plane");
    assert_eq!(error.field.as_deref(), Some("plane"));
}

#[test]
fn malformed_compressed_png_profile_has_no_untagged_fallback() {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_chunk(png::chunk::iCCP, b"invalid\x00\x00invalid deflate stream")
        .unwrap();
    writer.write_image_data(&[255, 0, 0]).unwrap();
    writer.finish().unwrap();
    let error = decode(&bytes, None, None).unwrap_err();
    assert_eq!(error.code, "invalid_profile");
    assert_eq!(error.field.as_deref(), Some("interpretation.profile"));
}
