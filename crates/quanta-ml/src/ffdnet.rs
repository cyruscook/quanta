//! Full-resolution FFDNet phase packing and halo-tile assembly.

use quanta_core::{Error, Rect, Result};

use crate::ModelPackManifest;

pub const PACK_ID: &str = "quanta-ffdnet-color";
pub const GRAPH: &str = "ffdnet.onnx";
pub const INPUT: &str = "phases_and_noise";
pub const OUTPUT: &str = "denoised_phases";
pub const MANIFEST: &str =
    include_str!("../../../packaging/model-packs/quanta-ffdnet-color/manifest.json");

const CORE: u32 = 256;
const HALO: u32 = 24;
const MAX_PIXELS: u64 = 24_000_000;
const COLORS: usize = 12;
const CHANNELS: usize = COLORS + 1;

pub fn manifest() -> Result<ModelPackManifest> {
    let manifest: ModelPackManifest = serde_json::from_str(MANIFEST)
        .map_err(|error| Error::new("model_pack_incompatible", error.to_string()))?;
    manifest.validate()?;
    Ok(manifest)
}

pub fn tiles(width: u32, height: u32) -> Result<Vec<Rect>> {
    if !(1..=MAX_PIXELS).contains(&(u64::from(width) * u64::from(height))) {
        return Err(Error::new(
            "resource_limit",
            "Denoising supports up to 24 million pixels",
        )
        .field("resolution")
        .detail("max_pixels", MAX_PIXELS));
    }
    Ok((0..height)
        .step_by(CORE as usize)
        .flat_map(|y| {
            (0..width).step_by(CORE as usize).map(move |x| Rect {
                x,
                y,
                width: (width - x).min(CORE),
                height: (height - y).min(CORE),
            })
        })
        .collect())
}

pub struct Tile {
    pub core: Rect,
    window: Rect,
    pub shape: [usize; 4],
    pub values: Vec<f32>,
}

impl Tile {
    pub fn prepare(
        pixels: &[[f32; 4]],
        width: u32,
        height: u32,
        core: Rect,
        sigma: f32,
    ) -> Result<Self> {
        if pixels.len() as u64 != u64::from(width) * u64::from(height)
            || !core.fits(width, height)
            || core.width > CORE
            || core.height > CORE
            || !core.x.is_multiple_of(2)
            || !core.y.is_multiple_of(2)
        {
            return Err(Error::new(
                "frame_mismatch",
                "The denoising tile does not fit the developed grid",
            )
            .field("frame"));
        }
        if !(0.0..=75.0).contains(&sigma) {
            return Err(Error::new(
                "invalid_parameter",
                "Use a noise estimate from 0 to 75 sRGB code values",
            )
            .field("sigma"));
        }
        let x = core.x.saturating_sub(HALO);
        let y = core.y.saturating_sub(HALO);
        let window = Rect {
            x,
            y,
            width: (core.x + core.width).saturating_add(HALO).min(width) - x,
            height: (core.y + core.height).saturating_add(HALO).min(height) - y,
        };
        let columns = window.width.div_ceil(2) as usize;
        let rows = window.height.div_ceil(2) as usize;
        let sites = columns * rows;
        let mut values = vec![sigma / 255.0; CHANNELS * sites];
        for row in 0..rows {
            for column in 0..columns {
                let site = row * columns + column;
                for phase in 0..4 {
                    let u =
                        window.x as usize + (2 * column + phase % 2).min(window.width as usize - 1);
                    let v =
                        window.y as usize + (2 * row + phase / 2).min(window.height as usize - 1);
                    let pixel = pixels[v * width as usize + u];
                    if !pixel.into_iter().all(f32::is_finite) {
                        return Err(Error::new(
                            "invalid_source",
                            "The developed denoising frame has nonfinite samples",
                        )
                        .field("frame"));
                    }
                    for channel in 0..3 {
                        values[(channel * 4 + phase) * sites + site] = if pixel[3] == 0.0 {
                            0.0
                        } else {
                            pixel[channel].clamp(0.0, 1.0)
                        };
                    }
                }
            }
        }
        Ok(Self {
            core,
            window,
            shape: [1, CHANNELS, rows, columns],
            values,
        })
    }

