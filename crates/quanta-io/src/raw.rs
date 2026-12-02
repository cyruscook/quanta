use std::{
    io::Cursor,
    panic::{AssertUnwindSafe, catch_unwind},
};

use quanta_core::{Alpha, Error, InputDomain, Interpretation, QResult, Transfer, digest_json};
use rawler::{
    RawImage, RawImageData,
    bits::Endian,
    decoders::RawDecodeParams,
    decompressors::ljpeg::LjpegDecompressor,
    formats::tiff::{IFD, Value},
    imgop::xyz::Illuminant,
    rawimage::RawPhotometricInterpretation,
    rawsource::RawSource,
    tags::{DngTag, TiffCommonTag},
};

use crate::{
    DecodedImage, DecodedPixels, ImageInfo, RawInfo, RawLayout, RawPlane,
    camera_dng::{self, CameraDng},
    check_dimensions, decode_error, raf, unsupported, valid_xtrans_pattern,
};

pub(crate) const DECODER: &str = "rawler-0.8.0/ae01bcb2d0f8a74f9dfbb9f7b5c7e315c8e668b7";
pub(crate) const CANON_MODE: &str = "full-size-14bit-bayer-v1";
pub(crate) const DNG_BAYER: &str = "uncompressed-16bit-bayer-v1";
pub(crate) const DNG_LINEAR: &str = "uncompressed-16bit-linear-rgb-v1";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Canon7d,
    DngBayer,
    DngLinear,
    CameraDng(CameraDng),
    Raf(raf::Recording),
}

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Self::Canon7d => CANON_MODE,
            Self::DngBayer => DNG_BAYER,
            Self::DngLinear => DNG_LINEAR,
            Self::CameraDng(camera) => camera.name(),
            Self::Raf(recording) => recording.mode,
        }
    }
}

pub(crate) fn decode(
    bytes: &[u8],
    requested: Option<&str>,
    max_pixels: u64,
) -> QResult<DecodedImage> {
    // Upstream RAW decoders can panic on malformed internal TIFF tags and compressed data.
    // Keep the fallible third-party boundary outside document mutation.
    catch_unwind(AssertUnwindSafe(|| {
        decode_inner(bytes, requested, max_pixels)
    }))
    .map_err(|_| decode_error("RAW decoder rejected malformed source data"))?
}

fn decode_inner(bytes: &[u8], requested: Option<&str>, max_pixels: u64) -> QResult<DecodedImage> {
    if bytes.starts_with(raf::SIGNATURE) {
        reject_raw_override(requested)?;
        let recording = raf::preflight(bytes)?;
        let sensor_limit = match recording.crop {
            Some([left, top, right, bottom]) => {
                crate::check_raster_dimensions(right - left, bottom - top, max_pixels)?;
                crate::cropped_raf_sensor_pixel_limit(max_pixels)
            }
            None => max_pixels,
        };
        crate::check_raster_dimensions(
            recording.dimensions[0],
            recording.dimensions[1],
            sensor_limit,
        )?;
        let source = RawSource::new_from_slice(bytes);
        let raw = rawler::decode(&source, &RawDecodeParams::default()).map_err(decode_error)?;
        return adapt(raw, Mode::Raf(recording), recording.orientation, None);
    }
    let big_endian = bytes.starts_with(b"MM");
    let endian = if big_endian {
        Endian::Big
    } else {
        Endian::Little
    };
    let offset = |start| -> QResult<u32> {
        let data = bytes
            .get(start..start + 4)
            .ok_or_else(|| decode_error("Truncated TIFF header"))?;
        let array = [data[0], data[1], data[2], data[3]];
        Ok(if big_endian {
            u32::from_be_bytes(array)
        } else {
            u32::from_le_bytes(array)
        })
    };
    let root =
        IFD::new(&mut Cursor::new(bytes), offset(4)?, 0, 0, endian, &[]).map_err(decode_error)?;
    let mut forward = None;
    let mode = if root.has_entry(DngTag::DNGVersion) {
        let cam = match make_model(&root) {
            (Some("RaspberryPi"), Some("RP_imx477")) => Some(CameraDng::RaspberryPiHq),
            (Some("Canon"), Some("Canon EOS 5D Mark III")) => Some(CameraDng::Canon5d3Adobe),
            _ => None,
        };
        if let Some(camera) = cam {
            let (w, h) = camera.dimensions();
            crate::check_raster_dimensions(w, h, max_pixels)?;
            forward = Some(camera.preflight(&root, bytes)?);
            Mode::CameraDng(camera)
        } else {
            preflight_dng(&root, bytes, max_pixels)?
        }
    } else if bytes.get(8..12) == Some(b"CR\x02\x00") {
        let raw = IFD::new(&mut Cursor::new(bytes), offset(12)?, 0, 0, endian, &[])
            .map_err(decode_error)?;
        crate::check_raster_dimensions(5360, 3516, max_pixels)?;
        preflight_cr2(&root, &raw, bytes)?;
        Mode::Canon7d
    } else {
        return super::linear_tiff::decode(bytes, requested, max_pixels);
    };
    reject_raw_override(requested)?;
    let raw = rawler::decode(
        &RawSource::new_from_slice(bytes),
        &RawDecodeParams::default(),
    )
    .map_err(decode_error)?;
    let orientation = tag_u32(&root, TiffCommonTag::Orientation as u16).unwrap_or(1);
    let orientation = u8::try_from(orientation)
        .ok()
        .filter(|n| (1..=8).contains(n))
        .ok_or_else(|| decode_error("Invalid RAW orientation"))?;
    adapt(raw, mode, orientation, forward)
}

