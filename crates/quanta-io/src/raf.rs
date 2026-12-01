//! Fujifilm RAF container and X-Trans recording modes.

use std::io::Cursor;

use quanta_core::QResult;
use rawler::{
    decoders::raf::{FujiIFD, RafTags, parse_raf_format},
    formats::tiff::{IFD, Value},
    rawsource::RawSource,
    tags::TiffCommonTag,
};

use crate::{
    check_dimensions, decode_error,
    raw::{tag_u32, unsupported_mode},
    valid_xtrans_pattern,
};

pub const SIGNATURE: &[u8] = b"FUJIFILMCCD-RAW ";
pub const UNCOMPRESSED: &str = "x-trans-uncompressed-v1";
pub const LOSSLESS: &str = "x-trans-lossless-compressed-v1";
pub const LOSSY: &str = "x-trans-lossy-compressed-v1";
pub const DEMOSAIC: &str = "x-trans-markesteijn-3-pass-v1";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recording {
    pub mode: &'static str,
    pub bit_depth: u8,
    pub dimensions: [u32; 2],
    pub crop: Option<[u32; 4]>,
    pub orientation: u8,
}

pub(crate) fn preflight(bytes: &[u8]) -> QResult<Recording> {
    let invalid = || decode_error("Invalid or truncated Fujifilm RAF container");
    let section = |index| -> QResult<&[u8]> {
        let pair = bytes.get(index..index + 8).ok_or_else(invalid)?;
        let start = u32::from_be_bytes(pair[..4].try_into().unwrap());
        let size = u32::from_be_bytes(pair[4..].try_into().unwrap());
        let end = start.checked_add(size).ok_or_else(invalid)?;
        bytes.get(start as usize..end as usize).ok_or_else(invalid)
    };
    let preview = section(84)?;
    let directory = section(92)?;
    let raw_section = section(100)?;
    if preview.len() < 20 || directory.len() < 4 || raw_section.len() < 8 {
        return Err(invalid());
    }
    let meta = parse_raf_format(&RawSource::new_from_slice(directory), 0).map_err(decode_error)?;
    let pattern = meta.get_entry(RafTags::XTransLayout).and_then(|entry| {
        let Value::Byte(values) = &entry.value else {
            return None;
        };
        (values.len() == 36)
            .then(|| std::array::from_fn(|y| std::array::from_fn(|x| values[35 - y * 6 - x])))
    });
    if !pattern.is_some_and(valid_xtrans_pattern) {
        return Err(unsupported_mode(
            "RAF must contain a supported Fujifilm X-Trans mosaic",
        ));
    }
    let root = IFD::new_root_with_correction(
        &mut Cursor::new(raw_section),
        0,
        0,
        0,
        10,
        &[FujiIFD::FujiIFD as u16],
    )
    .map_err(decode_error)?;
    let raw = root
        .find_first_ifd_with_tag(FujiIFD::StripOffsets)
        .ok_or_else(invalid)?;
    let read = |tag: FujiIFD| tag_u32(raw, tag as u16).ok_or_else(invalid);
    let width = read(FujiIFD::RawImageFullWidth)?;
    let height = read(FujiIFD::RawImageFullHeight)?;
    // Rawler's Fuji decompressor accepts dimensions through 0x3000.
    if !(6..=0x3000).contains(&width) || !(6..=0x3000).contains(&height) {
        return Err(invalid());
    }
    let count = check_dimensions(width, height)?;
    let start = raw
        .base
        .checked_add(read(FujiIFD::StripOffsets)?)
        .ok_or_else(invalid)? as usize;
    let size = read(FujiIFD::StripByteCounts)? as usize;
    let end = start.checked_add(size).ok_or_else(invalid)?;
    let strip = raw_section.get(start..end).ok_or_else(invalid)?;
    let bit_depth = u8::try_from(read(FujiIFD::BitsPerSample)?).map_err(|_| invalid())?;
    if !matches!(bit_depth, 12 | 14 | 16) {
        return Err(unsupported_mode(
            "Unsupported Fujifilm X-Trans recording depth",
        ));
    }
    let mode = if size < count * usize::from(bit_depth) / 8 {
        let header = strip.get(..16).ok_or_else(invalid)?;
        if !header.starts_with(b"IS")
            || header[3] != 16
            || header[4] != bit_depth
            || u32::from(u16::from_be_bytes([header[5], header[6]])) != height
            || u32::from(u16::from_be_bytes([header[9], header[10]])) != width
        {
            return Err(invalid());
        }
        match header[2] {
            0 => LOSSY,
            1 => LOSSLESS,
            _ => return Err(invalid()),
        }
    } else {
        let expected = if bit_depth == 12 {
            count * 3 / 2
        } else {
            count * 2
        };
        if size != expected || (bit_depth == 12 && !width.is_multiple_of(2)) {
            return Err(invalid());
        }
        UNCOMPRESSED
    };
    let pair = |tag| -> QResult<Option<[u32; 2]>> {
        match meta.get_entry(tag).map(|entry| &entry.value) {
            None => Ok(None),
            Some(Value::Short(values)) if values.len() == 2 => {
                Ok(Some([u32::from(values[1]), u32::from(values[0])]))
            }
            _ => Err(invalid()),
        }
    };
    let crop = match (
        pair(RafTags::RawImageCropTopLeft)?,
        pair(RafTags::RawImageCroppedSize)?,
    ) {
        (Some([x, y]), Some([w, h])) if w >= 6 && h >= 6 && x + w <= width && y + h <= height => {
            Some([x, y, x + w, y + h])
        }
        (None, None) => None,
        _ => return Err(invalid()),
    };
    let exif = IFD::new_root(&mut Cursor::new(preview), 12).map_err(decode_error)?;
    let orientation = tag_u32(&exif, TiffCommonTag::Orientation as u16).unwrap_or(1);
    let orientation = u8::try_from(orientation)
        .ok()
        .filter(|n| (1..=8).contains(n))
        .ok_or_else(invalid)?;
    Ok(Recording {
        mode,
        bit_depth,
        dimensions: [width, height],
        crop,
        orientation,
    })
}
