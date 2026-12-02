use std::{collections::BTreeMap, sync::Arc};

use quanta_core::{Error, RepairPatch, Result, sha256};

use crate::Manifest;

pub(crate) type Patches = BTreeMap<String, Arc<[u8]>>;
pub(crate) const MAX_PATCH_STORAGE: u64 = 32 * 1024 * 1024;
pub(crate) const MAX_PATCH_COUNT: usize = 4096;

impl Manifest {
    pub fn repair_patch(&self, digest: &str) -> Option<&[u8]> {
        self.repair_patches.get(digest).map(AsRef::as_ref)
    }

    pub fn retain_repair_patch(&mut self, bytes: Vec<u8>) -> Result<String> {
        let patch = RepairPatch::parse(&bytes)?;
        let source = &self.source.identity.interpretation;
        if !patch.region.fits(source.width, source.height) {
            return Err(Error::new(
                "invalid_artifact",
                "Repair patch exceeds the source grid",
            ));
        }
        let digest = sha256(&bytes);
        if !self.repair_patches.contains_key(&digest) {
            let used: u64 = self
                .repair_patches
                .values()
                .map(|value| value.len() as u64)
                .sum();
            if self.repair_patches.len() >= MAX_PATCH_COUNT
                || used + bytes.len() as u64 > MAX_PATCH_STORAGE
            {
                return Err(limit_exceeded());
            }
            self.repair_patches.insert(digest.clone(), bytes.into());
        }
        Ok(digest)
    }
}

pub(crate) fn patch_missing(digest: &str) -> Error {
    Error::new("artifact_unavailable", "Retained repair patch is missing")
        .field("params.patch")
        .detail("digest", digest)
}

pub(crate) fn limit_exceeded() -> Error {
    Error::new(
        "artifact_limit",
        "Document reached its retained repair patch budget",
    )
    .detail("maximum_patch_bytes", MAX_PATCH_STORAGE)
    .detail("maximum_patch_count", MAX_PATCH_COUNT as u64)
}
