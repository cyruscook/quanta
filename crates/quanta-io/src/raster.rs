use std::io::Cursor;

use image::{
    DynamicImage, ImageDecoder, Limits,
    codecs::{jpeg::JpegDecoder, png::PngDecoder},
};
use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use quanta_core::{Alpha, Error, InputDomain, Interpretation, QResult, Transfer, sha256};
use zune_core::{bytestream::ZCursor, options::DecoderOptions};

use crate::{
    DISPLAY_LINEAR_SRGB, DecodedImage, DecodedPixels, ImageInfo, LINEAR_SRGB, SRGB,
    check_raster_dimensions,
    color::{DISPLAY_P3_ICC, DISPLAY_P3_INPUT_BASIS, decode_display_p3},
    decode_error, unsupported,
};

const JPEG_DECODER: &str = "image-0.25.10/zune-jpeg-0.5.15";
const PNG_DECODER: &str = "image-0.25.10/png-0.18.1";
const ICC_TRANSFORM: &str = "moxcms-0.8.1/relative-colorimetric-f32-v1";

pub(crate) fn decode_jpeg(
    bytes: &[u8],
    requested: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    let mut header_decoder = zune_jpeg::JpegDecoder::new_with_options(
        ZCursor::new(bytes),
        DecoderOptions::default()
            .set_strict_mode(false)
            .set_max_width(usize::MAX)
            .set_max_height(usize::MAX),
    );
    header_decoder.decode_headers().map_err(decode_error)?;
    let info = header_decoder
        .info()
        .ok_or_else(|| decode_error("Missing JPEG header"))?;
    if info.multi_picture_information.is_some() || !info.gain_map_info.is_empty() {
        return Err(Error::new(
            "unsupported_plane",
            "Multipicture JPEG and JPEG HDR gain-map planes are outside the supported codec matrix",
        )
        .field("plane"));
    }
    if !matches!(info.components, 1 | 3) {
        return Err(unsupported(
            "JPEG supports grayscale and RGB color channels",
        ));
    }
    let decoder = JpegDecoder::new(Cursor::new(bytes)).map_err(decode_error)?;
    decode_raster(
        decoder,
        "jpeg",
        JPEG_DECODER,
        8,
        PngColor::default(),
        requested,
        max_pixels,
    )
}

pub(crate) fn decode_png(
    bytes: &[u8],
    requested: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    let mut png = png::Decoder::new(Cursor::new(bytes));
    png.set_ignore_text_chunk(true);
    let header = png.read_header_info().map_err(decode_error)?;
    check_raster_dimensions(header.width, header.height, max_pixels)?;
    // The decoder charges a scanline to its allocation limit alongside ancillary chunks.
    let row_bytes = if cfg!(target_arch = "wasm32") {
        0
    } else {
        u64::from(header.width) * 8
    };
    let mut header_limits = png::Limits::default();
    header_limits.bytes += row_bytes as usize;
    png.set_limits(header_limits);
    let reader = png.read_info().map_err(decode_error)?;
    let info = reader.info();
    if info.animation_control.is_some() {
        return Err(Error::new(
            "unsupported_plane",
            "Animated PNG has multiple temporal planes",
        )
        .field("plane"));
    }
    if info.coding_independent_code_points.is_some() {
        return Err(
            unsupported("PNG cICP color coding is outside the supported profile matrix")
                .field("interpretation"),
        );
    }
    if info.icc_profile.is_none() && has_png_profile_chunk(&bytes[8..]) {
        return Err(Error::new(
            "invalid_profile",
            "PNG contains an invalid embedded ICC chunk",
        )
        .field("interpretation.profile"));
    }
    let bit_depth = info.bit_depth as u8;
    let srgb_chromaticities =
        png::SourceChromaticities::new((0.3127, 0.3290), (0.64, 0.33), (0.30, 0.60), (0.15, 0.06));
    let color = PngColor {
        tagged_srgb: info.srgb.is_some(),
        gamma: info.gama_chunk.map(|gamma| gamma.into_value()),
        other_primaries: info
            .chrm_chunk
            .is_some_and(|chroma| chroma != srgb_chromaticities),
    };
    let mut limits = Limits::default();
    limits.max_alloc = limits.max_alloc.map(|budget| budget + row_bytes);
    let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(decode_error)?;
    decode_raster(
        decoder,
        "png",
        PNG_DECODER,
        bit_depth,
        color,
        requested,
        max_pixels,
    )
}

// The PNG crate intentionally ignores decompression errors inside iCCP. Detect the
// chunk itself so malformed embedded profiles cannot silently select an untagged fallback.
fn has_png_profile_chunk(mut chunks: &[u8]) -> bool {
    while let Some(header) = chunks.get(..8) {
        match &header[4..] {
            b"iCCP" => return true,
            b"IDAT" | b"IEND" => return false,
            _ => {}
        }
        let length = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let next = u64::from(length) + 12;
        let Ok(next) = usize::try_from(next) else {
            return false;
        };
        let Some(remaining) = chunks.get(next..) else {
            return false;
        };
        chunks = remaining;
    }
    false
}

#[derive(Default)]
struct PngColor {
    tagged_srgb: bool,
    gamma: Option<f32>,
    other_primaries: bool,
}

