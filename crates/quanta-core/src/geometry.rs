use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    Error, LensCoefficients, Node, QResult, Rect, lens_calibration_for,
    lens_profiles::radial_derivative_min, resolve_lens_correction,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f64; 6]);

impl Affine {
    pub const IDENTITY: Self = Self([1., 0., 0., 0., 1., 0.]);

    pub fn point(self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + b * y + c, d * x + e * y + f]
    }

    pub fn then(self, next: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [g, h, i, j, k, l] = next.0;
        Self([
            g * a + h * d,
            g * b + h * e,
            g * c + h * f + i,
            j * a + k * d,
            j * b + k * e,
            j * c + k * f + l,
        ])
    }

    pub fn inverse(self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let determinant = a * e - b * d;
        if determinant == 0.0 || !determinant.is_finite() || !self.0.iter().all(|v| v.is_finite()) {
            return None;
        }
        let inverse = [
            e / determinant,
            -b / determinant,
            (b * f - e * c) / determinant,
            -d / determinant,
            a / determinant,
            (d * c - a * f) / determinant,
        ];
        inverse
            .iter()
            .all(|value| value.is_finite())
            .then_some(Self(inverse))
    }

    pub fn translate(x: f64, y: f64) -> Self {
        Self([1., 0., x, 0., 1., y])
    }

    pub fn scale(x: f64, y: f64) -> Self {
        Self([x, 0., 0., 0., y, 0.])
    }
}

/// A sequence of source-to-output projections in continuous edge-origin coordinates.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryMap {
    pub version: u32,
    pub steps: Vec<GeometryStep>,
}

impl GeometryMap {
    pub fn is_valid(&self, output: Option<[u32; 2]>) -> bool {
        self.version == 1
            && !self.steps.is_empty()
            && output.is_none_or(|size| self.steps.last().is_some_and(|step| step.output == size))
            && self.steps.iter().all(GeometryStep::is_valid)
            && self
                .steps
                .windows(2)
                .all(|pair| pair[0].output == pair[1].input)
    }

    /// Return the source point only when every preceding canvas contains it.
    pub fn to_source(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        self.steps
            .iter()
            .rev()
            .try_fold(point, |p, step| step.to_input(p))
    }

