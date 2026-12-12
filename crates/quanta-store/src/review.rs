use std::collections::BTreeSet;
#[cfg(feature = "native")]
use std::{
    fs,
    io::{self, Read, Seek},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(feature = "native")]
use quanta_core::sha256;
use quanta_core::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Manifest, is_digest};
#[cfg(feature = "native")]
use crate::{Store, files, new_id, store_io_error, sync_directory};

#[cfg(feature = "native")]
const MAX_REVIEW_BYTES: u64 = 128 * 1024 * 1024;
#[cfg(feature = "native")]
const MAX_RECEIPT_BYTES: u64 = 16 * 1024;
#[cfg(feature = "native")]
const MAX_FEEDBACK_BYTES: u64 = 3 * 1024 * 1024;
#[cfg(feature = "native")]
const MAX_COMMENT_BYTES: usize = 4096;
const MAX_TITLE_BYTES: usize = 256;

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewItemRequest {
    /// Full ID of the retained revision for the viewer to review.
    pub candidate_revision: String,
    /// Full ID of a retained revision to compare against the candidate.
    pub baseline_revision: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewItem {
    pub id: String,
    pub candidate_revision: String,
    pub baseline_revision: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub id: String,
    pub created_at_ms: u64,
    pub title: Option<String>,
    pub items: Vec<ReviewItem>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewComment {
    pub item_id: String,
    pub comment: String,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSubmission {
    pub version: u32,
    pub project_id: String,
    pub review_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submitted_at_ms: Option<u64>,
    pub comments: Vec<ReviewComment>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
pub struct ReviewRecord {
    pub review: Review,
    pub submission: Option<ReviewSubmission>,
}

impl Manifest {
    pub fn validate_review_request(
        &self,
        title: Option<&str>,
        items: &[ReviewItemRequest],
    ) -> Result<()> {
        if !(1..=100).contains(&items.len()) {
            return Err(
                Error::new("invalid_request", "A review requires 1–100 comparisons").field("items"),
            );
        }
        if title
            .map(str::trim)
            .is_some_and(|title| title.len() > MAX_TITLE_BYTES)
        {
            return Err(
                Error::new("invalid_request", "Review title exceeds 256 UTF-8 bytes")
                    .field("title"),
            );
        }
        for (index, item) in items.iter().enumerate() {
            for (key, revision) in [
                ("candidate_revision", &item.candidate_revision),
                ("baseline_revision", &item.baseline_revision),
            ] {
                let field = format!("items.{index}.{key}");
                require_id(revision, &field)?;
                self.revision(revision)
                    .map_err(|error| error.field(field))?;
            }
        }
        Ok(())
    }

    pub fn review(&self, id: &str) -> Result<&Review> {
        require_id(id, "review_id")?;
        self.reviews.get(id).ok_or_else(|| {
            Error::new("review_not_found", "Review is unavailable in this document")
                .field("review_id")
                .detail("review_id", id)
        })
    }
}

#[cfg(feature = "native")]
impl Store {
    pub fn create_review(
        &self,
        title: Option<String>,
        items: Vec<ReviewItemRequest>,
    ) -> Result<Review> {
        let title = title
            .map(|title| title.trim().to_owned())
            .filter(|title| !title.is_empty());
        self.transact(|manifest| {
            manifest.validate_review_request(title.as_deref(), &items)?;
            let id = new_id("review")?;
            if manifest.reviews.contains_key(&id) {
                return Err(
                    Error::new("store_io", "Generated review ID already exists").retryable(true)
                );
            }
            let mut comparisons = Vec::with_capacity(items.len());
            for (index, item) in items.into_iter().enumerate() {
                comparisons.push(ReviewItem {
                    id: sha256(format!("{id}:{index}").as_bytes()),
                    candidate_revision: item.candidate_revision,
                    baseline_revision: item.baseline_revision,
                });
            }
            let created_at_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|duration| u64::try_from(duration.as_millis()).ok())
                .ok_or_else(|| Error::new("store_io", "System clock cannot timestamp a review"))?;
            let review = Review {
                id,
                created_at_ms,
                title,
                items: comparisons,
            };
            manifest.reviews.insert(review.id.clone(), review.clone());
            Ok(review)
        })
    }

    pub fn read_review_submission(
        &self,
        project_id: &str,
        review: &Review,
    ) -> Result<Option<ReviewSubmission>> {
        require_id(&review.id, "review_id")?;
        let path = feedback_path(self, &review.id);
        let file = match files::open_safe(self.root(), &path, false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(store_io_error(error, &path)),
        };
        let length = files::checked_length(&file, MAX_FEEDBACK_BYTES, &path)?;
        // A browser may create the target before it atomically replaces it on close.
        if length == 0 {
            return Ok(None);
        }
        let invalid = |message: &str| invalid_submission(&review.id, message);
        let mut bytes = Vec::with_capacity(length as usize);
        file.take(MAX_FEEDBACK_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| store_io_error(error, &path))?;
        if bytes.len() as u64 != length {
            return Err(invalid("Review submission changed while it was being read"));
        }
        let submission: ReviewSubmission = serde_json::from_slice(&bytes).map_err(|error| {
            invalid("Review submission is malformed").detail("cause", error.to_string())
        })?;
        if submission.version != 1
            || submission.project_id != project_id
            || submission.review_id != review.id
        {
            return Err(invalid(
                "Review submission does not match this project and review",
            ));
        }
        validate_comments(review, &submission.comments)?;
        Ok(Some(submission))
    }

    pub fn publish_review_submission(
        &self,
        project_id: &str,
        review: &Review,
        comments: Vec<ReviewComment>,
    ) -> Result<ReviewSubmission> {
        validate_comments(review, &comments)?;
        let _lock = self.lock()?;
        let manifest = self.read()?;
        if manifest.project_id != project_id || manifest.reviews.get(&review.id) != Some(review) {
            return Err(Error::new(
                "review_unavailable",
                "The project or review changed. Reopen the review.",
            ));
        }
        if let Some(existing) = self.read_review_submission(project_id, review)? {
            return Ok(existing);
        }
        let submitted_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| u64::try_from(duration.as_millis()).ok())
            .ok_or_else(|| Error::new("store_io", "System clock cannot timestamp feedback"))?;
        let submission = ReviewSubmission {
            version: 1,
            project_id: project_id.to_owned(),
            review_id: review.id.clone(),
            submitted_at_ms: Some(submitted_at_ms),
            comments,
        };
        let bytes = serde_json::to_vec(&submission)
            .map_err(|error| invalid_submission(&review.id, &error.to_string()))?;
        if bytes.len() as u64 > MAX_FEEDBACK_BYTES {
            return Err(invalid_submission(
                &review.id,
                "Review submission is too large",
            ));
        }
        files::publish_if_absent(self.root(), &feedback_path(self, &review.id), &bytes)?;
        // The browser creates the destination before completing its atomic write.
        self.read_review_submission(project_id, review)?
            .ok_or_else(|| {
                Error::new(
                "review_submission_pending",
                "The Viewer has reserved the feedback file. Finish submission there or try again.",
            )
            .retryable(true)
            })
    }
}

#[cfg(feature = "native")]
fn validate_comments(review: &Review, comments: &[ReviewComment]) -> Result<()> {
    if comments.len() != review.items.len()
        || comments.iter().zip(&review.items).any(|(comment, item)| {
            comment.item_id != item.id || comment.comment.len() > MAX_COMMENT_BYTES
        })
    {
        return Err(invalid_submission(
            &review.id,
            "Review submission must contain one comment of at most 4096 UTF-8 bytes for each item in order",
        ));
    }
    Ok(())
}

#[cfg(feature = "native")]
fn invalid_submission(id: &str, message: &str) -> Error {
    Error::new("invalid_review_submission", message)
        .field("review_id")
        .detail("review_id", id)
}

fn require_id(id: &str, field: &str) -> Result<()> {
    if is_digest(id) {
        return Ok(());
    }
    Err(Error::new(
        "invalid_request",
        "Expected a full lowercase hexadecimal ID",
    )
    .field(field))
}

pub(crate) fn validate_definitions(manifest: &Manifest) -> Result<()> {
    for (id, review) in &manifest.reviews {
        let mut item_ids = BTreeSet::new();
        if !is_digest(id)
            || id != &review.id
            || !(1..=100).contains(&review.items.len())
            || review.title.as_ref().is_some_and(|title| {
                title.is_empty() || title.len() > MAX_TITLE_BYTES || title.trim() != title
            })
            || review.items.iter().any(|item| {
                !is_digest(&item.id)
                    || !item_ids.insert(&item.id)
                    || !manifest.revisions.contains_key(&item.candidate_revision)
                    || !manifest.revisions.contains_key(&item.baseline_revision)
            })
        {
            return Err(Error::new(
                "invalid_review",
                "Invalid review definition or missing revision reference",
            )
            .detail("review_id", id.as_str()));
        }
    }
    Ok(())
}

#[cfg(feature = "native")]
fn feedback_path(store: &Store, id: &str) -> PathBuf {
    store
        .root()
        .join("review")
        .join(format!("feedback-{id}.json"))
}

#[cfg(feature = "native")]
pub(crate) fn copy_feedback(from: &Store, manifest: &Manifest, to: &Store) -> Result<()> {
    for review in manifest.reviews.values() {
        if let Some(submission) = from.read_review_submission(&manifest.project_id, review)? {
            let directory = to.root().join("review");
            fs::create_dir_all(&directory).map_err(|error| store_io_error(error, &directory))?;
            sync_directory(to.root())?;
            let bytes = serde_json::to_vec(&submission)
                .map_err(|error| Error::new("invalid_review_submission", error.to_string()))?;
            files::publish_root(to.root(), &feedback_path(to, &review.id), &bytes)?;
        }
    }
    Ok(())
}

#[cfg(feature = "native")]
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

#[cfg(feature = "native")]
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

#[cfg(feature = "native")]
fn invalid_revision_review(revision: &str, message: impl Into<String>) -> Error {
    Error::new("invalid_review", message)
        .field("review_revisions")
        .detail("revision", revision)
}
