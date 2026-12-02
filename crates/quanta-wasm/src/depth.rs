use quanta_core::{Error, QResult};
use quanta_service::{
    Command,
    depth::{self, DepthRequest},
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use crate::{Request, ViewerRenderer, author, js_error};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    size: [u32; 2],
    input_digest: String,
}

#[wasm_bindgen]
pub struct DepthInput {
    data: Vec<f32>,
    observation: String,
    previous: Option<String>,
}

#[wasm_bindgen]
impl DepthInput {
    #[wasm_bindgen(getter)]
    pub fn observation(&self) -> String {
        self.observation.clone()
    }

    #[wasm_bindgen(getter, js_name = previousResult)]
    pub fn previous_result(&self) -> Option<String> {
        self.previous.clone()
    }

    #[wasm_bindgen(js_name = takeTensor)]
    pub fn take_tensor(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.data)
    }
}

fn metadata_error(error: impl ToString) -> Error {
    Error::new("invalid_artifact", error.to_string())
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserDepthInput)]
    pub fn browser_depth_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<DepthInput, JsError> {
        self.depth_input(request_json, root, objects)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn depth_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<DepthInput> {
        let (manifest, _) = author::read_project(root, objects)?;
        let request: DepthRequest = author::parse_request(Command::Depth, request_json)?;
        if let Some(result) = depth::existing(&manifest, &request)? {
            return Ok(DepthInput {
                data: Vec::new(),
                observation: String::new(),
                previous: Some(serde_json::to_string(&result).map_err(metadata_error)?),
            });
        }
        let frame = depth::observation(&manifest, &request)?;
        let size = depth::extent(frame);
        let rendered = self.render_image_with_reserve(
            Request {
                revision: request.revision,
                settings: depth::render_spec(frame),
            },
            None,
            depth::WORKING_SET_BYTES,
            false,
        )?;
        if [rendered.frame.width, rendered.frame.height] != size {
            return Err(Error::new(
                "depth_frame_mismatch",
                "Rendered thumbnail differs from the expected depth grid",
            ));
        }
        let (data, input_digest) = depth::tensor(size, &rendered.pixels)?;
        Ok(DepthInput {
            data,
            observation: serde_json::to_string(&Observation { size, input_digest })
                .map_err(metadata_error)?,
            previous: None,
        })
    }
}

#[wasm_bindgen(js_name = publishBrowserDepth)]
pub fn publish_browser_depth(
    request_json: &str,
    root: &str,
    objects: &str,
    observation: &str,
    samples: &[f32],
) -> Result<author::BrowserReply, JsError> {
    publish(request_json, root, objects, observation, samples).map_err(js_error)
}

fn publish(
    request_json: &str,
    root: &str,
    objects: &str,
    observation: &str,
    samples: &[f32],
) -> QResult<author::BrowserReply> {
    let (mut manifest, generation) = author::read_project(root, objects)?;
    let request: DepthRequest = author::parse_request(Command::Depth, request_json)?;
    let observation: Observation = serde_json::from_str(observation).map_err(metadata_error)?;
    let result = depth::publish(
        &mut manifest,
        &request,
        &observation.input_digest,
        observation.size,
        samples,
        "onnxruntime-web-wasm-1.23.2",
    )?;
    let publication =
        author::publication_with_depth(&manifest, generation, &result.inference.depth_map)?;
    author::encode_reply(result, Some(publication), None)
}
