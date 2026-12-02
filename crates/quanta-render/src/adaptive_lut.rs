use quanta_core::{Error, QResult};

use crate::pixels::{linear_to_srgb, srgb_to_linear};

/// Validated, straight RGB authored in nonlinear sRGB, with little-endian f32 samples.
/// Entries are RGB triplets in blue-major, green-middle, red-fastest order.
pub struct AdaptiveLut<'a> {
    dimension: usize,
    bytes: &'a [u8],
    identity: bool,
}

impl<'a> AdaptiveLut<'a> {
    pub fn from_bytes(dimension: u8, bytes: &'a [u8]) -> QResult<Self> {
        let dimension = usize::from(dimension);
        let invalid = || Error::new("invalid_artifact", "Invalid adaptive RGB LUT payload");
        if !(2..=65).contains(&dimension) || bytes.len() != dimension.pow(3) * 12 {
            return Err(invalid());
        }

        let mut lut = Self {
            dimension,
            bytes,
            identity: true,
        };
        let levels = (dimension - 1) as f32;
        for index in 0..dimension.pow(3) {
            let rgb = lut.entry(index);
            if rgb.iter().any(|channel| !channel.is_finite()) {
                return Err(invalid());
            }
            let [red, green, blue] = [
                index % dimension,
                (index / dimension) % dimension,
                index / dimension.pow(2),
            ];
            lut.identity &= rgb
                == [
                    red as f32 / levels,
                    green as f32 / levels,
                    blue as f32 / levels,
                ];
        }
        Ok(lut)
    }

    /// Blend in linear sRGB. Carry signed and above-white excursions through
    /// unchanged as offsets from the display domain sampled by the table.
    pub fn grade(&self, pixel: [f32; 4], strength: f32, coverage: f32) -> [f32; 4] {
        let weight = strength * coverage;
        if self.identity || weight == 0.0 || pixel[3] == 0.0 {
            return pixel;
        }
        let [red, green, blue, alpha] = pixel;
        let source = [red, green, blue];
        let bounded = source.map(|channel| channel.clamp(0.0, 1.0));
        let coordinate = bounded
            .map(|channel| linear_to_srgb(channel).clamp(0.0, 1.0) * (self.dimension - 1) as f32);
        let lower = coordinate.map(|value| value.floor() as usize);
        let upper = lower.map(|value| (value + 1).min(self.dimension - 1));
        let fraction = std::array::from_fn::<_, 3, _>(|axis| coordinate[axis] - lower[axis] as f32);
        let sample = |x, y, z| self.entry((z * self.dimension + y) * self.dimension + x);
        let plane = |z| {
            rgb_mix(
                rgb_mix(
                    sample(lower[0], lower[1], z),
                    sample(upper[0], lower[1], z),
                    fraction[0],
                ),
                rgb_mix(
                    sample(lower[0], upper[1], z),
                    sample(upper[0], upper[1], z),
                    fraction[0],
                ),
                fraction[1],
            )
        };
        let mapped = rgb_mix(plane(lower[2]), plane(upper[2]), fraction[2])
            .map(|value| srgb_to_linear(value.clamp(0.0, 1.0)));
        let [r, g, b] = std::array::from_fn(|axis| {
            mix(bounded[axis], mapped[axis], weight) + (source[axis] - bounded[axis])
        });
        [r, g, b, alpha]
    }

    fn entry(&self, index: usize) -> [f32; 3] {
        std::array::from_fn(|channel| {
            let offset = index * 12 + channel * 4;
            f32::from_le_bytes(self.bytes[offset..offset + 4].try_into().unwrap())
        })
    }
}

fn mix(a: f32, b: f32, weight: f32) -> f32 {
    a * (1.0 - weight) + b * weight
}

fn rgb_mix(a: [f32; 3], b: [f32; 3], weight: f32) -> [f32; 3] {
    std::array::from_fn(|axis| mix(a[axis], b[axis], weight))
}

pub(crate) fn load<'a>(
    resources: &crate::MaskResources<'a>,
    digest: &str,
    node: &quanta_core::Node,
) -> QResult<&'a [u8]> {
    resources.rasters.adaptive_grade_lut(digest).ok_or_else(|| {
        Error::new("artifact_unavailable", "Adaptive grade LUT is missing")
            .field("params.lut")
            .node(&node.id)
            .detail("digest", digest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct GradeVector {
        pixel: [f32; 4],
        strength: f32,
        coverage: f32,
        rgba: [f32; 4],
        exact: bool,
    }

    #[test]
    fn matches_independent_replay() {
        let fixture = include_bytes!("../../../benchmarks/grade-depth-style/grade-table.f32le");
        let lut = AdaptiveLut::from_bytes(2, fixture).unwrap();
        let vectors: Vec<GradeVector> = serde_json::from_str(include_str!(
            "../../../benchmarks/grade-depth-style/grade-vectors.json"
        ))
        .unwrap();
        for vector in vectors {
            let rgba = lut.grade(vector.pixel, vector.strength, vector.coverage);
            if vector.exact {
                assert_eq!(rgba.map(f32::to_bits), vector.pixel.map(f32::to_bits));
            }
            for (actual, expected) in rgba.into_iter().zip(vector.rgba) {
                assert!((actual - expected).abs() <= 2e-6, "{actual} != {expected}");
            }
            assert_eq!(rgba[3].to_bits(), vector.pixel[3].to_bits());
        }
    }

    #[test]
    fn identity_is_bit_exact_at_non_grid_values() {
        let mut table = Vec::new();
        for b in [0f32, 0.5, 1.0] {
            for g in [0f32, 0.5, 1.0] {
                for r in [0f32, 0.5, 1.0] {
                    table.extend([r, g, b].into_iter().flat_map(f32::to_le_bytes));
                }
            }
        }
        let lut = AdaptiveLut::from_bytes(3, &table).unwrap();
        let pixel = [-0.0, 1.4, 0.00532, 0.25];
        assert_eq!(
            lut.grade(pixel, 0.7, 0.1).map(f32::to_bits),
            pixel.map(f32::to_bits)
        );
    }

    #[test]
    fn invalid_payloads_fail_before_replay() {
        assert!(AdaptiveLut::from_bytes(0, &[]).is_err());
        assert!(AdaptiveLut::from_bytes(2, &[0; 95]).is_err());
        let mut bytes = [0; 96];
        bytes[8..12].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(AdaptiveLut::from_bytes(2, &bytes).is_err());
    }
}
