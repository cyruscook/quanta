use std::collections::{BTreeSet, VecDeque};

use image::{ImageBuffer, Rgb, imageops};
use quanta_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{Inference, Model, validate_frame};

#[path = "cpu_point_v2.rs"]
mod v2;
pub use v2::{CPU_V2_MODEL_ID, CpuPointV2};

pub const CPU_MODEL_ID: &str = "cpu-point-v1";
const PRIORS: &str = include_str!("cpu_point_v1.json");
const UNSET: usize = usize::MAX;
const HARD_LABEL: i32 = 100_000;

#[derive(Clone, Copy, Debug)]
pub struct CpuPoint;

#[derive(Deserialize)]
struct Priors {
    long_edge: u32,
    patch_fraction: f64,
    foreground_sigma: Color,
    negative_sigma: Color,
    border_sigma: Color,
    border_components: usize,
    training_rounds: usize,
    distance_penalty: f64,
    foreground_penalty: f64,
    border_penalty: f64,
    unary_scale: f64,
    pairwise_weight: f64,
    edge_sigma: Color,
    maximum_hole_area: usize,
}

type Color = [f64; 3];

#[derive(Serialize)]
struct Gaussian {
    mean: Color,
    variance: Color,
    log_scale: f64,
}

impl Gaussian {
    fn fit(samples: &[Color], sigma: Color) -> Self {
        let count = samples.len() as f64;
        let mean = std::array::from_fn(|channel| {
            samples.iter().map(|sample| sample[channel]).sum::<f64>() / count
        });
        let variance = std::array::from_fn(|channel| {
            let sum = samples
                .iter()
                .map(|sample| (sample[channel] - mean[channel]).powi(2))
                .sum::<f64>();
            (sum / count).max(sigma[channel].powi(2))
        });
        let log_scale = 0.5 * variance.iter().map(|value| value.ln()).sum::<f64>();
        Self {
            mean,
            variance,
            log_scale,
        }
    }

    fn cost(&self, color: Color) -> f64 {
        self.log_scale
            + 0.5
                * (0..3)
                    .map(|channel| {
                        (color[channel] - self.mean[channel]).powi(2) / self.variance[channel]
                    })
                    .sum::<f64>()
    }
}

struct Grid {
    width: usize,
    height: usize,
}

impl Grid {
    fn len(&self) -> usize {
        self.width * self.height
    }

    fn index(&self, x: usize, y: usize) -> usize {
        y * self.width + x
    }

    fn project(&self, point: [f64; 2], input: &Grid) -> usize {
        let x = (point[0] * self.width as f64 / input.width as f64) as usize;
        let y = (point[1] * self.height as f64 / input.height as f64) as usize;
        self.index(x.min(self.width - 1), y.min(self.height - 1))
    }

    fn position(&self, index: usize) -> (usize, usize) {
        (index % self.width, index / self.width)
    }

    fn neighbors(&self, index: usize) -> impl Iterator<Item = usize> {
        let (x, y) = self.position(index);
        [
            (x > 0).then(|| index - 1),
            (x + 1 < self.width).then(|| index + 1),
            (y > 0).then(|| index - self.width),
            (y + 1 < self.height).then(|| index + self.width),
        ]
        .into_iter()
        .flatten()
    }

    fn patch(&self, colors: &[Color], at: usize, radius: usize) -> Vec<Color> {
        let (x, y) = self.position(at);
        let x0 = x.saturating_sub(radius);
        let x1 = (x + radius + 1).min(self.width);
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius + 1).min(self.height);
        (y0..y1)
            .flat_map(|row| {
                colors[self.index(x0, row)..self.index(x1, row)]
                    .iter()
                    .copied()
            })
            .collect()
    }

    fn border(&self, colors: &[Color]) -> Vec<Color> {
        let horizontal = (0..self.width).step_by(2).flat_map(|x| {
            [
                colors[self.index(x, 0)],
                colors[self.index(x, self.height - 1)],
            ]
        });
        let vertical = (0..self.height).step_by(2).flat_map(|y| {
            [
                colors[self.index(0, y)],
                colors[self.index(self.width - 1, y)],
            ]
        });
        horizontal.chain(vertical).collect()
    }
}