fn reject_raw_override(requested: Option<&str>) -> QResult<()> {
    if requested.is_some() {
        return Err(Error::new(
            "unsupported_interpretation",
            "RAW source interpretation is defined by its verified camera mode",
        )
        .field("interpretation"));
    }
    Ok(())
}

fn preflight_cr2(root: &IFD, raw: &IFD, bytes: &[u8]) -> QResult<()> {
    if make_model(root) != (Some("Canon"), Some("Canon EOS 7D")) {
        return Err(unsupported("The verified CR2 camera is Canon EOS 7D"));
    }
    // Tag 0xc6c5 records the number of samples per photosite in Canon's raw IFD.
    // Canon sets it to 4 for the reduced color modes, whose rawler path also applies color processing.
    if tag_u32(raw, 0xc6c5) != Some(1) {
        return Err(unsupported_mode(
            "Canon EOS 7D reduced RAW mode is outside the verified Bayer mode",
        ));
    }
    let offset = tag_u32(raw, TiffCommonTag::StripOffsets as u16)
        .ok_or_else(|| decode_error("CR2 lacks the raw strip offset"))? as usize;
    let size = tag_u32(raw, TiffCommonTag::StripByteCounts as u16)
        .ok_or_else(|| decode_error("CR2 lacks the raw strip length"))? as usize;
    let end = offset
        .checked_add(size)
        .ok_or_else(|| decode_error("Invalid CR2 raw strip bounds"))?;
    let strip = bytes
        .get(offset..end)
        .ok_or_else(|| decode_error("Truncated CR2 raw strip"))?;
    let compressed = LjpegDecompressor::new(strip).map_err(decode_error)?;
    if (
        compressed.width(),
        compressed.height(),
        compressed.super_h(),
    ) != (5360, 3516, 1)
    {
        return Err(unsupported_mode(
            "CR2 sensor samples do not match the full-size Canon EOS 7D layout",
        ));
    }
    Ok(())
}

