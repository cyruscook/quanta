use std::{
    fs,
    io::{Read, Seek},
};

use quanta_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::{Manifest, Store, files, is_digest, store_io_error, sync_directory};

const MAX_REVIEW_BYTES: u64 = 128 * 1024 * 1024;
const MAX_RECEIPT_BYTES: u64 = 16 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    revision: String,
    renderer_version: String,
    source_digest: String,
    source_fingerprint: String,
    width: u32,
    height: u32,
    profile: String,
    digest: String,
    frame: String,
}

pub(crate) fn copy_reviews(
    from: &Store,
    manifest: &Manifest,
    to: &Store,
    revisions: &[String],
) -> Result<()> {
    if revisions.is_empty() {
        return Ok(());
    }
    let directory = to.root().join("review");
    fs::create_dir(&directory).map_err(|error| store_io_error(error, &directory))?;
    sync_directory(to.root())?;
    for revision in revisions {
        if !is_digest(revision) {
            return Err(
                Error::new("invalid_digest", "Expected a full revision ID").field("revision")
            );
        }
        manifest.revision(revision)?;
        let name = format!("preview-{revision}.json");
        let (receipt, origin) = ["cache", "review"]
            .into_iter()
            .find_map(|origin| {
                let path = from.root().join(origin).join(&name);
                match files::open_safe(from.root(), &path, false) {
                    Ok(file) => Some((file, origin)),
                    Err(_) => None,
                }
            })
            .ok_or_else(|| invalid_revision_review(revision, "Stored preview is unavailable"))?;
        let receipt: Receipt = serde_json::from_reader(receipt.take(MAX_RECEIPT_BYTES + 1))
            .map_err(|_| invalid_revision_review(revision, "Stored preview receipt is invalid"))?;
        let source = &manifest.source.identity;
        let observed = manifest.frame(&receipt.frame)?;
        if receipt.version != 1
            || receipt.revision != *revision
            || receipt.renderer_version != manifest.revision(revision)?.recipe.renderer_version
            || receipt.source_digest != source.digest
            || receipt.source_fingerprint != source.fingerprint()
            || observed.revision != *revision
            || observed.width != receipt.width
            || observed.height != receipt.height
            || receipt.profile != "srgb-v1"
            || !is_digest(&receipt.digest)
        {
            return Err(invalid_revision_review(
                revision,
                "Stored preview binding is invalid",
            ));
        }
        let image = format!("{}.png", receipt.digest);
        let input = from.root().join(origin).join(&image);
        let output = directory.join(&image);
        let mut file = files::open_blob(from.root(), &input, &receipt.digest)?;
        let mut header = [0_u8; 24];
        file.read_exact(&mut header)
            .map_err(|error| store_io_error(error, &input))?;
        if &header[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR"
            || header[16..20] != receipt.width.to_be_bytes()
            || header[20..24] != receipt.height.to_be_bytes()
        {
            return Err(invalid_revision_review(
                revision,
                "Stored preview PNG does not match its receipt",
            ));
        }
        file.rewind()
            .map_err(|error| store_io_error(error, &input))?;
        files::put_blob(to.root(), &output, &receipt.digest, |writer| {
            files::transfer_verified(file, &receipt.digest, MAX_REVIEW_BYTES, &input, writer)?;
            Ok(())
        })?;
        let bytes = serde_json::to_vec(&receipt)
            .map_err(|error| invalid_revision_review(revision, error.to_string()))?;
        files::publish_root(to.root(), &directory.join(name), &bytes)?;
    }
    Ok(())
}

fn invalid_revision_review(revision: &str, message: impl Into<String>) -> Error {
    Error::new("invalid_review", message)
        .field("review_revisions")
        .detail("revision", revision)
}
