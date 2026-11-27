use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use moxcms::ColorProfile;
use quanta_core::{Alpha, Error, QResult, sha256};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{
    DecodedPixels, SRGB, check_dimensions, decode,
    raster::{from_srgb, to_srgb},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Jpeg,
    #[default]
    Png,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub bit_depth: u8,
    #[serde(rename = "jpeg_quality")]
    pub quality: u8,
    pub replace: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Png,
            bit_depth: 8,
            quality: 90,
            replace: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportReceipt {
    pub destination: PathBuf,
    pub digest: String,
    pub width: u32,
    pub height: u32,
    pub profile: String,
    pub encoder_version: String,
    pub format: ExportFormat,
    pub bit_depth: u8,
    pub quality: Option<u8>,
    pub alpha: Alpha,
    pub alpha_handling: String,
    pub compression: String,
    pub metadata: String,
}

pub fn encoder_version(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Jpeg => "image-0.25.10/jpeg+moxcms-0.8.1/srgb-icc-v1",
        ExportFormat::Png => "png-0.18.1/srgb-v1",
    }
}

/// Encode an sRGB image with straight alpha and deterministic metadata.
pub fn encode(
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<Vec<u8>> {
    validate_options(width, height, rgba, options)?;
    let mut output = Vec::new();
    encode_into(&mut output, width, height, rgba, options)?;
    Ok(output)
}

/// Write to a temporary sibling, reopen it, and atomically publish the validated file.
pub fn export(
    source: &Path,
    destination: &Path,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<ExportReceipt> {
    validate_options(width, height, rgba, options)?;
    let source = source.canonicalize().map_err(|error| {
        Error::new("source_unavailable", error.to_string())
            .field("source")
            .retryable(true)
    })?;
    let file_name = destination.file_name().ok_or_else(|| {
        Error::new("invalid_destination", "Export destination must name a file")
            .field("destination")
    })?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize().map_err(export_io)?;
    let publication_path = parent.join(file_name);
    check_destination(&source, &publication_path, options.replace)?;

    let mut temporary = NamedTempFile::new_in(&parent).map_err(export_io)?;
    {
        let mut writer = io::BufWriter::new(temporary.as_file_mut());
        encode_into(&mut writer, width, height, rgba, options)?;
        writer.flush().map_err(export_io)?;
    }
    temporary.as_file().sync_all().map_err(export_io)?;
    let bytes = fs::read(temporary.path()).map_err(export_io)?;
    let resolved = validate_encoded(&bytes, width, height, rgba, options)?;
    let digest = sha256(&bytes);

    check_destination(&source, &publication_path, options.replace)?;
    if options.replace {
        temporary
            .persist(&publication_path)
            .map_err(|error| export_io(error.error))?;
    } else {
        temporary
            .persist_noclobber(&publication_path)
            .map_err(|error| {
                if error.error.kind() == io::ErrorKind::AlreadyExists {
                    collision()
                } else {
                    export_io(error.error)
                }
            })?;
    }
    #[cfg(unix)]
    fs::File::open(&parent)
        .and_then(|directory| directory.sync_all())
        .map_err(export_io)?;

    let jpeg = options.format == ExportFormat::Jpeg;
    Ok(ExportReceipt {
        destination: publication_path,
        digest,
        width: resolved.width,
        height: resolved.height,
        profile: resolved.profile,
        encoder_version: encoder_version(options.format).into(),
        format: options.format,
        bit_depth: resolved.bit_depth,
        quality: jpeg.then_some(options.quality),
        alpha: resolved.alpha,
        alpha_handling: if jpeg {
            "composited_over_linear_white"
        } else {
            "straight"
        }
        .into(),
        compression: if jpeg {
            "baseline_jpeg_4_4_4"
        } else {
            "png_balanced"
        }
        .into(),
        metadata: "output_color_only_v1".into(),
    })
}

fn validate_options(
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<()> {
    if check_dimensions(width, height)? != rgba.len()
        || rgba.iter().flatten().any(|value| !value.is_finite())
    {
        return Err(Error::new(
            "invalid_pixels",
            "Output samples must be finite and match the output dimensions",
        )
        .field("pixels"));
    }
    if !matches!(
        (options.format, options.bit_depth),
        (ExportFormat::Jpeg, 8) | (ExportFormat::Png, 8 | 16)
    ) {
        return Err(Error::new(
            "unsupported_export",
            "JPEG supports 8 bits per sample and PNG supports 8 or 16",
        )
        .field("bit_depth"));
    }
    if options.format == ExportFormat::Jpeg {
        if !(1..=100).contains(&options.quality) {
            return Err(Error::new(
                "invalid_parameter",
                "JPEG quality must be between 1 and 100",
            )
            .field("jpeg_quality"));
        }
        if width > u16::MAX as u32 || height > u16::MAX as u32 {
            return Err(Error::new(
                "unsupported_dimensions",
                "JPEG dimensions must fit in 16 bits",
            )
            .field("dimensions"));
        }
    }
    Ok(())
}

fn encode_into<W: Write>(
    writer: W,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<()> {
    match options.format {
        ExportFormat::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(writer, options.quality);
            encoder
                .set_icc_profile(output_icc()?)
                .map_err(encode_error)?;
            let samples: Vec<u8> = rgba
                .iter()
                .flat_map(|pixel| {
                    let alpha = pixel[3].clamp(0.0, 1.0);
                    std::array::from_fn::<_, 3, _>(|channel| {
                        let encoded = pixel[channel].clamp(0.0, 1.0);
                        let composite = if alpha == 1.0 {
                            encoded
                        } else {
                            to_srgb(from_srgb(encoded) * alpha + (1.0 - alpha))
                        };
                        quantize(composite, 255) as u8
                    })
                })
                .collect();
            encoder
                .encode(&samples, width, height, ExtendedColorType::Rgb8)
                .map_err(encode_error)
        }
        ExportFormat::Png => {
            let mut encoder = png::Encoder::new(writer, width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(if options.bit_depth == 8 {
                png::BitDepth::Eight
            } else {
                png::BitDepth::Sixteen
            });
            encoder.set_compression(png::Compression::Balanced);
            encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
            let packed: Vec<u8> = if options.bit_depth == 8 {
                rgba.iter()
                    .flatten()
                    .map(|&sample| quantize(sample, 255) as u8)
                    .collect()
            } else {
                rgba.iter()
                    .flatten()
                    .flat_map(|&sample| quantize(sample, 65535).to_be_bytes())
                    .collect()
            };
            let mut writer = encoder.write_header().map_err(encode_error)?;
            writer.write_image_data(&packed).map_err(encode_error)?;
            writer.finish().map_err(encode_error)
        }
    }
}

fn quantize(sample: f32, max_value: u16) -> u16 {
    (sample.clamp(0.0, 1.0) * f32::from(max_value)).round() as u16
}

fn output_icc() -> QResult<Vec<u8>> {
    let mut profile = ColorProfile::new_srgb().encode().map_err(encode_error)?;
    // moxcms 0.8.1 writes the current time at ICC header bytes 24 through 35.
    // The generated profile has an unset profile ID, so normalizing this date is sufficient.
    profile[24..36].copy_from_slice(&[0x07, 0xd0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    Ok(profile)
}

fn validate_encoded(
    bytes: &[u8],
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<quanta_core::Interpretation> {
    let failure = || {
        Error::new(
            "export_validation_failed",
            "Decoded export does not match the requested encoding",
        )
        .field("destination")
    };
    let image = decode(bytes, Some(0), None)
        .map_err(|error| failure().detail("decoder_error", error.message))?;
    let info = image.info.interpretation;
    let (format, alpha) = match options.format {
        ExportFormat::Jpeg => ("jpeg", Alpha::None),
        ExportFormat::Png => ("png", Alpha::Straight),
    };
    if image.info.format != format
        || info.width != width
        || info.height != height
        || info.bit_depth != options.bit_depth
        || info.profile != SRGB
        || info.orientation != 1
        || info.alpha != alpha
    {
        return Err(failure());
    }
    if options.format == ExportFormat::Jpeg {
        if image.info.icc_digest != Some(sha256(&output_icc()?)) {
            return Err(failure());
        }
    } else if let DecodedPixels::Raster(actual) = image.pixels {
        let max_value = if options.bit_depth == 8 { 255 } else { 65535 };
        let matches =
            actual
                .iter()
                .flatten()
                .zip(rgba.iter().flatten())
                .all(|(&actual, &expected)| {
                    quantize(actual, max_value) == quantize(expected, max_value)
                });
        if !matches || image.info.interpretation_basis != "embedded-srgb-v1" {
            return Err(failure());
        }
    }
    Ok(info)
}

fn check_destination(source: &Path, destination: &Path, replace: bool) -> QResult<()> {
    let protected = || {
        Error::new(
            "source_overwrite",
            "Export destination identifies the photographic source",
        )
        .field("destination")
    };
    if source == destination {
        return Err(protected());
    }
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            match same_file::is_same_file(source, destination) {
                Ok(true) => return Err(protected()),
                Ok(false) => {}
                Err(error) if metadata.is_symlink() && error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(export_io(error)),
            }
            if !replace {
                return Err(collision());
            }
            if !metadata.is_file() && !metadata.is_symlink() {
                return Err(Error::new(
                    "invalid_destination",
                    "Only a file or symbolic link can be replaced",
                )
                .field("destination"));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(export_io(error)),
    }
    Ok(())
}

fn collision() -> Error {
    Error::new("destination_conflict", "Export destination already exists").field("destination")
}

fn export_io(error: io::Error) -> Error {
    Error::new("export_io", error.to_string())
        .field("destination")
        .retryable(error.kind() == io::ErrorKind::Interrupted)
}

fn encode_error(error: impl std::fmt::Display) -> Error {
    Error::new("encode_failed", error.to_string()).field("destination")
}
