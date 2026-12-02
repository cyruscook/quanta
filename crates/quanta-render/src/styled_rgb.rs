use quanta_core::{Error, QResult};

use crate::pixels::srgb_to_linear;

/// Retained straight sRGB samples as interleaved little-endian UNORM16 RGB.
/// An accepted style result is bound to the digest of the exact content frame.
pub struct StyledRgb<'a> {
    width: u32,
    height: u32,
    bytes: &'a [u8],
}

impl<'a> StyledRgb<'a> {
    pub fn for_frame(
        width: u32,
        height: u32,
        bytes: &'a [u8],
        recorded_frame: &[u8; 32],
        current_frame: &[u8; 32],
    ) -> QResult<Self> {
        if recorded_frame != current_frame {
            return Err(Error::new(
                "stale_artifact",
                "Styled pixels were inferred from a different frame",
            ));
        }
        let length = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|samples| samples.checked_mul(6));
        if width == 0 || height == 0 || length != Some(bytes.len() as u64) {
            return Err(Error::new("invalid_artifact", "Invalid styled RGB payload"));
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    /// x and y address the bound developed display frame at native scale.
    /// Target samples are converted to linear sRGB before masked blending.
    pub fn blend(
        &self,
        x: u32,
        y: u32,
        source: [f32; 4],
        strength: f32,
        coverage: f32,
    ) -> Option<[f32; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let weight = strength * coverage;
        if weight == 0.0 || source[3] == 0.0 {
            return Some(source);
        }

        let offset = 6 * (y as usize * self.width as usize + x as usize);
        let mut output = source;
        for (channel, base) in output[..3]
            .iter_mut()
            .zip(self.bytes[offset..offset + 6].chunks_exact(2))
        {
            let code = u16::from_le_bytes([base[0], base[1]]);
            let styled = srgb_to_linear(f32::from(code) / 65535.0);
            *channel = *channel * (1.0 - weight) + styled * weight;
        }
        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct StyleVector {
        xy: [u32; 2],
        pixel: [f32; 4],
        strength: f32,
        coverage: f32,
        rgba: [f32; 4],
        exact: bool,
    }

    #[test]
    fn compares_to_reference_without_embedding_or_model() {
        let digest = [22; 32];
        let bytes = include_bytes!("../../../benchmarks/grade-depth-style/style-grid.u16le");
        let grid = StyledRgb::for_frame(2, 2, bytes, &digest, &digest).unwrap();
        let vectors: Vec<StyleVector> = serde_json::from_str(include_str!(
            "../../../benchmarks/grade-depth-style/style-vectors.json"
        ))
        .unwrap();
        for vector in vectors {
            let [x, y] = vector.xy;
            let rgba = grid
                .blend(x, y, vector.pixel, vector.strength, vector.coverage)
                .unwrap();
            if vector.exact {
                assert_eq!(rgba.map(f32::to_bits), vector.pixel.map(f32::to_bits));
            }
            assert_eq!(rgba[3].to_bits(), vector.pixel[3].to_bits());
            for (actual, expected) in rgba.into_iter().zip(vector.rgba) {
                assert!((actual - expected).abs() <= 2e-6, "{actual} != {expected}");
            }
        }
        assert_eq!(grid.blend(2, 0, [0.0; 4], 0.5, 0.5), None);
    }

    #[test]
    fn rejects_stale_frame_and_malformed_grid() {
        assert!(StyledRgb::for_frame(1, 1, &[0; 6], &[0; 32], &[1; 32]).is_err());
        assert!(StyledRgb::for_frame(1, 2, &[0; 6], &[0; 32], &[0; 32]).is_err());
    }
}
