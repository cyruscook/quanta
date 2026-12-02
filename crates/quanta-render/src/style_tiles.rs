use quanta_core::{Error, MAX_STYLE_EDGE, QResult, STYLE_PATCH_EDGE};

use crate::pixels::{linear_to_srgb, srgb_to_linear};

pub const STYLE_TILE_EDGE: usize = 384;
pub const STYLE_TILE_STRIDE: usize = STYLE_PATCH_EDGE as usize;
const OVERLAP: usize = STYLE_TILE_EDGE - STYLE_TILE_STRIDE;
const HALO: usize = OVERLAP / 2;
const TILE_CHANNELS: usize = STYLE_TILE_EDGE * STYLE_TILE_EDGE * 3;

/// Native source-grid style inference with reflected borders and one inference tile in flight.
pub struct StyleTiles {
    width: usize,
    height: usize,
    columns: usize,
    rows: usize,
    source: Vec<[f32; 4]>,
    sum: Vec<[f32; 4]>,
    taper: [f32; STYLE_TILE_EDGE],
    next: usize,
    preview_origin: Option<(i32, i32)>,
}

impl StyleTiles {
    pub fn new(width: u32, height: u32, source: Vec<[f32; 4]>) -> QResult<Self> {
        let limited = 1..=MAX_STYLE_EDGE;
        if !limited.contains(&width) || !limited.contains(&height) {
            return Err(Error::new(
                "resource_limit",
                "Reference style supports source grids up to 1024 pixels per axis",
            )
            .detail("max_edge", MAX_STYLE_EDGE));
        }
        let (width, height) = (width as usize, height as usize);
        if source.len() != width * height || source.iter().flatten().any(|value| !value.is_finite())
        {
            return Err(Error::new(
                "invalid_artifact",
                "Style source samples do not match their grid",
            ));
        }
        Ok(Self {
            width,
            height,
            columns: width.div_ceil(STYLE_TILE_STRIDE),
            rows: height.div_ceil(STYLE_TILE_STRIDE),
            source,
            sum: crate::pixels::allocate_pixels(width * height)?,
            taper: std::array::from_fn(|index| {
                let distance =
                    (index.min(STYLE_TILE_EDGE - 1 - index) as f32 + 0.5) / OVERLAP as f32;
                0.5 - 0.5 * libm::cosf(std::f32::consts::PI * distance.min(1.0))
            }),
            next: 0,
            preview_origin: None,
        })
    }

    /// Fit the entire small rendered preview to one reflected inference tile.
    pub fn preview(width: u32, height: u32, source: Vec<[f32; 4]>) -> QResult<Self> {
        if width > STYLE_TILE_EDGE as u32 || height > STYLE_TILE_EDGE as u32 {
            return Err(Error::new(
                "resource_limit",
                "Style preview exceeds its 384-pixel frame",
            ));
        }
        let mut preview = Self::new(width, height, source)?;
        preview.columns = 1;
        preview.rows = 1;
        preview.preview_origin = Some((
            -(STYLE_TILE_EDGE as i32 - width as i32) / 2,
            -(STYLE_TILE_EDGE as i32 - height as i32) / 2,
        ));
        Ok(preview)
    }

    pub fn tile_count(&self) -> usize {
        self.columns * self.rows
    }

    /// Return one NHWC, nonlinear sRGB tensor for the next output tile.
    pub fn next_input(&self) -> Option<Vec<f32>> {
        if self.next == self.tile_count() {
            return None;
        }
        let (left, top) = self.origin();
        let mut data = Vec::with_capacity(TILE_CHANNELS);
        for y in 0..STYLE_TILE_EDGE as i32 {
            let y = reflect(top + y, self.height);
            for x in 0..STYLE_TILE_EDGE as i32 {
                let x = reflect(left + x, self.width);
                let [r, g, b, a] = self.source[y * self.width + x];
                data.extend(if a == 0.0 {
                    [0.0; 3]
                } else {
                    [r, g, b].map(|channel| channel.clamp(0.0, 1.0))
                });
            }
        }
        Some(data)
    }

    pub fn accept(&mut self, output: &[f32]) -> QResult<()> {
        if self.next == self.tile_count()
            || output.len() != TILE_CHANNELS
            || output.iter().any(|sample| !sample.is_finite())
        {
            return Err(Error::new(
                "inference_failed",
                "Style graph did not return a finite 384 by 384 RGB tile",
            ));
        }
        let (left, top) = self.origin();
        for y in top.max(0)..(top + STYLE_TILE_EDGE as i32).min(self.height as i32) {
            let dy = (y - top) as usize;
            for x in left.max(0)..(left + STYLE_TILE_EDGE as i32).min(self.width as i32) {
                let dx = (x - left) as usize;
                let weight = self.taper[dy] * self.taper[dx];
                let sample = (dy * STYLE_TILE_EDGE + dx) * 3;
                let accum = &mut self.sum[y as usize * self.width + x as usize];
                for channel in 0..3 {
                    accum[channel] += weight * output[sample + channel].clamp(0.0, 1.0);
                }
                accum[3] += weight;
            }
        }
        self.next += 1;
        Ok(())
    }

