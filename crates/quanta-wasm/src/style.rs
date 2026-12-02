use quanta_core::{Error, Frame, QResult, sha256};
use quanta_render::{RenderSpec, StyleTiles, blend_style_preview};
use quanta_service::{
    Command, PreviewArtifact,
    style::{self, StylePreviewRequest, StylePreviewResult, StyleRequest},
};
use wasm_bindgen::prelude::*;

use crate::{
    Request, ViewerRenderer,
    author::{
        BrowserReply, encode_preview_reply, encode_reply, parse_request, publication_with_patches,
        read_project,
    },
    js_error,
};

#[wasm_bindgen]
pub struct BrowserStyleInput {
    target: StyleTarget,
    frame: Frame,
    reference_digest: String,
    reference_input: Vec<f32>,
    tiles: Option<StyleTiles>,
}

enum StyleTarget {
    Candidate(StyleRequest),
    Preview {
        request: StylePreviewRequest,
        source: Vec<[f32; 4]>,
        mask: Option<Vec<[f32; 4]>>,
    },
}

#[wasm_bindgen]
impl BrowserStyleInput {
    #[wasm_bindgen(getter, js_name = referenceDigest)]
    pub fn reference_digest(&self) -> String {
        self.reference_digest.clone()
    }

    #[wasm_bindgen(getter, js_name = packDigest)]
    pub fn pack_digest(&self) -> String {
        sha256(style::PACK_MANIFEST.as_bytes())
    }

    #[wasm_bindgen(getter, js_name = tileCount)]
    pub fn tile_count(&self) -> usize {
        self.tiles.as_ref().map_or(0, StyleTiles::tile_count)
    }

    #[wasm_bindgen(js_name = takeReference)]
    pub fn take_reference(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.reference_input)
    }

    #[wasm_bindgen(js_name = nextTile)]
    pub fn next_tile(&self) -> Vec<f32> {
        self.tiles
            .as_ref()
            .and_then(StyleTiles::next_input)
            .unwrap_or_default()
    }

    #[wasm_bindgen(js_name = acceptTile)]
    pub fn accept_tile(&mut self, output: &[f32]) -> Result<(), JsError> {
        self.tiles
            .as_mut()
            .ok_or_else(|| js_error(completed()))?
            .accept(output)
            .map_err(js_error)
    }

    #[wasm_bindgen(js_name = finishStylePreview)]
    pub fn finish_style_preview(&mut self) -> Result<BrowserReply, JsError> {
        self.preview().map_err(js_error)
    }

    #[wasm_bindgen(js_name = publishStyle)]
    pub fn publish_style(
        &mut self,
        root: &str,
        objects: &str,
        embedding: &[f32],
        runtime: &str,
    ) -> Result<BrowserReply, JsError> {
        self.publish(root, objects, embedding, runtime)
            .map_err(js_error)
    }
}

impl BrowserStyleInput {
    fn preview(&mut self) -> QResult<BrowserReply> {
        let StyleTarget::Preview {
            request,
            source,
            mask,
        } = &self.target
        else {
            return Err(Error::new("invalid_request", "Expected a style preview"));
        };
        let styled = self.tiles.take().ok_or_else(completed)?.finish()?;
        let frame = self.frame.clone();
        let pixels =
            blend_style_preview(source, &styled, mask.as_deref(), request.strength as f32)?;
        let bytes = quanta_io::encode(
            frame.width,
            frame.height,
            &pixels,
            &quanta_io::ExportOptions::default(),
        )?;
        let digest = sha256(&bytes);
        let preview = PreviewArtifact {
            path: request.document.join("cache").join(format!("{digest}.png")),
            digest,
            mime_type: "image/png",
            width: frame.width,
            height: frame.height,
            profile: "srgb-v1",
            frame: frame.id.clone(),
        };
        encode_preview_reply(
            StylePreviewResult {
                frame,
                preview,
                reference_sha256: self.reference_digest.clone(),
                model: style::PACK_ID.into(),
                model_revision: style::PACK_REVISION.into(),
            },
            bytes,
        )
    }

