//! Camera recording modes qualified against independent DNG container and LibRaw sample data.

use std::{collections::BTreeSet, io::Cursor};

use quanta_core::{Error, QResult};
use rawler::{
    formats::tiff::{IFD, Value},
    tags::{DngTag, TiffCommonTag},
};

use crate::{
    check_dimensions, decode_error,
    raw::{tag_u32, unsupported_mode},
};

pub(crate) const PI_MODE: &str = "pydng-full-size-12bit-bayer-v1";
pub(crate) const ADOBE_MODE: &str = "adobe-uncompressed-16bit-linear-rgb-v1";
pub(crate) const PROFILE: &str = "dng-forward-matrix-d65-bradford-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CameraDng {
    RaspberryPiHq,
    Canon5d3Adobe,
}

impl CameraDng {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::RaspberryPiHq => PI_MODE,
            Self::Canon5d3Adobe => ADOBE_MODE,
        }
    }

    pub(crate) fn dimensions(self) -> (u32, u32) {
        match self {
            Self::RaspberryPiHq => (4056, 3040),
            Self::Canon5d3Adobe => (3960, 2640),
        }
    }

    pub(crate) fn bit_depth(self) -> u8 {
        match self {
            Self::RaspberryPiHq => 12,
            Self::Canon5d3Adobe => 16,
        }
    }

    pub(crate) fn preflight(self, root: &IFD, bytes: &[u8]) -> QResult<[[f32; 3]; 3]> {
        let invalid =
            || unsupported_mode("DNG tags do not match the verified camera recording mode");
        if !matches!(root.get_entry(DngTag::DNGVersion).map(|entry| &entry.value), Some(Value::Byte(version)) if version.as_slice() == [1, 4, 0, 0])
        {
            return Err(invalid());
        }
        let raw = photographic_ifd(root, bytes)?;
        let tag = |field: TiffCommonTag| tag_u32(&raw, field as u16);
        let (width, height) = self.dimensions();
        let pixels = check_dimensions(width, height)?;
        let mosaic = self == Self::RaspberryPiHq;
        let components = if mosaic { 1 } else { 3 };
        let photometric = if mosaic { 32803 } else { 34892 };
        let depth = self.bit_depth();
        if tag(TiffCommonTag::ImageWidth) != Some(width)
            || tag(TiffCommonTag::ImageLength) != Some(height)
            || tag(TiffCommonTag::PhotometricInt) != Some(photometric)
            || tag(TiffCommonTag::SamplesPerPixel) != Some(components as u32)
            || tag(TiffCommonTag::Compression) != Some(1)
            || tag_u32(&raw, 284).unwrap_or(1) != 1 // PlanarConfiguration
            || tag_u32(&raw, 266).unwrap_or(1) != 1 // FillOrder
            || tag(TiffCommonTag::Predictor).unwrap_or(1) != 1
            || !matches!(raw.get_entry(TiffCommonTag::BitsPerSample).map(|entry| &entry.value), Some(Value::Short(depths)) if depths.len() == components && depths.iter().all(|&bits| bits == u16::from(depth)))
            || raw.get_entry(TiffCommonTag::SampleFormat).is_some_and(|entry| !matches!(&entry.value, Value::Short(samples) if samples.len() == components && samples.iter().all(|&sample| sample == 1)))
            || raw.get_entry(TiffCommonTag::BlackLevels).map(|entry| entry.count()) != Some(components as u32)
            || raw.get_entry(DngTag::WhiteLevel).map(|entry| entry.count()) != Some(components as u32)
            || tag_u32(&raw, DngTag::ColumnInterleaveFactor as u16).unwrap_or(1) != 1
            || tag_u32(&raw, DngTag::RowInterleaveFactor as u16).unwrap_or(1) != 1
        {
            return Err(invalid());
        }
        let size = pixels * components * usize::from(depth) / 8;
        if mosaic {
            if tag(TiffCommonTag::TileWidth) != Some(width)
                || tag(TiffCommonTag::TileLength) != Some(height)
                || raw.has_entry(TiffCommonTag::StripOffsets)
                || tag_u32(&raw, DngTag::CFALayout as u16).unwrap_or(1) != 1
                || !matches!(raw.get_entry(TiffCommonTag::CFARepeatPatternDim).map(|entry| &entry.value), Some(Value::Short(dims)) if dims.as_slice() == [2, 2])
                || !matches!(raw.get_entry(TiffCommonTag::CFAPattern).map(|entry| &entry.value), Some(Value::Byte(pattern)) if pattern.as_slice() == [2, 1, 1, 0])
                || raw.get_entry(DngTag::CFAPlaneColor).is_some_and(|entry| !matches!(&entry.value, Value::Byte(planes) if planes.as_slice() == [0, 1, 2]))
            {
                return Err(invalid());
            }
            validate_storage(
                &raw,
                TiffCommonTag::TileOffsets,
                TiffCommonTag::TileByteCounts,
                size,
                bytes.len(),
            )?;
        } else {
            if tag(TiffCommonTag::RowsPerStrip) != Some(height)
                || raw.has_entry(TiffCommonTag::TileOffsets)
            {
                return Err(invalid());
            }
            validate_storage(
                &raw,
                TiffCommonTag::StripOffsets,
                TiffCommonTag::StripByteCounts,
                size,
                bytes.len(),
            )?;
        }
        if [
            DngTag::LinearizationTable,
            DngTag::BlackLevelDeltaH,
            DngTag::BlackLevelDeltaV,
            DngTag::OpcodeList1,
            DngTag::OpcodeList2,
            DngTag::OpcodeList3,
        ]
        .iter()
        .any(|tag| raw.has_entry(*tag) || root.has_entry(*tag))
        {
            return Err(invalid());
        }
        if tag_u32(root, DngTag::CalibrationIlluminant2 as u16) != Some(21)
            || matrix_tag(root, DngTag::ColorMatrix2).is_none()
            || !matches!(root.get_entry(DngTag::AsShotNeutral).map(|entry| &entry.value), Some(Value::Rational(neutral)) if neutral.len() == 3 && neutral.iter().all(|value| value.as_f32().is_finite() && value.as_f32() > 0.0))
            || root.get_entry(DngTag::AnalogBalance).is_some_and(|entry| !matches!(&entry.value, Value::Rational(gains) if gains.len() == 3 && gains.iter().all(|gain| gain.as_f32().is_finite() && gain.as_f32() > 0.0)))
            || [DngTag::CameraCalibration1, DngTag::CameraCalibration2].iter().any(|tag| root.has_entry(*tag) && !diagonal_calibration(matrix_tag(root, *tag)))
        {
            return Err(invalid());
        }
        let forward = matrix_tag(root, DngTag::ForwardMatrix2).ok_or_else(invalid)?;
        to_d65(forward).ok_or_else(invalid)
    }
}

