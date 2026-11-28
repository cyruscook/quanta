use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

use quanta_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use super::{CutGraph, Grid, HARD_LABEL, color_features, connected_selection};
use crate::{Inference, Model, validate_frame};

pub const CPU_V2_MODEL_ID: &str = "cpu-point-v2";
const PRIORS: &str = include_str!("cpu_point_v2.json");
const TRAVEL_UNITS: f64 = 256.0;

pub struct CpuPointV2;

type Feature = [f64; 4];

#[derive(Deserialize)]
struct Priors {
    long_edge: u32,
    mean_sigma: f64,
    texture_sigma: f64,
    patch_radius: usize,
    feature_sigma_floor: Feature,
    travel_feature_weight: Feature,
    border_travel_scale: f64,
    border_travel_offset: f64,
    negative_travel_margin: f64,
    appearance_scale: f64,
    unary_scale: f64,
    pairwise_weight: f64,
    pairwise_decay: f64,
    pairwise_prompt_scale_distance: f64,
    pairwise_min_scale: f64,
}

#[derive(Serialize)]
struct Appearance {
    mean: Feature,
    variance: Feature,
}

impl Appearance {
    fn fit(samples: &[Feature], floor: Feature) -> Self {
        let mean = std::array::from_fn(|channel| {
            samples.iter().map(|sample| sample[channel]).sum::<f64>() / samples.len() as f64
        });
        let variance = std::array::from_fn(|channel| {
            let spread = samples
                .iter()
                .map(|sample| (sample[channel] - mean[channel]).powi(2))
                .sum::<f64>()
                / samples.len() as f64;
            spread.max(floor[channel].powi(2))
        });
        Self { mean, variance }
    }

    fn distance(&self, sample: Feature) -> f64 {
        (0..4)
            .map(|i| (sample[i] - self.mean[i]).powi(2) / self.variance[i])
            .sum()
    }
}

#[derive(Clone, Copy, Default)]
struct Neighbor {
    travel: u32,
    cut: i32,
}

struct NeighborEdges<'a> {
    grid: &'a Grid,
    right: Vec<Neighbor>,
    down: Vec<Neighbor>,
}

