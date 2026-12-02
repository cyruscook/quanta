use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use quanta_store::{Review, ReviewRecord, Store};

use crate::{
    Result, ReviewCreateRequest, ReviewCreateResult, ReviewLinkRequest, ReviewLinkResult,
    ReviewReadRequest, ReviewReadResult, Service,
};

const VIEWER: &str = "https://cyruscook.github.io/quanta/viewer/";

impl Service {
    pub fn review_link(&self, request: ReviewLinkRequest) -> Result<ReviewLinkResult> {
        let store = Store::open(&request.document)?;
        let project_id = store.review_link_identity(request.revision.as_deref())?;
        let (project_name, mut fragment) = project_link(&store, &project_id);
        if let Some(revision) = &request.revision {
            fragment.push_str("&revision=");
            fragment.push_str(revision);
        }
        Ok(ReviewLinkResult {
            url: format!("{VIEWER}{fragment}"),
            fragment,
            project_name,
            project_id,
            revision: request.revision,
        })
    }

    pub fn review_create(&self, request: ReviewCreateRequest) -> Result<ReviewCreateResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        let review = store.create_review(request.title, request.items)?;
        Ok(review_result(&store, manifest.project_id, review))
    }

    pub fn review_read(&self, request: ReviewReadRequest) -> Result<ReviewReadResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        let mut definitions = if let Some(id) = request.review_id {
            vec![manifest.review(&id)?]
        } else {
            manifest.reviews.values().collect::<Vec<_>>()
        };
        definitions.sort_unstable_by(|left, right| {
            right
                .created_at_ms
                .cmp(&left.created_at_ms)
                .then_with(|| left.id.cmp(&right.id))
        });
        let reviews = definitions
            .into_iter()
            .map(|review| {
                let submission = store.read_review_submission(&manifest.project_id, review)?;
                Ok(ReviewRecord {
                    review: review.clone(),
                    submission,
                })
            })
            .collect::<Result<_>>()?;
        Ok(ReviewReadResult {
            project_id: manifest.project_id,
            reviews,
        })
    }
}

pub(crate) fn review_result(
    store: &Store,
    project_id: String,
    review: Review,
) -> ReviewCreateResult {
    let (project_name, mut fragment) = project_link(store, &project_id);
    fragment.push_str("&review=");
    fragment.push_str(&review.id);
    ReviewCreateResult {
        review,
        url: format!("{VIEWER}{fragment}"),
        fragment,
        project_name,
        project_id,
    }
}

fn project_link(store: &Store, project_id: &str) -> (String, String) {
    let name = store
        .root()
        .file_name()
        .filter(|name| name.len() <= 1024)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Quanta project".to_owned());
    let encoded_name = utf8_percent_encode(&name, NON_ALPHANUMERIC);
    let fragment = format!("#review?project={project_id}&name={encoded_name}");
    (name, fragment)
}
