use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use quanta_store::{Review, ReviewSubmission, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, Service};

const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_TIMEOUT_MS: u64 = 3_600_000;
const POLL_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewWaitRequest {
    pub document: PathBuf,
    /// Full ID returned by review-create or review-read.
    pub review_id: String,
    /// Maximum time to wait, in milliseconds. Defaults to 30000. Use 0 for one immediate check.
    #[schemars(range(max = 3_600_000))]
    pub timeout_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, Serialize)]
pub struct ReviewWaitResult {
    pub project_id: String,
    pub review: Review,
    /// The submitted feedback, or null if the time elapsed before submission.
    pub submission: Option<ReviewSubmission>,
}

impl Service {
    pub fn review_wait(&self, request: ReviewWaitRequest) -> Result<ReviewWaitResult> {
        let timeout_ms = request.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
        if timeout_ms > MAX_TIMEOUT_MS {
            return Err(Error::new(
                "invalid_request",
                format!("Maximum timeout is {MAX_TIMEOUT_MS} ms"),
            )
            .field("timeout_ms"));
        }
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        let review = manifest.review(&request.review_id)?.clone();
        let project_id = manifest.project_id;
        loop {
            if self.cancellation.is_cancelled() {
                return Err(Error::new("cancelled", "Review wait was cancelled"));
            }
            let submission = store.read_review_submission(&project_id, &review)?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if submission.is_some() || remaining.is_zero() {
                return Ok(ReviewWaitResult {
                    project_id,
                    review,
                    submission,
                });
            }
            thread::sleep(remaining.min(POLL_INTERVAL));
        }
    }
}
