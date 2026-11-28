use std::collections::{BTreeMap, BTreeSet};

use quanta_core::{Error, Frame, Mask, MaskKind, QResult, Recipe};

use quanta_core::Affine;

use crate::geometry::{Mapping, contains, frame_mapping_error, point_to_source};
use crate::hash_value;

#[derive(Clone, Copy)]
pub struct MaskResources<'a> {
    pub masks: &'a BTreeMap<String, Mask>,
    pub rasters: &'a BTreeMap<String, Vec<f32>>,
    pub recipes: &'a BTreeMap<String, Recipe>,
}

pub fn create_mask(frame: &Frame, kind: MaskKind) -> QResult<Mask> {
    let invalid = |field, message| Error::new("invalid_parameter", message).field(field);
    let valid_feather = |feather: f64| {
        if feather.is_finite() && feather >= 0.0 {
            Ok(())
        } else {
            Err(invalid(
                "feather",
                "Feather must be a nonnegative radius in frame pixels",
            ))
        }
    };
    let mapping = Mapping::frame(frame)?;
    let valid_points = |points: &[[f64; 2]]| -> QResult<()> {
        for &point in points {
            point_to_source(frame, point).map_err(|error| error.field("points"))?;
        }
        Ok(())
    };
    match &kind {
        MaskKind::Rectangle {
            x,
            y,
            width,
            height,
            feather,
        }
        | MaskKind::Ellipse {
            x,
            y,
            width,
            height,
            feather,
        } => {
            if !contains(frame.width, frame.height, [*x, *y]) {
                return Err(invalid(
                    "position",
                    "Mask top-left lies outside the observation frame",
                ));
            }
            if !(width.is_finite() && *width > 0.0 && x + width <= f64::from(frame.width)) {
                return Err(invalid(
                    "width",
                    "Mask width exceeds the observed frame or is empty",
                ));
            }
            if !(height.is_finite() && *height > 0.0 && y + height <= f64::from(frame.height)) {
                return Err(invalid(
                    "height",
                    "Mask height exceeds the observed frame or is empty",
                ));
            }
            valid_feather(*feather)?;
        }
        MaskKind::Polygon { points, feather } => {
            valid_points(points)?;
            if points.len() < 3 || polygon_area(points) == 0.0 {
                return Err(invalid(
                    "points",
                    "A polygon needs at least three points and nonzero area",
                ));
            }
            valid_feather(*feather)?;
        }
        MaskKind::Gradient { start, end } => {
            for (field, [x, y]) in [("start", *start), ("end", *end)] {
                if !(0.0..=f64::from(frame.width)).contains(&x)
                    || !(0.0..=f64::from(frame.height)).contains(&y)
                {
                    return Err(invalid(field, "Point lies outside the observed frame")
                        .detail("frame", frame.id.as_str()));
                }
                mapping
                    .to_source([x, y])
                    .ok_or_else(|| frame_mapping_error(&frame.id).field(field))?;
            }
            if start == end {
                return Err(invalid("end", "Gradient endpoints must differ"));
            }
        }
        MaskKind::Brush {
            points,
            radius,
            feather,
        } => {
            valid_points(points)?;
            if points.is_empty() {
                return Err(invalid("points", "A brush needs at least one point"));
            }
            if !radius.is_finite() || *radius <= 0.0 {
                return Err(invalid(
                    "radius",
                    "Brush radius must be positive in frame pixels",
                ));
            }
            valid_feather(*feather)?;
        }
        MaskKind::LuminanceRange {
            min,
            max,
            feather,
            upstream_revision,
        } => {
            if !min.is_finite() || *min < 0.0 {
                return Err(invalid(
                    "min",
                    "Minimum luminance must be finite and nonnegative",
                ));
            }
            if !max.is_finite() || min > max {
                return Err(invalid(
                    "max",
                    "Maximum luminance must equal or exceed the minimum",
                ));
            }
            if !feather.is_finite() || *feather < 0.0 {
                return Err(invalid(
                    "feather",
                    "Luminance feather must be finite and nonnegative",
                ));
            }
            if upstream_revision.is_empty() {
                return Err(invalid(
                    "upstream_revision",
                    "Luminance range requires a named upstream revision",
                ));
            }
        }
        MaskKind::Combine { left, right, .. } => {
            if left.is_empty() || right.is_empty() {
                return Err(invalid("kind", "Mask composition requires two mask IDs"));
            }
        }
        MaskKind::Raster {
            digest,
            width,
            height,
        } => {
            if *width != frame.width || *height != frame.height {
                return Err(invalid(
                    "kind",
                    "Raster coverage dimensions must match the observed frame",
                ));
            }
            if digest.len() != 64
                || !digest
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            {
                return Err(invalid(
                    "digest",
                    "Raster coverage requires a lowercase SHA-256 digest",
                ));
            }
        }
    }
    let id = if let Some(geometry) = &frame.geometry {
        hash_value(&(&frame.id, &frame.source_fingerprint, geometry, &kind))?
    } else {
        hash_value(&(
            &frame.id,
            &frame.source_fingerprint,
            frame.source_to_frame,
            &kind,
        ))?
    };
    Ok(Mask {
        id,
        source_fingerprint: frame.source_fingerprint.clone(),
        frame: frame.id.clone(),
        source_to_frame: frame.source_to_frame,
        geometry: frame.geometry.clone(),
        kind,
    })
}

