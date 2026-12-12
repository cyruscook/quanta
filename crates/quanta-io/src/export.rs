use std::{
    borrow::Cow,
    io::{self, Cursor, Seek, Write},
};
#[cfg(feature = "native")]
use std::{
    fs,
    path::{Path, PathBuf},
};

use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
#[cfg(feature = "native")]
use quanta_core::{Alpha, sha256};
use quanta_core::{Error, QResult, Transfer};
#[cfg(feature = "native")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[cfg(feature = "native")]
use tempfile::NamedTempFile;
use tiff::{
    encoder::{self, DeflateLevel, TiffEncoder, colortype},
    tags::{ExtraSamples, Tag, Type},
};

#[cfg(feature = "native")]
use crate::{DecodedPixels, decode};
use crate::{
    ExportColor, check_dimensions,
    color::output_icc,
    quantize_sample,
    raster::{from_srgb, to_srgb},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Jpeg,
    #[default]
    Png,
    Tiff,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
#[serde(default)]
pub struct ExportOptions {
    pub format: ExportFormat,
    pub bit_depth: u8,
    #[serde(rename = "jpeg_quality")]
    pub quality: u8,
    pub replace: bool,
    pub alpha_handling: AlphaHandling,
    pub compression: ExportCompression,
    pub metadata: MetadataPolicy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AlphaHandling {
    #[default]
    Auto,
    Straight,
    CompositeWhite,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExportCompression {
    #[default]
    Auto,
    None,
    Deflate,
    Fast,
    Balanced,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "native", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MetadataPolicy {
    #[default]
    ColorOnly,
    Strip,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Png,
            bit_depth: 8,
            quality: 90,
            replace: false,
            alpha_handling: AlphaHandling::Auto,
            compression: ExportCompression::Auto,
            metadata: MetadataPolicy::ColorOnly,
        }
    }
}

#[cfg(feature = "native")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExportReceipt {
    pub destination: PathBuf,
    pub digest: String,
    pub width: u32,
    pub height: u32,
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_digest: Option<String>,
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
        ExportFormat::Tiff => "tiff-0.11.3/rgb-strip-v1",
    }
}

pub fn encoder_version_for_color(format: ExportFormat, color: ExportColor) -> &'static str {
    match (color, format) {
        (ExportColor::DisplayP3, ExportFormat::Jpeg) => "image-0.25.10/jpeg+display-p3-icc-v1",
        (ExportColor::DisplayP3, ExportFormat::Png) => "png-0.18.1/display-p3-icc-v1",
        (ExportColor::DisplayP3, ExportFormat::Tiff) => {
            "tiff-0.11.3/rgb-strip-v1/display-p3-icc-v1"
        }
        (ExportColor::DisplayLinearSrgb, ExportFormat::Tiff) => DISPLAY_LINEAR_TIFF_ENCODER,
        _ => encoder_version(format),
    }
}

pub(crate) const DISPLAY_LINEAR_TIFF_ENCODER: &str =
    "tiff-0.11.3/rgb-strip-v2/display-linear-srgb-v1";