    /// Emit materialized linear sRGB, retaining the original source-grid footprint.
    pub fn finish(self) -> QResult<Vec<[f32; 3]>> {
        if self.next != self.tile_count() {
            return Err(Error::new(
                "inference_failed",
                "Style result is missing output tiles",
            ));
        }
        Ok(self
            .sum
            .into_iter()
            .map(|[r, g, b, weight]| {
                [r, g, b].map(|value| srgb_to_linear((value / weight).clamp(0.0, 1.0)))
            })
            .collect())
    }

    fn origin(&self) -> (i32, i32) {
        if let Some(origin) = self.preview_origin {
            return origin;
        }
        let coordinate = |index| (index * STYLE_TILE_STRIDE) as i32 - HALO as i32;
        (
            coordinate(self.next % self.columns),
            coordinate(self.next / self.columns),
        )
    }
}

/// Blend a preview in linear sRGB and return encoded RGBA with the source alpha.
pub fn blend_style_preview(
    source: &[[f32; 4]],
    styled: &[[f32; 3]],
    mask: Option<&[[f32; 4]]>,
    strength: f32,
) -> QResult<Vec<[f32; 4]>> {
    if source.len() != styled.len() || mask.is_some_and(|values| values.len() != source.len()) {
        return Err(Error::new(
            "frame_mismatch",
            "Style preview samples do not match their frame",
        ));
    }
    Ok(source
        .iter()
        .zip(styled)
        .enumerate()
        .map(|(index, (&original, target))| {
            let weight = strength * mask.map_or(1.0, |coverage| coverage[index][0]);
            if weight == 0.0 || original[3] == 0.0 {
                return original;
            }
            let mut pixel = original;
            for channel in 0..3 {
                let linear = srgb_to_linear(original[channel]);
                pixel[channel] = linear_to_srgb(linear * (1.0 - weight) + target[channel] * weight);
            }
            pixel
        })
        .collect())
}

fn reflect(coordinate: i32, extent: usize) -> usize {
    if extent == 1 {
        return 0;
    }
    let edge = (extent - 1) as i32;
    let position = coordinate.rem_euclid(2 * edge);
    position.min(2 * edge - position) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_scale_survives_reflection_and_overlap() {
        let input = (0..540)
            .map(|index| [(index % 16) as f32 / 16.0, 0.2, 0.8, 1.0])
            .collect::<Vec<_>>();
        let mut tiles = StyleTiles::new(270, 2, input.clone()).unwrap();
        assert_eq!(tiles.tile_count(), 2);
        while let Some(samples) = tiles.next_input() {
            assert_eq!(samples.len(), TILE_CHANNELS);
            tiles.accept(&samples).unwrap();
        }
        for (input, result) in input.into_iter().zip(tiles.finish().unwrap()) {
            for channel in 0..3 {
                assert!((srgb_to_linear(input[channel]) - result[channel]).abs() <= 2e-6);
            }
        }
    }

    #[test]
    fn whole_frame_preview_uses_one_tile_and_preserves_protected_samples() {
        let source = vec![[-0.0, 0.6, 0.8, 0.5]; 350 * 384];
        let mut preview = StyleTiles::preview(350, 384, source.clone()).unwrap();
        assert_eq!(preview.tile_count(), 1);
        preview.accept(&vec![0.4; TILE_CHANNELS]).unwrap();
        let styled = preview.finish().unwrap();
        let coverage = vec![[0.0; 4]; source.len()];
        let protected = blend_style_preview(&source, &styled, Some(&coverage), 1.0).unwrap();
        assert!(
            source.iter().zip(protected).all(|(original, result)| {
                original.map(f32::to_bits) == result.map(f32::to_bits)
            })
        );
        assert_eq!(styled.len(), source.len());
    }

    #[test]
    fn partial_or_nonfinite_output_cannot_become_a_retained_result() {
        let source = [[0.3, 0.4, 0.5, 1.0]];
        let mut tiles = StyleTiles::new(1, 1, source.to_vec()).unwrap();
        assert!(tiles.accept(&[0.5; 3]).is_err());
        assert!(tiles.accept(&vec![f32::NAN; TILE_CHANNELS]).is_err());
        assert!(tiles.finish().is_err());
    }
}
