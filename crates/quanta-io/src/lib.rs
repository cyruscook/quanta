//! Source interpretation and export for verified RAW and raster codecs.

#[cfg(feature = "camera")]
mod camera_dng;
mod color;
#[cfg(feature = "encoding")]
mod export;
#[cfg(feature = "tiff-input")]
mod linear_tiff;
mod proof;
#[cfg(feature = "camera")]
mod raf;
mod raster;
#[cfg(feature = "camera")]
mod raw;

use quanta_core::{Error, Interpretation, MAX_IMAGE_PIXELS, QResult};
use serde::{Deserialize, Serialize};
#[cfg(feature = "native")]
use serde_json::{Value, json};

#[cfg(feature = "encoding")]
pub use color::ExportColor;
pub use color::{DISPLAY_P3, DISPLAY_P3_ICC_DIGEST, linear_p3_to_srgb, linear_srgb_to_p3};
#[cfg(feature = "encoding")]
pub use export::{
    AlphaHandling, ExportCompression, ExportFormat, ExportOptions, MetadataPolicy, encode,
    encode_with_color, encoder_version, encoder_version_for_color, validate_color_encoding,
    validate_encoding,
};
#[cfg(feature = "native")]
pub use export::{
    ExportReceipt, PreparedExport, StagedExport, export, export_with_color, export_with_transfer,
    protect_export_original, resolve_export_destination, validate_export_destination,
};
pub use proof::{FOGRA39_COATED_ICC_DIGEST, PRINT_PROOF_SCRATCH_BYTES, simulate_fogra39_coated};

pub(crate) const SRGB: &str = "srgb-v1";
pub(crate) const LINEAR_SRGB: &str = "scene-linear-srgb-v1";
pub(crate) const DISPLAY_LINEAR_SRGB: &str = "display-linear-srgb-v1";

