use std::collections::BTreeSet;

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use quanta_store::{Manifest, Review, ReviewRecord, Store};

use crate::{
    RenderRequest, RenderTarget, Result, ReviewCreateRequest, ReviewCreateResult,
    ReviewLinkRequest, ReviewLinkResult, ReviewReadRequest, ReviewReadResult, Service,
};

const STUDIO: &str = "https://quantaedit.com/studio/local";

impl Service {
    pub(crate) fn prepare_studio_previews<'a>(
        &self,
        store: &Store,
        manifest: &Manifest,
        revisions: impl IntoIterator<Item = &'a String>,
    ) -> Result<()> {
        for revision in revisions.into_iter().collect::<BTreeSet<_>>() {
            self.prepare_studio_preview(store, manifest, revision)?;
        }
        Ok(())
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
        // A later save may move the head to a revision without a native preview.
        let revision = request.revision.unwrap_or_else(|| manifest.head.clone());
        let project_id = store.review_link_identity(Some(&revision))?;
        self.prepare_studio_preview(&store, &manifest, &revision)?;
        let (project_name, mut fragment) = project_link(&store, &project_id);
        fragment.push_str("&revision=");
        fragment.push_str(&revision);
        Ok(ReviewLinkResult {
            url: format!("{STUDIO}{fragment}"),
            fragment,
            project_name,
            project_id,
            revision: Some(revision),
        })
    }

    pub fn review_create(&self, request: ReviewCreateRequest) -> Result<ReviewCreateResult> {
        let (store, manifest) = Store::open_snapshot(&request.document)?;
        // Invalid input must not trigger rendering; failed renders must not leave a new review.
        manifest.validate_review_request(request.title.as_deref(), &request.items)?;
        self.prepare_studio_previews(
            &store,
            &manifest,
            request
                .items
                .iter()
                .flat_map(|item| [&item.baseline_revision, &item.candidate_revision]),
        )?;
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
            url: format!("{STUDIO}{fragment}"),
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
