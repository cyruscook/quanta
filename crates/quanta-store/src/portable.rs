//! Content-addressed project publications for hosts that provide their own storage.

use std::{collections::BTreeMap, path::Path};

use quanta_core::{Error, MaskKind, Recipe, Result, sha256};

use crate::{MANIFEST_FILE, Manifest, Source, SourceStorage, catalog};

pub fn create_project(
    project_id: String,
    source: Source,
    source_bytes: &[u8],
    recipe: Recipe,
) -> Result<Manifest> {
    Manifest::create_with_storage(
        project_id,
        source,
        source_bytes.len() as u64,
        &sha256(source_bytes),
        recipe,
        SourceStorage::default(),
    )
}

#[derive(Debug)]
pub struct PreparedPublication {
    pub root: Vec<u8>,
    pub objects: BTreeMap<String, Vec<u8>>,
    /// Required source and coverage payloads, keyed by digest with their byte lengths.
    pub blobs: BTreeMap<String, u64>,
}

/// Build a self-contained managed project's metadata. The host verifies and stages all
/// objects and payloads, then commits the root using its expected-generation check.
pub fn prepare_publication(manifest: &Manifest, generation: u64) -> Result<PreparedPublication> {
    let SourceStorage::Managed { byte_length, .. } = &manifest.source_storage else {
        return Err(Error::new(
            "source_unavailable",
            "Embed the linked source to publish a portable project",
        )
        .field("source"));
    };
    let mut objects = BTreeMap::new();
    let mut blobs = BTreeMap::from([(
        manifest.source.identity.digest.clone(),
        byte_length.unwrap_or_default(),
    )]);
    let root = catalog::write(
        manifest,
        generation,
        None,
        Path::new(MANIFEST_FILE),
        &mut |digest, bytes| {
            objects.insert(digest.to_owned(), bytes.to_vec());
            Ok(())
        },
        &mut |mask| {
            if let MaskKind::Raster {
                digest,
                width,
                height,
            } = &mask.kind
            {
                let length = u64::from(*width) * u64::from(*height);
                if let Some(prior) = blobs.insert(digest.clone(), length)
                    && prior != length
                {
                    return Err(Error::new(
                        "invalid_mask",
                        "Raster coverage length differs from its shape",
                    )
                    .field("mask")
                    .detail("mask", mask.id.as_str()));
                }
            }
            Ok(())
        },
    )?;
    Ok(PreparedPublication {
        root,
        objects,
        blobs,
    })
}

/// Read the root and its hashed metadata objects. Source and raster bytes are
/// read separately when needed by the host.
pub fn read_publication(
    root: &[u8],
    mut read_object: impl FnMut(&str, u64) -> Result<Vec<u8>>,
) -> Result<(Manifest, u64)> {
    let (manifest, publication) =
        catalog::read(root, Path::new(MANIFEST_FILE), &mut |digest, limit| {
            let bytes = read_object(digest, limit)?;
            if bytes.len() as u64 <= limit {
                let observed = sha256(&bytes);
                if observed != digest {
                    return Err(Error::new(
                        "blob_digest_mismatch",
                        "Dependency blob digest differs",
                    )
                    .detail("digest", digest)
                    .detail("observed_digest", observed));
                }
            }
            Ok(bytes)
        })?;
    Ok((manifest, publication.generation))
}
