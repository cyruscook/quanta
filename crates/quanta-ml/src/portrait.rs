use std::sync::OnceLock;

use image::{ImageBuffer, Rgb, imageops};
use quanta_core::{Error, Result, sha256};
use serde::{Deserialize, Serialize};

use crate::{Model, ModelPackManifest};

pub const PORTRAIT_MODEL_ID: &str = "mediapipe-portrait";
pub const PORTRAIT_MAX_FRAME_PIXELS: u64 = 4 * 1024 * 1024;
const PORTRAIT_MAX_FRAME_EDGE: u32 = 4096;
const SEGMENT_EDGE: usize = 256;
const DETECTOR_EDGE: usize = 128;
const CLASS_COUNT: usize = 6;
const ANCHOR_COUNT: usize = 896;
const CLASS_SUPPORT_CONFIDENCE: f32 = 0.55;
const CLASS_SUPPORT_AREA_DENOMINATOR: usize = 50;
const LANDMARK_COUNT: usize = 478;
const FACE: &[usize] = &[
    10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152,
    148, 176, 149, 150, 136, 172, 58, 132, 93, 234, 127, 162, 21, 54, 103, 67, 109,
];
const LEFT_EYE: &[usize] = &[
    263, 249, 390, 373, 374, 380, 381, 382, 362, 398, 384, 385, 386, 387, 388, 466,
];
const RIGHT_EYE: &[usize] = &[
    33, 7, 163, 144, 145, 153, 154, 155, 133, 173, 157, 158, 159, 160, 161, 246,
];
const OUTER_LIP: &[usize] = &[
    61, 185, 40, 39, 37, 0, 267, 269, 270, 409, 291, 375, 321, 405, 314, 17, 84, 181, 91, 146,
];
const INNER_LIP: &[usize] = &[
    78, 191, 80, 81, 82, 13, 312, 311, 310, 415, 308, 324, 318, 402, 317, 14, 87, 178, 88, 95,
];

pub fn portrait_pack_manifest() -> &'static ModelPackManifest {
    static MANIFEST: OnceLock<ModelPackManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../packaging/model-packs/mediapipe-portrait/manifest.json"
        ))
        .expect("embedded portrait pack manifest")
    })
}

pub fn portrait_model() -> Model {
    let manifest = portrait_pack_manifest();
    Model {
        id: manifest.id.clone(),
        model_revision: manifest.revision.clone(),
        weights_sha256: manifest.digest(),
        worker_sha256: sha256(include_bytes!("portrait.rs")),
    }
}