pub fn retained_interpretation_override(source: &quanta_core::Source) -> Option<&str> {
    // Earlier decoders mapped this ICC into bounded sRGB. Existing source
    // identities must reproduce that conversion when reopening their projects.
    source.interpretation_override.as_deref().or_else(|| {
        (source.identity.interpretation.profile == SRGB
            && source.metadata["icc_digest"].as_str() == Some(DISPLAY_P3_ICC_DIGEST))
        .then_some(SRGB)
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageInfo {
    pub plane: u32,
    pub format: String,
    pub interpretation: Interpretation,
    pub interpretation_basis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icc_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<RawInfo>,
}

impl ImageInfo {
    pub fn profile_digests(&self) -> impl Iterator<Item = &str> {
        self.icc_digest
            .as_deref()
            .into_iter()
            .chain(self.raw.as_ref().map(|raw| raw.profile_digest.as_str()))
    }
}

#[derive(Clone, Debug)]
pub struct DecodedImage {
    pub info: ImageInfo,
    pub pixels: DecodedPixels,
}

#[derive(Clone, Debug)]
pub enum DecodedPixels {
    /// Unoriented, row-major RGB in the declared transfer function, with linear straight alpha.
    Raster(Vec<[f32; 4]>),
    /// Unoriented, uncalibrated integer photosite or camera-channel values.
    Raw(RawPlane),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RawLayout {
    /// Row-major pattern at the untrimmed plane origin. Red = 0, green = 1, blue = 2.
    Bayer([u8; 4]),
    /// Row-major 6×6 pattern at the untrimmed plane origin.
    XTrans([[u8; 6]; 6]),
    /// Interleaved RGB camera channels, no mosaic.
    LinearRgb,
}

impl RawLayout {
    pub fn mosaic_channel(&self, x: u32, y: u32) -> Option<usize> {
        match self {
            Self::Bayer(pattern) => Some(pattern[((y % 2) * 2 + x % 2) as usize] as usize),
            Self::XTrans(pattern) => Some(pattern[(y % 6) as usize][(x % 6) as usize] as usize),
            Self::LinearRgb => None,
        }
    }
}

pub fn valid_xtrans_pattern(pattern: [[u8; 6]; 6]) -> bool {
    // Markesteijn's hexagonal neighborhoods assume the Fuji pattern and its periodic shifts.
    let base = [
        [1, 1, 0, 1, 1, 2],
        [1, 1, 2, 1, 1, 0],
        [2, 0, 1, 0, 2, 1],
        [1, 1, 2, 1, 1, 0],
        [1, 1, 0, 1, 1, 2],
        [0, 2, 1, 2, 0, 1],
    ];
    (0..36).any(|phase| {
        (0..6).all(|y| {
            (0..6).all(|x| pattern[y][x] == base[(y + phase / 6) % 6][(x + phase % 6) % 6])
        })
    })
}

#[derive(Clone, Debug)]
pub struct RawPlane {
    pub samples: Vec<u16>,
    pub width: u32,
    pub height: u32,
    /// Left, top, right, bottom in the full sensor plane. Right and bottom are exclusive.
    pub active_area: [u32; 4],
    pub layout: RawLayout,
    pub black_levels: [f32; 3],
    pub white_levels: [f32; 3],
    pub bayer_black_levels: Option<[f32; 4]>,
    pub bayer_white_levels: Option<[f32; 4]>,
    pub xtrans_black_levels: Option<[[f32; 6]; 6]>,
    pub as_shot_wb: [f32; 3],
    /// Maps white-balanced camera RGB to CIE XYZ with a D65 white point.
    pub camera_to_xyz: [[f32; 3]; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RawInfo {
    pub make: String,
    pub model: String,
    pub mode: String,
    pub width: u32,
    pub height: u32,
    pub active_area: [u32; 4],
    pub layout: RawLayout,
    pub black_levels: [f32; 3],
    pub white_levels: [f32; 3],
    pub bayer_black_levels: Option<[f32; 4]>,
    pub bayer_white_levels: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xtrans_black_levels: Option<[[f32; 6]; 6]>,
    pub as_shot_wb: [f32; 3],
    pub camera_to_xyz: [[f32; 3]; 3],
    pub profile_digest: String,
    pub calibration_applied: bool,
    pub supported_development: Vec<String>,
}

/// Decode the photographic plane from the same bytes the caller verified for source identity.
pub fn decode(
    bytes: &[u8],
    plane: Option<u32>,
    interpretation: Option<&str>,
) -> QResult<DecodedImage> {
    decode_limited(bytes, plane, interpretation, MAX_IMAGE_PIXELS)
}

pub fn decode_limited(
    bytes: &[u8],
    plane: Option<u32>,
    interpretation: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    let max_pixels = max_pixels.min(MAX_IMAGE_PIXELS);
    #[cfg(feature = "camera")]
    if bytes.starts_with(b"II\x2a\x00")
        || bytes.starts_with(b"MM\x00\x2a")
        || bytes.starts_with(raf::SIGNATURE)
    {
        check_plane(plane)?;
        return raw::decode(bytes, interpretation, max_pixels);
    }
    #[cfg(all(feature = "tiff-input", not(feature = "camera")))]
    if bytes.starts_with(b"II\x2a\x00") || bytes.starts_with(b"MM\x00\x2a") {
        check_plane(plane)?;
        return linear_tiff::decode(bytes, interpretation, max_pixels);
    }
    decode_raster(bytes, plane, interpretation, max_pixels)
}

/// Decode JPEG or PNG using the native source interpretation and a caller-supplied pixel limit.
/// The limit is checked against the encoded dimensions before allocating decoded pixels.
pub fn decode_raster(
    bytes: &[u8],
    plane: Option<u32>,
    interpretation: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    check_plane(plane)?;
    let max_pixels = max_pixels.min(MAX_IMAGE_PIXELS);
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        raster::decode_png(bytes, interpretation, max_pixels)
    } else if bytes.starts_with(b"\xff\xd8") {
        raster::decode_jpeg(bytes, interpretation, max_pixels)
    } else {
        Err(unsupported(
            "Input bytes do not identify a supported source format",
        ))
    }
}

fn check_plane(plane: Option<u32>) -> QResult<()> {
    if plane.unwrap_or_default() != 0 {
        return Err(
            Error::new("unsupported_plane", "The supported photographic plane is 0").field("plane"),
        );
    }
    Ok(())
}

#[cfg(feature = "native")]
pub fn codec_support() -> Value {
    json!({
        "input": [
            {"format":"jpeg", "bit_depths":[8], "profiles":["embedded_rgb_icc", "embedded_gray_icc", SRGB]},
            {"format":"png", "bit_depths":[1,2,4,8,16], "profiles":["embedded_rgb_icc", "embedded_gray_icc", SRGB, LINEAR_SRGB, "gamma_with_srgb_primaries"], "animation":false},
            {"format":"tiff", "bit_depths":[8,16], "profiles":[SRGB,"embedded_rgb_icc"], "layout":["chunky_rgb","chunky_rgba_unassociated"], "compression":["none","deflate"], "predictors":["none","horizontal_with_deflate"], "storage":"strips", "planes":1, "untagged_interpretation":"explicit", "decoder":linear_tiff::DECODER},
            {"format":"tiff", "bit_depths":[16], "profiles":[LINEAR_SRGB], "layout":["chunky_rgb","chunky_rgba_unassociated"], "compression":["none","deflate"], "predictors":["none","horizontal_with_deflate"], "storage":"strips", "planes":1, "embedded_linear_profile":"quanta_linear_srgb_v1", "untagged_interpretation":"explicit", "decoder":linear_tiff::DECODER},
            {"format":"tiff", "bit_depths":[16], "profiles":[DISPLAY_LINEAR_SRGB], "layout":["chunky_rgb","chunky_rgba_unassociated"], "compression":["none","deflate"], "predictors":["none","horizontal_with_deflate"], "storage":"strips", "planes":1, "embedded_linear_profile":"quanta_display_linear_srgb_v1", "untagged_interpretation":"explicit", "decoder":linear_tiff::DECODER},
            {"format":"raf", "sensor":"fujifilm_x_trans", "modes":[raf::UNCOMPRESSED, raf::LOSSLESS, raf::LOSSY], "bit_depths":[12,14,16], "demosaic":raf::DEMOSAIC, "decoder":raw::DECODER},
            {"format":"cr2", "camera":"Canon EOS 7D", "mode":raw::CANON_MODE, "bit_depths":[14], "decoder":raw::DECODER},
            {"format":"dng", "camera":"Quanta Reference Camera", "modes":[raw::DNG_BAYER, raw::DNG_LINEAR], "bit_depths":[16], "decoder":raw::DECODER},
            {"format":"dng", "camera":"RaspberryPi RP_imx477", "mode":camera_dng::PI_MODE, "bit_depths":[12], "compression":"none", "storage":"single_tile", "decoder":raw::DECODER},
            {"format":"dng", "camera":"Canon EOS 5D Mark III", "mode":camera_dng::ADOBE_MODE, "bit_depths":[16], "compression":"none", "storage":"single_raw_strip", "decoder":raw::DECODER}
        ],
        "output": [
            {"format":"jpeg", "bit_depths":[8], "profile":SRGB, "alpha_handling":["composite_white"], "compression":["baseline_4_4_4"], "metadata":["color_only","strip"], "encoder":encoder_version(ExportFormat::Jpeg)},
            {"format":"png", "bit_depths":[8,16], "profile":SRGB, "alpha_handling":["straight","composite_white"], "compression":["none","fast","balanced","high"], "metadata":["color_only","strip"], "encoder":encoder_version(ExportFormat::Png)},
            {"format":"tiff", "bit_depths":[8,16], "profile":SRGB, "alpha_handling":["straight","composite_white"], "compression":["none","deflate"], "metadata":["color_only","strip"], "encoder":encoder_version(ExportFormat::Tiff)},
            {"format":"tiff", "bit_depths":[16], "profile":DISPLAY_LINEAR_SRGB, "alpha_handling":["straight","composite_white"], "compression":["none","deflate"], "metadata":["color_only","strip"], "encoder":export::DISPLAY_LINEAR_TIFF_ENCODER, "renderer_versions":[quanta_core::RENDERER_VERSION]},
            {"format":"jpeg", "bit_depths":[8], "profile":DISPLAY_P3, "selector":"display_p3", "profile_digest":DISPLAY_P3_ICC_DIGEST, "alpha_handling":["composite_white"], "compression":["baseline_4_4_4"], "metadata":["color_only"], "encoder":encoder_version_for_color(ExportFormat::Jpeg, ExportColor::DisplayP3)},
            {"format":"png", "bit_depths":[8,16], "profile":DISPLAY_P3, "selector":"display_p3", "profile_digest":DISPLAY_P3_ICC_DIGEST, "alpha_handling":["straight","composite_white"], "compression":["none","fast","balanced","high"], "metadata":["color_only"], "encoder":encoder_version_for_color(ExportFormat::Png, ExportColor::DisplayP3)},
            {"format":"tiff", "bit_depths":[8,16], "profile":DISPLAY_P3, "selector":"display_p3", "profile_digest":DISPLAY_P3_ICC_DIGEST, "alpha_handling":["straight","composite_white"], "compression":["none","deflate"], "metadata":["color_only"], "encoder":encoder_version_for_color(ExportFormat::Tiff, ExportColor::DisplayP3)}
        ],
        "gamut_mapping": ["luminance_preserving", "clip"],
        "print_proof": [{"profile":"fogra39_coated", "profile_digest":FOGRA39_COATED_ICC_DIGEST,
            "rendering_intent":"relative-colorimetric", "preview_profile":SRGB}]
    })
}

#[cfg(feature = "encoding")]
fn check_dimensions(width: u32, height: u32) -> QResult<usize> {
    check_raster_dimensions(width, height, MAX_IMAGE_PIXELS)
}

fn check_raster_dimensions(width: u32, height: u32, max_pixels: u64) -> QResult<usize> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > max_pixels {
        return Err(Error::new(
            "unsupported_dimensions",
            "Image dimensions lie outside the supported pixel limits",
        )
        .field("dimensions")
        .detail("width", width)
        .detail("height", height)
        .detail("max_pixels", max_pixels));
    }
    Ok(count as usize)
}

/// Clamp and round a normalized sample to the integer range used by raster exports.
pub fn quantize_sample(sample: f32, max_value: u16) -> u16 {
    (sample.clamp(0.0, 1.0) * f32::from(max_value)).round() as u16
}

fn unsupported(message: impl Into<String>) -> Error {
    Error::new("unsupported_source", message).field("source")
}

fn decode_error(error: impl std::fmt::Display) -> Error {
    Error::new("decode_failed", error.to_string()).field("source")
}