impl CpuPoint {
    pub fn model() -> Model {
        Model {
            id: CPU_MODEL_ID.to_owned(),
            model_revision: "1".to_owned(),
            weights_sha256: hex::encode(Sha256::digest(PRIORS)),
            worker_sha256: hex::encode(Sha256::digest(include_bytes!("cpu_point.rs"))),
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
        let pixels = validate_frame(width, height, rgb8, positive, negative)?;
        let priors: Priors = serde_json::from_str(PRIORS).expect("embedded CPU model priors");
        let seed = seed.unwrap_or_default();
        let input = Grid {
            width: width as usize,
            height: height as usize,
        };
        let input_positive: BTreeSet<_> = positive
            .iter()
            .map(|&point| input.project(point, &input))
            .collect();
        let input_negative: BTreeSet<_> = negative
            .iter()
            .map(|&point| input.project(point, &input))
            .collect();
        if !input_positive.is_disjoint(&input_negative) {
            return Err(Error::new(
                "invalid_request",
                "positive and negative points select the same input pixel",
            )
            .field("negative_points"));
        }

        let input_image = ImageBuffer::<Rgb<u8>, _>::from_raw(width, height, rgb8)
            .expect("validated segmentation RGB frame");
        let long_edge = width.max(height);
        let scaled = |dimension: u32| {
            ((u64::from(dimension) * u64::from(priors.long_edge) + u64::from(long_edge / 2))
                / u64::from(long_edge))
            .max(1) as u32
        };
        let resized = (long_edge > priors.long_edge).then(|| {
            imageops::resize(
                &input_image,
                scaled(width),
                scaled(height),
                imageops::FilterType::Triangle,
            )
        });
        let (grid_width, grid_height, samples) =
            resized.as_ref().map_or((width, height, rgb8), |small| {
                (small.width(), small.height(), small.as_raw().as_slice())
            });
        let grid = Grid {
            width: grid_width as usize,
            height: grid_height as usize,
        };
        let colors: Vec<_> = samples.chunks_exact(3).map(color_features).collect();
        let positives: BTreeSet<_> = positive
            .iter()
            .map(|&point| grid.project(point, &input))
            .collect();
        let negatives: BTreeSet<_> = negative
            .iter()
            .map(|&point| grid.project(point, &input))
            .filter(|index| !positives.contains(index))
            .collect();

        let short_edge = grid.width.min(grid.height) as f64;
        let patch_radius = (short_edge * priors.patch_fraction)
            .round()
            .clamp(1.0, 10.0) as usize;
        let train = |prompts: &BTreeSet<usize>, sigma: Color| {
            prompts
                .iter()
                .map(|&point| Gaussian::fit(&grid.patch(&colors, point, patch_radius), sigma))
                .collect::<Vec<_>>()
        };
        let foreground = train(&positives, priors.foreground_sigma);
        let background = train(&negatives, priors.negative_sigma);
        let border = border_model(&grid.border(&colors), &priors, seed);

        let sources: Vec<_> = positives
            .iter()
            .map(|&point| grid.position(point))
            .collect();
        let source = grid.len();
        let sink = source + 1;
        let mut graph = CutGraph::new(grid.len() + 2);
        for (index, &color) in colors.iter().enumerate() {
            let (x, y) = grid.position(index);
            let distance = sources
                .iter()
                .map(|&(px, py)| (x.abs_diff(px) as f64).powi(2) + (y.abs_diff(py) as f64).powi(2))
                .fold(f64::INFINITY, f64::min)
                / short_edge.powi(2);
            let cost_fg = best_cost(&foreground, color)
                + priors.foreground_penalty
                + priors.distance_penalty * distance;
            let cost_bg = best_cost(&background, color)
                .min(best_cost(&border, color) + priors.border_penalty);
            let delta = ((cost_bg - cost_fg) * priors.unary_scale) as i32;
            if positives.contains(&index) {
                graph.edge(source, index, HARD_LABEL, 0);
            } else if negatives.contains(&index) {
                graph.edge(index, sink, HARD_LABEL, 0);
            } else if delta > 0 {
                graph.edge(source, index, delta.min(HARD_LABEL / 2), 0);
            } else if delta < 0 {
                graph.edge(index, sink, delta.saturating_abs().min(HARD_LABEL / 2), 0);
            }

            for neighbor in grid.neighbors(index).filter(|&neighbor| neighbor > index) {
                let difference = (0..3)
                    .map(|channel| {
                        ((color[channel] - colors[neighbor][channel]) / priors.edge_sigma[channel])
                            .powi(2)
                    })
                    .sum::<f64>();
                let capacity = 1 + (priors.pairwise_weight / (1.0 + difference)) as i32;
                graph.edge(index, neighbor, capacity, capacity);
            }
        }

        let cut = graph.foreground(source, sink);
        let mut selected = connected_selection(&grid, &cut, &positives);
        fill_holes(&grid, &mut selected, &negatives, priors.maximum_hole_area);
        let mut coverage = vec![0; pixels];
        for (index, pixel) in coverage.iter_mut().enumerate() {
            let (x, y) = input.position(index);
            // Map output pixel centers back onto the segmentation grid.
            let u = ((2 * x as u64 + 1) * grid.width as u64 / (2 * u64::from(width))) as usize;
            let v = ((2 * y as u64 + 1) * grid.height as u64 / (2 * u64::from(height))) as usize;
            *pixel = if selected[grid.index(u, v)] { 255 } else { 0 };
        }
        for index in input_positive {
            coverage[index] = 255;
        }
        for index in input_negative {
            coverage[index] = 0;
        }

        let fitted = json!({ "foreground": foreground, "background_prompts": background, "background_border": border });
        Ok(Inference {
            model: Self::model(),
            coverage,
            preprocessing: json!({
                "input": { "format": "RGB8", "width": width, "height": height },
                "grid": { "width": grid_width, "height": grid_height, "filter": "triangle" },
                "channels": ["luma", "red minus green", "blue minus green"],
                "output_mapping": { "frame": "input raster", "filter": "nearest", "samples": "pixel centers" },
            }),
            settings: json!({
                "model_weights": "versioned prior parameters",
                "fitted_components_sha256": hex::encode(Sha256::digest(serde_json::to_vec(&fitted).expect("finite fitted parameters"))),
                "seed": seed,
                "prompt_patch_radius": patch_radius,
                "border_components": priors.border_components,
                "training_rounds": priors.training_rounds,
                "selection": "positive-connected four-neighbor graph cut",
                "maximum_hole_area": priors.maximum_hole_area,
            }),
        })
    }
}

fn color_features(value: &[u8]) -> Color {
    let (r, g, b) = (
        f64::from(value[0]),
        f64::from(value[1]),
        f64::from(value[2]),
    );
    [0.2126 * r + 0.7152 * g + 0.0722 * b, r - g, b - g]
}

fn best_cost(components: &[Gaussian], color: Color) -> f64 {
    components
        .iter()
        .map(|component| component.cost(color))
        .fold(f64::INFINITY, f64::min)
}

fn border_model(samples: &[Color], priors: &Priors, seed: u64) -> Vec<Gaussian> {
    let clusters = priors.border_components.min(samples.len());
    let offset = (seed % samples.len() as u64) as usize;
    let mut centroids: Vec<_> = (0..clusters)
        .map(|index| samples[(index * samples.len() / clusters + offset) % samples.len()])
        .collect();
    let mut groups = vec![Vec::new(); clusters];
    for _ in 0..priors.training_rounds {
        for group in &mut groups {
            group.clear();
        }
        for &color in samples {
            let distance = |mean: Color| {
                (color[0] - mean[0]).powi(2)
                    + 0.25 * ((color[1] - mean[1]).powi(2) + (color[2] - mean[2]).powi(2))
            };
            let index = centroids
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| distance(**a).total_cmp(&distance(**b)))
                .map(|(index, _)| index)
                .expect("at least one border component");
            groups[index].push(color);
        }
        for (center, group) in centroids.iter_mut().zip(&groups) {
            if !group.is_empty() {
                *center = std::array::from_fn(|channel| {
                    group.iter().map(|color| color[channel]).sum::<f64>() / group.len() as f64
                });
            }
        }
    }
    groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| Gaussian::fit(group, priors.border_sigma))
        .collect()
}

