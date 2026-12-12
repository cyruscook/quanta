use std::{collections::BTreeMap, path::PathBuf};

use quanta_core::{Error, Frame, Result, Revision};
use quanta_io::{ExportFormat, ExportOptions};
use quanta_render::{RenderSpec, Rendered};
use quanta_store::{Manifest, Review, ReviewComment, ReviewSubmission, Store};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ReviewCreateResult, Service, evaluation::Work};

const PREVIEW_LONG_EDGES: [u32; 5] = [1600, 1280, 960, 640, 448];
const MAX_IMAGE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewAppOpenRequest {
    pub document: PathBuf,
    /// Full ID of an existing review in the document.
    pub review_id: String,
    /// Explicitly authorize this original when the document uses linked source storage.
    pub linked_source: Option<PathBuf>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewAppPreviewRequest {
    #[schemars(length(equal = 43))]
    pub token: String,
    #[schemars(length(equal = 64))]
    pub item_id: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewAppSubmitRequest {
    #[schemars(length(equal = 43))]
    pub token: String,
    #[schemars(length(min = 1, max = 100))]
    pub comments: Vec<ReviewComment>,
}

#[derive(Serialize, JsonSchema)]
pub struct ReviewAppSubmitResult {
    pub submission: ReviewSubmission,
}

pub struct ReviewAppAccess {
    store: Store,
    project_id: String,
    review: Review,
}

pub struct ReviewAppLaunch {
    pub body: ReviewCreateResult,
    pub access: ReviewAppAccess,
    pub submission: Option<ReviewSubmission>,
    pub labels: BTreeMap<String, ReviewAppLabels>,
}

#[derive(Serialize)]
pub struct ReviewAppLabels {
    baseline: String,
    candidate: String,
}

#[derive(JsonSchema, Serialize)]
pub struct ReviewAppPreviewInfo {
    pub item_id: String,
    pub can_wipe: bool,
    pub submission: Option<ReviewSubmission>,
    baseline: PreviewSize,
    candidate: PreviewSize,
}

#[derive(JsonSchema, Serialize)]
struct PreviewSize {
    width: u32,
    height: u32,
}

pub struct ReviewAppImage {
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}

impl Service {
    pub fn review_app_open(&self, request: ReviewAppOpenRequest) -> Result<ReviewAppLaunch> {
        self.open_review_session(request, true)
    }

    /// Attach the embedded app immediately after review-create prepared every comparison.
    pub fn attach_created_review(&self, request: ReviewAppOpenRequest) -> Result<ReviewAppLaunch> {
        self.open_review_session(request, false)
    }

    fn open_review_session(
        &self,
        request: ReviewAppOpenRequest,
        prepare: bool,
    ) -> Result<ReviewAppLaunch> {
        let authorized = request
            .linked_source
            .map(|path| self.with_linked_source(path));
        let service = authorized.as_ref().unwrap_or(self);
        let (store, manifest) = service.open_snapshot(&request.document)?;
        let review = manifest.review(&request.review_id)?.clone();
        let submission = store.read_review_submission(&manifest.project_id, &review)?;
        if prepare {
            service.prepare_studio_previews(
                &store,
                &manifest,
                review
                    .items
                    .iter()
                    .flat_map(|item| [&item.baseline_revision, &item.candidate_revision]),
            )?;
        }
        let mut labels = BTreeMap::new();
        for item in &review.items {
            labels.insert(
                item.id.clone(),
                ReviewAppLabels {
                    baseline: revision_label(manifest.revision(&item.baseline_revision)?),
                    candidate: revision_label(manifest.revision(&item.candidate_revision)?),
                },
            );
        }
        let body = self.review_result(&store, manifest.project_id.clone(), review.clone());
        Ok(ReviewAppLaunch {
            body,
            access: ReviewAppAccess {
                store,
                project_id: manifest.project_id,
                review,
            },
            submission,
            labels,
        })
    }

    pub fn review_app_preview(
        &self,
        access: &ReviewAppAccess,
        item_id: &str,
    ) -> Result<(ReviewAppPreviewInfo, [ReviewAppImage; 2])> {
        let review = &access.review;
        let item = review
            .items
            .iter()
            .find(|item| item.id == item_id)
            .ok_or_else(|| {
                Error::new(
                    "invalid_request",
                    "This comparison is outside the open review.",
                )
                .field("item_id")
            })?;
        let manifest = access.snapshot()?;
        let interpretation = &manifest.source.identity.interpretation;
        let long_edge = PREVIEW_LONG_EDGES[0].min(interpretation.width.max(interpretation.height));
        let mut settings = RenderSpec {
            long_edge: Some(long_edge),
            ..RenderSpec::default()
        };
        let revisions = [
            item.baseline_revision.as_str(),
            item.candidate_revision.as_str(),
        ];
        let evaluation = self.evaluation_for(
            &access.store,
            &manifest,
            &revisions,
            &settings,
            None,
            Work::Render { preview: true },
        )?;
        let smaller_edges = PREVIEW_LONG_EDGES
            .into_iter()
            .filter(|edge| *edge < long_edge);
        for edge in std::iter::once(long_edge).chain(smaller_edges) {
            settings.long_edge = Some(edge);
            let baseline = evaluation.render(revisions[0], &settings)?;
            let Some(baseline_image) = encode_preview(&baseline)? else {
                continue;
            };
            let candidate = evaluation.render(revisions[1], &settings)?;
            let Some(candidate_image) = encode_preview(&candidate)? else {
                continue;
            };
            let submission = access
                .store
                .read_review_submission(&access.project_id, review)?;
            return Ok((
                ReviewAppPreviewInfo {
                    item_id: item.id.clone(),
                    can_wipe: same_geometry(&baseline.frame, &candidate.frame),
                    submission,
                    baseline: PreviewSize::from(&baseline.frame),
                    candidate: PreviewSize::from(&candidate.frame),
                },
                [baseline_image, candidate_image],
            ));
        }
        Err(Error::new(
            "preview_too_large",
            "The rendered comparison exceeds the inline size limit.",
        ))
    }
}

impl ReviewAppAccess {
    fn snapshot(&self) -> Result<Manifest> {
        let manifest = self.store.read()?;
        if manifest.project_id != self.project_id
            || manifest.reviews.get(&self.review.id) != Some(&self.review)
        {
            return Err(Error::new(
                "review_unavailable",
                "The project or review changed. Reopen the review.",
            ));
        }
        Ok(manifest)
    }

    pub fn refresh_studio_previews(&self, service: &Service) -> Result<()> {
        let manifest = self.snapshot()?;
        let authorized = match manifest.source_storage {
            quanta_store::SourceStorage::Linked { .. } => {
                Some(service.with_linked_source(self.store.source_path_from(&manifest)?))
            }
            _ => None,
        };
        authorized
            .as_ref()
            .unwrap_or(service)
            .prepare_studio_previews(
                &self.store,
                &manifest,
                self.review
                    .items
                    .iter()
                    .flat_map(|item| [&item.baseline_revision, &item.candidate_revision]),
            )
    }

    pub fn current_submission(&self) -> Result<Option<ReviewSubmission>> {
        self.snapshot()?;
        self.store
            .read_review_submission(&self.project_id, &self.review)
    }

    pub fn submit(&self, comments: Vec<ReviewComment>) -> Result<ReviewAppSubmitResult> {
        let submission =
            self.store
                .publish_review_submission(&self.project_id, &self.review, comments)?;
        Ok(ReviewAppSubmitResult { submission })
    }
}

impl From<&Frame> for PreviewSize {
    fn from(frame: &Frame) -> Self {
        Self {
            width: frame.width,
            height: frame.height,
        }
    }
}

fn revision_label(revision: &Revision) -> String {
    if let Some(label) = &revision.label {
        return label.clone();
    }
    if revision.parent.is_none() && revision.recipe.operations.is_empty() {
        return "Original".to_owned();
    }
    let short_id = revision.id.chars().take(8).collect::<String>();
    format!("Revision {short_id}")
}

fn same_geometry(baseline: &Frame, candidate: &Frame) -> bool {
    baseline.width == candidate.width
        && baseline.height == candidate.height
        && baseline.region == candidate.region
        && baseline.full_width == candidate.full_width
        && baseline.full_height == candidate.full_height
        && baseline.source_to_frame == candidate.source_to_frame
        && baseline.geometry == candidate.geometry
}

fn encode_preview(rendered: &Rendered) -> Result<Option<ReviewAppImage>> {
    let encode = |options| {
        quanta_io::encode(
            rendered.frame.width,
            rendered.frame.height,
            &rendered.pixels,
            &options,
        )
    };
    let png = encode(ExportOptions::default())?;
    if png.len() <= MAX_IMAGE_BYTES {
        return Ok(Some(ReviewAppImage {
            mime_type: "image/png",
            bytes: png,
        }));
    }
    drop(png);
    if rendered.pixels.iter().all(|pixel| pixel[3] == 1.0) {
        for quality in [94, 90] {
            let jpeg = encode(ExportOptions {
                format: ExportFormat::Jpeg,
                quality,
                ..ExportOptions::default()
            })?;
            if jpeg.len() <= MAX_IMAGE_BYTES {
                return Ok(Some(ReviewAppImage {
                    mime_type: "image/jpeg",
                    bytes: jpeg,
                }));
            }
        }
    }
    Ok(None)
}
