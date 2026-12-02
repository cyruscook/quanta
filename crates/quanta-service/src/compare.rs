use std::path::Path;

use quanta_core::{Error, Result};
use quanta_render::{Comparison, OutputProfile};

use crate::{
    AlignedPreviews, CompareMode, CompareRequest, CompareResult, Service, artifacts,
    evaluation::Engine, persist_frame,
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
        let (store, manifest) = self.open_snapshot(&request.document)?;
        let frame = request
            .frame
            .as_deref()
            .map(|id| manifest.frame(id))
            .transpose()?;
        let revisions = [&request.revision, &request.other_revision];
        let context = self.evaluation_for(
            &store,
            &manifest,
            &[revisions[0], revisions[1]],
            &request.settings,
            None,
            crate::evaluation::Work::Compare {
                frame,
                mode: request.mode,
            },
        )?;
        let left = context.render(revisions[0], &request.settings)?;
        let right = context.render(revisions[1], &request.settings)?;
        let compare = match request.mode {
            CompareMode::Aligned => quanta_render::compare_aligned,
            CompareMode::Difference | CompareMode::Statistics => quanta_render::compare,
        };
        let comparison = compare(&left, &right, frame, request.difference_scale)?;
        let document = store.root().to_path_buf();
        let (preview, aligned_previews) = match request.mode {
            CompareMode::Difference => (
                Some(artifacts::preview(
                    &self.engine,
                    &document,
                    &comparison.frame,
                    &comparison.difference,
                )?),
                None,
            ),
            CompareMode::Aligned => (
                None,
                Some(aligned_previews(
                    &self.engine,
                    &document,
                    &comparison,
                    request.settings.profile,
                )?),
            ),
            CompareMode::Statistics => (None, None),
        };
        if frame.is_none() {
            persist_frame(&store, &manifest, &comparison.frame, &request.settings)?;
        }
        Ok(CompareResult {
            document,
            revision: request.revision,
            other_revision: request.other_revision,
            comparison,
            mode: request.mode,
            left_settings: left.settings.clone(),
            right_settings: right.settings.clone(),
            preview,
            aligned_previews,
        })
    }
}

fn aligned_previews(
    engine: &Engine,
    document: &Path,
    comparison: &Comparison,
    profile: OutputProfile,
) -> Result<AlignedPreviews> {
    let encode = |pixels: &[[f32; 4]]| {
        let digest = quanta_render::pixel_digest(pixels);
        artifacts::output_preview(
            engine,
            document,
            &comparison.frame,
            pixels,
            &digest,
            profile,
        )?
        .ok_or_else(|| {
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