pub(crate) fn load_mask<'a>(
    resources: MaskResources<'a>,
    id: &str,
    source_fingerprint: &str,
) -> QResult<&'a Mask> {
    let mask = resources.masks.get(id).ok_or_else(|| {
        Error::new("mask_not_found", "The document does not retain this mask")
            .field("mask")
            .detail("mask", id)
    })?;
    if mask.source_fingerprint != source_fingerprint {
        return Err(Error::new(
            "frame_mismatch",
            "The mask belongs to a different source interpretation",
        )
        .field("mask")
        .detail("mask", id));
    }
    Mapping::mask(mask)?;
    Ok(mask)
}

pub(crate) fn mask_dependencies(
    resources: MaskResources<'_>,
    id: &str,
    source_fingerprint: &str,
    seen: &mut BTreeSet<String>,
    active: &mut BTreeSet<String>,
    luminance_revisions: &mut BTreeMap<String, String>,
) -> QResult<()> {
    if seen.contains(id) {
        return Ok(());
    }
    if !active.insert(id.to_owned()) {
        return Err(
            Error::new("mask_cycle", "The mask definition contains a cycle")
                .field("mask")
                .detail("mask", id),
        );
    }
    match &load_mask(resources, id, source_fingerprint)?.kind {
        MaskKind::Combine { left, right, .. } => {
            mask_dependencies(
                resources,
                left,
                source_fingerprint,
                seen,
                active,
                luminance_revisions,
            )?;
            mask_dependencies(
                resources,
                right,
                source_fingerprint,
                seen,
                active,
                luminance_revisions,
            )?;
        }
        MaskKind::Raster {
            digest,
            width,
            height,
        } => {
            let expected = u64::from(*width) * u64::from(*height);
            let valid = resources.rasters.get(digest).is_some_and(|values| {
                expected > 0
                    && values.len() as u64 == expected
                    && values
                        .iter()
                        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
            });
            if !valid {
                return Err(Error::new(
                    "invalid_mask_data",
                    "The raster coverage dependency is missing or invalid",
                )
                .field("mask")
                .detail("mask", id)
                .detail("digest", digest.as_str()));
            }
        }
        MaskKind::LuminanceRange {
            upstream_revision, ..
        } => {
            luminance_revisions
                .entry(upstream_revision.clone())
                .or_insert_with(|| id.to_owned());
        }
        _ => {}
    }
    active.remove(id);
    seen.insert(id.to_owned());
    Ok(())
}

pub(crate) struct MaskEvaluator<'a> {
    pub resources: MaskResources<'a>,
    pub luminance: &'a BTreeMap<String, Vec<f32>>,
    pub width: u32,
    pub height: u32,
}

