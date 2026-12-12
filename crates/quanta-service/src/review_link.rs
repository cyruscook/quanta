use std::collections::BTreeSet;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use quanta_store::{Manifest, Review, ReviewRecord, Store};

use crate::{
    RenderRequest, RenderTarget, Result, ReviewCreateRequest, ReviewCreateResult,
    ReviewLinkRequest, ReviewLinkResult, ReviewReadRequest, ReviewReadResult, Service,
};

const VIEWER: &str = "https://cyruscook.github.io/quanta/viewer/";

impl Service {
    pub fn with_studio_reviews(mut self) -> Self {
        self.studio_reviews = true;
        self
    }

    fn review_url(&self, fragment: &str) -> String {
        let base = if self.studio_reviews {
            "https://quantaedit.com/studio/local"
        } else {
            VIEWER
        };
        format!("{base}{fragment}")
    }

    fn prepare_studio_preview(
        &self,
        store: &Store,
        manifest: &Manifest,
        revision: &str,
    ) -> Result<()> {
        let image = &manifest.source.identity.interpretation;
        self.render(RenderRequest {
            document: store.root().to_owned(),
            revision: revision.to_owned(),
            targets: Some(vec![RenderTarget::Preview]),
            settings: quanta_render::RenderSpec {
                long_edge: Some(1600.min(image.width.max(image.height))),
                ..Default::default()
            },
        })?;
        Ok(())
    }

    pub fn review_link(&self, request: ReviewLinkRequest) -> Result<ReviewLinkResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        let mut revision = request.revision;
        let project_id = store.review_link_identity(revision.as_deref())?;
        if self.studio_reviews {
            // A later save may move the head to a revision without a native preview.
            let selected = revision.get_or_insert_with(|| manifest.head.clone());
            self.prepare_studio_preview(&store, &manifest, selected)?;
        }
        let (project_name, mut fragment) = project_link(&store, &project_id);
        if let Some(revision) = &revision {
            fragment.push_str("&revision=");
            fragment.push_str(revision);
        }
        Ok(ReviewLinkResult {
            url: self.review_url(&fragment),
            fragment,
            project_name,
            project_id,
            revision,
        })
    }

    pub fn review_create(&self, request: ReviewCreateRequest) -> Result<ReviewCreateResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        if self.studio_reviews {
            // Invalid input must not trigger rendering; failed renders must not leave a new review.
            manifest.validate_review_request(request.title.as_deref(), &request.items)?;
            let revisions = request
                .items
                .iter()
                .flat_map(|item| [&item.baseline_revision, &item.candidate_revision])
                .collect::<BTreeSet<_>>();
            for revision in revisions {
                self.prepare_studio_preview(&store, &manifest, revision)?;
            }
        }
        let review = store.create_review(request.title, request.items)?;
        Ok(self.review_result(&store, manifest.project_id, review))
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

    pub(crate) fn review_result(
        &self,
        store: &Store,
        project_id: String,
        review: Review,
    ) -> ReviewCreateResult {
        let (project_name, mut fragment) = project_link(store, &project_id);
        fragment.push_str("&review=");
        fragment.push_str(&review.id);
        ReviewCreateResult {
            review,
            url: self.review_url(&fragment),
            fragment,
            project_name,
            project_id,
        }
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
