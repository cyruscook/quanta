use quanta_core::{Error, Frame, QResult, Rect, sha256};
use quanta_ml::ffdnet::{self, Tile};
use quanta_service::{
    Command,
    denoise::{self, DenoiseRequest, DenoiseResult},
};
use wasm_bindgen::prelude::*;

use crate::{
    Request, ViewerRenderer,
    author::{BrowserReply, encode_reply, parse_request, publication_with_patches, read_project},
    js_error,
};

struct Prepared {
    frame: Frame,
    pixel_digest: String,
    pixels: Vec<[f32; 4]>,
    output: Vec<[f32; 3]>,
    regions: Vec<Rect>,
    completed: usize,
    pending: Option<Tile>,
}

#[wasm_bindgen]
pub struct BrowserDenoiseInput {
    request: DenoiseRequest,
    state: Option<Prepared>,
    previous: Option<DenoiseResult>,
}

#[wasm_bindgen]
impl BrowserDenoiseInput {
    #[wasm_bindgen(getter, js_name = previousResult)]
    pub fn previous_result(&self) -> Option<String> {
        self.previous
            .as_ref()
            .and_then(|result| serde_json::to_string(result).ok())
    }

    #[wasm_bindgen(getter, js_name = packDigest)]
    pub fn pack_digest(&self) -> String {
        sha256(denoise::PACK_MANIFEST.as_bytes())
    }

    #[wasm_bindgen(getter, js_name = tileCount)]
    pub fn tile_count(&self) -> usize {
        self.state.as_ref().map_or(0, |state| state.regions.len())
    }

    #[wasm_bindgen(js_name = nextTile)]
    pub fn next_tile(&mut self) -> Result<Vec<f32>, JsError> {
        let state = self.state.as_mut().ok_or_else(|| js_error(incomplete()))?;
        if state.pending.is_some() {
            return Err(js_error(incomplete()));
        }
        let core = *state
            .regions
            .get(state.completed)
            .ok_or_else(|| js_error(incomplete()))?;
        let mut tile = Tile::prepare(
            &state.pixels,
            state.frame.width,
            state.frame.height,
            core,
            self.request.sigma,
        )
        .map_err(js_error)?;
        let values = std::mem::take(&mut tile.values);
        state.pending = Some(tile);
        Ok(values)
    }

    #[wasm_bindgen(getter, js_name = tileShape)]
    pub fn tile_shape(&self) -> Vec<u32> {
        self.state
            .as_ref()
            .and_then(|state| state.pending.as_ref())
            .map_or_else(Vec::new, |tile| {
                tile.shape.map(|length| length as u32).to_vec()
            })
    }

    #[wasm_bindgen(js_name = acceptTile)]
    pub fn accept_tile(&mut self, shape: &[u32], output: &[f32]) -> Result<(), JsError> {
        let state = self.state.as_mut().ok_or_else(|| js_error(incomplete()))?;
        let tile = state.pending.take().ok_or_else(|| js_error(incomplete()))?;
        let shape: Vec<_> = shape.iter().copied().map(i64::from).collect();
        let pixels = tile.finish(&shape, output).map_err(js_error)?;
        let region = tile.core;
        for (row, pixels) in pixels.chunks_exact(region.width as usize).enumerate() {
            let offset = (region.y as usize + row) * state.frame.width as usize + region.x as usize;
            state.output[offset..offset + pixels.len()].copy_from_slice(pixels);
        }
        state.completed += 1;
        Ok(())
    }

    #[wasm_bindgen(js_name = publishDenoise)]
    pub fn publish_denoise(
        &mut self,
        root: &str,
        objects: &str,
        runtime: &str,
    ) -> Result<BrowserReply, JsError> {
        self.publish(root, objects, runtime).map_err(js_error)
    }
}

impl BrowserDenoiseInput {
    fn publish(&mut self, root: &str, objects: &str, runtime: &str) -> QResult<BrowserReply> {
        let state = self.state.take().ok_or_else(incomplete)?;
        if state.completed != state.regions.len() {
            return Err(incomplete());
        }
        let (mut manifest, generation) = read_project(root, objects)?;
        let result = denoise::publish(
            &mut manifest,
            &self.request,
            &state.frame,
            &state.pixel_digest,
            &state.output,
            runtime,
        )?;
        let publication =
            publication_with_patches(&manifest, generation, &result.inference.patches)?;
        encode_reply(result, Some(publication), None)
    }
}

fn incomplete() -> Error {
    Error::new(
        "invalid_model_output",
        "The complete denoising tile grid is unavailable",
    )
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserDenoiseInput)]
    pub fn browser_denoise_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> Result<BrowserDenoiseInput, JsError> {
        self.prepare_denoise(request_json, root, objects)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn prepare_denoise(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
    ) -> QResult<BrowserDenoiseInput> {
        let request: DenoiseRequest = parse_request(Command::Denoise, request_json)?;
        let (manifest, _) = read_project(root, objects)?;
        denoise::validate_source(&manifest, &request)?;
        let previous = denoise::retained_result(&manifest, &request)?;
        if previous.is_some() {
            return Ok(BrowserDenoiseInput {
                request,
                state: None,
                previous,
            });
        }
        drop(manifest);
        let working_set = ffdnet::manifest()?.limits.working_set_bytes;
        let rendered = self.render_image_with_reserve(
            Request {
                revision: request.revision.clone(),
                settings: denoise::source_spec(),
            },
            None,
            working_set + 48 * 1024 * 1024,
            false,
        )?;
        let regions = ffdnet::tiles(rendered.frame.width, rendered.frame.height)?;
        let output = vec![[0.0; 3]; rendered.pixels.len()];
        Ok(BrowserDenoiseInput {
            request,
            previous: None,
            state: Some(Prepared {
                frame: rendered.frame,
                pixel_digest: rendered.pixel_digest,
                pixels: rendered.pixels,
                output,
                regions,
                completed: 0,
                pending: None,
            }),
        })
    }
}