    pub fn finish(&self, shape: &[i64], output: &[f32]) -> Result<Vec<[f32; 3]>> {
        let [_, _, rows, columns] = self.shape;
        let sites = rows * columns;
        if shape != [1, COLORS as i64, rows as i64, columns as i64]
            || output.len() != COLORS * sites
            || !output.iter().all(|sample| sample.is_finite())
        {
            return Err(Error::new(
                "inference_failed",
                "The denoising output tensor is invalid",
            ));
        }
        let mut pixels = Vec::with_capacity((self.core.width * self.core.height) as usize);
        for y in self.core.y..self.core.y + self.core.height {
            for x in self.core.x..self.core.x + self.core.width {
                let x = (x - self.window.x) as usize;
                let y = (y - self.window.y) as usize;
                let phase = y % 2 * 2 + x % 2;
                let site = y / 2 * columns + x / 2;
                pixels.push(std::array::from_fn(|channel| {
                    output[(channel * 4 + phase) * sites + site].clamp(0.0, 1.0)
                }));
            }
        }
        Ok(pixels)
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "native-onnx"))]
pub fn run_native(
    pixels: &[[f32; 4]],
    width: u32,
    height: u32,
    sigma: f32,
    runtime: &std::path::Path,
    pack: &std::path::Path,
    mut receive: impl FnMut(Rect, Vec<[f32; 3]>) -> Result<()>,
) -> Result<()> {
    let regions = tiles(width, height)?;
    let manifest = manifest()?;
    let assets = crate::load_pack_files(&manifest, pack)?;
    let mut session = crate::open_cpu_session(runtime, &manifest, &assets, GRAPH)?;
    for core in regions {
        let mut tile = Tile::prepare(pixels, width, height, core, sigma)?;
        let input = std::mem::take(&mut tile.values);
        let (shape, output) = crate::run_cpu_f32(&mut session, INPUT, &tile.shape, input, OUTPUT)?;
        receive(core, tile.finish(&shape, &output)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_order_removes_halos_and_repeated_odd_boundaries() {
        let (width, height) = (259, 5);
        let pixels: Vec<_> = (0..width * height)
            .map(|index| {
                let v = index as f32 / (width * height) as f32;
                [v, 0.75 * v, 0.5 * v, 1.0]
            })
            .collect();
        for core in tiles(width, height).unwrap() {
            let tile = Tile::prepare(&pixels, width, height, core, 12.0).unwrap();
            let [_, _, rows, columns] = tile.shape;
            assert!(
                tile.values[COLORS * rows * columns..]
                    .iter()
                    .all(|&v| v == 12.0 / 255.0)
            );
            let output = &tile.values[..COLORS * rows * columns];
            let unpacked = tile
                .finish(&[1, COLORS as i64, rows as i64, columns as i64], output)
                .unwrap();
            for (index, rgb) in unpacked.into_iter().enumerate() {
                let x = core.x as usize + index % core.width as usize;
                let y = core.y as usize + index / core.width as usize;
                assert_eq!(rgb, pixels[y * width as usize + x][..3]);
            }
        }
    }

    #[test]
    fn model_manifest_accepts_the_exact_reproducible_graph() {
        let model = manifest().unwrap();
        assert_eq!(model.id, PACK_ID);
        let bytes =
            include_bytes!("../../../packaging/model-packs/quanta-ffdnet-color/ffdnet.onnx");
        assert_eq!(model.assets[0].name, GRAPH);
        assert_eq!(model.assets[0].bytes, bytes.len() as u64);
        assert_eq!(model.assets[0].sha256, quanta_core::sha256(bytes));
    }
    #[cfg(feature = "native-onnx")]
    #[test]
    #[ignore = "needs the pinned native ONNX Runtime shared library"]
    fn verified_graph_runs_on_odd_tiled_grid() {
        let runtime = std::env::var_os("QUANTA_ONNXRUNTIME_LIBRARY").unwrap();
        let pack = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/model-packs/quanta-ffdnet-color");
        let (width, height) = (259, 5);
        let pixels: Vec<_> = (0..width * height)
            .map(|index| {
                let v = 0.35 + (index % 11) as f32 / 100.0;
                [v, v, v, 1.0]
            })
            .collect();
        let mut emitted = Vec::new();
        run_native(
            &pixels,
            width,
            height,
            12.0,
            std::path::Path::new(&runtime),
            &pack,
            |region, output| {
                assert_eq!(output.len(), (region.width * region.height) as usize);
                assert!(
                    output
                        .iter()
                        .flatten()
                        .all(|value| (0.0..=1.0).contains(value))
                );
                assert!(output.iter().any(|&value| value != [pixels[0][0]; 3]));
                emitted.push(region);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(emitted, tiles(width, height).unwrap());
    }
}