fn photographic_ifd(root: &IFD, bytes: &[u8]) -> QResult<IFD> {
    let multiple = || {
        Error::new(
            "unsupported_plane",
            "DNG requires one full-resolution photographic plane with optional reduced previews",
        )
        .field("plane")
    };
    if root.next_ifd != 0 {
        return Err(multiple());
    }
    let mut photographic = Vec::new();
    let mut add = |ifd: IFD| -> QResult<()> {
        if ifd.next_ifd != 0 || ifd.offset != root.offset && ifd.has_entry(TiffCommonTag::SubIFDs) {
            return Err(multiple());
        }
        let kind = tag_u32(&ifd, TiffCommonTag::NewSubFileType as u16).unwrap_or(0);
        match kind {
            0 => photographic.push(ifd),
            1 => {} // An explicitly tagged reduced-resolution preview.
            _ => return Err(multiple()),
        }
        Ok(())
    };
    add(root.clone())?;
    if let Some(entry) = root.get_entry(TiffCommonTag::SubIFDs) {
        let Value::Long(offsets) = &entry.value else {
            return Err(multiple());
        };
        if offsets.len() > 16 {
            return Err(multiple());
        }
        let mut seen = BTreeSet::from([root.offset]);
        for &offset in offsets {
            if !seen.insert(offset) {
                return Err(multiple());
            }
            let child = IFD::new(&mut Cursor::new(bytes), offset, 0, 0, root.endian, &[])
                .map_err(decode_error)?;
            add(child)?;
        }
    }
    if photographic.len() != 1 {
        return Err(multiple());
    }
    Ok(photographic.pop().expect("one photographic directory"))
}

