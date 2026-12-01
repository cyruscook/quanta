use std::{collections::BTreeSet, fs, io, path::Path};

use quanta_core::{Error, MaskKind, Result};
use schemars::JsonSchema;
use serde::Serialize;

use crate::{
    MANIFEST_FILE, SourceStorage, Store, catalog, files, path_value, store_io_error, sync_directory,
};

#[derive(Clone, Debug, JsonSchema, Serialize)]
pub struct Verification {
    pub version: u32,
    pub project_id: String,
    pub generation: u64,
    pub revisions: usize,
    pub masks: usize,
    pub frames: usize,
    pub inferences: usize,
    pub source_verified: bool,
}

impl Store {
    /// Verify committed metadata and permanent payloads without rendering or loading models.
    pub fn verify(&self) -> Result<Verification> {
        let (manifest, publication) = self.read_snapshot()?;
        catalog::validate(&manifest, &self.root.join(MANIFEST_FILE))?;
        self.verify_source_from(&manifest)?;
        for mask in manifest.masks.values() {
            catalog::verify_raster(self, mask)?;
        }
        for review in manifest.reviews.values() {
            self.read_review_submission(&manifest.project_id, review)?;
        }
        Ok(Verification {
            version: manifest.version,
            project_id: manifest.project_id,
            generation: publication.generation,
            revisions: manifest.revisions.len(),
            masks: manifest.masks.len(),
            frames: manifest.frames.len(),
            inferences: manifest.inferences.len(),
            source_verified: true,
        })
    }

    /// Materialize and validate a committed snapshot before publishing a new document.
    pub fn snapshot(&self, destination: impl AsRef<Path>, bundle_linked: bool) -> Result<Self> {
        self.snapshot_with_reviews(destination, bundle_linked, &[])
    }

    pub fn snapshot_with_reviews(
        &self,
        destination: impl AsRef<Path>,
        bundle_linked: bool,
        review_revisions: &[String],
    ) -> Result<Self> {
        let destination = destination.as_ref();
        let name = destination.file_name().ok_or_else(|| {
            Error::new(
                "invalid_destination",
                "Snapshot destination must name a directory",
            )
            .field("destination")
        })?;
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let parent = parent
            .canonicalize()
            .map_err(|error| store_io_error(error, parent))?;
        let destination = parent.join(name);
        if destination.starts_with(self.root()) {
            return Err(Error::new(
                "invalid_destination",
                "Snapshot must be outside the source document",
            )
            .field("destination"));
        }
        match fs::symlink_metadata(&destination) {
            Ok(_) => return Err(destination_exists(&destination)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(store_io_error(error, &destination)),
        }
        let (before, publication) = self.read_snapshot()?;
        catalog::validate(&before, &self.root.join(MANIFEST_FILE))?;
        let staging = tempfile::Builder::new()
            .prefix(".quanta-snapshot-")
            .tempdir_in(&parent)
            .map_err(|error| store_io_error(error, &parent))?;
        let mut staged = Self::new_destination(staging.path())?;
        let mut after = before.clone();
        if matches!(before.source_storage, SourceStorage::Managed { .. }) || bundle_linked {
            let digest = &before.source.identity.digest;
            let path = staged.blob_path(digest)?;
            let mut seen = None;
            files::put_blob(staged.root(), &path, digest, |file| {
                seen = Some(self.transfer_source(&before, files::MAX_PAYLOAD, file)?);
                Ok(())
            })?;
            let provenance = match &before.source_storage {
                SourceStorage::Managed { provenance, .. } => provenance.clone(),
                SourceStorage::Linked { locator } => Some(locator.clone()),
            };
            after.source_storage = SourceStorage::Managed {
                byte_length: seen,
                provenance,
            };
        } else {
            self.verify_source_from(&before)?;
            staged.authorized_source.clone_from(&self.authorized_source);
        }
        let mut copied = BTreeSet::new();
        for mask in before.masks.values() {
            if let MaskKind::Raster { digest, .. } = &mask.kind
                && copied.insert(digest)
            {
                let old_path = self.blob_path(digest)?;
                let new_path = staged.blob_path(digest)?;
                files::put_blob(staged.root(), &new_path, digest, |writer| {
                    let file = files::open_blob(self.root(), &old_path, digest)?;
                    files::transfer_verified(file, digest, files::MAX_PAYLOAD, &old_path, writer)?;
                    Ok(())
                })
                .map_err(|error| error.detail("mask", mask.id.as_str()))?;
            }
        }
        staged.write_manifest(&after, publication.generation, None)?;
        let reopened = staged.read()?;
        if reopened != after {
            return Err(Error::new(
                "snapshot_mismatch",
                "Snapshot metadata did not round-trip",
            ));
        }
        staged.verify_source_from(&reopened)?;
        crate::review::copy_reviews(self, &before, &staged, review_revisions)?;
        crate::review::copy_feedback(self, &before, &staged)?;
        publish(staging.path(), &destination)?;
        sync_directory(&parent)?;
        staged.root = destination;
        Ok(staged)
    }
}

fn destination_exists(destination: &Path) -> Error {
    Error::new("destination_exists", "Snapshot destination already exists")
        .field("destination")
        .detail("destination", path_value(destination))
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn publish(staging: &Path, destination: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    renameat_with(CWD, staging, CWD, destination, RenameFlags::NOREPLACE).map_err(|error| {
        let error: io::Error = error.into();
        if error.kind() == io::ErrorKind::AlreadyExists {
            destination_exists(destination)
        } else {
            store_io_error(error, destination)
        }
    })
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
fn publish(staging: &Path, destination: &Path) -> Result<()> {
    // Reserve the path with no clobber. The root remains absent until all assets are present.
    fs::create_dir(destination).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            destination_exists(destination)
        } else {
            store_io_error(error, destination)
        }
    })?;
    let result = (|| {
        for name in ["objects", "review", MANIFEST_FILE] {
            let source = staging.join(name);
            if name == "review" && !source.exists() {
                continue;
            }
            let target = destination.join(name);
            fs::rename(source, &target).map_err(|error| store_io_error(error, &target))?;
            sync_directory(destination)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(destination);
    }
    result
}
