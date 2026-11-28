use quanta_core::{
    Affine, Error, Frame, GeometryMap, GeometryStep, GeometryTransform, Mask, QResult,
};

pub(crate) fn contains(width: u32, height: u32, [x, y]: [f64; 2]) -> bool {
    x >= 0.0 && y >= 0.0 && x < f64::from(width) && y < f64::from(height)
}

#[derive(Clone, Copy)]
pub(crate) enum Mapping<'a> {
    Affine { forward: Affine, inverse: Affine },
    Explicit(&'a GeometryMap),
}

impl<'a> Mapping<'a> {
    fn new(
        affine: Option<[f64; 6]>,
        map: Option<&'a GeometryMap>,
        output: Option<[u32; 2]>,
    ) -> Option<Self> {
        match (affine, map) {
            (Some(coefficients), None) => {
                let forward = Affine(coefficients);
                Some(Self::Affine {
                    forward,
                    inverse: forward.inverse()?,
                })
            }
            (None, Some(map)) if map.is_valid(output) => Some(Self::Explicit(map)),
            _ => None,
        }
    }

    pub fn frame(frame: &'a Frame) -> QResult<Self> {
        Self::new(
            frame.source_to_frame,
            frame.geometry.as_ref(),
            Some([frame.width, frame.height]),
        )
        .ok_or_else(|| frame_mapping_error(&frame.id))
    }

    pub fn mask(mask: &'a Mask) -> QResult<Self> {
        Self::new(mask.source_to_frame, mask.geometry.as_ref(), None)
            .ok_or_else(|| frame_mapping_error(&mask.frame).detail("mask", mask.id.as_str()))
    }

    pub fn to_source(self, point: [f64; 2]) -> Option<[f64; 2]> {
        match self {
            Self::Affine { inverse, .. } => Some(inverse.point(point)),
            Self::Explicit(map) => map.to_source(point),
        }
    }

    pub fn map_from_source(self, point: [f64; 2]) -> Option<[f64; 2]> {
        match self {
            Self::Affine { forward, .. } => Some(forward.point(point)),
            Self::Explicit(map) => map.from_source(point),
        }
    }
}

pub(crate) fn frame_mapping_error(frame: &str) -> Error {
    Error::new(
        "frame_mismatch",
        "The frame has no unambiguous source mapping",
    )
    .field("frame")
    .detail("frame", frame)
}

pub fn point_to_source(frame: &Frame, point: [f64; 2]) -> QResult<[f64; 2]> {
    if !contains(frame.width, frame.height, point) {
        return Err(
            Error::new("invalid_parameter", "Point lies outside the observed frame")
                .field("point")
                .detail("frame", frame.id.as_str()),
        );
    }
    Mapping::frame(frame)?
        .to_source(point)
        .ok_or_else(|| frame_mapping_error(&frame.id).field("point"))
}

pub fn point_from_source(frame: &Frame, point: [f64; 2]) -> QResult<[f64; 2]> {
    Mapping::frame(frame)?
        .map_from_source(point)
        .filter(|&mapped| contains(frame.width, frame.height, mapped))
        .ok_or_else(|| frame_mapping_error(&frame.id).field("point"))
}

pub(crate) fn append_affine(map: &mut GeometryMap, size: [u32; 2], affine: Affine) {
    let input = map
        .steps
        .last()
        .expect("canvas map always has an orientation step")
        .output;
    if size != input || affine != Affine::IDENTITY {
        map.steps.push(GeometryStep {
            input,
            output: size,
            transform: GeometryTransform::Affine {
                coefficients: affine.0,
            },
        });
    }
}