fn validate_storage(
    ifd: &IFD,
    offset: TiffCommonTag,
    count: TiffCommonTag,
    expected: usize,
    file_len: usize,
) -> QResult<()> {
    let scalar = |tag: TiffCommonTag| {
        ifd.get_entry(tag)
            .filter(|entry| entry.count() == 1)
            .and_then(|entry| entry.value.get_u32(0).ok().flatten())
            .map(|value| value as usize)
    };
    let start =
        scalar(offset).ok_or_else(|| decode_error("DNG lacks one verified raw plane offset"))?;
    if scalar(count) != Some(expected)
        || start.checked_add(expected).is_none_or(|end| end > file_len)
    {
        return Err(decode_error(
            "DNG raw plane storage size differs from the verified mode",
        ));
    }
    Ok(())
}

fn matrix_tag(root: &IFD, tag: DngTag) -> Option<[[f32; 3]; 3]> {
    let Value::SRational(values) = &root.get_entry(tag)?.value else {
        return None;
    };
    if values.len() != 9 {
        return None;
    }
    let matrix = std::array::from_fn(|row| {
        std::array::from_fn(|column| {
            let ratio = values[row * 3 + column];
            ratio.n as f32 / ratio.d as f32
        })
    });
    matrix
        .iter()
        .flatten()
        .all(|sample| sample.is_finite())
        .then_some(matrix)
}

fn diagonal_calibration(matrix: Option<[[f32; 3]; 3]>) -> bool {
    matrix.is_some_and(|matrix| {
        matrix.iter().enumerate().all(|(row, values)| {
            values.iter().enumerate().all(|(column, &value)| {
                if row == column {
                    value > 0.0
                } else {
                    value == 0.0
                }
            })
        })
    })
}

fn to_d65(forward: [[f32; 3]; 3]) -> Option<[[f32; 3]; 3]> {
    // DNG ForwardMatrix2 maps balanced reference camera channels to XYZ D50. Positive
    // diagonal analog and camera calibrations cancel when channels are normalized by
    // the as-shot neutral. Apply fixed Bradford D50→D65 and normalize the rounded
    // forward coefficients so a balanced camera neutral reproduces the D65 white point.
    let bradford = [
        [0.9555766, -0.0230393, 0.0631636],
        [-0.0282895, 1.0099416, 0.0210077],
        [0.0122982, -0.020483, 1.3299098],
    ];
    let d65 = [0.95047, 1.0, 1.08883];
    let mut matrix = bradford.map(|row| {
        std::array::from_fn::<_, 3, _>(|channel| {
            row[0] * forward[0][channel]
                + row[1] * forward[1][channel]
                + row[2] * forward[2][channel]
        })
    });
    for (row, white) in matrix.iter_mut().zip(d65) {
        let neutral = row.iter().sum::<f32>();
        if !neutral.is_finite() || neutral <= 0.0 {
            return None;
        }
        *row = row.map(|value| value * white / neutral);
    }
    let [a, b, c] = matrix;
    let determinant = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]);
    (determinant.is_finite() && determinant.abs() > 1e-8).then_some(matrix)
}
