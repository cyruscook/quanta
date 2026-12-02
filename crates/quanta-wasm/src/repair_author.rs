use quanta_core::{Error, QResult};
use quanta_service::{
    Command,
    repair_candidate::RepairResult,
    repair_model::{self, GenerateRepairRequest, PreparedRepair},
};
use wasm_bindgen::prelude::*;

use crate::{
    Request, ViewerRenderer,
    author::{BrowserReply, encode_reply, parse_request, publication_with_patches, read_project},
    js_error,
};

#[wasm_bindgen]
pub struct BrowserRepairInput {
    request: GenerateRepairRequest,
    prepared: Option<PreparedRepair>,
    previous: Option<RepairResult>,
    generation: u64,
    project_id: String,
}

#[wasm_bindgen]
impl BrowserRepairInput {
    #[wasm_bindgen(getter, js_name = needsInference)]
    pub fn needs_inference(&self) -> bool {
        self.prepared
            .as_ref()
            .is_some_and(|prepared| prepared.period.is_none())
    }

    #[wasm_bindgen(js_name = takeTensor)]
    pub fn take_tensor(&mut self) -> Vec<f32> {
        self.prepared
            .as_mut()
            .filter(|prepared| prepared.period.is_none())
            .map_or_else(Vec::new, |prepared| std::mem::take(&mut prepared.tensor))
    }
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserRepairInput)]
    pub fn browser_repair_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<BrowserRepairInput, JsError> {
        self.prepare_repair(request_json, root, objects)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn prepare_repair(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<BrowserRepairInput> {
        let request: GenerateRepairRequest =
            parse_request(Command::GenerativeRepair, request_json)?;
        let (manifest, generation) = read_project(root, objects)?;
        if let Some(previous) = repair_model::existing_result(&manifest, &request)? {
            return Ok(BrowserRepairInput {
                request,
                prepared: None,
                previous: Some(previous),
                generation,
                project_id: manifest.project_id,
            });
        }
        let plan = repair_model::plan(&manifest, &request)?;
        let project_id = manifest.project_id;
        let mut render = |settings| {
            self.render_image_with_reserve(
                Request {
                    revision: request.revision.clone(),
                    settings,
                },
                None,
                8 * 1024 * 1024,
                false,
            )
        };
        let image = render(plan.image_spec.clone())?;
        let mask = render(plan.mask_spec.clone())?;
        let prepared = repair_model::prepare(plan, &image, &mask)?;
        Ok(BrowserRepairInput {
            request,
            prepared: Some(prepared),
            previous: None,
            generation,
            project_id,
        })
    }
}

#[wasm_bindgen(js_name = publishBrowserRepair)]
pub fn publish_browser_repair(
    input: &mut BrowserRepairInput,
    root: &str,
    objects: &str,
    output: &[f32],
    runtime: &str,
) -> Result<BrowserReply, JsError> {
    publish_repair(input, root, objects, output, runtime).map_err(js_error)
}

fn publish_repair(
    input: &mut BrowserRepairInput,
    root: &str,
    objects: &str,
    output: &[f32],
    runtime: &str,
) -> QResult<BrowserReply> {
    let (mut manifest, generation) = read_project(root, objects)?;
    if generation != input.generation || manifest.project_id != input.project_id {
        return Err(Error::new(
            "document_changed",
            "Document changed during repair",
        ));
    }
    if let Some(previous) = input.previous.take() {
        return encode_reply(previous, None, None);
    }
    let prepared = input
        .prepared
        .take()
        .ok_or_else(|| Error::new("invalid_request", "Repair input already consumed"))?;
    let sampled = prepared.period.is_some();
    let result = prepared.publish(
        &mut manifest,
        &input.request,
        (!sampled).then_some(output),
        if sampled {
            "quanta-periodic-sampler-v1".into()
        } else {
            runtime.into()
        },
    )?;
    let publication = publication_with_patches(
        &manifest,
        generation,
        std::slice::from_ref(&result.receipt.patch_sha256),
    )?;
    encode_reply(result, Some(publication), None)
}