fn preflight_dng(root: &IFD, bytes: &[u8], max_pixels: u64) -> QResult<Mode> {
    if make_model(root) != (Some("Quanta"), Some("Quanta Reference Camera")) {
        return Err(unsupported_mode(
            "DNG camera profile is outside the verified Quanta reference modes",
        ));
    }
    if root.next_ifd != 0 || root.has_entry(TiffCommonTag::SubIFDs) {
        return Err(Error::new(
            "unsupported_plane",
            "Verified DNG modes contain one image directory",
        )
        .field("plane"));
    }
    let invalid = || {
        unsupported_mode("DNG tags do not match a verified uncompressed, calibrated, integer mode")
    };
    let value = |tag: TiffCommonTag| tag_u32(root, tag as u16);
    let tag = |number| tag_u32(root, number);
    let mode = match (
        value(TiffCommonTag::PhotometricInt),
        value(TiffCommonTag::SamplesPerPixel),
    ) {
        (Some(32803), Some(1)) => Mode::DngBayer,
        (Some(34892), Some(3)) => Mode::DngLinear,
        _ => return Err(invalid()),
    };
    let components = if mode == Mode::DngBayer { 1 } else { 3 };
    let width = value(TiffCommonTag::ImageWidth).ok_or_else(invalid)?;
    let height = value(TiffCommonTag::ImageLength).ok_or_else(invalid)?;
    let pixels = crate::check_raster_dimensions(width, height, max_pixels)?;
    if value(TiffCommonTag::Compression) != Some(1) || value(TiffCommonTag::RowsPerStrip) != Some(height)
        || tag(284).unwrap_or(1) != 1 || value(TiffCommonTag::NewSubFileType).unwrap_or(0) != 0
        || !matches!(root.get_entry(TiffCommonTag::BitsPerSample).map(|entry| &entry.value), Some(Value::Short(depths)) if depths.len() == components && depths.iter().all(|&depth| depth == 16))
        || root.get_entry(TiffCommonTag::SampleFormat).is_some_and(|entry| !matches!(&entry.value, Value::Short(values) if values.len() == components && values.iter().all(|&value| value == 1)))
        || !matches!(root.get_entry(DngTag::DNGVersion).map(|entry| &entry.value), Some(Value::Byte(version)) if version.as_slice() == [1, 4, 0, 0])
        || tag(DngTag::CalibrationIlluminant1 as u16) != Some(21)
        || !matches!(root.get_entry(DngTag::ColorMatrix1).map(|entry| &entry.value), Some(Value::SRational(matrix)) if matrix.len() == 9)
        || !matches!(root.get_entry(DngTag::AsShotNeutral).map(|entry| &entry.value), Some(Value::Rational(neutral)) if neutral.len() == 3)
        || [DngTag::LinearizationTable, DngTag::BlackLevelDeltaH, DngTag::BlackLevelDeltaV, DngTag::OpcodeList1,
            DngTag::OpcodeList2, DngTag::OpcodeList3, DngTag::AnalogBalance, DngTag::CameraCalibration1,
            DngTag::CameraCalibration2, DngTag::ColorMatrix2, DngTag::ForwardMatrix1, DngTag::ForwardMatrix2]
            .into_iter().any(|tag| root.has_entry(tag))
    {
        return Err(invalid());
    }
    if mode == Mode::DngBayer {
        let valid_pattern = |pattern: &[u8]| {
            matches!(
                pattern,
                [0, 1, 1, 2] | [2, 1, 1, 0] | [1, 0, 2, 1] | [1, 2, 0, 1]
            )
        };
        if !matches!(root.get_entry(TiffCommonTag::CFARepeatPatternDim).map(|entry| &entry.value), Some(Value::Short(dims)) if dims.as_slice() == [2, 2])
            || !matches!(root.get_entry(TiffCommonTag::CFAPattern).map(|entry| &entry.value), Some(Value::Byte(pattern)) if valid_pattern(pattern))
            || tag(DngTag::CFALayout as u16).unwrap_or(1) != 1
            || !matches!(root.get_entry(DngTag::CFAPlaneColor).map(|entry| &entry.value), Some(Value::Byte(colors)) if colors.as_slice() == [0, 1, 2])
        {
            return Err(invalid());
        }
    }
    let count = |tag: TiffCommonTag| root.get_entry(tag).map_or(0, |entry| entry.count());
    if count(TiffCommonTag::StripOffsets) != 1 || count(TiffCommonTag::StripByteCounts) != 1 {
        return Err(invalid());
    }
    let byte_count = value(TiffCommonTag::StripByteCounts).ok_or_else(invalid)? as usize;
    let offset = value(TiffCommonTag::StripOffsets).ok_or_else(invalid)? as usize;
    if byte_count != pixels * components * 2
        || offset
            .checked_add(byte_count)
            .is_none_or(|end| end > bytes.len())
    {
        return Err(decode_error("Invalid DNG raw strip size"));
    }
    Ok(mode)
}