fn decode_raster(
    mut decoder: impl ImageDecoder,
    format: &str,
    name: &str,
    bit_depth: u8,
    color: PngColor,
    requested: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    if !matches!(requested, None | Some(SRGB | LINEAR_SRGB)) {
        return Err(Error::new(
            "unsupported_interpretation",
            "Choose srgb-v1 or scene-linear-srgb-v1",
        )
        .field("interpretation"));
    }
    if format == "jpeg" && requested == Some(LINEAR_SRGB) {
        return Err(Error::new(
            "unsupported_interpretation",
            "JPEG enters development in the display-referred domain",
        )
        .field("interpretation"));
    }
    let (width, height) = decoder.dimensions();
    check_raster_dimensions(width, height, max_pixels)?;
    let orientation = decoder.orientation().map_err(decode_error)?.to_exif();
    let alpha = if decoder.color_type().has_alpha() {
        Alpha::Straight
    } else {
        Alpha::None
    };
    let grayscale = !decoder.color_type().has_color();
    let icc = decoder.icc_profile().map_err(decode_error)?;
    if icc.is_none() && !color.tagged_srgb && color.other_primaries {
        return Err(
            unsupported("PNG chromaticities require a supported embedded ICC profile")
                .field("interpretation"),
        );
    }
    let tagged_linear = !color.tagged_srgb && color.gamma == Some(1.0);
    if requested == Some(LINEAR_SRGB)
        && (icc.is_some() || color.tagged_srgb || color.gamma.is_some_and(|gamma| gamma != 1.0))
        || requested == Some(SRGB) && icc.is_none() && tagged_linear
    {
        return Err(Error::new(
            "unsupported_interpretation",
            "The requested interpretation conflicts with embedded color metadata",
        )
        .field("interpretation"));
    }
    let pinned_p3 = !grayscale && icc.as_deref() == Some(DISPLAY_P3_ICC) && requested.is_none();
    let transfer =
        if pinned_p3 || icc.is_none() && (tagged_linear || requested == Some(LINEAR_SRGB)) {
            Transfer::Linear
        } else {
            Transfer::Srgb
        };
    let domain = if requested == Some(LINEAR_SRGB) {
        InputDomain::SceneLinear
    } else {
        InputDomain::DisplayReferred
    };
    let profile = if pinned_p3 {
        DISPLAY_LINEAR_SRGB
    } else if transfer == Transfer::Linear {
        LINEAR_SRGB
    } else {
        SRGB
    };
    let basis = if pinned_p3 {
        DISPLAY_P3_INPUT_BASIS
    } else if icc.is_some() {
        "embedded-icc-v1"
    } else if color.tagged_srgb {
        "embedded-srgb-v1"
    } else if color.gamma.is_some() {
        "png-gamma-srgb-primaries-v1"
    } else if requested.is_some() {
        "caller-defined-v1"
    } else {
        "untagged-srgb-fallback-v1"
    };
    let pixels = DynamicImage::from_decoder(decoder)
        .map_err(decode_error)?
        .into_rgba32f();
    let mut pixels: Vec<[f32; 4]> = pixels.pixels().map(|pixel| pixel.0).collect();
    let icc_digest = icc.as_deref().map(sha256);
    let decoder = if pinned_p3 {
        decode_display_p3(&mut pixels);
        format!("{name}+display-p3-to-linear-srgb-v1")
    } else if let Some(icc) = icc {
        apply_icc(&mut pixels, grayscale, &icc)?;
        format!("{name}+{ICC_TRANSFORM}")
    } else {
        if let Some(gamma) = color
            .gamma
            .filter(|_| !color.tagged_srgb && transfer == Transfer::Srgb)
        {
            for pixel in &mut pixels {
                for channel in &mut pixel[..3] {
                    *channel = to_srgb(channel.powf(1.0 / gamma));
                }
            }
        }
        name.to_owned()
    };
    Ok(DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: format.to_owned(),
            interpretation: Interpretation {
                domain,
                width,
                height,
                orientation,
                bit_depth,
                profile: profile.to_owned(),
                transfer,
                alpha,
                decoder,
            },
            interpretation_basis: basis.to_owned(),
            icc_digest,
            raw: None,
        },
        pixels: DecodedPixels::Raster(pixels),
    })
}

pub(crate) fn apply_icc(pixels: &mut [[f32; 4]], grayscale: bool, icc: &[u8]) -> QResult<()> {
    let bad_profile =
        |message: String| Error::new("invalid_profile", message).field("interpretation.profile");
    let source =
        ColorProfile::new_from_slice(icc).map_err(|error| bad_profile(error.to_string()))?;
    let expected = if grayscale {
        DataColorSpace::Gray
    } else {
        DataColorSpace::Rgb
    };
    if source.color_space != expected {
        return Err(bad_profile(
            "ICC color space does not match the decoded channel layout".into(),
        ));
    }
    let output = ColorProfile::new_srgb();
    let source_layout = if grayscale { Layout::Gray } else { Layout::Rgb };
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        allow_use_cicp_transfer: false,
        prefer_fixed_point: false,
        ..Default::default()
    };
    let transform = source
        .create_transform_f32(source_layout, &output, Layout::Rgb, options)
        .map_err(|error| bad_profile(error.to_string()))?;
    let channels = if grayscale { 1 } else { 3 };
    // Process bounded batches and preserve the original straight alpha independently of the ICC transform.
    for batch in pixels.chunks_mut(4096) {
        let input: Vec<f32> = batch
            .iter()
            .flat_map(|pixel| pixel[..channels].iter().copied())
            .collect();
        let mut transformed = vec![0.0; batch.len() * 3];
        transform
            .transform(&input, &mut transformed)
            .map_err(|error| bad_profile(error.to_string()))?;
        if transformed.iter().any(|sample| !sample.is_finite()) {
            return Err(bad_profile(
                "ICC transform produced a non-finite sample".into(),
            ));
        }
        for (pixel, rgb) in batch.iter_mut().zip(transformed.chunks_exact(3)) {
            pixel[..3].copy_from_slice(rgb);
        }
    }
    Ok(())
}

pub(crate) fn from_srgb(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn to_srgb(value: f32) -> f32 {
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}