impl<'a> NeighborEdges<'a> {
    fn new(grid: &'a Grid, values: &[Feature], priors: &Priors, pairwise_weight: f64) -> Self {
        let mut right = vec![Neighbor::default(); grid.len()];
        let mut down = vec![Neighbor::default(); grid.len()];
        for (i, value) in values.iter().enumerate() {
            let (x, y) = grid.position(i);
            let edge = |j: usize| {
                let change = (0..4)
                    .map(|k| ((value[k] - values[j][k]) * priors.travel_feature_weight[k]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                Neighbor {
                    travel: ((1.0 + change) * TRAVEL_UNITS).round() as u32,
                    cut: 1
                        + (pairwise_weight / (1.0 + priors.pairwise_decay * change.powi(2))).round()
                            as i32,
                }
            };
            if x + 1 < grid.width {
                right[i] = edge(i + 1);
            }
            if y + 1 < grid.height {
                down[i] = edge(i + grid.width);
            }
        }
        Self { grid, right, down }
    }

    fn get(&self, i: usize, j: usize) -> Neighbor {
        let (first, second) = (i.min(j), i.max(j));
        if second - first == self.grid.width {
            self.down[first]
        } else {
            self.right[first]
        }
    }

    fn shortest(&self, points: impl IntoIterator<Item = usize>) -> Vec<u32> {
        let mut distances = vec![u32::MAX; self.grid.len()];
        let mut queue = BinaryHeap::new();
        for point in points {
            distances[point] = 0;
            queue.push(Reverse((0_u32, point)));
        }
        while let Some(Reverse((distance, i))) = queue.pop() {
            if distance != distances[i] {
                continue;
            }
            for j in self.grid.neighbors(i) {
                let candidate = distance.saturating_add(self.get(i, j).travel);
                if candidate < distances[j] {
                    distances[j] = candidate;
                    queue.push(Reverse((candidate, j)));
                }
            }
        }
        distances
    }
}

impl CpuPointV2 {
    pub fn model() -> Model {
        let mut code = Sha256::new();
        code.update(include_bytes!("cpu_point.rs"));
        code.update(include_bytes!("cpu_point_v2.rs"));
        Model {
            id: CPU_V2_MODEL_ID.to_owned(),
            model_revision: "1".to_owned(),
            weights_sha256: hex::encode(Sha256::digest(PRIORS)),
            worker_sha256: hex::encode(code.finalize()),
        }
    }

    pub fn segment(
        width: u32,
        height: u32,
        rgb8: &[u8],
        positive: &[[f64; 2]],
        negative: &[[f64; 2]],
        seed: Option<u64>,
    ) -> Result<Inference> {
        validate_frame(width, height, rgb8, positive, negative)?;
        let priors: Priors = serde_json::from_str(PRIORS).expect("embedded CPU v2 model priors");
        let input = Grid {
            width: width as usize,
            height: height as usize,
        };
        let input_positive = project(&input, &input, positive);
        let input_negative = project(&input, &input, negative);
        if !input_positive.is_disjoint(&input_negative) {
            return Err(Error::new(
                "invalid_request",
                "positive and negative points select the same input pixel",
            )
            .field("negative_points"));
        }
        let source = image::ImageBuffer::<image::Rgb<u8>, _>::from_raw(width, height, rgb8)
            .expect("validated segmentation RGB frame");
        let edge = width.max(height);
        let scale = |dimension: u32| {
            ((u64::from(dimension) * u64::from(priors.long_edge) + u64::from(edge / 2))
                / u64::from(edge))
            .max(1) as u32
        };
        let smaller = (edge > priors.long_edge).then(|| {
            image::imageops::resize(
                &source,
                scale(width),
                scale(height),
                image::imageops::FilterType::Triangle,
            )
        });
        let (grid, rgb) = smaller.as_ref().map_or(
            (
                Grid {
                    width: input.width,
                    height: input.height,
                },
                rgb8,
            ),
            |raster| {
                (
                    Grid {
                        width: raster.width() as usize,
                        height: raster.height() as usize,
                    },
                    raster.as_raw().as_slice(),
                )
            },
        );
        let positive = project(&grid, &input, positive);
        let negative: BTreeSet<_> = project(&grid, &input, negative)
            .difference(&positive)
            .copied()
            .collect();
        let feature = descriptors(&grid, rgb, &priors);
        let pairwise_scale = prompt_pairwise_scale(&grid, &positive, &negative, &priors);
        let edges = NeighborEdges::new(
            &grid,
            &feature,
            &priors,
            priors.pairwise_weight * pairwise_scale,
        );
        let foreground_labels = edges.shortest(positive.iter().copied());
        let background_labels = edges.shortest(negative.iter().copied());
        let periphery = edges.shortest((0..grid.len()).filter(|&i| on_border(&grid, i)));

        // A foreground seed's travel distance to its nearest explicit negative bounds
        // foreground influence in regions beyond all the prompts.
        let foreground_radius = if negative.is_empty() {
            f64::INFINITY
        } else {
            let longest = positive
                .iter()
                .map(|&i| background_labels[i])
                .max()
                .unwrap_or(0);
            f64::from(longest) / TRAVEL_UNITS + priors.negative_travel_margin
        };
        let foreground = appearances(&grid, &feature, &positive, &priors);
        let background = appearances(&grid, &feature, &negative, &priors);
        let source = grid.len();
        let sink = source + 1;
        let mut graph = CutGraph::new(grid.len() + 2);

        for (i, &sample) in feature.iter().enumerate() {
            let d_f = f64::from(foreground_labels[i]) / TRAVEL_UNITS;
            let d_b = f64::from(background_labels[i]) / TRAVEL_UNITS;
            let d_border = f64::from(periphery[i]) * priors.border_travel_scale / TRAVEL_UNITS
                + priors.border_travel_offset;
            let d_b = d_b.min(d_border).min(foreground_radius);
            let spatial = ((d_b + 1.0e-5) / (d_f + 1.0e-5)).ln();
            let appearance = (best_distance(&background, sample)
                - best_distance(&foreground, sample))
                / priors.appearance_scale;
            let confidence = (spatial + 0.6 * appearance.tanh()) * priors.unary_scale;
            let confidence =
                confidence.clamp(-f64::from(HARD_LABEL / 2), f64::from(HARD_LABEL / 2)) as i32;
            if positive.contains(&i) {
                graph.edge(source, i, HARD_LABEL, 0);
            } else if negative.contains(&i) {
                graph.edge(i, sink, HARD_LABEL, 0);
            } else if confidence > 0 {
                graph.edge(source, i, confidence, 0);
            } else if confidence < 0 {
                graph.edge(i, sink, -confidence, 0);
            }
            for j in grid.neighbors(i).filter(|&j| j > i) {
                let cut = edges.get(i, j).cut;
                graph.edge(i, j, cut, cut);
            }
        }

        let cut = graph.foreground(source, sink);
        let selected = connected_selection(&grid, &cut, &positive);
        let mut coverage = Vec::with_capacity(input.len());
        for i in 0..input.len() {
            let (x, y) = input.position(i);
            let u = ((2 * x as u64 + 1) * grid.width as u64 / (2 * u64::from(width))) as usize;
            let v = ((2 * y as u64 + 1) * grid.height as u64 / (2 * u64::from(height))) as usize;
            coverage.push(if selected[grid.index(u, v)] { 255 } else { 0 });
        }
        for i in input_positive {
            coverage[i] = 255;
        }
        for i in input_negative {
            coverage[i] = 0;
        }

        let fitted =
            serde_json::to_vec(&(foreground, background)).expect("finite fitted descriptors");
        Ok(Inference {
            model: Self::model(),
            coverage,
            preprocessing: json!({
                "input": {"format": "RGB8", "width": width, "height": height},
                "grid": {"width": grid.width, "height": grid.height, "filter": "triangle"},
                "channels": ["mean luma", "mean red minus green", "mean blue minus green", "local luma standard deviation"],
                "output_mapping": {"frame": "input raster", "filter": "nearest", "samples": "pixel centers"}
            }),
            settings: json!({
                "seed": seed.unwrap_or_default(),
                "stochastic": false,
                "model_weights": "versioned prior parameters",
                "fitted_components_sha256": hex::encode(Sha256::digest(fitted)),
                "negative_model": if negative.is_empty() { "image border" } else { "prompt neighborhoods" },
                "patch_radius": priors.patch_radius,
                "pairwise_scale": pairwise_scale,
                "selection": "edge-weighted nearest seed geodesics with a connected four-neighbor graph cut"
            }),
        })
    }
}

fn project(grid: &Grid, input: &Grid, points: &[[f64; 2]]) -> BTreeSet<usize> {
    points
        .iter()
        .map(|&point| grid.project(point, input))
        .collect()
}

fn prompt_pairwise_scale(
    grid: &Grid,
    positive: &BTreeSet<usize>,
    negative: &BTreeSet<usize>,
    priors: &Priors,
) -> f64 {
    // A cross-label pair close together calls for finer boundaries. Reduce the
    // perimeter penalty so a very small foreground is not eroded to its core.
    let distance = positive
        .iter()
        .flat_map(|&a| {
            let (x, y) = grid.position(a);
            negative.iter().map(move |&b| {
                let (u, v) = grid.position(b);
                (x.abs_diff(u) as f64).hypot(y.abs_diff(v) as f64)
            })
        })
        .fold(f64::INFINITY, f64::min);
    (distance / priors.pairwise_prompt_scale_distance).clamp(priors.pairwise_min_scale, 1.0)
}

fn on_border(grid: &Grid, i: usize) -> bool {
    let (x, y) = grid.position(i);
    x == 0 || x + 1 == grid.width || y == 0 || y + 1 == grid.height
}

fn descriptors(grid: &Grid, rgb: &[u8], priors: &Priors) -> Vec<Feature> {
    let colors: Vec<_> = rgb
        .chunks_exact(3)
        .map(|pixel| {
            let [y, r, b] = color_features(pixel).map(|channel| channel / 255.0);
            [y, r, b]
        })
        .collect();
    let mean = blur(grid, &colors, priors.mean_sigma);
    let luminance: Vec<_> = colors
        .iter()
        .map(|color| [color[0], color[0].powi(2)])
        .collect();
    let texture = blur(grid, &luminance, priors.texture_sigma);
    mean.into_iter()
        .zip(texture)
        .map(|([y, r, b], [level, square])| [y, r, b, (square - level.powi(2)).max(0.0).sqrt()])
        .collect()
}

fn blur<const N: usize>(grid: &Grid, input: &[[f64; N]], sigma: f64) -> Vec<[f64; N]> {
    let radius = (sigma * 4.0).round() as isize;
    let mut kernel: Vec<_> = (-radius..=radius)
        .map(|offset| (-0.5 * (offset as f64 / sigma).powi(2)).exp())
        .collect();
    let norm: f64 = kernel.iter().sum();
    kernel.iter_mut().for_each(|weight| *weight /= norm);

    let pass = |pixels: &[[f64; N]], vertical: bool| {
        (0..grid.len())
            .map(|i| {
                let (x, y) = grid.position(i);
                let mut value = [0.0; N];
                for (offset, &weight) in (-radius..=radius).zip(&kernel) {
                    let j = if vertical {
                        grid.index(x, reflect(y as isize + offset, grid.height))
                    } else {
                        grid.index(reflect(x as isize + offset, grid.width), y)
                    };
                    for (accumulator, sample) in value.iter_mut().zip(pixels[j]) {
                        *accumulator += weight * sample;
                    }
                }
                value
            })
            .collect::<Vec<_>>()
    };

    pass(&pass(input, true), false)
}

fn reflect(position: isize, length: usize) -> usize {
    let period = 2 * length as isize;
    let wrapped = position.rem_euclid(period) as usize;
    if wrapped < length {
        wrapped
    } else {
        period as usize - wrapped - 1
    }
}

fn appearances(
    grid: &Grid,
    values: &[Feature],
    points: &BTreeSet<usize>,
    priors: &Priors,
) -> Vec<Appearance> {
    if points.is_empty() {
        let along_border: Vec<_> = values
            .iter()
            .enumerate()
            .filter(|&(i, _)| on_border(grid, i))
            .map(|(_, &value)| value)
            .collect();
        return vec![Appearance::fit(&along_border, priors.feature_sigma_floor)];
    }
    points
        .iter()
        .map(|&i| {
            let (x, y) = grid.position(i);
            let x0 = x.saturating_sub(priors.patch_radius);
            let y0 = y.saturating_sub(priors.patch_radius);
            let x1 = (x + priors.patch_radius + 1).min(grid.width);
            let y1 = (y + priors.patch_radius + 1).min(grid.height);
            let patch: Vec<_> = (y0..y1)
                .flat_map(|row| {
                    values[grid.index(x0, row)..grid.index(x1, row)]
                        .iter()
                        .copied()
                })
                .collect();
            Appearance::fit(&patch, priors.feature_sigma_floor)
        })
        .collect()
}

fn best_distance(model: &[Appearance], value: Feature) -> f64 {
    model
        .iter()
        .map(|component| component.distance(value))
        .fold(f64::INFINITY, f64::min)
}