pub struct PortraitInputs {
    pub segmenter: Vec<f32>,
    pub person: Vec<f32>,
    pub detector: Vec<f32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct PortraitRoi {
    pub x: f32,
    pub y: f32,
    pub center: [f32; 2],
}

impl PortraitRoi {
    fn display(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let x0 = x - 128.0;
        let y0 = y - 128.0;
        [
            self.center[0] + self.x * x0 - self.y * y0,
            self.center[1] + self.y * x0 + self.x * y0,
        ]
    }
}

pub struct PortraitCrop {
    pub roi: PortraitRoi,
    pub pixels: Vec<f32>,
}

pub struct PortraitLandmarks {
    pub roi: PortraitRoi,
    pub coordinates: Vec<f32>,
    pub presence_logit: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct PortraitFace {
    pub id: usize,
    pub center: [f32; 2],
    pub bounds: [f32; 4],
}

pub struct PortraitCoverage {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

pub struct PortraitInference {
    pub masks: Vec<PortraitCoverage>,
    pub faces: Vec<PortraitFace>,
    pub selected_face: Option<usize>,
    pub person_detected: bool,
}

type Image<'a> = ImageBuffer<Rgb<u8>, &'a [u8]>;
type Point = [f32; 2];

pub fn validate_portrait_frame(width: u32, height: u32) -> Result<usize> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0
        || pixels > PORTRAIT_MAX_FRAME_PIXELS
        || width.max(height) > PORTRAIT_MAX_FRAME_EDGE
    {
        return Err(Error::new(
            "resource_limit",
            "Portrait frame exceeds the supported area",
        )
        .field("frame")
        .detail("maximum_pixels", PORTRAIT_MAX_FRAME_PIXELS)
        .detail("maximum_edge", PORTRAIT_MAX_FRAME_EDGE));
    }
    Ok(pixels as usize)
}

fn input_image(width: u32, height: u32, rgb8: &[u8]) -> Result<Image<'_>> {
    let pixels = validate_portrait_frame(width, height)?;
    if rgb8.len() != 3 * pixels {
        return Err(invalid_tensor("rgb8"));
    }
    Ok(ImageBuffer::from_raw(width, height, rgb8).expect("validated RGB frame"))
}

pub fn portrait_inputs(width: u32, height: u32, rgb8: &[u8]) -> Result<PortraitInputs> {
    let image = input_image(width, height, rgb8)?;
    let segmenter: Vec<f32> = imageops::resize(
        &image,
        SEGMENT_EDGE as u32,
        SEGMENT_EDGE as u32,
        imageops::FilterType::Triangle,
    )
    .into_raw()
    .into_iter()
    .map(|byte| f32::from(byte) / 255.0)
    .collect();
    let person = (0..3)
        .flat_map(|channel| segmenter.chunks_exact(3).map(move |pixel| pixel[channel]))
        .collect();
    let (side, offset) = detector_transform(width, height);
    let image = imageops::resize(
        &image,
        (width as f32 * DETECTOR_EDGE as f32 / side)
            .round()
            .max(1.0) as u32,
        (height as f32 * DETECTOR_EDGE as f32 / side)
            .round()
            .max(1.0) as u32,
        imageops::FilterType::Triangle,
    );
    let mut detector = vec![-1.0_f32; DETECTOR_EDGE * DETECTOR_EDGE * 3];
    let dx = (offset[0] * DETECTOR_EDGE as f32 / side).round() as usize;
    let dy = (offset[1] * DETECTOR_EDGE as f32 / side).round() as usize;
    for (x, y, pixel) in image.enumerate_pixels() {
        let index = ((dy + y as usize) * DETECTOR_EDGE + dx + x as usize) * 3;
        for (channel, byte) in pixel.0.into_iter().enumerate() {
            detector[index + channel] = f32::from(byte) * (2.0 / 255.0) - 1.0;
        }
    }
    Ok(PortraitInputs {
        segmenter,
        person,
        detector,
    })
}

fn detector_transform(width: u32, height: u32) -> (f32, Point) {
    let side = width.max(height) as f32;
    (
        side,
        [(side - width as f32) / 2.0, (side - height as f32) / 2.0],
    )
}

fn detail_transform(width: u32, height: u32, point: [f64; 2]) -> (f32, Point) {
    let side = (width.min(height) as f32 * 0.35).max(1.0);
    (side, point.map(|coordinate| side / 2.0 - coordinate as f32))
}

pub fn portrait_has_support(logits: &[f32]) -> Result<bool> {
    require_tensor(
        logits,
        SEGMENT_EDGE * SEGMENT_EDGE * CLASS_COUNT,
        "Identity",
    )?;
    let count = logits
        .chunks_exact(CLASS_COUNT)
        .filter(|pixel| {
            let max = pixel[1..5]
                .iter()
                .copied()
                .fold(f32::NEG_INFINITY, f32::max);
            pixel
                .iter()
                .map(|value| (value - max).exp())
                .sum::<f32>()
                .recip()
                >= CLASS_SUPPORT_CONFIDENCE
        })
        .count();
    Ok(count * CLASS_SUPPORT_AREA_DENOMINATOR >= SEGMENT_EDGE * SEGMENT_EDGE)
}

pub fn portrait_detail_input(
    width: u32,
    height: u32,
    rgb8: &[u8],
    point: [f64; 2],
) -> Result<Vec<f32>> {
    let image = input_image(width, height, rgb8)?;
    let (side, offset) = detail_transform(width, height, point);
    let scale = side / DETECTOR_EDGE as f32;
    let mut output = Vec::with_capacity(DETECTOR_EDGE * DETECTOR_EDGE * 3);
    for y in 0..DETECTOR_EDGE {
        for x in 0..DETECTOR_EDGE {
            let point = [
                (x as f32 + 0.5) * scale - offset[0],
                (y as f32 + 0.5) * scale - offset[1],
            ];
            output.extend(sample_rgb(&image, point).map(|value| value * 2.0 - 1.0));
        }
    }
    Ok(output)
}

#[derive(Clone)]
struct Detection {
    values: [f32; 16],
    score: f32,
}

impl Detection {
    fn bounds(&self) -> [f32; 4] {
        let [x, y, width, height, ..] = self.values;
        [
            x - width / 2.0,
            y - height / 2.0,
            x + width / 2.0,
            y + height / 2.0,
        ]
    }