/// Encode an sRGB image with straight alpha and deterministic metadata.
pub fn encode(
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<Vec<u8>> {
    encode_with_color(width, height, rgba, options, ExportColor::Srgb)
}

/// Encode rendered pixels in memory using the selected color intent.
pub fn encode_with_color(
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<Vec<u8>> {
    validate_options(width, height, rgba, options, color)?;
    let mut output = Vec::new();
    encode_into(
        Cursor::new(&mut output),
        width,
        height,
        rgba,
        options,
        color,
    )?;
    Ok(output)
}

/// Write to a temporary sibling, reopen it, and atomically publish the validated file.
#[cfg(feature = "native")]
pub fn export(
    source: &Path,
    destination: &Path,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
) -> QResult<ExportReceipt> {
    export_with_color(
        source,
        destination,
        width,
        height,
        rgba,
        options,
        ExportColor::Srgb,
    )
}

/// Encode rendered pixels using the historical profile associated with this transfer.
#[cfg(feature = "native")]
pub fn export_with_transfer(
    source: &Path,
    destination: &Path,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    transfer: Transfer,
) -> QResult<ExportReceipt> {
    let color = match transfer {
        Transfer::Srgb => ExportColor::Srgb,
        Transfer::Linear => ExportColor::SceneLinearSrgb,
    };
    export_with_color(source, destination, width, height, rgba, options, color)
}

/// Encode the rendered color intent and transfer and atomically publish the verified file.
#[cfg(feature = "native")]
pub fn export_with_color(
    source: &Path,
    destination: &Path,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<ExportReceipt> {
    validate_options(width, height, rgba, options, color)?;
    let (source, publication_path, parent) = checked_paths(source, destination, options.replace)?;
    let mut temporary = NamedTempFile::new_in(&parent).map_err(export_io)?;
    {
        let mut writer = io::BufWriter::new(temporary.as_file_mut());
        encode_into(&mut writer, width, height, rgba, options, color)?;
        writer.flush().map_err(export_io)?;
    }
    temporary.as_file().sync_all().map_err(export_io)?;
    let bytes = fs::read(temporary.path()).map_err(export_io)?;
    let resolved = validate_encoded(&bytes, width, height, rgba, options, color)?;
    let digest = sha256(&bytes);

    publish_file(
        temporary,
        &source,
        &publication_path,
        &parent,
        options.replace,
    )?;
    build_receipt(publication_path, digest, resolved, options, color)
}

#[cfg(feature = "native")]
fn checked_paths(
    source: &Path,
    destination: &Path,
    replace: bool,
) -> QResult<(PathBuf, PathBuf, PathBuf)> {
    let source = source.canonicalize().map_err(|error| {
        Error::new("source_unavailable", error.to_string())
            .field("source")
            .retryable(true)
    })?;
    let (publication_path, parent) = resolve_export_destination(destination)?;
    check_destination(&source, &publication_path, replace)?;
    Ok((source, publication_path, parent))
}

#[cfg(feature = "native")]
pub fn resolve_export_destination(destination: &Path) -> QResult<(PathBuf, PathBuf)> {
    // file_name() strips trailing separators and "/.", which can retarget a replacement.
    let raw = destination.as_os_str().as_encoded_bytes();
    let file_name = destination
        .file_name()
        .filter(|name| raw.ends_with(name.as_encoded_bytes()))
        .ok_or_else(|| {
            Error::new("invalid_destination", "Export destination must name a file")
                .field("destination")
        })?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize().map_err(export_io)?;
    Ok((parent.join(file_name), parent))
}

#[cfg(feature = "native")]
fn publish_file(
    temporary: NamedTempFile,
    source: &Path,
    publication_path: &Path,
    parent: &Path,
    replace: bool,
) -> QResult<()> {
    check_destination(source, publication_path, replace)?;
    if replace {
        temporary
            .persist(publication_path)
            .map_err(|error| export_io(error.error))?;
    } else {
        temporary
            .persist_noclobber(publication_path)
            .map_err(|error| {
                if error.error.kind() == io::ErrorKind::AlreadyExists {
                    collision()
                } else {
                    export_io(error.error)
                }
            })?;
    }
    #[cfg(unix)]
    fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(export_io)?;

    Ok(())
}

#[cfg(feature = "native")]
fn build_receipt(
    publication_path: PathBuf,
    digest: String,
    resolved: quanta_core::Interpretation,
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<ExportReceipt> {
    let jpeg = options.format == ExportFormat::Jpeg;
    Ok(ExportReceipt {
        destination: publication_path,
        digest,
        width: resolved.width,
        height: resolved.height,
        profile: color.profile().into(),
        profile_digest: Some(sha256(&output_icc(color).map_err(encode_error)?)),
        encoder_version: encoder_version_for_color(options.format, color).into(),
        format: options.format,
        bit_depth: resolved.bit_depth,
        quality: jpeg.then_some(options.quality),
        alpha: resolved.alpha,
        alpha_handling: if preserve_alpha(options) {
            "straight"
        } else {
            "composited_over_linear_white"
        }
        .into(),
        compression: compression_name(options).into(),
        metadata: match options.metadata {
            MetadataPolicy::ColorOnly => "output_color_only_v1",
            MetadataPolicy::Strip => "strip_v1",
        }
        .into(),
    })
}

/// Validated encoding whose bytes and receipt are independent of its destination.
#[cfg(feature = "native")]
#[derive(Debug)]
pub struct PreparedExport {
    bytes: Vec<u8>,
    receipt: ExportReceipt,
}

#[cfg(feature = "native")]
impl PreparedExport {
    pub fn encode(
        width: u32,
        height: u32,
        rgba: &[[f32; 4]],
        options: &ExportOptions,
        color: ExportColor,
    ) -> QResult<Self> {
        let bytes = encode_with_color(width, height, rgba, options, color)?;
        Self::validate(bytes, width, height, rgba, options, color)
    }

    pub fn validate(
        bytes: Vec<u8>,
        width: u32,
        height: u32,
        rgba: &[[f32; 4]],
        options: &ExportOptions,
        color: ExportColor,
    ) -> QResult<Self> {
        validate_options(width, height, rgba, options, color)?;
        let resolved = validate_encoded(&bytes, width, height, rgba, options, color)?;
        let receipt = build_receipt(PathBuf::new(), sha256(&bytes), resolved, options, color)?;
        Ok(Self { bytes, receipt })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn stage(&self, source: &Path, destination: &Path, replace: bool) -> QResult<StagedExport> {
        let (source, publication_path, parent) = checked_paths(source, destination, replace)?;
        let mut temporary = NamedTempFile::new_in(&parent).map_err(export_io)?;
        temporary.write_all(&self.bytes).map_err(export_io)?;
        temporary.as_file().sync_all().map_err(export_io)?;
        Ok(StagedExport {
            temporary,
            source,
            parent,
            replace,
            receipt: ExportReceipt {
                destination: publication_path,
                ..self.receipt.clone()
            },
        })
    }
}

#[cfg(feature = "native")]
pub struct StagedExport {
    temporary: NamedTempFile,
    source: PathBuf,
    parent: PathBuf,
    replace: bool,
    receipt: ExportReceipt,
}

#[cfg(feature = "native")]
impl StagedExport {
    pub fn publish(self, guard: impl FnOnce(&Path) -> QResult<()>) -> QResult<ExportReceipt> {
        let destination = &self.receipt.destination;
        guard(destination)?;
        publish_file(
            self.temporary,
            &self.source,
            destination,
            &self.parent,
            self.replace,
        )?;
        Ok(self.receipt)
    }
}

#[cfg(feature = "native")]
pub fn validate_export_destination(
    source: &Path,
    destination: &Path,
    replace: bool,
) -> QResult<()> {
    checked_paths(source, destination, replace).map(|_| ())
}

#[cfg(feature = "native")]
pub fn protect_export_original(original: &Path, destination: &Path) -> QResult<()> {
    if original == destination || same_file::is_same_file(original, destination).unwrap_or(false) {
        return Err(source_overwrite());
    }
    Ok(())
}

pub fn validate_color_encoding(options: &ExportOptions, color: ExportColor) -> QResult<()> {
    if color == ExportColor::DisplayP3 && options.metadata == MetadataPolicy::Strip {
        return Err(Error::new(
            "unsupported_export",
            "Display P3 requires its embedded ICC profile",
        )
        .field("metadata"));
    }
    validate_encoding(options, color.transfer())
}

pub fn validate_encoding(options: &ExportOptions, transfer: Transfer) -> QResult<()> {
    if transfer == Transfer::Linear && options.format != ExportFormat::Tiff {
        return Err(
            Error::new("unsupported_profile", "Linear sRGB export requires TIFF").field("profile"),
        );
    }
    if !matches!(
        (options.format, options.bit_depth, transfer),
        (ExportFormat::Jpeg, 8, Transfer::Srgb)
            | (
                ExportFormat::Png | ExportFormat::Tiff,
                8 | 16,
                Transfer::Srgb
            )
            | (ExportFormat::Tiff, 16, Transfer::Linear)
    ) {
        return Err(Error::new(
            "unsupported_export",
            "Bit depth is unsupported for the requested format and profile",
        )
        .field("bit_depth"));
    }
    let supported_compression = match options.format {
        ExportFormat::Jpeg => options.compression == ExportCompression::Auto,
        ExportFormat::Png => matches!(
            options.compression,
            ExportCompression::Auto
                | ExportCompression::None
                | ExportCompression::Fast
                | ExportCompression::Balanced
                | ExportCompression::High
        ),
        ExportFormat::Tiff => matches!(
            options.compression,
            ExportCompression::Auto | ExportCompression::None | ExportCompression::Deflate
        ),
    };
    if !supported_compression {
        return Err(Error::new(
            "unsupported_export",
            "Compression is unsupported for the requested format",
        )
        .field("compression"));
    }
    if options.format == ExportFormat::Jpeg {
        if options.alpha_handling == AlphaHandling::Straight {
            return Err(Error::new(
                "unsupported_export",
                "JPEG output requires white alpha compositing",
            )
            .field("alpha_handling"));
        }
        if !(1..=100).contains(&options.quality) {
            return Err(Error::new(
                "invalid_parameter",
                "JPEG quality must be between 1 and 100",
            )
            .field("jpeg_quality"));
        }
    }
    Ok(())
}

fn validate_options(
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<()> {
    validate_color_encoding(options, color)?;
    if check_dimensions(width, height)? != rgba.len()
        || rgba.iter().flatten().any(|value| !value.is_finite())
    {
        return Err(Error::new(
            "invalid_pixels",
            "Output samples must be finite and match the output dimensions",
        )
        .field("pixels"));
    }
    if options.format == ExportFormat::Jpeg && (width > u16::MAX as u32 || height > u16::MAX as u32)
    {
        return Err(Error::new(
            "unsupported_dimensions",
            "JPEG dimensions must fit in 16 bits",
        )
        .field("dimensions"));
    }
    Ok(())
}

fn preserve_alpha(options: &ExportOptions) -> bool {
    options.format != ExportFormat::Jpeg && options.alpha_handling != AlphaHandling::CompositeWhite
}

fn encoded_samples(
    rgba: &[[f32; 4]],
    transfer: Transfer,
    preserve_alpha: bool,
    maximum: u16,
) -> impl Iterator<Item = u16> + '_ {
    let channels = if preserve_alpha { 4 } else { 3 };
    rgba.iter().flat_map(move |pixel| {
        let mut samples = pixel.map(|value| value.clamp(0.0, 1.0));
        let alpha = samples[3];
        if !preserve_alpha && alpha != 1.0 {
            for sample in &mut samples[..3] {
                *sample = match transfer {
                    Transfer::Srgb => to_srgb(from_srgb(*sample) * alpha + (1.0 - alpha)),
                    Transfer::Linear => *sample * alpha + (1.0 - alpha),
                };
            }
        }
        samples
            .into_iter()
            .take(channels)
            .map(move |sample| quantize_sample(sample, maximum))
    })
}

fn encode_into<W: Write + Seek>(
    writer: W,
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<()> {
    let straight = preserve_alpha(options);
    let color_only = options.metadata == MetadataPolicy::ColorOnly;
    let eight_bit = options.bit_depth == 8;
    let maximum = if eight_bit { 255 } else { 65535 };
    let samples = encoded_samples(rgba, color.transfer(), straight, maximum);
    match options.format {
        ExportFormat::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(writer, options.quality);
            if color_only {
                encoder
                    .set_icc_profile(output_icc(color).map_err(encode_error)?)
                    .map_err(encode_error)?;
            }
            let packed: Vec<u8> = samples.map(|sample| sample as u8).collect();
            encoder
                .encode(&packed, width, height, ExtendedColorType::Rgb8)
                .map_err(encode_error)
        }
        ExportFormat::Png => {
            let mut info = png::Info::with_size(width, height);
            if color == ExportColor::DisplayP3 {
                info.icc_profile = Some(Cow::Borrowed(crate::color::DISPLAY_P3_ICC));
            }
            let mut encoder = png::Encoder::with_info(writer, info).map_err(encode_error)?;
            encoder.set_color(if straight {
                png::ColorType::Rgba
            } else {
                png::ColorType::Rgb
            });
            encoder.set_depth(if eight_bit {
                png::BitDepth::Eight
            } else {
                png::BitDepth::Sixteen
            });
            encoder.set_compression(match options.compression {
                ExportCompression::None => png::Compression::NoCompression,
                ExportCompression::Fast => png::Compression::Fast,
                ExportCompression::High => png::Compression::High,
                _ => png::Compression::Balanced,
            });
            if color_only && color == ExportColor::Srgb {
                encoder.set_source_srgb(png::SrgbRenderingIntent::RelativeColorimetric);
            }
            let packed: Vec<u8> = if eight_bit {
                samples.map(|sample| sample as u8).collect()
            } else {
                samples.flat_map(u16::to_be_bytes).collect()
            };
            let mut writer = encoder.write_header().map_err(encode_error)?;
            writer.write_image_data(&packed).map_err(encode_error)?;
            writer.finish().map_err(encode_error)
        }
        ExportFormat::Tiff => {
            let compression = if options.compression == ExportCompression::Deflate {
                encoder::Compression::Deflate(DeflateLevel::Balanced)
            } else {
                encoder::Compression::Uncompressed
            };
            let profile = color_only
                .then(|| output_icc(color))
                .transpose()
                .map_err(encode_error)?;
            let mut encoder = TiffEncoder::new(writer)
                .map_err(encode_error)?
                .with_compression(compression);
            if eight_bit {
                let image = encoder
                    .new_image::<colortype::RGB8>(width, height)
                    .map_err(encode_error)?;
                let packed: Vec<u8> = samples.map(|sample| sample as u8).collect();
                encode_tiff(image, &packed, straight, profile)
            } else {
                let image = encoder
                    .new_image::<colortype::RGB16>(width, height)
                    .map_err(encode_error)?;
                let packed: Vec<u16> = samples.collect();
                encode_tiff(image, &packed, straight, profile)
            }
        }
    }
}

fn encode_tiff<W, C>(
    mut image: encoder::ImageEncoder<'_, W, C, encoder::TiffKindStandard>,
    samples: &[C::Inner],
    straight: bool,
    profile: Option<Vec<u8>>,
) -> QResult<()>
where
    W: Write + Seek,
    C: encoder::colortype::ColorType,
    [C::Inner]: encoder::TiffValue,
{
    if straight {
        image
            .extra_samples(&[ExtraSamples::UnassociatedAlpha])
            .map_err(encode_error)?;
    }
    image
        .encoder()
        .write_tag(Tag::Orientation, 1_u16)
        .map_err(encode_error)?;
    if let Some(profile) = profile {
        image
            .encoder()
            .write_tag(Tag::IccProfile, IccBytes(&profile))
            .map_err(encode_error)?;
    }
    image.write_data(samples).map_err(encode_error)
}

struct IccBytes<'a>(&'a [u8]);

impl encoder::TiffValue for IccBytes<'_> {
    const BYTE_LEN: u8 = 1;
    const FIELD_TYPE: Type = Type::UNDEFINED;

    fn count(&self) -> usize {
        self.0.len()
    }

    fn data(&self) -> Cow<'_, [u8]> {
        Cow::Borrowed(self.0)
    }
}

#[cfg(feature = "native")]
fn compression_name(options: &ExportOptions) -> &'static str {
    match (options.format, options.compression) {
        (ExportFormat::Jpeg, _) => "baseline_jpeg_4_4_4",
        (ExportFormat::Tiff, ExportCompression::Deflate) => "tiff_deflate_balanced",
        (ExportFormat::Tiff, _) => "tiff_uncompressed",
        (ExportFormat::Png, ExportCompression::None) => "png_uncompressed_deflate",
        (ExportFormat::Png, ExportCompression::Fast) => "png_fast",
        (ExportFormat::Png, ExportCompression::High) => "png_high",
        (ExportFormat::Png, _) => "png_balanced",
    }
}

#[cfg(feature = "native")]
fn validate_encoded(
    bytes: &[u8],
    width: u32,
    height: u32,
    rgba: &[[f32; 4]],
    options: &ExportOptions,
    color: ExportColor,
) -> QResult<quanta_core::Interpretation> {
    let failure = || {
        Error::new(
            "export_validation_failed",
            "Decoded export does not match the requested encoding",
        )
        .field("destination")
    };
    let profile = color.profile();
    let transfer = color.transfer();
    let p3 = color == ExportColor::DisplayP3;
    let stripped = options.metadata == MetadataPolicy::Strip;
    let selector = (options.format == ExportFormat::Tiff && stripped).then_some(profile);
    let image = decode(bytes, Some(0), selector)
        .map_err(|error| failure().detail("decoder_error", error.message))?;
    let info = image.info.interpretation;
    let format = match options.format {
        ExportFormat::Jpeg => "jpeg",
        ExportFormat::Png => "png",
        ExportFormat::Tiff => "tiff",
    };
    let straight = preserve_alpha(options);
    let alpha = if straight {
        Alpha::Straight
    } else {
        Alpha::None
    };
    if image.info.format != format
        || info.width != width
        || info.height != height
        || info.bit_depth != options.bit_depth
        || info.profile
            != if p3 {
                crate::DISPLAY_LINEAR_SRGB
            } else {
                profile
            }
        || info.domain != color.domain()
        || info.transfer != if p3 { Transfer::Linear } else { transfer }
        || info.orientation != 1
        || info.alpha != alpha
    {
        return Err(failure());
    }
    let expected_icc = if p3 || options.format != ExportFormat::Png && !stripped {
        Some(sha256(&output_icc(color).map_err(encode_error)?))
    } else {
        None
    };
    let expected_basis = match (options.format, stripped) {
        (ExportFormat::Tiff, true) => "caller-defined-v1",
        (_, true) => "untagged-srgb-fallback-v1",
        (ExportFormat::Png, false) if !p3 => "embedded-srgb-v1",
        _ => color.embedded_basis(),
    };
    if image.info.icc_digest != expected_icc || image.info.interpretation_basis != expected_basis {
        return Err(failure());
    }
    if options.format != ExportFormat::Jpeg {
        let DecodedPixels::Raster(actual) = image.pixels else {
            return Err(failure());
        };
        let maximum = if options.bit_depth == 8 { 255 } else { 65535 };
        let channels = if straight { 4 } else { 3 };
        let quantized = actual.into_iter().flat_map(|mut pixel| {
            if p3 {
                let rgb = [pixel[0], pixel[1], pixel[2]].map(f64::from);
                let encoded = crate::linear_srgb_to_p3(rgb).map(|sample| to_srgb(sample as f32));
                pixel[..3].copy_from_slice(&encoded);
            }
            pixel
                .into_iter()
                .take(channels)
                .map(|sample| quantize_sample(sample, maximum))
        });
        if !quantized.eq(encoded_samples(rgba, transfer, straight, maximum)) {
            return Err(failure());
        }
    }
    Ok(info)
}

#[cfg(feature = "native")]
fn check_destination(source: &Path, destination: &Path, replace: bool) -> QResult<()> {
    if source == destination {
        return Err(source_overwrite());
    }
    match fs::symlink_metadata(destination) {
        Ok(metadata) => {
            match same_file::is_same_file(source, destination) {
                Ok(true) => return Err(source_overwrite()),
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

#[cfg(feature = "native")]
fn source_overwrite() -> Error {
    Error::new(
        "source_overwrite",
        "Export destination identifies the photographic source",
    )
    .field("destination")
}

#[cfg(feature = "native")]
fn collision() -> Error {
    Error::new("destination_conflict", "Export destination already exists").field("destination")
}

#[cfg(feature = "native")]
fn export_io(error: io::Error) -> Error {
    writer_io_error(&error)
}

fn writer_io_error(error: &io::Error) -> Error {
    let mut result = Error::new("export_io", error.to_string())
        .field("destination")
        .retryable(error.kind() == io::ErrorKind::Interrupted);
    if let Some(number) = error.raw_os_error() {
        result = result.detail("os_error", number);
    }
    result
}

fn encode_error(error: impl std::error::Error + 'static) -> Error {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(&error);
    while let Some(current) = source {
        if let Some(error) = current.downcast_ref::<io::Error>() {
            return writer_io_error(error);
        }
        // The image and png wrappers do not expose their IoError variant via source().
        if let Some(image::ImageError::IoError(error)) = current.downcast_ref::<image::ImageError>()
        {
            return writer_io_error(error);
        }
        if let Some(png::EncodingError::IoError(error)) =
            current.downcast_ref::<png::EncodingError>()
        {
            return writer_io_error(error);
        }
        source = current.source();
    }
    Error::new("encode_failed", error.to_string()).field("destination")
}
