use std::{collections::BTreeMap, sync::Arc};

use quanta_core::{Error, Frame, RelativeDepthMap, Result, sha256};

use crate::Manifest;

pub(crate) type Maps = BTreeMap<String, Arc<[u8]>>;
pub(crate) const MAX_MAP_COUNT: usize = 64;
pub(crate) const MAX_DEPTH_STORAGE: u64 = 64 * 1024 * 1024;

impl Manifest {
    pub fn relative_depth_map(&self, digest: &str) -> Option<&[u8]> {
        self.relative_depth_maps.get(digest).map(AsRef::as_ref)
    }

    pub fn retain_relative_depth_map(&mut self, bytes: Vec<u8>) -> Result<String> {
        let map = RelativeDepthMap::parse(&bytes)?;
        map.verify_frame(self.frame(map.frame)?)?;
        let digest = sha256(&bytes);
        if !self.relative_depth_maps.contains_key(&digest) {
            check_limits(&self.relative_depth_maps, bytes.len() as u64, 1)?;
            self.relative_depth_maps
                .insert(digest.clone(), bytes.into());
        }
        Ok(digest)
    }

    pub fn relative_depth_for_frame(
        &self,
        digest: &str,
        frame: &Frame,
    ) -> Result<RelativeDepthMap<'_>> {
        let map = RelativeDepthMap::parse(
            self.relative_depth_map(digest)
                .ok_or_else(|| missing(digest))?,
        )?;
        map.verify_frame(frame)?;
        Ok(map)
    }
}

pub(crate) fn check_limits(
    maps: &Maps,
    additional_bytes: u64,
    additional_maps: usize,
) -> Result<()> {
    if maps.len() + additional_maps > MAX_MAP_COUNT
        || maps.values().map(|bytes| bytes.len() as u64).sum::<u64>() + additional_bytes
            > MAX_DEPTH_STORAGE
    {
        Err(limit_exceeded())
    } else {
        Ok(())
    }
}

pub(crate) fn missing(digest: &str) -> Error {
    Error::new(
        "artifact_unavailable",
        "Retained relative depth map is missing",
    )
    .detail("digest", digest)
}

pub(crate) fn limit_exceeded() -> Error {
    Error::new(
        "artifact_limit",
        "Relative depth maps exceed the project limit",
    )
}
