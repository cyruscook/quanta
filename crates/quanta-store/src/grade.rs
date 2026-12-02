use std::{collections::BTreeMap, sync::Arc};

use quanta_core::{Error, Result, sha256, validate_adaptive_grade_lut};

use crate::Manifest;

pub(crate) type Luts = BTreeMap<String, Arc<[u8]>>;
pub(crate) const MAX_GRADE_LUTS: usize = 128;

impl Manifest {
    pub fn grade_lut(&self, digest: &str) -> Option<&[u8]> {
        self.grade_luts.get(digest).map(AsRef::as_ref)
    }

    pub fn retain_grade_lut(&mut self, bytes: Vec<u8>) -> Result<String> {
        validate_adaptive_grade_lut(&bytes)?;
        let digest = sha256(&bytes);
        if !self.grade_luts.contains_key(&digest) {
            if self.grade_luts.len() == MAX_GRADE_LUTS {
                return Err(limit_exceeded());
            }
            self.grade_luts.insert(digest.clone(), bytes.into());
        }
        Ok(digest)
    }
}

pub(crate) fn lut_missing(digest: &str) -> Error {
    Error::new("artifact_unavailable", "Adaptive grade LUT is missing")
        .field("params.lut")
        .detail("digest", digest)
}

pub(crate) fn limit_exceeded() -> Error {
    Error::new(
        "artifact_limit",
        "Document reached its retained grade LUT limit",
    )
    .detail("maximum_grade_luts", MAX_GRADE_LUTS as u64)
}