    fn publish(
        &mut self,
        root: &str,
        objects: &str,
        embedding: &[f32],
        runtime: &str,
    ) -> QResult<BrowserReply> {
        if embedding.len() != 100 || !embedding.iter().all(|sample| sample.is_finite()) {
            return Err(Error::new(
                "invalid_model_output",
                "The model returned an invalid style embedding",
            )
            .field("reference"));
        }
        let embedding_digest = sha256(
            &embedding
                .iter()
                .flat_map(|sample| sample.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let rgb = self.tiles.take().ok_or_else(completed)?.finish()?;
        let (mut manifest, generation) = read_project(root, objects)?;
        let StyleTarget::Candidate(request) = &self.target else {
            return Err(Error::new(
                "invalid_request",
                "A style preview has no exportable revision",
            ));
        };
        let result = style::publish(
            &mut manifest,
            request,
            &self.frame,
            self.reference_digest.clone(),
            embedding_digest,
            rgb,
            runtime.to_owned(),
        )?;
        let publication =
            publication_with_patches(&manifest, generation, &result.inference.patches)?;
        encode_reply(result, Some(publication), None)
    }
}

fn completed() -> Error {
    Error::new("invalid_request", "The style result was already published").field("reference")
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(js_name = browserStylePreviewInput)]
    pub fn browser_style_preview_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
        reference_bytes: &[u8],
    ) -> Result<BrowserStyleInput, JsError> {
        self.prepare_style_preview(request_json, root, objects, reference_bytes)
            .map_err(js_error)
    }

    #[wasm_bindgen(js_name = browserStyleInput)]
    pub fn browser_style_input(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
        reference_bytes: &[u8],
    ) -> Result<BrowserStyleInput, JsError> {
        self.prepare_style(request_json, root, objects, reference_bytes)
            .map_err(js_error)
    }
}

impl ViewerRenderer {
    fn prepare_style_preview(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
        reference_bytes: &[u8],
    ) -> QResult<BrowserStyleInput> {
        let request: StylePreviewRequest = parse_request(Command::StylePreview, request_json)?;
        let (manifest, _) = read_project(root, objects)?;
        style::validate_preview(&manifest, &request)?;
        drop(manifest);
        let settings = style::preview_spec();
        let rendered = self.render_image_with_reserve(
            Request {
                revision: request.revision.clone(),
                settings: settings.clone(),
            },
            None,
            192 * 1024 * 1024,
            false,
        )?;
        let mask = request
            .mask
            .as_ref()
            .map(|id| {
                self.render_image_with_reserve(
                    Request {
                        revision: request.revision.clone(),
                        settings: RenderSpec {
                            coverage: Some(id.clone()),
                            ..settings
                        },
                    },
                    None,
                    192 * 1024 * 1024,
                    false,
                )
                .map(|coverage| coverage.pixels)
            })
            .transpose()?;
        let reference = style::reference(reference_bytes)?;
        let tiles = StyleTiles::preview(
            rendered.frame.width,
            rendered.frame.height,
            rendered.pixels.clone(),
        )?;
        Ok(BrowserStyleInput {
            target: StyleTarget::Preview {
                request,
                source: rendered.pixels,
                mask,
            },
            frame: rendered.frame,
            reference_digest: reference.digest,
            reference_input: reference.data,
            tiles: Some(tiles),
        })
    }

    fn prepare_style(
        &mut self,
        request_json: &str,
        root: &str,
        objects: &str,
        reference_bytes: &[u8],
    ) -> QResult<BrowserStyleInput> {
        let request: StyleRequest = parse_request(Command::Style, request_json)?;
        let (manifest, _) = read_project(root, objects)?;
        style::validate_source(&manifest, &request)?;
        drop(manifest);
        let reference = style::reference(reference_bytes)?;
        let rendered = self.render_image_with_reserve(
            Request {
                revision: request.revision.clone(),
                settings: style::source_spec(),
            },
            None,
            192 * 1024 * 1024,
            false,
        )?;
        let tiles = StyleTiles::new(rendered.frame.width, rendered.frame.height, rendered.pixels)?;
        Ok(BrowserStyleInput {
            target: StyleTarget::Candidate(request),
            frame: rendered.frame,
            reference_digest: reference.digest,
            reference_input: reference.data,
            tiles: Some(tiles),
        })
    }
}