    fn overlaps(&self, other: &Self) -> bool {
        let [x0, y0, x1, y1] = self.bounds();
        let [u0, v0, u1, v1] = other.bounds();
        let intersection = (x1.min(u1) - x0.max(u0)).max(0.0) * (y1.min(v1) - y0.max(v0)).max(0.0);
        intersection > 0.3 * ((x1 - x0) * (y1 - y0) + (u1 - u0) * (v1 - v0) - intersection)
    }

    fn roi(&self, side: f32, offset: Point) -> PortraitRoi {
        let [cx, cy, width, height, rx, ry, lx, ly, ..] = self.values;
        let angle = (ly - ry).atan2(lx - rx);
        let scale = width.max(height) * side * 1.5 / SEGMENT_EDGE as f32;
        PortraitRoi {
            x: angle.cos() * scale,
            y: angle.sin() * scale,
            center: [cx * side - offset[0], cy * side - offset[1]],
        }
    }
}

pub fn portrait_crops(
    width: u32,
    height: u32,
    rgb8: &[u8],
    regressors: &[f32],
    logits: &[f32],
    detail_point: Option<[f64; 2]>,
) -> Result<Vec<PortraitCrop>> {
    let image = input_image(width, height, rgb8)?;
    require_tensor(regressors, 16 * ANCHOR_COUNT, "regressors")?;
    require_tensor(logits, ANCHOR_COUNT, "classificators")?;
    let anchors = [(16, 2), (8, 6)].into_iter().flat_map(|(grid, repeats)| {
        (0..grid * grid).flat_map(move |cell| {
            let x = (cell % grid) as f32 + 0.5;
            let y = (cell / grid) as f32 + 0.5;
            std::iter::repeat_n([x / grid as f32, y / grid as f32], repeats)
        })
    });
    let mut candidates: Vec<_> = anchors
        .zip(regressors.chunks_exact(16))
        .zip(logits)
        .filter_map(|((anchor, regressors), &logit)| {
            let [x, y] = anchor;
            if logit < 0.0 || regressors[2] <= 0.0 || regressors[3] <= 0.0 {
                return None;
            }
            let mut values = std::array::from_fn(|index| regressors[index] / DETECTOR_EDGE as f32);
            values[0] += x;
            values[1] += y;
            for pair in values[4..].chunks_exact_mut(2) {
                pair[0] += x;
                pair[1] += y;
            }
            Some(Detection {
                values,
                score: 1.0 / (1.0 + (-logit).exp()),
            })
        })
        .collect();
    candidates.sort_by(|left, right| right.score.total_cmp(&left.score));
    let (side, offset) = detail_point.map_or_else(
        || detector_transform(width, height),
        |point| detail_transform(width, height, point),
    );
    let mut crops = Vec::new();
    while let Some(best) = candidates.first().cloned() {
        let mut total = 0.0;
        let mut weighted = [0.0; 16];
        candidates.retain(|candidate| {
            if !best.overlaps(candidate) {
                return true;
            }
            total += candidate.score;
            for (result, value) in weighted.iter_mut().zip(candidate.values) {
                *result += value * candidate.score;
            }
            false
        });
        if total == 0.0 {
            return Err(invalid_tensor("regressors"));
        }
        let best = Detection {
            values: weighted.map(|value| value / total),
            ..best
        };
        let roi = best.roi(side, offset);
        let mut pixels = Vec::with_capacity(SEGMENT_EDGE * SEGMENT_EDGE * 3);
        for y in 0..SEGMENT_EDGE {
            for x in 0..SEGMENT_EDGE {
                pixels.extend(sample_rgb(
                    &image,
                    roi.display([x as f32 + 0.5, y as f32 + 0.5]),
                ));
            }
        }
        crops.push(PortraitCrop { roi, pixels });
        if crops.len() == 6 {
            break;
        }
    }
    Ok(crops)
}

fn sample_rgb(image: &Image<'_>, [x, y]: Point) -> [f32; 3] {
    let [x, y] = [x - 0.5, y - 0.5];
    let [x0, y0] = [x.floor(), y.floor()];
    let [tx, ty] = [x - x0, y - y0];
    let mut result = [0.0; 3];
    for (p, sx) in [(x0, 1.0 - tx), (x0 + 1.0, tx)] {
        for (q, sy) in [(y0, 1.0 - ty), (y0 + 1.0, ty)] {
            if (0.0..image.width() as f32).contains(&p) && (0.0..image.height() as f32).contains(&q)
            {
                for (channel, byte) in image
                    .get_pixel(p as u32, q as u32)
                    .0
                    .into_iter()
                    .enumerate()
                {
                    result[channel] += f32::from(byte) * (sx * sy / 255.0);
                }
            }
        }
    }
    result
}

struct Polygon {
    points: Vec<Point>,
    bounds: [f32; 4],
}

impl Polygon {
    fn new(points: &[Point], indices: &[usize]) -> Self {
        let points: Vec<_> = indices.iter().map(|&index| points[index]).collect();
        let bounds = points.iter().fold(
            [
                f32::INFINITY,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NEG_INFINITY,
            ],
            |[x0, y0, x1, y1], &[x, y]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        );
        Self { points, bounds }
    }

