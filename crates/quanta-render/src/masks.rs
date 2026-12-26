use std::collections::BTreeMap;

use quanta_core::{Error, Frame, Mask, MaskKind, QResult, Recipe};

use quanta_core::Affine;

use crate::geometry::{Mapping, contains, frame_mapping_error, point_to_source};
use crate::hash_value;

#[derive(Clone, Copy)]
pub struct MaskResources<'a> {
    pub masks: &'a BTreeMap<String, Mask>,
    pub rasters: &'a dyn RasterSource,
    pub recipes: &'a BTreeMap<String, Recipe>,
}

pub trait RasterSource: Sync {
    fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>>;

    fn adaptive_grade_lut(&self, _digest: &str) -> Option<&[u8]> {
        None
    }
}

impl RasterSource for BTreeMap<String, Vec<f32>> {
    fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>> {
        self.get(digest).map(|pixels| RasterCoverage::Float(pixels))
    }
}

#[derive(Clone, Copy)]
pub enum RasterCoverage<'a> {
    Float(&'a [f32]),
    Bytes(&'a [u8]),
}

impl RasterCoverage<'_> {
    fn valid_for(self, expected: usize) -> bool {
        match self {
            Self::Float(pixels) => {
                pixels.len() == expected
                    && pixels
                        .iter()
                        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
            }
            Self::Bytes(pixels) => pixels.len() == expected,
        }
    }

    fn sample(self, index: usize) -> f32 {
        match self {
            Self::Float(pixels) => pixels[index],
            Self::Bytes(pixels) => f32::from(pixels[index]) / 255.0,
        }
    }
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
        MaskKind::RadialGradient {
            version,
            center,
            radii,
            rotation_degrees,
            feather,
        } => {
            validate_radial_gradient(*version, *center, *radii, *rotation_degrees, *feather)?;
            point_to_source(frame, *center).map_err(|error| error.field("center"))?;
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
        MaskKind::SampledColor {
            version,
            include,
            exclude,
            tolerance,
            upstream_revision,
        } => {
            crate::selection::validate_version(*version)?;
            crate::selection::validate_samples(include, exclude, *tolerance)?;
            for (field, points) in [("include", include), ("exclude", exclude)] {
                valid_points(points).map_err(|error| error.field(field))?;
            }
            validate_observed_revision(frame, upstream_revision)?;
        }
        MaskKind::Refine {
            version,
            mask,
            upstream_revision,
            offset,
            edge_radius,
        } => {
            crate::selection::validate_version(*version)?;
            if mask.is_empty() {
                return Err(invalid("mask", "Refinement requires a retained input mask"));
            }
            crate::selection::validate_refinement(*offset, *edge_radius)?;
            validate_observed_revision(frame, upstream_revision)?;
        }
        MaskKind::Adjust {
            version,
            mask,
            feather,
            opacity,
            ..
        } => {
            validate_adjust(*version, mask, *feather, *opacity)?;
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

pub(crate) fn validate_adjust(version: u32, mask: &str, feather: u32, opacity: f64) -> QResult<()> {
    crate::selection::validate_version(version)?;
    if mask.is_empty() {
        return Err(
            Error::new("invalid_parameter", "Adjustment requires a retained mask").field("mask"),
        );
    }
    if feather > 256 {
        return Err(Error::new(
            "invalid_parameter",
            "Feather radius cannot exceed 256 source pixels",
        )
        .field("feather"));
    }
    if !(0.0..=1.0).contains(&opacity) {
        return Err(
            Error::new("invalid_parameter", "Opacity must be between zero and one")
                .field("opacity"),
        );
    }
    Ok(())
}

fn validate_observed_revision(frame: &Frame, upstream_revision: &str) -> QResult<()> {
    if upstream_revision != frame.revision {
        return Err(Error::new(
            "frame_mismatch",
            "Use the revision of the observation frame",
        )
        .field("upstream_revision")
        .detail("frame", frame.id.as_str())
        .detail("revision", frame.revision.as_str()));
    }
    Ok(())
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

pub(crate) fn validate_raster(
    resources: MaskResources<'_>,
    id: &str,
    digest: &str,
    width: u32,
    height: u32,
) -> QResult<()> {
    let expected = (width as usize).checked_mul(height as usize);
    let valid = expected
        .filter(|&size| size > 0)
        .zip(resources.rasters.raster(digest))
        .is_some_and(|(size, values)| values.valid_for(size));
    if valid {
        Ok(())
    } else {
        Err(Error::new(
            "invalid_mask_data",
            "The raster coverage dependency is missing or invalid",
        )
        .field("mask")
        .detail("mask", id)
        .detail("digest", digest))
    }
}

pub(crate) struct MaskEvaluator<'a> {
    pub resources: MaskResources<'a>,
    pub luminance: &'a BTreeMap<String, Vec<f32>>,
    pub selections: &'a BTreeMap<String, Vec<f32>>,
    pub width: u32,
    pub height: u32,
}

impl MaskEvaluator<'_> {
    /// Dependencies and frame compatibility are checked before pixels are evaluated.
    pub fn coverage(&self, id: &str, source: [f64; 2]) -> f32 {
        let mask = &self.resources.masks[id];
        let p = if matches!(
            mask.kind,
            MaskKind::Combine { .. }
                | MaskKind::LuminanceRange { .. }
                | MaskKind::SampledColor { .. }
                | MaskKind::Adjust { .. }
                | MaskKind::Refine { .. }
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
            MaskKind::RadialGradient {
                center,
                radii,
                rotation_degrees,
                feather,
                ..
            } => radial_gradient(p, *center, *radii, *rotation_degrees, *feather),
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
                    RasterCoverage::Float(&self.luminance[upstream_revision]),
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
            MaskKind::SampledColor { .. } | MaskKind::Refine { .. } => f64::from(sample_coverage(
                RasterCoverage::Float(&self.selections[id]),
                self.width,
                self.height,
                source,
            )),
            MaskKind::Adjust {
                mask,
                feather,
                invert,
                opacity,
                ..
            } => {
                let input = if *feather == 0 {
                    self.coverage(mask, source)
                } else {
                    sample_coverage(
                        RasterCoverage::Float(&self.selections[id]),
                        self.width,
                        self.height,
                        source,
                    )
                };
                let value = f64::from(input);
                opacity * if *invert { 1.0 - value } else { value }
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
                self.resources
                    .rasters
                    .raster(digest)
                    .expect("validated raster coverage"),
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

pub(crate) fn validate_radial_gradient(
    version: u32,
    center: [f64; 2],
    radii: [f64; 2],
    degrees: f64,
    feather: f64,
) -> QResult<()> {
    use crate::selection::parameter;
    crate::selection::validate_version(version)?;
    if !center.iter().all(|c| c.is_finite() && *c >= 0.0) {
        return Err(parameter(
            "center",
            "Center coordinates must be finite and nonnegative",
        ));
    }
    if !radii.iter().all(|&r| r.is_finite() && r > 0.0) {
        return Err(parameter(
            "radii",
            "Both outer radii must be positive finite frame distances",
        ));
    }
    if !(-360.0..=360.0).contains(&degrees) {
        return Err(parameter(
            "rotation_degrees",
            "Rotation must be in [-360, 360] degrees",
        ));
    }
    if !(0.0..=1.0).contains(&feather) {
        return Err(parameter(
            "feather",
            "Radial feather must be a fraction in [0, 1]",
        ));
    }
    Ok(())
}

fn radial_gradient(
    [x, y]: [f64; 2],
    [cx, cy]: [f64; 2],
    [rx, ry]: [f64; 2],
    degrees: f64,
    feather: f64,
) -> f64 {
    let (dx, dy) = (x - cx, y - cy);
    let (u, v) = match degrees {
        0.0 | 180.0 | -180.0 | 360.0 | -360.0 => (dx, dy),
        90.0 | -90.0 | 270.0 | -270.0 => (dy, dx),
        _ => {
            let (sin, cos) = libm::sincos(degrees.to_radians());
            (dx * cos + dy * sin, dy * cos - dx * sin)
        }
    };
    let (u, v) = (u / rx, v / ry);
    let r2 = u * u + v * v;
    if feather == 0.0 {
        return f64::from(u8::from(r2 <= 1.0));
    }
    if r2 >= 1.0 {
        return 0.0;
    }
    let t = ((1.0 - r2.sqrt()) / feather).min(1.0);
    t * t * (3.0 - 2.0 * t)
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

fn sample_coverage(values: RasterCoverage<'_>, width: u32, height: u32, point: [f64; 2]) -> f32 {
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
    let upper = f64::from(values.sample(y0 * width + x0)) * (1.0 - tx)
        + f64::from(values.sample(y0 * width + x1)) * tx;
    let lower = f64::from(values.sample(y1 * width + x0)) * (1.0 - tx)
        + f64::from(values.sample(y1 * width + x1)) * tx;
    (upper * (1.0 - ty) + lower * ty) as f32
}