    /// Project a source point only through canvases in which the source remains visible.
    pub fn from_source(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        self.steps
            .iter()
            .try_fold(point, |p, step| step.to_output(p))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GeometryStep {
    pub input: [u32; 2],
    pub output: [u32; 2],
    pub transform: GeometryTransform,
}

impl GeometryStep {
    fn is_valid(&self) -> bool {
        self.input.into_iter().chain(self.output).all(|n| n > 0)
            && match &self.transform {
                GeometryTransform::Affine { coefficients } => {
                    Affine(*coefficients).inverse().is_some()
                }
                GeometryTransform::Projective { forward, inverse } => {
                    let [w, h] = self.output.map(f64::from);
                    let corners = [[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
                    let denominator =
                        |[x, y]: [f64; 2]| inverse[6] * x + inverse[7] * y + inverse[8];
                    let sign = denominator(corners[0]).is_sign_positive();
                    corners.into_iter().all(|point| {
                        denominator(point).is_sign_positive() == sign
                            && project(*inverse, point)
                                .filter(|&source| on_canvas(source, self.input))
                                .and_then(|source| project(*forward, source))
                                .is_some_and(|[x, y]| {
                                    (x - point[0]).abs() <= 1e-8 * w
                                        && (y - point[1]).abs() <= 1e-8 * h
                                })
                    })
                }
                GeometryTransform::Radial {
                    center,
                    radius_scale,
                    maximum_radius,
                    coefficients,
                } => {
                    let r = *maximum_radius;
                    let derivative_lower_bound = radial_derivative_min(*coefficients, r);
                    center.iter().all(|v| v.is_finite())
                        && radius_scale.is_finite()
                        && *radius_scale > 0.0
                        && r.is_finite()
                        && r > 0.0
                        && coefficients.iter().all(|v| v.is_finite())
                        && derivative_lower_bound.is_finite()
                        && derivative_lower_bound > 0.0
                }
            }
    }

    pub fn to_input(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        if !on_canvas(point, self.output) {
            return None;
        }
        let source = match self.transform {
            GeometryTransform::Affine { coefficients } => {
                Affine(coefficients).inverse()?.point(point)
            }
            GeometryTransform::Projective { inverse, .. } => project(inverse, point)?,
            GeometryTransform::Radial {
                center,
                radius_scale,
                maximum_radius,
                coefficients,
            } => radial(
                point,
                center,
                radius_scale,
                maximum_radius,
                coefficients,
                false,
            )?,
        };
        on_canvas(source, self.input).then(|| clamp_edges(source, self.input))
    }

    pub fn to_output(&self, point: [f64; 2]) -> Option<[f64; 2]> {
        if !on_canvas(point, self.input) {
            return None;
        }
        let mapped = match self.transform {
            GeometryTransform::Affine { coefficients } => Affine(coefficients).point(point),
            GeometryTransform::Projective { forward, .. } => project(forward, point)?,
            GeometryTransform::Radial {
                center,
                radius_scale,
                maximum_radius,
                coefficients,
            } => radial(
                point,
                center,
                radius_scale,
                maximum_radius,
                coefficients,
                true,
            )?,
        };
        on_canvas(mapped, self.output).then(|| clamp_edges(mapped, self.output))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryTransform {
    /// Row-major coefficients for x'=ax+by+c, y'=dx+ey+f.
    Affine { coefficients: [f64; 6] },
    /// Row-major homogeneous matrices in continuous pixel coordinates.
    Projective {
        forward: [f64; 9],
        inverse: [f64; 9],
    },
    /// Full-frame correction with captured radius r*(c0+c1*r+c2*r²+c3*r³).
    Radial {
        center: [f64; 2],
        radius_scale: f64,
        maximum_radius: f64,
        coefficients: [f64; 4],
    },
}

fn on_canvas(point: [f64; 2], size: [u32; 2]) -> bool {
    point.into_iter().zip(size).all(|(coordinate, dimension)| {
        let dimension = f64::from(dimension);
        let rounding = (dimension * 1e-12).max(1e-10);
        coordinate >= -rounding && coordinate <= dimension + rounding
    })
}

fn clamp_edges(point: [f64; 2], size: [u32; 2]) -> [f64; 2] {
    [
        point[0].clamp(0.0, f64::from(size[0])),
        point[1].clamp(0.0, f64::from(size[1])),
    ]
}

fn radial(
    point: [f64; 2],
    center: [f64; 2],
    radius_scale: f64,
    maximum_radius: f64,
    coefficients: [f64; 4],
    invert: bool,
) -> Option<[f64; 2]> {
    let [x, y] = [point[0] - center[0], point[1] - center[1]];
    let radius = libm::hypot(x, y) / radius_scale;
    if radius == 0.0 {
        return Some(point);
    }
    let [d, c, b, a] = coefficients;
    let evaluate = |r: f64| r * (((a * r + b) * r + c) * r + d);
    let mapped = if invert {
        if radius > evaluate(maximum_radius) {
            return None;
        }
        let (mut lower, mut upper) = (0.0, maximum_radius);
        let mut estimate = radius.min(upper);
        for _ in 0..48 {
            let residual = evaluate(estimate) - radius;
            if residual.abs() <= 1e-13 {
                break;
            }
            if residual > 0.0 {
                upper = estimate;
            } else {
                lower = estimate;
            }
            let slope = ((4.0 * a * estimate + 3.0 * b) * estimate + 2.0 * c) * estimate + d;
            let next = estimate - residual / slope;
            estimate = if next > lower && next < upper {
                next
            } else {
                (lower + upper) * 0.5
            };
        }
        if (evaluate(estimate) - radius).abs() > 1e-12 {
            return None;
        }
        estimate
    } else {
        if radius > maximum_radius {
            return None;
        }
        evaluate(radius)
    };
    let scale = mapped / radius;
    Some([center[0] + x * scale, center[1] + y * scale])
}

fn matrix_inverse([a, b, c, d, e, f, g, h, i]: [f64; 9]) -> Option<[f64; 9]> {
    let cofactors = [
        e * i - f * h,
        c * h - b * i,
        b * f - c * e,
        f * g - d * i,
        a * i - c * g,
        c * d - a * f,
        d * h - e * g,
        b * g - a * h,
        a * e - b * d,
    ];
    let determinant = a * cofactors[0] + b * cofactors[3] + c * cofactors[6];
    if !determinant.is_finite() || determinant == 0.0 {
        return None;
    }
    let inverse = cofactors.map(|coefficient| coefficient / determinant);
    inverse.iter().all(|v| v.is_finite()).then_some(inverse)
}

fn project([a, b, c, d, e, f, g, h, i]: [f64; 9], [x, y]: [f64; 2]) -> Option<[f64; 2]> {
    let denominator = g * x + h * y + i;
    if !denominator.is_finite() || denominator.abs() < 1e-12 {
        return None;
    }
    let mapped = [
        (a * x + b * y + c) / denominator,
        (d * x + e * y + f) / denominator,
    ];
    mapped.iter().all(|v| v.is_finite()).then_some(mapped)
}

fn oriented(width: u32, height: u32, orientation: u8) -> QResult<([u32; 2], Affine)> {
    let (w, h) = (f64::from(width), f64::from(height));
    let coefficients = match orientation {
        1 => Affine::IDENTITY.0,
        2 => [-1., 0., w, 0., 1., 0.],
        3 => [-1., 0., w, 0., -1., h],
        4 => [1., 0., 0., 0., -1., h],
        5 => [0., 1., 0., 1., 0., 0.],
        6 => [0., -1., h, 1., 0., 0.],
        7 => [0., -1., h, -1., 0., w],
        8 => [0., 1., 0., -1., 0., w],
        _ => {
            return Err(Error::new("invalid_source", "Invalid EXIF orientation")
                .field("source.interpretation.orientation"));
        }
    };
    let size = if orientation >= 5 {
        [height, width]
    } else {
        [width, height]
    };
    Ok((size, Affine(coefficients)))
}

#[derive(Clone, Debug)]
pub struct CanvasGeometry {
    pub width: u32,
    pub height: u32,
    pub source_to_canvas: Affine,
    pub map: GeometryMap,
    /// Legacy orthogonal operations retain their single-sample raster path and frame representation.
    pub explicit_map: bool,
}

impl CanvasGeometry {
    pub fn oriented(width: u32, height: u32, orientation: u8) -> QResult<Self> {
        let (size, transform) = oriented(width, height, orientation)?;
        Ok(Self {
            width: size[0],
            height: size[1],
            source_to_canvas: transform,
            explicit_map: false,
            map: GeometryMap {
                version: 1,
                steps: vec![GeometryStep {
                    input: [width, height],
                    output: size,
                    transform: GeometryTransform::Affine {
                        coefficients: transform.0,
                    },
                }],
            },
        })
    }

    fn append(&mut self, size: [u32; 2], transform: GeometryTransform) {
        if let GeometryTransform::Affine { coefficients } = transform {
            self.source_to_canvas = self.source_to_canvas.then(Affine(coefficients));
        }
        self.map.steps.push(GeometryStep {
            input: [self.width, self.height],
            output: size,
            transform,
        });
        [self.width, self.height] = size;
    }

    pub fn apply(&mut self, node: &Node) -> QResult<()> {
        let invalid = |field: &str, message| {
            Error::new("invalid_parameter", message)
                .node(&node.id)
                .field(format!("params.{field}"))
        };
        let float = |field: &str| {
            node.params
                .get(field)
                .and_then(serde_json::Value::as_f64)
                .filter(|v| v.is_finite())
                .ok_or_else(|| invalid(field, "Expected a normalized finite number"))
        };
        let integer = |field: &str| {
            node.params
                .get(field)
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| invalid(field, "Expected a normalized positive dimension"))
        };
        let size = [self.width, self.height];
        let (output, transform) = match (node.kind.as_str(), node.version) {
            ("crop", 1) => {
                let rect = Rect {
                    x: integer("x")?,
                    y: integer("y")?,
                    width: integer("width")?,
                    height: integer("height")?,
                };
                if !rect.fits(self.width, self.height) {
                    let field = if rect.x >= self.width {
                        "x"
                    } else if rect.y >= self.height {
                        "y"
                    } else if rect.width == 0 || rect.width > self.width - rect.x {
                        "width"
                    } else {
                        "height"
                    };
                    return Err(invalid(field, "Crop exceeds incoming canvas")
                        .detail("incoming_width", self.width)
                        .detail("incoming_height", self.height));
                }
                (
                    [rect.width, rect.height],
                    Affine::translate(-f64::from(rect.x), -f64::from(rect.y)),
                )
            }
            ("rotate", 1) => {
                let degrees = node
                    .params
                    .get("degrees")
                    .and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| invalid("degrees", "Expected a normalized quarter turn"))?;
                let orientation = quarter_turn(degrees.rem_euclid(360) as f64)
                    .ok_or_else(|| invalid("degrees", "Expected a multiple of 90 degrees"))?;
                oriented(self.width, self.height, orientation)?
            }
            ("flip", 1) => {
                let orientation = match node.params.get("axis").and_then(serde_json::Value::as_str)
                {
                    Some("horizontal") => 2,
                    Some("vertical") => 4,
                    _ => return Err(invalid("axis", "Expected a horizontal or vertical axis")),
                };
                oriented(self.width, self.height, orientation)?
            }
            ("rotate", 2) | ("straighten", 1) => {
                let degrees = float("degrees")?.rem_euclid(360.0);
                let expand = node
                    .params
                    .get("canvas")
                    .and_then(serde_json::Value::as_str)
                    == Some("expand");
                if degrees == 0.0 {
                    return Ok(());
                }
                if let Some(orientation) = quarter_turn(degrees)
                    && (expand || self.width == self.height || orientation == 3)
                {
                    oriented(self.width, self.height, orientation)?
                } else {
                    self.explicit_map = true;
                    rotation(size, degrees, expand).ok_or_else(|| {
                        invalid(
                            "degrees",
                            "Expanded rotation exceeds addressable canvas dimensions",
                        )
                    })?
                }
            }
            ("perspective", 1) => {
                let mut corners = [[0.0; 2]; 4];
                for ([x, y], pair) in corners.iter_mut().zip([
                    ["top_left_x", "top_left_y"],
                    ["top_right_x", "top_right_y"],
                    ["bottom_right_x", "bottom_right_y"],
                    ["bottom_left_x", "bottom_left_y"],
                ]) {
                    *x = float(pair[0])?;
                    *y = float(pair[1])?;
                }
                let output = [integer("width")?, integer("height")?];
                let output = [
                    if output[0] == 0 { size[0] } else { output[0] },
                    if output[1] == 0 { size[1] } else { output[1] },
                ];
                if output == size && corners == [[0., 0.], [1., 0.], [1., 1.], [0., 1.]] {
                    return Ok(());
                }
                let [forward, inverse] = perspective(corners, size, output).ok_or_else(|| {
                    Error::new("invalid_parameter", "Perspective corners need a well-conditioned convex quadrilateral in clockwise order")
                        .field("params").node(&node.id).detail("coordinates", "perspective_corners")
                })?;
                self.explicit_map = true;
                self.append(output, GeometryTransform::Projective { forward, inverse });
                return Ok(());
            }
            ("lens_distortion", 1) => {
                let profile = lens_calibration_for(node, self.width, self.height)?;
                let strength = float("strength")?;
                if strength == 0.0 {
                    return Ok(());
                }
                let [a, b, c] = profile.ptlens;
                let d = 1.0 - a - b - c;
                let coefficients = [
                    1.0,
                    strength * c / (d * d),
                    strength * b / (d * d * d),
                    strength * a / (d * d * d * d),
                ];
                self.explicit_map = true;
                self.append(
                    size,
                    GeometryTransform::Radial {
                        center: size.map(|span| f64::from(span) / 2.0),
                        radius_scale: f64::from(self.width.min(self.height)) / 2.0,
                        maximum_radius: 2.0,
                        coefficients,
                    },
                );
                return Ok(());
            }
            ("lens_distortion", 2) => {
                let correction = resolve_lens_correction(node, self.width, self.height)?;
                let LensCoefficients::Distortion(terms) = correction.coefficients else {
                    unreachable!("lens distortion coefficients")
                };
                let strength = float("strength")?;
                if strength == 0.0 || terms == [0.0; 3] {
                    return Ok(());
                }
                let [a, b, c] = terms.map(|term| strength * term);
                let center = size.map(|span| f64::from(span) / 2.0);
                self.explicit_map = true;
                self.append(
                    size,
                    GeometryTransform::Radial {
                        center,
                        radius_scale: libm::hypot(center[0], center[1]),
                        maximum_radius: 1.0,
                        coefficients: [1.0, a, b, c],
                    },
                );
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.append(
            output,
            GeometryTransform::Affine {
                coefficients: transform.0,
            },
        );
        Ok(())
    }
}

fn quarter_turn(degrees: f64) -> Option<u8> {
    match degrees {
        0.0 => Some(1),
        90.0 => Some(6),
        180.0 => Some(3),
        270.0 => Some(8),
        _ => None,
    }
}

fn rotation(size: [u32; 2], degrees: f64, expand: bool) -> Option<([u32; 2], Affine)> {
    let [width, height] = size.map(f64::from);
    let (sin, cos) = match degrees {
        90.0 => (1.0, 0.0),
        270.0 => (-1.0, 0.0),
        _ => libm::sincos(degrees * (std::f64::consts::PI / 180.0)),
    };
    let output = if expand {
        [
            width * cos.abs() + height * sin.abs(),
            width * sin.abs() + height * cos.abs(),
        ]
        .map(f64::ceil)
    } else {
        [width, height]
    };
    if output
        .iter()
        .any(|&span| !(1.0..=u32::MAX as f64).contains(&span))
    {
        return None;
    }
    let center = Affine([cos, -sin, 0.0, sin, cos, 0.0]);
    let transform = Affine::translate(-width / 2.0, -height / 2.0)
        .then(center)
        .then(Affine::translate(output[0] / 2.0, output[1] / 2.0));
    Some((output.map(|span| span as u32), transform))
}

fn perspective(corners: [[f64; 2]; 4], input: [u32; 2], output: [u32; 2]) -> Option<[[f64; 9]; 2]> {
    for index in 0..4 {
        let [ax, ay] = corners[index];
        let [bx, by] = corners[(index + 1) % 4];
        let [cx, cy] = corners[(index + 2) % 4];
        let cross = (bx - ax) * (cy - by) - (by - ay) * (cx - bx);
        if cross <= 1e-6 {
            return None;
        }
    }
    let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = corners;
    let (dx1, dy1) = (x1 - x2, y1 - y2);
    let (dx2, dy2) = (x3 - x2, y3 - y2);
    let (sx, sy) = (x0 - x1 + x2 - x3, y0 - y1 + y2 - y3);
    let denominator = dx1 * dy2 - dx2 * dy1;
    let g = (sx * dy2 - dx2 * sy) / denominator;
    let h = (dx1 * sy - sx * dy1) / denominator;
    if [1.0 + g, 1.0 + h, 1.0 + g + h]
        .iter()
        .any(|&weight| !(1e-6..=1e6).contains(&weight))
    {
        return None;
    }
    let [iw, ih] = input.map(f64::from);
    let [ow, oh] = output.map(f64::from);
    let inverse = [
        (x1 - x0 + g * x1) * iw / ow,
        (x3 - x0 + h * x3) * iw / oh,
        x0 * iw,
        (y1 - y0 + g * y1) * ih / ow,
        (y3 - y0 + h * y3) * ih / oh,
        y0 * ih,
        g / ow,
        h / oh,
        1.0,
    ];
    Some([matrix_inverse(inverse)?, inverse])
}
