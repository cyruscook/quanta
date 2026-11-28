//! Single-plane uncompressed and Deflate RGB TIFF, with explicit straight-alpha semantics.

use std::io::Cursor;

use quanta_core::{Alpha, Error, InputDomain, Interpretation, QResult, Transfer, sha256};
use tiff::{
    ColorType,
    decoder::{ChunkType, Decoder, DecodingResult, Limits},
    tags::{CompressionMethod, ExtraSamples, PlanarConfiguration, Predictor, SampleFormat, Tag},
};

use crate::{
    DecodedImage, DecodedPixels, ImageInfo, LINEAR_SRGB, SRGB, check_dimensions, color::output_icc,
    decode_error, raster::apply_icc, unsupported,
};

const LEGACY_DECODER: &str = "tiff-0.11.3-rgb16-v1";
pub(crate) const DECODER: &str = "tiff-0.11.3-rgb-strip-v2";

pub(crate) fn decode(bytes: &[u8], requested: Option<&str>) -> QResult<DecodedImage> {
    let mut decoder = Decoder::new(Cursor::new(bytes)).map_err(decode_error)?;
    if decoder.more_images() || has_any_tag(&mut decoder, &[Tag::SubIfd])? {
        return Err(Error::new(
            "unsupported_plane",
            "TIFF must contain one photographic plane",
        )
        .field("plane"));
    }
    let subfile = unsigned_tag(&mut decoder, Tag::NewSubfileType)?.unwrap_or(0);
    let legacy_subfile = unsigned_tag(&mut decoder, Tag::SubfileType)?.unwrap_or(1);
    if subfile != 0 || legacy_subfile != 1 {
        return Err(unsupported(
            "TIFF must contain a full-resolution photographic plane",
        ));
    }
    let raw_tags = [33421, 33422, 50706, 50707, 50708, 50710, 50714, 50717].map(Tag::Unknown);
    if has_any_tag(&mut decoder, &raw_tags)? {
        return Err(unsupported("TIFF contains RAW or DNG metadata"));
    }
    let color_tags = [
        Tag::ExifDirectory,
        Tag::Unknown(301), // TransferFunction
        Tag::Unknown(318), // WhitePoint
        Tag::Unknown(319), // PrimaryChromaticities
        Tag::Unknown(342), // TransferRange
        Tag::Unknown(532), // ReferenceBlackWhite
    ];
    if has_any_tag(&mut decoder, &color_tags)? {
        return Err(unsupported(
            "TIFF photometric color metadata requires a verified ICC-only profile path",
        )
        .field("interpretation"));
    }
    let color = decoder.colortype().map_err(decode_error)?;
    let samples = unsigned_tag(&mut decoder, Tag::SamplesPerPixel)?.unwrap_or(1);
    let extras = decoder
        .find_tag_unsigned_vec::<u16>(Tag::ExtraSamples)
        .map_err(decode_error)?;
    let (bit_depth, alpha) = match (color, samples, extras.as_deref()) {
        (ColorType::RGB(depth @ (8 | 16)), 3, None) => (depth, Alpha::None),
        (ColorType::RGBA(depth @ (8 | 16)), 4, Some([extra]))
            if *extra == ExtraSamples::UnassociatedAlpha.to_u16() =>
        {
            (depth, Alpha::Straight)
        }
        _ => {
            return Err(unsupported(
                "TIFF requires RGB8, RGB16, or explicitly unassociated RGBA8/RGBA16",
            ));
        }
    };
    let sample_format = decoder
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .map_err(decode_error)?;
    let planar = unsigned_tag(&mut decoder, Tag::PlanarConfiguration)?
        .unwrap_or(PlanarConfiguration::Chunky.to_u16());
    if planar != PlanarConfiguration::Chunky.to_u16()
        || sample_format.is_some_and(|formats| {
            formats.is_empty()
                || formats
                    .iter()
                    .any(|&format| format != SampleFormat::Uint.to_u16())
        })
    {
        return Err(unsupported(
            "TIFF requires interleaved unsigned RGB(A) channels",
        ));
    }
    let compression =
        unsigned_tag(&mut decoder, Tag::Compression)?.unwrap_or(CompressionMethod::None.to_u16());
    let predictor = unsigned_tag(&mut decoder, Tag::Predictor)?.unwrap_or(Predictor::None.to_u16());
    let deflate = compression == CompressionMethod::Deflate.to_u16()
        || compression == CompressionMethod::OldDeflate.to_u16();
    if !matches!(decoder.get_chunk_type(), ChunkType::Strip)
        || !(compression == CompressionMethod::None.to_u16() || deflate)
        || !(predictor == Predictor::None.to_u16()
            || deflate && predictor == Predictor::Horizontal.to_u16())
    {
        return Err(unsupported(
            "TIFF requires uncompressed or Deflate strips with a supported predictor",
        ));
    }
    let invalid_profile = |error: tiff::TiffError| {
        Error::new("invalid_profile", error.to_string()).field("interpretation.profile")
    };
    let icc = decoder
        .find_tag(Tag::IccProfile)
        .map_err(invalid_profile)?
        .map(|tag| tag.into_u8_vec())
        .transpose()
        .map_err(invalid_profile)?;
    if icc.as_ref().is_some_and(|profile| profile.len() < 128) {
        return Err(
            Error::new("invalid_profile", "TIFF ICC profile header is incomplete")
                .field("interpretation.profile"),
        );
    }
    let (transfer, interpretation_basis, transform_icc) =
        resolve_color(icc.as_deref(), requested, bit_depth)?;
    let orientation = unsigned_tag(&mut decoder, Tag::Orientation)?.unwrap_or(1);
    if !(1..=8).contains(&orientation) {
        return Err(Error::new(
            "invalid_orientation",
            "TIFF orientation must be between 1 and 8",
        )
        .field("interpretation.orientation"));
    }
    let (width, height) = decoder.dimensions().map_err(decode_error)?;
    let count = check_dimensions(width, height)?;
    let decoded_bytes = count * usize::from(samples) * usize::from(bit_depth / 8);
    let mut limits = Limits::default();
    limits.decoding_buffer_size = limits.decoding_buffer_size.max(decoded_bytes);
    limits.intermediate_buffer_size = limits.intermediate_buffer_size.max(decoded_bytes);
    let mut decoder = decoder.with_limits(limits);
    let mut pixels = match decoder.read_image().map_err(decode_error)? {
        DecodingResult::U8(values) if bit_depth == 8 => unpack(&values, samples, count, 255.0)?,
        DecodingResult::U16(values) if bit_depth == 16 => unpack(&values, samples, count, 65535.0)?,
        _ => {
            return Err(decode_error(
                "TIFF sample storage does not match the declared bit depth",
            ));
        }
    };
    if let Some(profile) = icc.as_ref().filter(|_| transform_icc) {
        apply_icc(&mut pixels, false, profile)?;
    }
    let linear = transfer == Transfer::Linear;
    let decoder = if linear && !deflate && alpha == Alpha::None && icc.is_none() {
        LEGACY_DECODER
    } else {
        DECODER
    };
    let decoder = if transform_icc {
        format!("{decoder}+moxcms-0.8.1/relative-colorimetric-f32-v1")
    } else {
        decoder.into()
    };
    Ok(DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: "tiff".into(),
            interpretation: Interpretation {
                domain: if linear {
                    InputDomain::SceneLinear
                } else {
                    InputDomain::DisplayReferred
                },
                width,
                height,
                orientation: orientation as u8,
                bit_depth,
                profile: if linear {
                    LINEAR_SRGB.into()
                } else {
                    SRGB.into()
                },
                transfer,
                alpha,
                decoder,
            },
            interpretation_basis: interpretation_basis.into(),
            icc_digest: icc.as_deref().map(sha256),
            raw: None,
        },
        pixels: DecodedPixels::Raster(pixels),
    })
}

