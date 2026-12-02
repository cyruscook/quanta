use crate::{Error, Frame, MAX_IMAGE_PIXELS, Result};

const MAGIC: &[u8; 8] = b"QDGRID01";
pub const RELATIVE_DEPTH_HEADER: usize = 32 + 3 * 64;
const MAX_GRID_EDGE: u32 = 1024;
pub const MAX_RELATIVE_DEPTH_BYTES: usize =
    RELATIVE_DEPTH_HEADER + MAX_GRID_EDGE as usize * MAX_GRID_EDGE as usize * 2;

/// Row-major UNORM16 little-endian inverse depth. Larger samples are nearer.
/// Raw extrema describe the normalization before quantization.
#[derive(Debug)]
pub struct RelativeDepthMap<'a> {
    pub grid_size: [u32; 2],
    pub frame_size: [u32; 2],
    pub frame: &'a str,
    pub input_digest: &'a str,
    pub model_digest: &'a str,
    pub raw_extrema: [f32; 2],
    pub samples: &'a [u8],
}

impl<'a> RelativeDepthMap<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        let (grid_size, frame_size, samples) = Self::grid_parts(bytes)?;
        let digest = |at| {
            let value = std::str::from_utf8(&bytes[at..at + 64]).map_err(|_| invalid())?;
            if value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                Ok(value)
            } else {
                Err(invalid())
            }
        };
        let raw_extrema = [
            f32::from_bits(word(bytes, 24)),
            f32::from_bits(word(bytes, 28)),
        ];
        if !raw_extrema.into_iter().all(f32::is_finite) || raw_extrema[0] > raw_extrema[1] {
            return Err(invalid());
        }
        Ok(Self {
            grid_size,
            frame_size,
            frame: digest(32)?,
            input_digest: digest(96)?,
            model_digest: digest(160)?,
            raw_extrema,
            samples,
        })
    }

    pub fn encode(
        frame: &Frame,
        input_digest: &str,
        model_digest: &str,
        grid_size: [u32; 2],
        raw_extrema: [f32; 2],
        samples: &[u8],
    ) -> Result<Vec<u8>> {
        if [frame.id.as_str(), input_digest, model_digest]
            .into_iter()
            .any(|digest| digest.len() != 64)
            || samples.len() > MAX_RELATIVE_DEPTH_BYTES - RELATIVE_DEPTH_HEADER
        {
            return Err(invalid());
        }
        let mut bytes = Vec::with_capacity(RELATIVE_DEPTH_HEADER + samples.len());
        bytes.extend_from_slice(MAGIC);
        for value in grid_size.into_iter().chain([frame.width, frame.height]) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in raw_extrema {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for digest in [frame.id.as_str(), input_digest, model_digest] {
            bytes.extend_from_slice(digest.as_bytes());
        }
        bytes.extend_from_slice(samples);
        RelativeDepthMap::parse(&bytes)?;
        Ok(bytes)
    }

    /// Read the sampling coordinates and payload without revalidating provenance on every pixel.
    pub fn grid_parts(bytes: &[u8]) -> Result<([u32; 2], [u32; 2], &[u8])> {
        if !(RELATIVE_DEPTH_HEADER..=MAX_RELATIVE_DEPTH_BYTES).contains(&bytes.len())
            || &bytes[..8] != MAGIC
        {
            return Err(invalid());
        }
        let grid_size = [word(bytes, 8), word(bytes, 12)];
        let frame_size = [word(bytes, 16), word(bytes, 20)];
        let samples = &bytes[RELATIVE_DEPTH_HEADER..];
        if !grid_size
            .into_iter()
            .all(|edge| (1..=MAX_GRID_EDGE).contains(&edge))
            || !(1..=MAX_IMAGE_PIXELS)
                .contains(&(u64::from(frame_size[0]) * u64::from(frame_size[1])))
            || samples.len() != grid_size[0] as usize * grid_size[1] as usize * 2
        {
            return Err(invalid());
        }
        Ok((grid_size, frame_size, samples))
    }

    pub fn verify_frame(&self, frame: &Frame) -> Result<()> {
        if self.frame == frame.id && self.frame_size == [frame.width, frame.height] {
            Ok(())
        } else {
            Err(Error::new(
                "depth_frame_mismatch",
                "The depth map belongs to a different observation frame",
            )
            .field("frame"))
        }
    }
}

fn invalid() -> Error {
    Error::new("invalid_artifact", "Invalid relative inverse-depth map")
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("depth header word"))
}
