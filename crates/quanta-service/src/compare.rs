use std::path::Path;

use quanta_core::{Error, Result};
use quanta_render::{Comparison, OutputProfile};
use quanta_store::Store;

use crate::{
    AlignedPreviews, CompareMode, CompareRequest, CompareResult, RenderContext, Service, artifacts,
    persist_frame,
};

impl Service {
    pub fn compare(&self, request: CompareRequest) -> Result<CompareResult> {
        if request.frame.is_some() && request.settings.region.is_some() {
            return Err(Error::new(
                "invalid_request",
                "The common frame already specifies the comparison region",
            )
            .field("region"));
        }
        let store = Store::open(&request.document)?;
        let manifest = store.read()?;
        let frame = request
            .frame
            .as_deref()
            .map(|id| manifest.frame(id))
            .transpose()?;
        let context = RenderContext::load(
            &store,
            &manifest,
            &[&request.revision, &request.other_revision],
            &request.settings,
            None,
        )?;
        let left = context.render(&manifest, &request.revision, &request.settings)?;
        let right = context.render(&manifest, &request.other_revision, &request.settings)?;
        let comparison = quanta_render::compare(&left, &right, frame, request.difference_scale)?;
        let document = store.root().to_path_buf();
        let (preview, aligned_previews) = match request.mode {
            CompareMode::Difference => (
                Some(artifacts::preview(
                    &document,
                    &comparison.frame,
                    &comparison.difference,
                )?),
                None,
            ),
            CompareMode::Aligned => (
                None,
                Some(aligned_previews(
                    &document,
                    &comparison,
                    request.settings.profile,
                )?),
            ),
            CompareMode::Statistics => (None, None),
        };
        if frame.is_none() {
            persist_frame(&store, &comparison.frame, &request.settings)?;
        }
        Ok(CompareResult {
            document,
            revision: request.revision,
            other_revision: request.other_revision,
            comparison,
            mode: request.mode,
            left_settings: left.settings,
            right_settings: right.settings,
            preview,
            aligned_previews,
        })
    }
}

fn aligned_previews(
    document: &Path,
    comparison: &Comparison,
    profile: OutputProfile,
) -> Result<AlignedPreviews> {
    let encode = |pixels| {
        artifacts::output_preview(document, &comparison.frame, pixels, profile)?.ok_or_else(|| {
            Error::new(
                "invalid_request",
                "Aligned previews require an output profile",
            )
            .field("profile")
        })
    };
    Ok(AlignedPreviews {
        left: encode(&comparison.left)?,
        right: encode(&comparison.right)?,
    })
}
