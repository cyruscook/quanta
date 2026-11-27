//! Shared document types, recipe identity, and operation registry.

mod error;
mod frame;
mod operation;
mod recipe;

pub use error::{Error, QResult, Result};
pub use frame::{Frame, Mask, MaskKind, MaskOperation, Rect};
pub use operation::{
    OperationSchema, ParameterSchema, ParameterType, Stage, available_operations, operation_schema,
};
pub use recipe::{
    Alpha, Baseline, Edit, InputDomain, Interpretation, Node, Parameters, RENDERER_VERSION, Recipe,
    Revision, Source, SourceIdentity, Transfer,
};

use serde::Serialize;
use sha2::{Digest, Sha256};

pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Hashes the compact JSON representation of a Quanta identity type.
/// Identity types use ordered collections for objects whose insertion order can vary.
pub fn digest_json<T: Serialize + ?Sized>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).expect("Quanta identity types serialize to JSON");
    sha256(&bytes)
}