fn connected_selection(grid: &Grid, cut: &[bool], positive: &BTreeSet<usize>) -> Vec<bool> {
    let mut result = vec![false; grid.len()];
    let mut queue = VecDeque::new();
    for &start in positive {
        result[start] = true;
        queue.push_back(start);
    }
    while let Some(index) = queue.pop_front() {
        for neighbor in grid.neighbors(index) {
            if cut[neighbor] && !result[neighbor] {
                result[neighbor] = true;
                queue.push_back(neighbor);
            }
        }
    }
    result
}

fn fill_holes(grid: &Grid, selected: &mut [bool], negative: &BTreeSet<usize>, max_area: usize) {
    let mut visited = selected.to_vec();
    let mut component = Vec::new();
    for start in 0..grid.len() {
        if visited[start] {
            continue;
        }
        component.clear();
        component.push(start);
        visited[start] = true;
        let mut cursor = 0;
        let mut preserve = false;
        while cursor < component.len() {
            let index = component[cursor];
            let (x, y) = grid.position(index);
            preserve |= x == 0
                || y == 0
                || x + 1 == grid.width
                || y + 1 == grid.height
                || negative.contains(&index);
            for neighbor in grid.neighbors(index) {
                if !visited[neighbor] {
                    visited[neighbor] = true;
                    component.push(neighbor);
                }
            }
            cursor += 1;
        }
        if !preserve && component.len() <= max_area {
            for &index in &component {
                selected[index] = true;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    target: usize,
    next: usize,
    capacity: i32,
}

struct CutGraph {
    first: Vec<usize>,
    edges: Vec<Edge>,
}

impl CutGraph {
    fn new(nodes: usize) -> Self {
        Self {
            first: vec![UNSET; nodes],
            edges: Vec::with_capacity(nodes * 6),
        }
    }

    fn edge(&mut self, a: usize, b: usize, forward: i32, reverse: i32) {
        let index = self.edges.len();
        self.edges.push(Edge {
            target: b,
            next: self.first[a],
            capacity: forward,
        });
        self.edges.push(Edge {
            target: a,
            next: self.first[b],
            capacity: reverse,
        });
        self.first[a] = index;
        self.first[b] = index + 1;
    }

    fn levels(&self, source: usize, levels: &mut [usize], queue: &mut VecDeque<usize>) {
        levels.fill(UNSET);
        levels[source] = 0;
        queue.push_back(source);
        while let Some(node) = queue.pop_front() {
            let mut index = self.first[node];
            while index != UNSET {
                let edge = self.edges[index];
                if edge.capacity > 0 && levels[edge.target] == UNSET {
                    levels[edge.target] = levels[node] + 1;
                    queue.push_back(edge.target);
                }
                index = edge.next;
            }
        }
    }

    fn foreground(mut self, source: usize, sink: usize) -> Vec<bool> {
        let mut levels = vec![UNSET; self.first.len()];
        let mut queue = VecDeque::new();
        let mut first = self.first.clone();
        let mut path = Vec::<usize>::new();
        let mut capacity = Vec::<i32>::new();
        loop {
            self.levels(source, &mut levels, &mut queue);
            if levels[sink] == UNSET {
                return levels.into_iter().map(|level| level != UNSET).collect();
            }
            first.copy_from_slice(&self.first);
            // Dinic's level graph. An explicit path avoids stack depth depending on the image.
            let mut node = source;
            let mut bottleneck = i32::MAX;
            loop {
                if node == sink {
                    for &index in &path {
                        self.edges[index].capacity -= bottleneck;
                        self.edges[index ^ 1].capacity += bottleneck;
                    }
                    path.clear();
                    capacity.clear();
                    node = source;
                    bottleneck = i32::MAX;
                    continue;
                }

                let index = first[node];
                if index == UNSET {
                    let Some(previous) = path.pop() else {
                        break;
                    };
                    node = self.edges[previous ^ 1].target;
                    first[node] = self.edges[previous].next;
                    bottleneck = capacity.pop().expect("path and capacity stacks match");
                    continue;
                }

                let edge = self.edges[index];
                if edge.capacity > 0 && levels[edge.target] == levels[node] + 1 {
                    path.push(index);
                    capacity.push(bottleneck);
                    bottleneck = bottleneck.min(edge.capacity);
                    node = edge.target;
                } else {
                    first[node] = edge.next;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CutGraph;

    #[test]
    fn residual_cut_matches_exhaustive_minimum() {
        const SOURCE: usize = 4;
        const SINK: usize = 5;
        let links = [
            (SOURCE, 0, 13, 0),
            (SOURCE, 1, 8, 0),
            (0, 1, 5, 1),
            (0, 2, 6, 4),
            (1, 2, 3, 2),
            (1, 3, 3, 1),
            (2, 3, 5, 5),
            (2, SINK, 4, 0),
            (3, SINK, 17, 0),
        ];
        let mut cut = CutGraph::new(6);
        for (from, to, forward, backward) in links {
            cut.edge(from, to, forward, backward);
        }
        let solved = cut.foreground(SOURCE, SINK);
        let cost = |foreground: &[bool]| {
            links
                .iter()
                .map(
                    |&(from, to, forward, backward)| match (foreground[from], foreground[to]) {
                        (true, false) => forward,
                        (false, true) => backward,
                        _ => 0,
                    },
                )
                .sum::<i32>()
        };
        let minimum = (0..16)
            .map(|bits| {
                let foreground: [bool; 6] =
                    std::array::from_fn(|index| index == SOURCE || bits & (1 << index) != 0);
                cost(&foreground)
            })
            .min();
        assert!(solved[SOURCE] && !solved[SINK]);
        assert_eq!(Some(cost(&solved)), minimum);
    }
}
