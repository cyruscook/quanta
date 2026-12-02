//! Shared document types, recipe identity, and operation registry.

mod adaptive_grade;
mod error;
mod frame;
mod geometry;
mod operation;
mod operations_geometry;
mod plan;
mod recipe;
mod relative_depth;
mod repair_patch;
mod style_patch;

pub use adaptive_grade::{
    ADAPTIVE_GRADE_LUT_BYTES, ADAPTIVE_GRADE_LUT_DIMENSION, adaptive_grade_lut,
    validate_adaptive_grade_lut,
};
pub use error::{Error, QResult, Result};
pub use frame::{ColorTolerance, Frame, Mask, MaskKind, MaskOperation, Rect};
pub use geometry::{Affine, CanvasGeometry, GeometryMap, GeometryStep, GeometryTransform};
pub use operation::{
    MAX_BLUR_SIGMA, MAX_REMOVE_DONOR_REGIONS, OperationSchema, OperationSignalContract,
    ParameterSchema, ParameterType, RemoveDonorRegion, Stage, available_operations,
    available_operations_for_renderer, normalize_remove_guides, operation_mask_references,
    operation_masks, operation_schema, operation_schema_for_renderer, retouch_sample_revision,
};
pub use operations_geometry::{
    LensCalibration, available_lens_calibrations, lens_calibration, lens_calibration_for,
};
pub use plan::{
    GridSpace, MAX_IMAGE_PIXELS, PlanGrid, PlanStep, PlanStepKind, Primaries, ResolvedPlan,
    SignalConversion, SignalIntent, SignalState, ViewTransform, WhitePoint, pixel_count,
};
pub use recipe::{
    Alpha, Baseline, Edit, InputDomain, Interpretation, Node, Parameters, RENDERER_VERSION, Recipe,
    Revision, Source, SourceIdentity, Transfer,
};

pub use relative_depth::{MAX_RELATIVE_DEPTH_BYTES, RELATIVE_DEPTH_HEADER, RelativeDepthMap};
pub use repair_patch::{
    MAX_REPAIR_PATCH_BYTES, REPAIR_PATCH_HEADER, RepairPatch, repair_input_key, repair_patch_digest,
};
pub use style_patch::{
    MAX_STYLE_EDGE, STYLE_PATCH_EDGE, style_patch_digests, style_patch_regions,
    tiled_pixel_operation, validate_style_patches,
};

use serde::Serialize;
use sha2::{Digest, Sha256};

pub const MANIFEST_VERSION: u32 = 3;

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Hashes the compact JSON representation of a Quanta identity type.
/// Identity types use ordered collections for objects whose insertion order can vary.
pub fn digest_json<T: Serialize + ?Sized>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).expect("Quanta identity types serialize to JSON");
    sha256(&bytes)
}