fn make_model(root: &IFD) -> (Option<&str>, Option<&str>) {
    let string = |tag| {
        root.get_entry(tag)
            .and_then(|entry| entry.value.get_string().ok())
            .map(|text| text.trim_end())
    };
    (string(TiffCommonTag::Make), string(TiffCommonTag::Model))
}

pub(crate) fn tag_u32(root: &IFD, tag: u16) -> Option<u32> {
    root.entries.get(&tag)?.value.get_u32(0).ok().flatten()
}

fn adapt(
    raw: RawImage,
    mode: Mode,
    orientation: u8,
    forward: Option<[[f32; 3]; 3]>,
) -> QResult<DecodedImage> {
    let invalid =
        || unsupported_mode("Decoded RAW layout or calibration is outside the verified mode");
    let width = u32::try_from(raw.width).map_err(|_| invalid())?;
    let height = u32::try_from(raw.height).map_err(|_| invalid())?;
    let count = check_dimensions(width, height)?;
    let mut active_area = raw
        .active_area
        .map(|rect| {
            [
                rect.p.x as u32,
                rect.p.y as u32,
                (rect.p.x + rect.d.w) as u32,
                (rect.p.y + rect.d.h) as u32,
            ]
        })
        .unwrap_or([0, 0, width, height]);
    if mode == Mode::Canon7d {
        if (width, height, active_area) != (5360, 3516, [158, 51, 5360, 3516]) {
            return Err(invalid());
        }
        // Align the top boundary to the independently verified inclusive LibRaw sensor margin.
        active_area[1] = 52;
    }
    if let Mode::CameraDng(camera) = mode
        && ((width, height) != camera.dimensions() || active_area != [0, 0, width, height])
    {
        return Err(invalid());
    }
    if let Mode::Raf(recording) = mode {
        if [width, height] != recording.dimensions {
            return Err(invalid());
        }
        active_area = recording.crop.unwrap_or(active_area);
    }
    let [left, top, right, bottom] = active_area;
    if left >= right || top >= bottom || right > width || bottom > height {
        return Err(invalid());
    }
    let mut xtrans_black_levels = None;
    let (layout, black_levels, white_levels, bayer_black_levels, bayer_white_levels) =
        match (&raw.photometric, raw.cpp, mode) {
            (
                RawPhotometricInterpretation::Cfa(config),
                1,
                Mode::Canon7d | Mode::DngBayer | Mode::CameraDng(CameraDng::RaspberryPiHq),
            ) if (config.cfa.width, config.cfa.height) == (2, 2)
                && right - left >= 2
                && bottom - top >= 2 =>
            {
                let pattern =
                    std::array::from_fn(|site| config.cfa.color_at(site / 2, site % 2) as u8);
                if !matches!(
                    pattern,
                    [0, 1, 1, 2] | [2, 1, 1, 0] | [1, 0, 2, 1] | [1, 2, 0, 1]
                ) {
                    return Err(invalid());
                }
                let black = if mode != Mode::Canon7d {
                    raw.blacklevel.shift(left as usize, top as usize)
                } else {
                    raw.blacklevel.clone()
                };
                if !matches!(
                    (black.width, black.height, black.cpp, black.levels.len()),
                    (1, 1, 1, 1) | (2, 2, 1, 4)
                ) || raw.whitelevel.0.len() != 1
                {
                    return Err(invalid());
                }
                let black = black.as_bayer_array();
                let white = raw.whitelevel.as_bayer_array();
                if black
                    .into_iter()
                    .zip(white)
                    .any(|(black, white)| !valid_levels(black, white))
                {
                    return Err(invalid());
                }
                (
                    RawLayout::Bayer(pattern),
                    summarize_sites(pattern, black),
                    summarize_sites(pattern, white),
                    Some(black),
                    Some(white),
                )
            }
            (RawPhotometricInterpretation::Cfa(config), 1, Mode::Raf(_))
                if (config.cfa.width, config.cfa.height) == (6, 6)
                    && right - left >= 6
                    && bottom - top >= 6 =>
            {
                let pattern = std::array::from_fn(|y| {
                    std::array::from_fn(|x| config.cfa.color_at(y, x) as u8)
                });
                if !valid_xtrans_pattern(pattern) || raw.whitelevel.0.len() != 1 {
                    return Err(invalid());
                }
                let white = raw.whitelevel.0[0] as f32;
                let black = raw.blacklevel.as_vec();
                let black = match (
                    raw.blacklevel.width,
                    raw.blacklevel.height,
                    raw.blacklevel.cpp,
                    black.as_slice(),
                ) {
                    (1, 1, 1, [black]) => [[*black; 6]; 6],
                    (6, 6, 1, black) if black.len() == 36 => {
                        std::array::from_fn(|y| std::array::from_fn(|x| black[y * 6 + x]))
                    }
                    _ => return Err(invalid()),
                };
                if black
                    .iter()
                    .flatten()
                    .any(|&black| !valid_levels(black, white))
                {
                    return Err(invalid());
                }
                let mut sums = [0.0; 3];
                let mut counts = [0; 3];
                for (color, value) in pattern
                    .into_iter()
                    .flatten()
                    .zip(black.into_iter().flatten())
                {
                    sums[color as usize] += value;
                    counts[color as usize] += 1;
                }
                xtrans_black_levels = Some(black);
                (
                    RawLayout::XTrans(pattern),
                    std::array::from_fn(|c| sums[c] / counts[c] as f32),
                    [white; 3],
                    None,
                    None,
                )
            }
            (
                RawPhotometricInterpretation::LinearRaw,
                3,
                Mode::DngLinear | Mode::CameraDng(CameraDng::Canon5d3Adobe),
            ) => {
                let black: [f32; 3] = raw.blacklevel.as_vec().try_into().map_err(|_| invalid())?;
                let white: [f32; 3] = raw.whitelevel.as_vec().try_into().map_err(|_| invalid())?;
                if (
                    raw.blacklevel.width,
                    raw.blacklevel.height,
                    raw.blacklevel.cpp,
                ) != (1, 1, 3)
                    || black
                        .into_iter()
                        .zip(white)
                        .any(|(black, white)| !valid_levels(black, white))
                {
                    return Err(invalid());
                }
                (RawLayout::LinearRgb, black, white, None, None)
            }
            _ => return Err(invalid()),
        };
    if raw.wb_coeffs[..3]
        .iter()
        .any(|coefficient| !coefficient.is_finite() || *coefficient <= 0.0)
    {
        return Err(invalid());
    }
    let as_shot_wb = std::array::from_fn(|channel| raw.wb_coeffs[channel] / raw.wb_coeffs[1]);
    if as_shot_wb
        .iter()
        .any(|gain| !gain.is_finite() || *gain <= 0.0)
    {
        return Err(invalid());
    }
    let (profile_name, camera_to_xyz) = if let Some(forward) = forward {
        (camera_dng::PROFILE, forward)
    } else {
        let matrix = raw
            .color_matrix
            .get(&Illuminant::D65)
            .and_then(|matrix| <&[f32; 9]>::try_from(matrix.as_slice()).ok())
            .ok_or_else(invalid)?;
        (
            "raw-d65-matrix-v1",
            balanced_matrix(*matrix).ok_or_else(invalid)?,
        )
    };
    let RawImageData::Integer(samples) = raw.data else {
        return Err(invalid());
    };
    if samples.len() != count * raw.cpp {
        return Err(decode_error(
            "Decoded RAW sample count does not match the sensor dimensions",
        ));
    }
    let (format, bit_depth) = match mode {
        Mode::Canon7d => ("cr2", 14),
        Mode::Raf(recording) => ("raf", recording.bit_depth),
        Mode::CameraDng(camera) => ("dng", camera.bit_depth()),
        _ => ("dng", 16),
    };
    let profile_identity = (
        profile_name,
        DECODER,
        &raw.make,
        &raw.model,
        mode.name(),
        layout,
        camera_to_xyz,
    );
    let profile_digest = if matches!(mode, Mode::Raf(_)) {
        digest_json(&(
            profile_identity,
            active_area,
            xtrans_black_levels,
            white_levels,
            as_shot_wb,
            raf::DEMOSAIC,
        ))
    } else if forward.is_some() {
        digest_json(&(
            profile_identity,
            active_area,
            black_levels,
            white_levels,
            bayer_black_levels,
            bayer_white_levels,
            as_shot_wb,
        ))
    } else {
        digest_json(&profile_identity)
    };
    let supported_development = match layout {
        RawLayout::Bayer(_) => vec![
            "bilinear-demosaic-v1".into(),
            "demosaic".into(),
            "highlight_reconstruction".into(),
            "white_balance".into(),
            "exposure".into(),
        ],
        RawLayout::XTrans(_) => vec![
            raf::DEMOSAIC.into(),
            "highlight_reconstruction".into(),
            "white_balance".into(),
            "exposure".into(),
        ],
        RawLayout::LinearRgb => vec![
            "highlight_reconstruction".into(),
            "white_balance".into(),
            "exposure".into(),
        ],
    };
    let metadata = RawInfo {
        make: raw.make,
        model: raw.model,
        mode: mode.name().into(),
        width,
        height,
        active_area,
        layout,
        black_levels,
        white_levels,
        bayer_black_levels,
        bayer_white_levels,
        xtrans_black_levels,
        as_shot_wb,
        camera_to_xyz,
        profile_digest: profile_digest.clone(),
        calibration_applied: false,
        supported_development,
    };
    Ok(DecodedImage {
        info: ImageInfo {
            plane: 0,
            format: format.into(),
            interpretation_basis: "verified-raw-mode-v1".into(),
            icc_digest: None,
            interpretation: Interpretation {
                domain: InputDomain::Raw,
                width: right - left,
                height: bottom - top,
                orientation,
                bit_depth,
                profile: format!("{profile_name}:{profile_digest}"),
                transfer: Transfer::Linear,
                alpha: Alpha::None,
                decoder: DECODER.into(),
            },
            raw: Some(metadata),
        },
        pixels: DecodedPixels::Raw(RawPlane {
            samples,
            width,
            height,
            active_area,
            layout,
            black_levels,
            white_levels,
            bayer_black_levels,
            bayer_white_levels,
            xtrans_black_levels,
            as_shot_wb,
            camera_to_xyz,
        }),
    })
}

