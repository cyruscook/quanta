use quanta_core::{Error, Frame, Node, QResult, Rect};

pub(crate) const IDENTITY: Affine = Affine([1., 0., 0., 0., 1., 0.]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Affine(pub [f64; 6]);

impl Affine {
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

    pub fn inverse(self) -> QResult<Self> {
        let [a, b, c, d, e, f] = self.0;
        let determinant = a * e - b * d;
        if determinant == 0.0 || !determinant.is_finite() || !self.0.iter().all(|v| v.is_finite()) {
            return Err(Error::new(
                "frame_mismatch",
                "The frame has no unambiguous source mapping",
            )
            .field("frame"));
        }
        let inverse = [
            e / determinant,
            -b / determinant,
            (b * f - e * c) / determinant,
            -d / determinant,
            a / determinant,
            (d * c - a * f) / determinant,
        ];
        if !inverse.iter().all(|value| value.is_finite()) {
            return Err(Error::new(
                "frame_mismatch",
                "The frame has no unambiguous source mapping",
            )
            .field("frame"));
        }
        Ok(Self(inverse))
    }

    pub fn translate(x: f64, y: f64) -> Self {
        Self([1., 0., x, 0., 1., y])
    }

    pub fn scale(x: f64, y: f64) -> Self {
        Self([x, 0., 0., 0., y, 0.])
    }
}

pub(crate) fn contains(width: u32, height: u32, [x, y]: [f64; 2]) -> bool {
    x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height)
}

pub fn point_to_source(frame: &Frame, point: [f64; 2]) -> QResult<[f64; 2]> {
    if !contains(frame.width, frame.height, point) {
        return Err(
            Error::new("invalid_parameter", "Point lies outside the observed frame").field("point"),
        );
    }
    Ok(Affine(frame.source_to_frame).inverse()?.point(point))
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Geometry {
    pub width: u32,
    pub height: u32,
    pub source_to_canvas: Affine,
}

impl Geometry {
    pub fn oriented(width: u32, height: u32, orientation: u8) -> QResult<Self> {
        let (w, h) = (f64::from(width), f64::from(height));
        let source_to_canvas = Affine(match orientation {
            1 => IDENTITY.0,
            2 => [-1., 0., w, 0., 1., 0.],
            3 => [-1., 0., w, 0., -1., h],
            4 => [1., 0., 0., 0., -1., h],
            5 => [0., 1., 0., 1., 0., 0.],
            6 => [0., -1., h, 1., 0., 0.],
            7 => [0., -1., h, -1., 0., w],
            8 => [0., 1., 0., -1., 0., w],
            _ => {
                return Err(Error::new("unsupported_source", "Invalid EXIF orientation")
                    .field("orientation"));
            }
        });
        let (width, height) = if orientation >= 5 {
            (height, width)
        } else {
            (width, height)
        };
        Ok(Self {
            width,
            height,
            source_to_canvas,
        })
    }

    pub fn apply(&mut self, node: &Node) -> QResult<()> {
        let invalid = |field| {
            Error::new(
                "invalid_parameter",
                "Geometry parameter is invalid for the current canvas",
            )
            .node(&node.id)
            .field(format!("params.{field}"))
        };
        let transform = match node.kind.as_str() {
            "crop" => {
                let parameter = |name| {
                    node.params
                        .get(name)
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| invalid(name))
                };
                let rect = Rect {
                    x: parameter("x")?,
                    y: parameter("y")?,
                    width: parameter("width")?,
                    height: parameter("height")?,
                };
                if rect.x >= self.width {
                    return Err(invalid("x"));
                }
                if rect.y >= self.height {
                    return Err(invalid("y"));
                }
                if rect.width == 0 || rect.width > self.width - rect.x {
                    return Err(invalid("width"));
                }
                if rect.height == 0 || rect.height > self.height - rect.y {
                    return Err(invalid("height"));
                }
                self.width = rect.width;
                self.height = rect.height;
                Affine::translate(-f64::from(rect.x), -f64::from(rect.y))
            }
            "rotate" => {
                let degrees = node
                    .params
                    .get("degrees")
                    .and_then(serde_json::Value::as_i64)
                    .ok_or_else(|| invalid("degrees"))?;
                let orientation = match degrees.rem_euclid(360) {
                    0 => 1,
                    90 => 6,
                    180 => 3,
                    270 => 8,
                    _ => return Err(invalid("degrees")),
                };
                let rotated = Self::oriented(self.width, self.height, orientation)?;
                self.width = rotated.width;
                self.height = rotated.height;
                rotated.source_to_canvas
            }
            "flip" => {
                let orientation = match node.params.get("axis").and_then(serde_json::Value::as_str)
                {
                    Some("horizontal") => 2,
                    Some("vertical") => 4,
                    _ => return Err(invalid("axis")),
                };
                Self::oriented(self.width, self.height, orientation)?.source_to_canvas
            }
            _ => return Ok(()),
        };
        self.source_to_canvas = self.source_to_canvas.then(transform);
        Ok(())
    }
}
