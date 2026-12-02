use quanta_core::{Error, Result};
use quanta_ml::ffdnet;

use crate::{
    Service,
    denoise::{self, DenoiseRequest, DenoiseResult},
    evaluation::Work,
    grade::GradePackAvailability,
    grade_native::{Installation, pack_availability},
};

fn cancelled() -> Error {
    Error::new(
        "cancelled",
        "Learned denoising cancelled before publication",
    )
}

pub(crate) fn availability() -> Result<GradePackAvailability> {
    Ok(pack_availability(&ffdnet::manifest()?))
}

impl Service {
    pub(crate) fn learned_denoise(&self, mut request: DenoiseRequest) -> Result<DenoiseResult> {
        let (store, project) = self.open_snapshot(&request.document)?;
        request.document = store.root().to_path_buf();
        denoise::validate_source(&project, &request)?;
        if let Some(retained) = denoise::retained_result(&project, &request)? {
            return Ok(retained);
        }
        let pack = ffdnet::manifest()?;
        let installation = Installation::resolve(&pack)?;
        let rendered = {
            let spec = denoise::source_spec();
            let evaluation = self.evaluation_for(
                &store,
                &project,
                &[&request.revision],
                &spec,
                None,
                Work::Render { preview: false },
            )?;
            evaluation.render(&request.revision, &spec)?
        };
        let frame = &rendered.frame;
        if self.cancellation.is_cancelled() {
            return Err(cancelled());
        }
        let _reservation = self
            .engine
            .reserve_model(pack.limits.working_set_bytes, &self.cancellation)?;
        let mut srgb = vec![[0.0; 3]; rendered.pixels.len()];
        ffdnet::run_native(
            &rendered.pixels,
            frame.width,
            frame.height,
            request.sigma,
            &installation.runtime,
            &installation.pack_directory,
            |region, pixels| {
                if self.cancellation.is_cancelled() {
                    return Err(cancelled());
                }
                for (index, row) in pixels.chunks_exact(region.width as usize).enumerate() {
                    let start =
                        (region.y as usize + index) * frame.width as usize + region.x as usize;
                    srgb[start..start + row.len()].copy_from_slice(row);
                }
                Ok(())
            },
        )?;
        store.transact(|current| {
            if self.cancellation.is_cancelled() {
                return Err(cancelled());
            }
            if current.project_id != project.project_id {
                return Err(Error::new(
                    "document_changed",
                    "Document changed during learned denoising",
                )
                .field("document")
                .retryable(true));
            }
            denoise::publish(
                current,
                &request,
                frame,
                &rendered.pixel_digest,
                &srgb,
                "onnxruntime-cpu-api-23",
            )
        })
    }
}
