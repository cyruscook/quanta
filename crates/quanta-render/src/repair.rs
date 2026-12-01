use std::collections::BTreeSet;

use quanta_core::{Affine, Mask, MaskKind, MaskOperation, Node, QResult};

use crate::{adjust::blend, masks::MaskEvaluator, number, pixel_center, pixels::allocation_error};

pub const REPAIR_SCRATCH_BYTES_PER_PIXEL: usize = size_of::<f32>();

const DIRECTIONS: [[i64; 2]; 8] = [
    [1, 0],
    [0, 1],
    [1, 1],
    [1, -1],
    [2, 1],
    [2, -1],
    [1, 2],
    [1, -2],
];

type Point = [i64; 2];
type Rgb = [f64; 3];

struct Donor {
    distance: f64,
    rgb: Rgb,
    mean: Rgb,
}

struct Neighborhood<'a> {
    pixels: &'a [[f32; 4]],
    mask: &'a [f32],
    width: i64,
    height: i64,
    radius: f64,
}

pub(crate) fn apply(
    node: &Node,
    pixels: &mut [[f32; 4]],
    evaluator: &MaskEvaluator<'_>,
) -> QResult<()> {
    let amount = number(node, "amount")? as f32;
    if amount == 0.0 {
        return Ok(());
    }
    let grain = number(node, "grain")?;
    let radius = number(node, "search_radius")?;
    let mut mask = Vec::new();
    mask.try_reserve_exact(pixels.len())
        .map_err(|_| allocation_error())?;
    mask.resize(pixels.len(), 0.0);
    let target = node
        .mask
        .as_deref()
        .expect("validated repair requires a mask");
    paint_mask(evaluator, target, &mut BTreeSet::new(), &mut mask);

    let (width, height) = (evaluator.width, evaluator.height);
    for (index, &coverage) in mask.iter().enumerate() {
        if coverage == 0.0 || pixels[index][3] == 0.0 {
            continue;
        }
        let point = [
            (index % width as usize) as i64,
            (index / width as usize) as i64,
        ];
        let neighborhood = Neighborhood {
            pixels,
            mask: &mask,
            width: width as i64,
            height: height as i64,
            radius,
        };
        // Donors must be outside the entire mask, so the input is immutable where it is sampled.
        if let Some(rgb) = neighborhood.reconstruct(point, grain) {
            blend(node, &mut pixels[index], rgb, coverage * amount)?;
        }
    }
    Ok(())
}

fn paint_mask<'a>(
    evaluator: &MaskEvaluator<'a>,
    id: &'a str,
    visited: &mut BTreeSet<&'a str>,
    output: &mut [f32],
) {
    if !visited.insert(id) {
        return;
    }
    let mask = &evaluator.resources.masks[id];
    if let MaskKind::Combine {
        operation: MaskOperation::Union,
        left,
        right,
    } = &mask.kind
    {
        paint_mask(evaluator, left, visited, output);
        paint_mask(evaluator, right, visited, output);
        return;
    }
    let [left, top, right, bottom] = brush_bounds(mask, evaluator.width, evaluator.height)
        .unwrap_or([0, 0, evaluator.width, evaluator.height]);
    for y in top..bottom {
        for x in left..right {
            let index = y as usize * evaluator.width as usize + x as usize;
            output[index] =
                output[index].max(evaluator.coverage(id, pixel_center(index, evaluator.width)));
        }
    }
}