    fn signed_distance(&self, [x, y]: Point) -> f32 {
        let mut is_inside = false;
        let mut squared = f32::INFINITY;
        for (&[a, b], &[c, d]) in self.points.iter().zip(self.points.iter().cycle().skip(1)) {
            if ((b > y) != (d > y)) && x < (c - a) * (y - b) / (d - b) + a {
                is_inside = !is_inside;
            }
            let [u, v] = [c - a, d - b];
            let length_squared = u * u + v * v;
            let t =
                (((x - a) * u + (y - b) * v) / length_squared.max(f32::EPSILON)).clamp(0.0, 1.0);
            let [dx, dy] = [x - a - t * u, y - b - t * v];
            squared = squared.min(dx * dx + dy * dy);
        }
        squared.sqrt() * if is_inside { 1.0 } else { -1.0 }
    }

    fn coverage(&self, point: Point, feather: f32) -> f32 {
        let [x0, y0, x1, y1] = self.bounds;
        if !(x0 - feather..=x1 + feather).contains(&point[0])
            || !(y0 - feather..=y1 + feather).contains(&point[1])
        {
            return 0.0;
        }
        (self.signed_distance(point) / (2.0 * feather) + 0.5).clamp(0.0, 1.0)
    }
}

pub fn portrait_coverage(
    width: u32,
    height: u32,
    logits: &[f32],
    alphas: &[f32],
    landmarks: &[PortraitLandmarks],
    face_point: [f64; 2],
) -> Result<PortraitInference> {
    let pixels = validate_portrait_frame(width, height)?;
    require_tensor(
        logits,
        SEGMENT_EDGE * SEGMENT_EDGE * CLASS_COUNT,
        "Identity",
    )?;
    require_tensor(alphas, SEGMENT_EDGE * SEGMENT_EDGE, "alphas")?;
    let probabilities: Vec<[f32; CLASS_COUNT + 1]> = logits
        .chunks_exact(CLASS_COUNT)
        .zip(alphas)
        .map(|(row, &alpha)| {
            let max = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let scaled: [f32; CLASS_COUNT] = std::array::from_fn(|index| (row[index] - max).exp());
            let sum: f32 = scaled.iter().sum();
            let mut pixel = [0.0; CLASS_COUNT + 1];
            for (probability, value) in pixel.iter_mut().zip(scaled) {
                *probability = value / sum;
            }
            pixel[CLASS_COUNT] = alpha;
            pixel
        })
        .collect();
    let mut shapes = Vec::new();
    for face in landmarks {
        require_tensor(&face.coordinates, LANDMARK_COUNT * 3, "Identity")?;
        if !face.presence_logit.is_finite() {
            return Err(invalid_tensor("Identity_1"));
        }
        if face.presence_logit < 0.0 {
            continue;
        }
        let points: Vec<_> = face
            .coordinates
            .chunks_exact(3)
            .map(|p| face.roi.display([p[0], p[1]]))
            .collect();
        if points.iter().flatten().any(|point| !point.is_finite()) {
            return Err(invalid_tensor("landmark coordinates"));
        }
        shapes.push((points[1], Polygon::new(&points, FACE), points));
    }
    shapes.sort_by(|left, right| {
        left.0[0]
            .total_cmp(&right.0[0])
            .then(left.0[1].total_cmp(&right.0[1]))
    });
    let click = face_point.map(|value| value as f32);
    let selected = shapes
        .iter()
        .enumerate()
        .filter(|(_, (_, outline, _))| outline.signed_distance(click) >= 0.0)
        .min_by(|(_, (left, _, _)), (_, (right, _, _))| {
            let distance = |point: &Point| (point[0] - click[0]).hypot(point[1] - click[1]);
            distance(left).total_cmp(&distance(right))
        });
    let faces = shapes
        .iter()
        .enumerate()
        .map(|(index, (center, outline, _))| PortraitFace {
            id: index + 1,
            center: *center,
            bounds: outline.bounds,
        })
        .collect();
    let named = ["person", "hair", "body-skin", "clothing"];
    let person_detected = !shapes.is_empty()
        || probabilities
            .iter()
            .filter(|pixel| {
                pixel[1..5]
                    .iter()
                    .any(|confidence| *confidence >= CLASS_SUPPORT_CONFIDENCE)
            })
            .count()
            * CLASS_SUPPORT_AREA_DENOMINATOR
            >= probabilities.len();
    if !person_detected {
        return Ok(PortraitInference {
            masks: named
                .into_iter()
                .map(|name| PortraitCoverage {
                    name,
                    bytes: vec![0; pixels],
                })
                .collect(),
            faces,
            selected_face: None,
            person_detected,
        });
    }
    let mut masks: Vec<_> = named
        .into_iter()
        .map(|name| PortraitCoverage {
            name,
            bytes: Vec::with_capacity(pixels),
        })
        .collect();
    if selected.is_some() {
        masks.extend(
            ["face-skin", "left-eye", "right-eye", "lips"]
                .into_iter()
                .map(|name| PortraitCoverage {
                    name,
                    bytes: Vec::with_capacity(pixels),
                }),
        );
    }
    let features = selected.map(|(_, (_, outline, points))| {
        let [x0, _, x1, _] = outline.bounds;
        (
            outline,
            ((x1 - x0) * 0.03).clamp(1.25, 8.0),
            Polygon::new(points, LEFT_EYE),
            Polygon::new(points, RIGHT_EYE),
            Polygon::new(points, OUTER_LIP),
            Polygon::new(points, INNER_LIP),
        )
    });
    let protected: Vec<_> = selected.map_or_else(Vec::new, |(id, _)| {
        shapes
            .iter()
            .enumerate()
            .filter_map(|(index, (_, outline, _))| (index != id).then_some(outline))
            .collect()
    });
    let quantize = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..height {
        for x in 0..width {
            let point = [x as f32 + 0.5, y as f32 + 0.5];
            let [_, hair, body, face, clothing, _, person] =
                sample_classes(&probabilities, point, width, height);
            for (mask, value) in masks[..4].iter_mut().zip([person, hair, body, clothing]) {
                mask.bytes.push(quantize(value));
            }
            if let Some((outline, feather, left, right, outer, inner)) = &features {
                let clothes_protection = ((0.5 - clothing) * 5.0).clamp(0.0, 1.0);
                let other_protection = protected.iter().fold(1.0_f32, |remaining, other| {
                    remaining.min(1.0 - other.coverage(point, *feather))
                });
                let face_coverage = face * outline.coverage(point, *feather) * clothes_protection;
                let mouth = outer.coverage(point, 0.75) * (1.0 - inner.coverage(point, 0.75));
                for (mask, value) in masks[4..].iter_mut().zip([
                    face_coverage,
                    left.coverage(point, 0.75),
                    right.coverage(point, 0.75),
                    mouth,
                ]) {
                    mask.bytes.push(quantize(value * other_protection));
                }
            }
        }
    }
    Ok(PortraitInference {
        masks,
        faces,
        selected_face: selected.map(|(index, _)| index + 1),
        person_detected,
    })
}

fn sample_classes(
    values: &[[f32; CLASS_COUNT + 1]],
    point: Point,
    width: u32,
    height: u32,
) -> [f32; CLASS_COUNT + 1] {
    let maximum = (SEGMENT_EDGE - 1) as f32;
    let x = (point[0] * SEGMENT_EDGE as f32 / width as f32 - 0.5).clamp(0.0, maximum);
    let y = (point[1] * SEGMENT_EDGE as f32 / height as f32 - 0.5).clamp(0.0, maximum);
    let [x0, y0] = [x as usize, y as usize];
    let [x1, y1] = [
        (x0 + 1).min(SEGMENT_EDGE - 1),
        (y0 + 1).min(SEGMENT_EDGE - 1),
    ];
    let [tx, ty] = [x.fract(), y.fract()];
    std::array::from_fn(|channel| {
        let a = values[y0 * SEGMENT_EDGE + x0][channel] * (1.0 - tx)
            + values[y0 * SEGMENT_EDGE + x1][channel] * tx;
        let b = values[y1 * SEGMENT_EDGE + x0][channel] * (1.0 - tx)
            + values[y1 * SEGMENT_EDGE + x1][channel] * tx;
        a * (1.0 - ty) + b * ty
    })
}

fn require_tensor(values: &[f32], length: usize, tensor: &str) -> Result<()> {
    if values.len() == length && values.iter().all(|value| value.is_finite()) {
        return Ok(());
    }
    Err(invalid_tensor(tensor))
}

fn invalid_tensor(tensor: &str) -> Error {
    Error::new("inference_failed", "Invalid portrait tensor").detail("tensor", tensor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_or_other_does_not_create_a_person_mask() {
        let logits = [4.0_f32, 0.0, 0.0, 0.0, 0.0, 4.3].repeat(SEGMENT_EDGE * SEGMENT_EDGE);
        let alphas = vec![1.0; SEGMENT_EDGE * SEGMENT_EDGE];
        let portrait = portrait_coverage(2, 3, &logits, &alphas, &[], [0.5, 0.5]).unwrap();
        assert!(!portrait.person_detected);
        assert!(portrait.faces.is_empty());
        assert_eq!(portrait.masks.len(), 4);
        assert!(portrait.masks.iter().all(|mask| mask.bytes == [0; 6]));
    }
}