fn valid_levels(black: f32, white: f32) -> bool {
    black.is_finite()
        && black >= 0.0
        && white.is_finite()
        && white > black
        && white <= f32::from(u16::MAX)
}

fn summarize_sites(pattern: [u8; 4], levels: [f32; 4]) -> [f32; 3] {
    let mut summary = [0.0; 3];
    for (channel, level) in pattern.into_iter().zip(levels) {
        summary[usize::from(channel)] += level;
    }
    summary[1] *= 0.5;
    summary
}

fn balanced_matrix([a, b, c, d, e, f, g, h, i]: [f32; 9]) -> Option<[[f32; 3]; 3]> {
    let inverse_cofactors = [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ];
    let determinant =
        a * inverse_cofactors[0][0] + b * inverse_cofactors[1][0] + c * inverse_cofactors[2][0];
    if !determinant.is_finite() || determinant.abs() < 1e-8 {
        return None;
    }
    let d65 = [0.95047, 1.0, 1.08883];
    let scaling = [[a, b, c], [d, e, f], [g, h, i]]
        .map(|row| row[0] * d65[0] + row[1] * d65[1] + row[2] * d65[2]);
    if scaling
        .iter()
        .any(|component| !component.is_finite() || *component <= 0.0)
    {
        return None;
    }
    let matrix = inverse_cofactors
        .map(|row| std::array::from_fn(|col| (row[col] / determinant) * scaling[col]));
    matrix
        .iter()
        .flatten()
        .all(|component| component.is_finite())
        .then_some(matrix)
}

pub(crate) fn unsupported_mode(message: &'static str) -> Error {
    Error::new("unsupported_recording_mode", message).field("source")
}
