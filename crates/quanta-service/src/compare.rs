use std::path::Path;

use quanta_core::{Error, Result};
use quanta_render::{Comparison, OutputProfile};
use quanta_store::Store;

use crate::{
    AlignedPreviews, CompareMode, CompareRequest, CompareResult, RenderContext, Service, artifacts,
    legacy, persist_frame,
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
        let revisions = [&request.revision, &request.other_revision];
        let (left, right) = if manifest.revision(revisions[0])?.recipe.renderer_available()
            && manifest.revision(revisions[1])?.recipe.renderer_available()
        {
            let context = RenderContext::load(
                &store,
                &manifest,
                &[revisions[0], revisions[1]],
                &request.settings,
                None,
            )?;
            (
                context.render(&manifest, revisions[0], &request.settings)?,
                context.render(&manifest, revisions[1], &request.settings)?,
            )
        } else {
            (
                legacy::render_revision(&store, &manifest, revisions[0], &request.settings, None)?,
                legacy::render_revision(&store, &manifest, revisions[1], &request.settings, None)?,
            )
        };
        let compare = if left.settings.renderer_version == right.settings.renderer_version {
            quanta_render::compare
        } else {
            quanta_render::compare_display_outputs
        };
        let comparison = compare(&left, &right, frame, request.difference_scale)?;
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
