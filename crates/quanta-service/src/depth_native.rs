use std::sync::LazyLock;

use quanta_core::{Error, Result};
use quanta_ml::{ModelPackManifest, load_pack_files, open_cpu_session, run_cpu_f32};

use crate::{
    Service,
    depth::{self, DepthRequest, DepthResult},
    evaluation::Work,
    grade_native::Installation,
};

fn pack() -> &'static ModelPackManifest {
    static PACK: LazyLock<ModelPackManifest> = LazyLock::new(|| {
        let pack: ModelPackManifest =
            serde_json::from_str(depth::PACK_MANIFEST).expect("built-in depth manifest");
        pack.validate().expect("valid built-in depth manifest");
        pack
    });
    &PACK
}

impl Service {
    pub(crate) fn depth(&self, mut request: DepthRequest) -> Result<DepthResult> {
        let (store, manifest) = self.open_snapshot(&request.document)?;
        request.document = store.root().to_path_buf();
        if let Some(existing) = depth::existing(&manifest, &request)? {
            return Ok(existing);
        }
        let frame = depth::observation(&manifest, &request)?;
        let installation = Installation::resolve(pack())?;
        let spec = depth::render_spec(frame);
        let rendered = {
            let evaluation = self.evaluation_for(
                &store,
                &manifest,
                &[&request.revision],
                &spec,
                None,
                Work::Render { preview: false },
            )?;
            evaluation.render(&request.revision, &spec)?
        };
        let [width, height] = depth::extent(frame);
        if [rendered.frame.width, rendered.frame.height] != [width, height] {
            return Err(Error::new(
                "depth_frame_mismatch",
                "The rendered thumbnail differs from the expected depth grid",
            ));
        }
        let (tensor, input_digest) = depth::tensor([width, height], &rendered.pixels)?;
        drop(rendered);
        let (shape, predicted) = {
            let _reservation = self
                .engine
                .reserve_model(pack().limits.working_set_bytes, &self.cancellation)?;
            let assets = load_pack_files(pack(), &installation.pack_directory)?;
            let mut session =
                open_cpu_session(&installation.runtime, pack(), &assets, depth::GRAPH_NAME)?;
            run_cpu_f32(
                &mut session,
                depth::INPUT,
                &[1, 3, height as usize, width as usize],
                tensor,
                depth::OUTPUT,
            )?
        };
        if shape != [1, i64::from(height), i64::from(width)] {
            return Err(Error::new(
                "inference_failed",
                "Depth model returned an unexpected tensor shape",
            ));
        }
        store.transact(|current| {
            if self.cancellation.is_cancelled() {
                return Err(Error::new(
                    "cancelled",
                    "Depth inference cancelled before publication",
                ));
            }
            if current.project_id != manifest.project_id {
                return Err(Error::new(
                    "document_changed",
                    "Document changed during depth inference",
                )
                .retryable(true));
            }
            depth::publish(
                current,
                &request,
                &input_digest,
                [width, height],
                &predicted,
                "onnxruntime-cpu-api-23",
            )
        })
    }
}