impl MaskEvaluator<'_> {
    /// Dependencies and frame compatibility are checked before pixels are evaluated.
    pub fn coverage(&self, id: &str, source: [f64; 2]) -> f32 {
        let mask = &self.resources.masks[id];
        let p = if matches!(
            mask.kind,
            MaskKind::Combine { .. } | MaskKind::LuminanceRange { .. }
        ) {
            // These definitions refer directly to source-stage coverage.
            source
        } else if let Some(affine) = mask.source_to_frame {
            Affine(affine).point(source)
        } else if let Some(p) = mask
            .geometry
            .as_ref()
            .and_then(|map| map.from_source(source))
        {
            p
        } else {
            return 0.0;
        };
        let coverage = match &mask.kind {
            MaskKind::Rectangle {
                x,
                y,
                width,
                height,
                feather,
            } => {
                let [px, py] = p;
                let dx = (px - x).min(x + width - px);
                let dy = (py - y).min(y + height - py);
                let inside = px >= *x && px < x + width && py >= *y && py < y + height;
                let distance = if inside {
                    dx.min(dy)
                } else {
                    -libm::hypot(dx.min(0.0), dy.min(0.0))
                };
                edge(distance, *feather, inside)
            }
            MaskKind::Ellipse {
                x,
                y,
                width,
                height,
                feather,
            } => {
                let rx = width / 2.0;
                let ry = height / 2.0;
                let normalized = libm::hypot((p[0] - x - rx) / rx, (p[1] - y - ry) / ry);
                edge((1.0 - normalized) * rx.min(ry), *feather, normalized <= 1.0)
            }
            MaskKind::Polygon { points, feather } => {
                let mut inside = false;
                let mut distance = f64::INFINITY;
                for (&a, &b) in edges(points) {
                    if (a[1] > p[1]) != (b[1] > p[1])
                        && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
                    {
                        inside = !inside;
                    }
                    if *feather > 0.0 {
                        distance = distance.min(segment_distance(p, a, b));
                    }
                }
                edge(if inside { distance } else { -distance }, *feather, inside)
            }
            MaskKind::Gradient { start, end } => projection(p, *start, *end),
            MaskKind::Brush {
                points,
                radius,
                feather,
            } => {
                let distance = points
                    .windows(2)
                    .map(|ends| segment_distance(p, ends[0], ends[1]))
                    .fold(
                        libm::hypot(p[0] - points[0][0], p[1] - points[0][1]),
                        f64::min,
                    );
                edge(radius - distance, *feather, distance <= *radius)
            }
            MaskKind::LuminanceRange {
                min,
                max,
                feather,
                upstream_revision,
            } => {
                let luma = f64::from(sample_coverage(
                    &self.luminance[upstream_revision],
                    self.width,
                    self.height,
                    source,
                ));
                edge(
                    (luma - min).min(max - luma),
                    *feather,
                    luma >= *min && luma <= *max,
                )
            }
            MaskKind::Combine {
                operation,
                left,
                right,
            } => {
                let a = self.coverage(left, source);
                let b = self.coverage(right, source);
                f64::from(operation.coverage(a, b))
            }
            MaskKind::Raster {
                digest,
                width,
                height,
            } => f64::from(sample_coverage(
                &self.resources.rasters[digest],
                *width,
                *height,
                p,
            )),
        };
        coverage as f32
    }
}

fn edge(distance: f64, feather: f64, inside: bool) -> f64 {
    if feather == 0.0 {
        f64::from(u8::from(inside))
    } else {
        (0.5 + 0.5 * (distance / feather)).clamp(0.0, 1.0)
    }
}

fn edges(points: &[[f64; 2]]) -> impl Iterator<Item = (&[f64; 2], &[f64; 2])> {
    points.iter().zip(points.iter().cycle().skip(1))
}

fn polygon_area(points: &[[f64; 2]]) -> f64 {
    edges(points)
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum::<f64>()
        / 2.0
}

fn projection(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let length = libm::hypot(dx, dy);
    if length == 0.0 {
        return 0.0;
    }
    (((p[0] - a[0]) * (dx / length) + (p[1] - a[1]) * (dy / length)) / length).clamp(0.0, 1.0)
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let t = projection(p, a, b);
    libm::hypot(
        p[0] - (a[0] + (b[0] - a[0]) * t),
        p[1] - (a[1] + (b[1] - a[1]) * t),
    )
}

fn sample_coverage(values: &[f32], width: u32, height: u32, point: [f64; 2]) -> f32 {
    if !contains(width, height, point) {
        return 0.0;
    }
    let [x, y] = point;
    let x = (x - 0.5).clamp(0.0, f64::from(width - 1));
    let y = (y - 0.5).clamp(0.0, f64::from(height - 1));
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = (
        (x0 + 1).min(width as usize - 1),
        (y0 + 1).min(height as usize - 1),
    );
    let (tx, ty) = (x - x0 as f64, y - y0 as f64);
    let width = width as usize;
    let upper =
        f64::from(values[y0 * width + x0]) * (1.0 - tx) + f64::from(values[y0 * width + x1]) * tx;
    let lower =
        f64::from(values[y1 * width + x0]) * (1.0 - tx) + f64::from(values[y1 * width + x1]) * tx;
    (upper * (1.0 - ty) + lower * ty) as f32
}
