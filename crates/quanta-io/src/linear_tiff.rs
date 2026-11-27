//! The verified single-plane, uncompressed scene-linear RGB16 TIFF path.

use std::io::Cursor;

use quanta_core::{Alpha, Error, InputDomain, Interpretation, QResult, Transfer};
use tiff::{
    ColorType,
    decoder::{ChunkType, Decoder, DecodingResult},
    tags::{CompressionMethod, PlanarConfiguration, Predictor, SampleFormat, Tag},
};

use crate::{
    DecodedImage, DecodedPixels, ImageInfo, LINEAR_SRGB, check_dimensions, decode_error,
    unsupported,
};

pub(crate) const DECODER: &str = "tiff-0.11.3-rgb16-v1";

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
    // DNG identifiers and calibration tags stay outside the rendered TIFF adapter.
    let raw_tags = [33421, 33422, 50706, 50707, 50708, 50710, 50714, 50717].map(Tag::Unknown);
    if has_any_tag(&mut decoder, &raw_tags)? {
        return Err(unsupported("TIFF contains RAW or DNG metadata"));
    }
    // TIFF colorimetry and EXIF ColorSpace are outside the untagged RGB16 matrix.
    let color_tags = [
        Tag::IccProfile,
        Tag::ExifDirectory,
        Tag::Unknown(301), // TransferFunction
        Tag::Unknown(318), // WhitePoint
        Tag::Unknown(319), // PrimaryChromaticities
        Tag::Unknown(342), // TransferRange
        Tag::Unknown(532), // ReferenceBlackWhite
    ];
    if has_any_tag(&mut decoder, &color_tags)? {
        return Err(
            unsupported("TIFF must use the explicit untagged scene-linear profile")
                .field("interpretation"),
        );
    }
    let color = decoder.colortype().map_err(decode_error)?;
    let samples = unsigned_tag(&mut decoder, Tag::SamplesPerPixel)?.unwrap_or(1);
    let sample_format = decoder
        .find_tag_unsigned_vec::<u16>(Tag::SampleFormat)
        .map_err(decode_error)?;
    let planar = unsigned_tag(&mut decoder, Tag::PlanarConfiguration)?
        .unwrap_or(PlanarConfiguration::Chunky.to_u16());
    if color != ColorType::RGB(16)
        || samples != 3
        || planar != PlanarConfiguration::Chunky.to_u16()
        || sample_format.is_some_and(|formats| {
            formats.is_empty()
                || formats
                    .iter()
                    .any(|format| *format != SampleFormat::Uint.to_u16())
        })
        || has_any_tag(&mut decoder, &[Tag::ExtraSamples])?
    {
        return Err(unsupported(
            "TIFF must contain three interleaved unsigned 16-bit RGB channels",
        ));
    }
    let compression =
        unsigned_tag(&mut decoder, Tag::Compression)?.unwrap_or(CompressionMethod::None.to_u16());
    let predictor = unsigned_tag(&mut decoder, Tag::Predictor)?.unwrap_or(Predictor::None.to_u16());
    if compression != CompressionMethod::None.to_u16()
        || predictor != Predictor::None.to_u16()
        || !matches!(decoder.get_chunk_type(), ChunkType::Strip)
    {
        return Err(unsupported("TIFF must use uncompressed strips"));
    }
    if requested != Some(LINEAR_SRGB) {
        return Err(Error::new(
            "unsupported_interpretation",
            "TIFF requires the explicit scene-linear-srgb-v1 interpretation",
        )
        .field("interpretation"));
    }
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
    let DecodingResult::U16(samples) = decoder.read_image().map_err(decode_error)? else {
        return Err(decode_error(
            "TIFF decoder did not return unsigned 16-bit RGB samples",
        ));
    };
    if samples.len() != 3 * count {
        return Err(decode_error(
            "TIFF sample count does not match the declared dimensions",
        ));
    }
    let pixels = samples
        .chunks_exact(3)
        .map(|channels| {
            let unit = |value| f32::from(value) / f32::from(u16::MAX);
            [unit(channels[0]), unit(channels[1]), unit(channels[2]), 1.0]
        })
        .collect();
    Ok(DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: "tiff".into(),
            interpretation: Interpretation {
                domain: InputDomain::SceneLinear,
                width,
                height,
                orientation: orientation as u8,
                bit_depth: 16,
                profile: LINEAR_SRGB.into(),
                transfer: Transfer::Linear,
                alpha: Alpha::None,
                decoder: DECODER.into(),
            },
            interpretation_basis: "caller-defined-v1".into(),
            icc_digest: None,
            raw: None,
        },
        pixels: DecodedPixels::Raster(pixels),
    })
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
