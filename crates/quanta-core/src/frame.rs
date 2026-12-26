use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::GeometryMap;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn fits(self, width: u32, height: u32) -> bool {
        self.width > 0
            && self.height > 0
            && self
                .x
                .checked_add(self.width)
                .is_some_and(|end| end <= width)
            && self
                .y
                .checked_add(self.height)
                .is_some_and(|end| end <= height)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct Frame {
    pub id: String,
    pub source_fingerprint: String,
    pub revision: String,
    pub width: u32,
    pub height: u32,
    pub region: Rect,
    pub full_width: u32,
    pub full_height: u32,
    /// Orthogonal pipeline mapping in continuous source coordinates, before orientation.
    /// For [a, b, c, d, e, f], x' = ax + by + c, y' = dx + ey + f.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_to_frame: Option<[f64; 6]>,
    /// Viewport-aware map for warped canvases. Exactly one mapping representation is present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometryMap>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
pub struct Mask {
    pub id: String,
    pub source_fingerprint: String,
    pub frame: String,
    /// Affine mapping to the original observation frame, where feather is evaluated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_to_frame: Option<[f64; 6]>,
    /// Explicit mapping to the original warped observation frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<GeometryMap>,
    pub kind: MaskKind,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MaskKind {
    Rectangle {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        feather: f64,
    },
    Ellipse {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[serde(default)]
        feather: f64,
    },
    Polygon {
        points: Vec<[f64; 2]>,
        #[serde(default)]
        feather: f64,
    },
    /// Elliptical falloff from full coverage at the center to zero at the outer radii.
    RadialGradient {
        #[schemars(range(min = 1, max = 1))]
        version: u32,
        /// Center [x, y] on the observed image in continuous frame pixels.
        center: [f64; 2],
        /// Positive outer radii [rx, ry] in frame pixels. May extend past the image.
        radii: [f64; 2],
        /// Clockwise rotation around the center, in degrees.
        #[serde(default)]
        #[schemars(range(min = -360.0, max = 360.0))]
        rotation_degrees: f64,
        /// Fraction of each radius over which coverage fades smoothly inward from the edge. Zero gives a hard edge.
        #[schemars(range(min = 0.0, max = 1.0))]
        feather: f64,
    },
    /// Linear ramp from zero coverage at start to full coverage at end, clamped beyond both.
    Gradient {
        /// Gradient start point [x, y] in continuous observed-frame pixels. Bounds are inclusive (0 <= x <= frame width, 0 <= y <= frame height). The point must map to the source and differ from end.
        start: [f64; 2],
        /// Gradient end point [x, y] in continuous observed-frame pixels. Bounds are inclusive (0 <= x <= frame width, 0 <= y <= frame height). The point must map to the source and differ from start.
        end: [f64; 2],
    },
    Brush {
        points: Vec<[f64; 2]>,
        radius: f64,
        #[serde(default)]
        feather: f64,
    },
    LuminanceRange {
        min: f64,
        max: f64,
        #[serde(default)]
        feather: f64,
        upstream_revision: String,
    },
    /// Select colors near one or more sampled points, with optional exclusion samples.
    SampledColor {
        #[schemars(range(min = 1, max = 1))]
        version: u32,
        /// Revision of the observation frame. Sampling uses its developed working pixels.
        upstream_revision: String,
        /// Positive sample points in continuous observation-frame pixels.
        #[schemars(length(min = 1, max = 32))]
        include: Vec<[f64; 2]>,
        /// Negative sample points in continuous observation-frame pixels.
        #[serde(default)]
        #[schemars(length(max = 32))]
        exclude: Vec<[f64; 2]>,
        #[serde(default)]
        tolerance: ColorTolerance,
    },
    /// Grow, shrink or trace the boundary of any retained mask on the source grid.
    Refine {
        #[schemars(range(min = 1, max = 1))]
        version: u32,
        mask: String,
        /// Revision of the observation frame, used for RGB edge guidance.
        upstream_revision: String,
        /// Signed square-radius offset in source pixels. Positive grows, negative shrinks.
        #[serde(default)]
        #[schemars(range(min = -32, max = 32))]
        offset: i32,
        /// Source pixel radius for tracing mixed foreground and background colors. Zero disables edge guidance.
        #[serde(default)]
        #[schemars(range(max = 8))]
        edge_radius: u32,
    },
    /// Soften a retained mask, optionally invert coverage, then scale its strength.
    Adjust {
        #[schemars(range(min = 1, max = 1))]
        version: u32,
        mask: String,
        /// Softening radius in full-resolution source pixels. Zero preserves the original edge.
        #[serde(default)]
        #[schemars(range(max = 256))]
        feather: u32,
        #[serde(default)]
        invert: bool,
        /// Final coverage multiplier, including for inverted selections.
        #[serde(default = "full_opacity")]
        #[schemars(range(min = 0.0, max = 1.0))]
        opacity: f64,
    },
    Combine {
        operation: MaskOperation,
        left: String,
        right: String,
    },
    Raster {
        digest: String,
        width: u32,
        height: u32,
    },
}

fn full_opacity() -> f64 {
    1.0
}

impl MaskKind {
    pub fn child_masks(&self) -> impl Iterator<Item = (&'static str, &str)> {
        match self {
            Self::Combine { left, right, .. } => [
                Some(("left", left.as_str())),
                Some(("right", right.as_str())),
            ],
            Self::Refine { mask, .. } | Self::Adjust { mask, .. } => {
                [Some(("mask", mask.as_str())), None]
            }
            _ => [None, None],
        }
        .into_iter()
        .flatten()
    }

    pub fn uses_working_pixels(&self) -> bool {
        match self {
            Self::LuminanceRange { .. } | Self::SampledColor { .. } => true,
            Self::Refine { edge_radius, .. } => *edge_radius > 0,
            _ => false,
        }
    }

    pub fn has_selection_plane(&self) -> bool {
        matches!(
            self,
            Self::SampledColor { .. } | Self::Refine { .. } | Self::Adjust { feather: 1.., .. }
        )
    }

    pub fn upstream_revision(&self) -> Option<&str> {
        match self {
            Self::LuminanceRange {
                upstream_revision, ..
            }
            | Self::SampledColor {
                upstream_revision, ..
            }
            | Self::Refine {
                upstream_revision, ..
            } => Some(upstream_revision),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ColorTolerance {
    /// Full-coverage hue tolerance in OKLCh degrees.
    #[schemars(range(min = 0.1, max = 180.0))]
    pub hue: f64,
    /// Full-coverage tolerance in OKLCh chroma units.
    #[schemars(range(min = 0.001, max = 1.0))]
    pub chroma: f64,
    /// Full-coverage tolerance in OKLab lightness units.
    #[schemars(range(min = 0.001, max = 1.0))]
    pub lightness: f64,
    /// Additional transition width as a proportion of each tolerance. Zero selects hard boundaries.
    #[schemars(range(min = 0.0, max = 2.0))]
    pub feather: f64,
}

impl Default for ColorTolerance {
    fn default() -> Self {
        Self {
            hue: 14.0,
            chroma: 0.045,
            lightness: 0.12,
            feather: 0.6,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaskOperation {
    Union,
    Intersection,
    Subtract,
}

impl MaskOperation {
    pub fn coverage(self, left: f32, right: f32) -> f32 {
        match self {
            Self::Union => left.max(right),
            Self::Intersection => left.min(right),
            Self::Subtract => left * (1.0 - right),
        }
    }
}