fn resolve_color(
    icc: Option<&[u8]>,
    requested: Option<&str>,
    bit_depth: u8,
) -> QResult<(Transfer, &'static str, bool)> {
    let error = |message| Error::new("unsupported_interpretation", message).field("interpretation");
    if !matches!(requested, None | Some(SRGB | LINEAR_SRGB)) {
        return Err(error("Choose srgb-v1 or scene-linear-srgb-v1"));
    }
    if let Some(profile) = icc {
        let linear = profile == output_icc(Transfer::Linear).map_err(decode_error)?;
        if linear {
            if bit_depth != 16 || requested == Some(SRGB) {
                return Err(error(
                    "The embedded linear sRGB TIFF profile requires 16-bit samples and a matching interpretation",
                ));
            }
            return Ok((Transfer::Linear, "embedded-linear-srgb-v1", false));
        }
        if requested == Some(LINEAR_SRGB) {
            return Err(error(
                "A scene-linear TIFF requires the verified embedded linear ICC profile or explicit untagged samples",
            ));
        }
        let exact_srgb = profile == output_icc(Transfer::Srgb).map_err(decode_error)?;
        return Ok((Transfer::Srgb, "embedded-icc-v1", !exact_srgb));
    }
    match requested {
        Some(LINEAR_SRGB) if bit_depth == 16 => Ok((Transfer::Linear, "caller-defined-v1", false)),
        Some(SRGB) => Ok((Transfer::Srgb, "caller-defined-v1", false)),
        _ => Err(error(
            "Untagged TIFF requires explicit srgb-v1 or 16-bit scene-linear-srgb-v1 interpretation",
        )),
    }
}

fn unpack<T: Copy + Into<f32>>(
    values: &[T],
    channels: u16,
    count: usize,
    maximum: f32,
) -> QResult<Vec<[f32; 4]>> {
    let channels = usize::from(channels);
    if values.len() != channels * count {
        return Err(decode_error(
            "TIFF sample count does not match the declared dimensions",
        ));
    }
    Ok(values
        .chunks_exact(channels)
        .map(|pixel| {
            let mut rgba = [1.; 4];
            for (channel, &sample) in rgba.iter_mut().zip(pixel) {
                *channel = sample.into() / maximum;
            }
            rgba
        })
        .collect())
}

type TiffDecoder<'a> = Decoder<Cursor<&'a [u8]>>;

fn unsigned_tag(decoder: &mut TiffDecoder<'_>, tag: Tag) -> QResult<Option<u16>> {
    decoder.find_tag_unsigned(tag).map_err(decode_error)
}

fn has_any_tag(decoder: &mut TiffDecoder<'_>, tags: &[Tag]) -> QResult<bool> {
    for tag in tags {
        if decoder.find_tag(*tag).map_err(decode_error)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}
