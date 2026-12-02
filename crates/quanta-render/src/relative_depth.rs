use quanta_core::{Error, QResult};

/// View of a row-major little-endian UNORM16 relative inverse-depth grid.
/// Zero is far and one is near. Coordinates follow the developed frame,
/// with top-left origin and sample centers at half-integer offsets.
pub struct RelativeDepth<'a> {
    width: u32,
    height: u32,
    bytes: &'a [u8],
}

impl<'a> RelativeDepth<'a> {
    pub fn from_bytes(width: u32, height: u32, bytes: &'a [u8]) -> QResult<Self> {
        let length = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|samples| samples.checked_mul(2));
        if width == 0 || height == 0 || length != Some(bytes.len() as u64) {
            return Err(Error::new(
                "invalid_artifact",
                "Invalid relative depth grid payload",
            ));
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    /// u and v are normalized coordinates of a destination pixel center
    /// in the covered developed frame. Boundary samples extend to the edges.
    pub fn sample(&self, u: f64, v: f64) -> f32 {
        let (x0, x1, tx) = grid_coordinate(u, self.width);
        let (y0, y1, ty) = grid_coordinate(v, self.height);
        let top = interpolate(self.code(x0, y0), self.code(x1, y0), tx);
        let bottom = interpolate(self.code(x0, y1), self.code(x1, y1), tx);
        interpolate(top, bottom, ty) / 65535.0
    }

    fn code(&self, x: usize, y: usize) -> f32 {
        let offset = 2 * (y * self.width as usize + x);
        f32::from(u16::from_le_bytes([
            self.bytes[offset],
            self.bytes[offset + 1],
        ]))
    }
}

/// The closed inverse-depth interval receives full coverage. Outside the
/// interval each side falls to zero over the same distance in depth units.
pub struct DepthRange {
    start: f32,
    end: f32,
    feather: f32,
}

impl DepthRange {
    pub fn new(start: f32, end: f32, feather: f32) -> QResult<Self> {
        let unit = 0.0..=1.0;
        if ![start, end, feather]
            .into_iter()
            .all(|value| unit.contains(&value))
            || start > end
        {
            return Err(Error::new(
                "invalid_parameters",
                "Invalid relative depth range or feather",
            ));
        }
        Ok(Self {
            start,
            end,
            feather,
        })
    }

    pub fn coverage(&self, sample: f32) -> f32 {
        let distance = (self.start - sample).max(sample - self.end);
        if distance <= 0.0 {
            return 1.0;
        }
        if distance >= self.feather {
            return 0.0;
        }
        let t = 1.0 - distance / self.feather;
        t * t * (3.0 - 2.0 * t)
    }
}

fn grid_coordinate(position: f64, size: u32) -> (usize, usize, f32) {
    let sample = (position * f64::from(size) - 0.5).clamp(0.0, f64::from(size - 1));
    let lower = sample as usize;
    let upper = (lower + 1).min(size as usize - 1);
    (lower, upper, (sample - lower as f64) as f32)
}

fn interpolate(a: f32, b: f32, fraction: f32) -> f32 {
    a + (b - a) * fraction
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize)]
    struct DepthVector {
        position: [f64; 2],
        range: [f32; 3],
        depth: f32,
        coverage: f32,
    }

    #[test]
    fn range_replay_reuses_the_same_map() {
        let bytes = include_bytes!("../../../benchmarks/grade-depth-style/depth-grid.u16le");
        let grid = RelativeDepth::from_bytes(3, 2, bytes).unwrap();
        let vectors: Vec<DepthVector> = serde_json::from_str(include_str!(
            "../../../benchmarks/grade-depth-style/depth-vectors.json"
        ))
        .unwrap();
        for vector in vectors {
            let [u, v] = vector.position;
            let [start, end, feather] = vector.range;
            let range = DepthRange::new(start, end, feather).unwrap();
            let depth = grid.sample(u, v);
            assert!((depth - vector.depth).abs() <= 2e-6);
            assert!((range.coverage(depth) - vector.coverage).abs() <= 2e-6);
        }
    }

    #[test]
    fn rejects_invalid_artifact_and_range() {
        assert!(RelativeDepth::from_bytes(1, 0, &[]).is_err());
        assert!(RelativeDepth::from_bytes(1, 1, &[1]).is_err());
        assert!(RelativeDepth::from_bytes(u32::MAX, u32::MAX, &[]).is_err());
        assert!(DepthRange::new(0.8, 0.2, 0.0).is_err());
        assert!(DepthRange::new(f32::NAN, 1.0, 0.0).is_err());
        assert!(DepthRange::new(0.0, 1.0, -0.1).is_err());
    }
}