fn brush_bounds(mask: &Mask, width: u32, height: u32) -> Option<[u32; 4]> {
    let MaskKind::Brush {
        points,
        radius,
        feather,
    } = &mask.kind
    else {
        return None;
    };
    let to_source = Affine(mask.source_to_frame?).inverse()?;
    let extent = radius + feather;
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for &[x, y] in points {
        for dx in [-extent, extent] {
            for dy in [-extent, extent] {
                let point = to_source.point([x + dx, y + dy]);
                if point.iter().any(|value| !value.is_finite()) {
                    return None;
                }
                for i in 0..2 {
                    lo[i] = lo[i].min(point[i]);
                    hi[i] = hi[i].max(point[i]);
                }
            }
        }
    }
    Some([
        lo[0].floor().clamp(0.0, f64::from(width)) as u32,
        lo[1].floor().clamp(0.0, f64::from(height)) as u32,
        hi[0].ceil().clamp(0.0, f64::from(width)) as u32,
        hi[1].ceil().clamp(0.0, f64::from(height)) as u32,
    ])
}

impl Neighborhood<'_> {
    fn reconstruct(&self, point: Point, grain: f64) -> Option<Rgb> {
        let mut pair: Option<(f64, Donor, Donor)> = None;
        let mut nearest = None;
        for [dx, dy] in DIRECTIONS {
            let distance = ((dx * dx + dy * dy) as f64).sqrt();
            let left = self.find(point, [-dx, -dy], distance);
            let right = self.find(point, [dx, dy], distance);
            match (left, right) {
                (Some(left), Some(right)) => {
                    let span = left.distance + right.distance;
                    // Compare local means so a chance grain match cannot easily outweigh an edge.
                    let contrast = left
                        .mean
                        .into_iter()
                        .zip(right.mean)
                        .map(|(a, b)| ((a - b) / (0.08 + a.abs() + b.abs())).powi(2))
                        .sum::<f64>();
                    let score = contrast + 0.0015 * span;
                    if pair.as_ref().is_none_or(|(best, ..)| score < *best) {
                        pair = Some((score, left, right));
                    }
                }
                (Some(donor), None) | (None, Some(donor)) => {
                    if nearest
                        .as_ref()
                        .is_none_or(|known: &Donor| donor.distance < known.distance)
                    {
                        nearest = Some(donor);
                    }
                }
                (None, None) => {}
            }
        }
        if let Some((_, left, right)) = pair {
            let a = right.distance / (left.distance + right.distance);
            let b = 1.0 - a;
            // Linear interpolation attenuates independent fine grain. Scale the local
            // residuals without increasing the low-frequency interpolation.
            let texture = 1.0 + grain * (1.0 / (a * a + b * b).sqrt() - 1.0);
            return Some(std::array::from_fn(|c| {
                let base = a * left.mean[c] + b * right.mean[c];
                let residual =
                    a * (left.rgb[c] - left.mean[c]) + b * (right.rgb[c] - right.mean[c]);
                base + texture * residual
            }));
        }
        nearest.map(|donor| donor.rgb)
    }

    fn find(&self, [x, y]: Point, [dx, dy]: Point, step: f64) -> Option<Donor> {
        let steps = (self.radius / step) as i64;
        for offset in 1..=steps {
            let point = [x + dx * offset, y + dy * offset];
            let index = self.index(point)?;
            let Some(rgb) = self.sample(index) else {
                continue;
            };
            let mut mean = rgb;
            let mut count = 1.0;
            for i in 1..=2 {
                let [x, y] = point;
                let Some(sample) = self
                    .index([x + dx * i, y + dy * i])
                    .and_then(|i| self.sample(i))
                else {
                    break;
                };
                for c in 0..3 {
                    mean[c] += sample[c];
                }
                count += 1.0;
            }
            return Some(Donor {
                distance: step * offset as f64,
                rgb,
                mean: mean.map(|channel| channel / count),
            });
        }
        None
    }

    fn index(&self, [x, y]: Point) -> Option<usize> {
        ((0..self.width).contains(&x) && (0..self.height).contains(&y))
            .then(|| y as usize * self.width as usize + x as usize)
    }

    fn sample(&self, index: usize) -> Option<Rgb> {
        let [r, g, b, a] = self.pixels[index];
        (self.mask[index] == 0.0 && a > 0.0).then_some([r, g, b].map(f64::from))
    }
}
