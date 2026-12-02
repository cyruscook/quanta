//! Browser boundary for rendering verified Quanta revisions.

mod assets;
mod author;
mod denoise;
mod depth;
mod portrait;
mod repair_author;
mod style;

use std::{collections::BTreeMap, io::Cursor};

use quanta_core::{
    Error, Frame, MANIFEST_VERSION, QResult, RENDERER_VERSION, SourceIdentity, Transfer, sha256,
};
use quanta_io::{
    DecodedImage, DecodedPixels, ExportColor, ExportFormat, ExportOptions, quantize_sample,
};
use quanta_render::{
    CheckpointCache, MaskResources, OutputProfile, RasterCoverage, RasterSource, RenderSettings,
    RenderSpec, Rendered, compile, output_dimensions,
};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

use assets::{Dependencies, Manifest, valid_digest};

const MAX_SOURCE_PIXELS: u64 = 24_000_000;
const MAX_SOURCE_BYTES: usize = 128 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 16 * 1024 * 1024;
const MAX_OUTPUT_PIXELS: u64 = 4_000_000;
const MAX_OUTPUT_DIMENSION: u32 = 4096;
const MAX_EXPORT_PIXELS: u64 = 24_000_000;
const MAX_RENDER_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_EXPORT_RENDER_BYTES: u64 = 1536 * 1024 * 1024;
const MAX_RASTER_BYTES: u64 = 192 * 1024 * 1024;
const MAX_RESIDENT_RASTERS: usize = 256;
const MAX_CHECKPOINT_BYTES: usize = 96 * 1024 * 1024;
const MAX_DISPLAY_RESIDENT_BYTES: u32 = 48 * 1024 * 1024;

struct ResidentRaster {
    bytes: Vec<u8>,
    last_used: u64,
}

struct ActiveRasters<'a> {
    cache: &'a BTreeMap<String, ResidentRaster>,
    active: &'a BTreeMap<String, u64>,
}

impl RasterSource for ActiveRasters<'_> {
    fn raster(&self, digest: &str) -> Option<RasterCoverage<'_>> {
        self.active.get(digest)?;
        self.cache
            .get(digest)
            .map(|raster| RasterCoverage::Bytes(&raster.bytes))
    }

    fn repair_patch(&self, digest: &str) -> Option<&[u8]> {
        self.active.get(digest)?;
        self.cache
            .get(digest)
            .map(|artifact| artifact.bytes.as_slice())
    }

    fn relative_depth_map(&self, digest: &str) -> Option<&[u8]> {
        self.active.get(digest)?;
        self.cache.get(digest).map(|asset| asset.bytes.as_slice())
    }

    fn adaptive_grade_lut(&self, digest: &str) -> Option<&[u8]> {
        self.active.get(digest)?;
        self.cache.get(digest).map(|asset| asset.bytes.as_slice())
    }
}

#[derive(Deserialize)]
struct ViewerSource {
    identity: SourceIdentity,
    #[serde(default)]
    interpretation_override: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    revision: String,
    settings: RenderSpec,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportRequest {
    revision: String,
    profile: OutputProfile,
    encoding: ExportOptions,
}

#[derive(Serialize)]
struct Receipt {
    frame: Frame,
    settings: RenderSettings,
    pixel_digest: String,
}

#[derive(Serialize)]
struct ExportDimensions {
    width: u32,
    height: u32,
}

#[derive(Serialize)]
struct MissingRaster<'a> {
    digest: &'a str,
    expected_bytes: u64,
}

/// Owns one verified, decoded source across sequential renders in the worker.
#[wasm_bindgen]
pub struct ViewerRenderer {
    source: ViewerSource,
    decoded: DecodedImage,
    manifest: Option<Manifest>,
    rasters: BTreeMap<String, ResidentRaster>,
    raster_clock: u64,
    checkpoints: CheckpointCache,
    display_bytes: u64,
}

#[wasm_bindgen]
impl ViewerRenderer {
    #[wasm_bindgen(constructor)]
    pub fn new(source_json: &str, source_bytes: &[u8]) -> Result<ViewerRenderer, JsError> {
        Self::open(source_json, source_bytes).map_err(js_error)
    }

    /// Accept the original manifest text so JSON number identities are preserved.
    #[wasm_bindgen(js_name = setManifest)]
    pub fn set_manifest(&mut self, manifest_json: &str) -> Result<(), JsError> {
        self.read_manifest(manifest_json).map_err(js_error)
    }

    /// Supply the verified raster coverage for a missing mask dependency.
    #[wasm_bindgen(js_name = addBlob)]
    pub fn add_blob(&mut self, digest: &str, bytes: &[u8]) -> Result<(), JsError> {
        self.cache_raster(digest, bytes).map_err(js_error)
    }

    #[wasm_bindgen(js_name = setDisplayResidentBytes)]
    pub fn set_display_resident_bytes(&mut self, bytes: u32) {
        self.display_bytes = u64::from(bytes.min(MAX_DISPLAY_RESIDENT_BYTES));
    }

    pub fn residency(&self) -> String {
        serde_json::json!({
            "raster_count": self.rasters.len(),
            "raster_bytes": self.rasters.values().map(|raster| raster.bytes.len()).sum::<usize>(),
            "checkpoints": self.checkpoints.stats()
        })
        .to_string()
    }

    pub fn render(&mut self, request_json: &str) -> Result<ViewerFrame, JsError> {
        let request = parse_json(request_json, "request").map_err(js_error)?;
        self.render_frame(request).map_err(js_error)
    }

    #[wasm_bindgen(js_name = exportImage)]
    pub fn export_image(&mut self, request_json: &str) -> Result<ViewerExport, JsError> {
        let request = parse_json(request_json, "request").map_err(js_error)?;
        self.encode_image(request).map_err(js_error)
    }
}

#[wasm_bindgen]
pub struct ViewerFrame {
    receipt: String,
    pixels: Vec<u8>,
}

#[wasm_bindgen]
impl ViewerFrame {
    #[wasm_bindgen(getter)]
    pub fn receipt(&self) -> String {
        self.receipt.clone()
    }

    /// Row-major SDR sRGB preview bytes with straight alpha.
    #[wasm_bindgen(js_name = takePixels)]
    pub fn take_pixels(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pixels)
    }
}

#[wasm_bindgen]
pub struct ViewerExport {
    receipt: String,
    bytes: Vec<u8>,
}

#[wasm_bindgen]
impl ViewerExport {
    #[wasm_bindgen(getter)]
    pub fn receipt(&self) -> String {
        self.receipt.clone()
    }

    #[wasm_bindgen(js_name = takeBytes)]
    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

/// Version of the shared renderer implemented by this viewer.
#[wasm_bindgen(js_name = rendererVersion)]
pub fn renderer_version() -> String {
    RENDERER_VERSION.into()
}

#[wasm_bindgen(js_name = rendererCapabilities)]
pub fn renderer_capabilities() -> String {
    #[cfg(feature = "camera")]
    let source_formats = ["jpeg", "png", "tiff", "dng", "cr2", "raf"].as_slice();
    #[cfg(not(feature = "camera"))]
    let source_formats = ["jpeg", "png", "tiff"].as_slice();
    #[cfg(feature = "camera")]
    let max_raf_sensor_pixels = Some(quanta_io::cropped_raf_sensor_pixel_limit(MAX_SOURCE_PIXELS));
    #[cfg(not(feature = "camera"))]
    let max_raf_sensor_pixels: Option<u64> = None;
    serde_json::json!({
        "renderer_versions": [RENDERER_VERSION],
        "execution_class": "wasm32-browser",
        "source_formats": source_formats,
        "source_planes": [0],
        "export_formats": ["jpeg", "png", "tiff"],
        "max_source_pixels": MAX_SOURCE_PIXELS,
        "max_source_bytes": MAX_SOURCE_BYTES,
        "max_raf_sensor_pixels": max_raf_sensor_pixels,
        "max_preview_pixels": MAX_OUTPUT_PIXELS,
        "max_preview_dimension": MAX_OUTPUT_DIMENSION,
        "max_export_pixels": MAX_EXPORT_PIXELS
    })
    .to_string()
}

/// Read the revision's full output grid without opening its source or mask blobs.
#[wasm_bindgen(js_name = exportDimensions)]
pub fn export_dimensions(manifest_json: &str, revision: &str) -> Result<String, JsError> {
    let dimensions = resolve_export_dimensions(manifest_json, revision).map_err(js_error)?;
    serde_json::to_string(&dimensions)
        .map_err(|error| js_error(Error::new("render_error", error.to_string())))
}

fn resolve_export_dimensions(manifest_json: &str, revision: &str) -> QResult<ExportDimensions> {
    let manifest = parse_manifest(manifest_json)?;
    let plan = manifest
        .verified_revision(revision)?
        .recipe
        .resolve_plan()?;
    let (width, height) = output_dimensions(&RenderSpec::default(), &plan.geometry)?;
    Ok(ExportDimensions { width, height })
}

impl ViewerRenderer {
    fn open(source_json: &str, source_bytes: &[u8]) -> QResult<Self> {
        let source: ViewerSource = parse_json(source_json, "source")?;
        if source_bytes.len() > MAX_SOURCE_BYTES {
            return Err(
                memory_limit("Encoded source exceeds the browser byte limit")
                    .field("source")
                    .detail("max_bytes", MAX_SOURCE_BYTES as u64),
            );
        }
        let observed_digest = sha256(source_bytes);
        if observed_digest != source.identity.digest {
            return Err(Error::new(
                "source_digest_mismatch",
                "Source bytes differ from the original",
            )
            .field("source")
            .detail("expected_digest", source.identity.digest.as_str())
            .detail("observed_digest", observed_digest));
        }
        let decoded = quanta_io::decode_limited(
            source_bytes,
            Some(source.identity.plane),
            source.interpretation_override.as_deref(),
            MAX_SOURCE_PIXELS,
        )?;
        if decoded.info.plane != source.identity.plane
            || decoded.info.interpretation != source.identity.interpretation
        {
            return Err(Error::new(
                "decoder_mismatch",
                "The browser decoder does not reproduce the recorded interpretation",
            )
            .field("source")
            .detail(
                "required_decoder",
                source.identity.interpretation.decoder.as_str(),
            )
            .detail(
                "active_decoder",
                decoded.info.interpretation.decoder.as_str(),
            ));
        }
        Ok(Self {
            source,
            decoded,
            manifest: None,
            rasters: BTreeMap::new(),
            raster_clock: 0,
            checkpoints: CheckpointCache::new(MAX_CHECKPOINT_BYTES),
            display_bytes: 0,
        })
    }

    fn read_manifest(&mut self, manifest_json: &str) -> QResult<()> {
        let manifest = parse_manifest(manifest_json)?;
        if manifest.source.identity != self.source.identity
            || manifest.source.interpretation_override != self.source.interpretation_override
        {
            return Err(Error::new(
                "source_mismatch",
                "The manifest describes a different source",
            )
            .field("source"));
        }
        self.manifest = Some(manifest);
        Ok(())
    }

    fn cache_raster(&mut self, digest: &str, bytes: &[u8]) -> QResult<()> {
        if !valid_digest(digest) {
            return Err(
                Error::new("invalid_digest", "Invalid raster coverage digest").field("mask"),
            );
        }
        let found_samples = bytes.len() as u64;
        if found_samples == 0 || found_samples > MAX_SOURCE_PIXELS {
            return Err(
                memory_limit("Raster coverage exceeds the browser memory limit")
                    .field("mask")
                    .detail("digest", digest),
            );
        }
        let observed_digest = sha256(bytes);
        if observed_digest != digest {
            return Err(
                Error::new("blob_digest_mismatch", "Dependency blob digest differs")
                    .detail("digest", digest)
                    .detail("observed_digest", observed_digest),
            );
        }
        if let Some(raster) = self.rasters.get_mut(digest) {
            raster.last_used = self.raster_clock;
            return Ok(());
        }
        let cached_bytes: usize = self.rasters.values().map(|raster| raster.bytes.len()).sum();
        if cached_bytes as u64 + found_samples > MAX_RASTER_BYTES
            || self.rasters.len() >= MAX_RESIDENT_RASTERS
        {
            return Err(
                memory_limit("Raster coverage exceeds the browser memory limit")
                    .field("mask")
                    .detail("digest", digest),
            );
        }
        self.rasters.insert(
            digest.to_owned(),
            ResidentRaster {
                bytes: bytes.to_vec(),
                last_used: self.raster_clock,
            },
        );
        Ok(())
    }

    fn render_frame(&mut self, request: Request) -> QResult<ViewerFrame> {
        if request.settings.profile != OutputProfile::Srgb || request.settings.region.is_some() {
            return Err(Error::new(
                "invalid_parameter",
                "Viewer previews require a full sRGB grid",
            )
            .field("settings"));
        }
        if request.settings.coverage.is_some() && request.settings.overlay.is_some() {
            return Err(
                Error::new("invalid_parameter", "Select a single mask visualization")
                    .field("coverage"),
            );
        }

        let rendered = self.render_image(request, None)?;
        let pixels = rendered
            .pixels
            .iter()
            .flatten()
            .map(|&sample| quantize_sample(sample, 255) as u8)
            .collect();
        let receipt = render_receipt(rendered)?;
        Ok(ViewerFrame { receipt, pixels })
    }

    fn encode_image(&mut self, request: ExportRequest) -> QResult<ViewerExport> {
        let ExportRequest {
            revision,
            profile,
            encoding,
        } = request;
        let transfer = match profile {
            OutputProfile::Srgb => Transfer::Srgb,
            OutputProfile::LinearSrgb => Transfer::Linear,
            OutputProfile::Working => {
                return Err(
                    Error::new("unsupported_profile", "Export requires an output profile")
                        .field("profile"),
                );
            }
        };
        quanta_io::validate_encoding(&encoding, transfer)?;
        let rendered = self.render_image(
            Request {
                revision,
                settings: RenderSpec {
                    profile,
                    ..RenderSpec::default()
                },
            },
            Some(&encoding),
        )?;
        let color = match (transfer, rendered.settings.renderer_version.as_str()) {
            (Transfer::Srgb, _) => ExportColor::Srgb,
            (Transfer::Linear, _) => ExportColor::DisplayLinearSrgb,
        };
        let bytes = quanta_io::encode_with_color(
            rendered.frame.width,
            rendered.frame.height,
            &rendered.pixels,
            &encoding,
            color,
        )?;
        let receipt = render_receipt(rendered)?;
        Ok(ViewerExport { receipt, bytes })
    }

    fn render_image(
        &mut self,
        request: Request,
        encoding: Option<&ExportOptions>,
    ) -> QResult<Rendered> {
        self.render_image_with_reserve(request, encoding, 0, true)
    }

    fn render_image_with_reserve(
        &mut self,
        request: Request,
        encoding: Option<&ExportOptions>,
        scratch_reserve: u64,
        default_preview_size: bool,
    ) -> QResult<Rendered> {
        let manifest = self.manifest.as_ref().ok_or_else(|| {
            Error::new(
                "invalid_manifest",
                "Load a manifest before requesting an image",
            )
            .field("manifest")
        })?;
        let Request {
            revision,
            mut settings,
        } = request;
        let resident_source_bytes = match &self.decoded.pixels {
            DecodedPixels::Raster(samples) => samples.capacity() as u64 * 16,
            DecodedPixels::Raw(plane) => plane.samples.capacity() as u64 * 2,
        };
        #[cfg(feature = "camera")]
        let development_scratch_bytes = match &self.decoded.pixels {
            DecodedPixels::Raw(plane)
                if matches!(plane.layout, quanta_io::RawLayout::XTrans(_)) =>
            {
                let [left, top, right, bottom] = plane.active_area;
                quanta_render::xtrans_scratch_bytes(right - left, bottom - top)
            }
            _ => 0,
        };
        #[cfg(not(feature = "camera"))]
        let development_scratch_bytes = 0;
        let mut dependencies = Dependencies::new(
            manifest,
            self.decoded.info.profile_digests().collect(),
            resident_source_bytes,
            development_scratch_bytes,
        );
        dependencies.add_revision(&revision, 0)?;
        if let Some(mask) = settings.overlay.as_ref().or(settings.coverage.as_ref()) {
            dependencies.add_mask(mask, 0)?;
        }
        let recipe = &dependencies.recipes[&revision];
        let plan = recipe.resolve_plan()?;
        let geometry = &plan.geometry;
        if default_preview_size
            && encoding.is_none()
            && settings.long_edge.is_none()
            && settings.width.is_none()
            && settings.height.is_none()
        {
            settings.long_edge = Some(geometry.width.max(geometry.height).min(1600));
        }
        let (width, height) = output_dimensions(&settings, geometry)?;
        let output_pixels = match encoding {
            Some(encoding) => check_export_size(width, height, encoding.format)?,
            None => {
                let (work_width, work_height) = settings
                    .region
                    .map_or((width, height), |region| (region.width, region.height));
                check_output_size(work_width, work_height)?
            }
        };
        let bounded_encoding = encoding.is_some_and(|encoding| {
            encoding.bit_depth == 8
                && matches!(encoding.format, ExportFormat::Jpeg | ExportFormat::Png)
        });
        let headroom = dependencies.check_memory(
            &plan,
            output_pixels,
            settings.coverage.is_some(),
            bounded_encoding,
            self.display_bytes.saturating_add(scratch_reserve),
        )?;
        let active_bytes: u64 = dependencies.rasters.values().sum();
        let inactive_bytes = trim_rasters(
            &mut self.rasters,
            &dependencies.rasters,
            headroom.min(MAX_RASTER_BYTES - active_bytes),
        );
        let checkpoint_bytes = (headroom - inactive_bytes) as usize;
        // The normal cache cap cannot hold a camera-sized developed X-Trans plane.
        // Reuse one verified plane only when it fits the existing render headroom.
        let cap = if development_scratch_bytes > 0 {
            let source_pixels =
                u64::from(plan.source_grid.width) * u64::from(plan.source_grid.height);
            MAX_CHECKPOINT_BYTES.max(source_pixels as usize * std::mem::size_of::<[f32; 4]>())
        } else {
            MAX_CHECKPOINT_BYTES
        };
        self.checkpoints.set_max_bytes(checkpoint_bytes.min(cap));

        self.raster_clock = self.raster_clock.saturating_add(1);
        let mut missing = Vec::new();
        for (digest, &pixels) in &dependencies.rasters {
            let Some(raster) = self.rasters.get_mut(digest) else {
                missing.push(MissingRaster {
                    digest,
                    expected_bytes: pixels,
                });
                continue;
            };
            if raster.bytes.len() as u64 != pixels {
                return Err(Error::new(
                    "invalid_mask_data",
                    "Stored raster coverage does not match its recorded dimensions",
                )
                .field("mask")
                .detail("digest", digest.as_str()));
            }
            raster.last_used = self.raster_clock;
        }
        if !missing.is_empty() {
            return Err(Error::new(
                "missing_dependency",
                "This revision needs raster coverage blobs",
            )
            .field("mask")
            .detail("digest", missing[0].digest)
            .detail("expected_bytes", missing[0].expected_bytes)
            .detail("missing", serde_json::json!(missing)));
        }
        let rasters = ActiveRasters {
            cache: &self.rasters,
            active: &dependencies.rasters,
        };
        compile(
            recipe,
            &revision,
            &settings,
            MaskResources {
                masks: &manifest.masks,
                rasters: &rasters,
                recipes: &dependencies.recipes,
            },
        )?
        .execute(&self.decoded, Some(&self.checkpoints))
    }
}

fn trim_rasters(
    cache: &mut BTreeMap<String, ResidentRaster>,
    active: &BTreeMap<String, u64>,
    max_inactive_bytes: u64,
) -> u64 {
    let mut inactive: Vec<_> = cache
        .iter()
        .filter(|(digest, _)| !active.contains_key(*digest))
        .map(|(digest, raster)| (raster.last_used, digest.clone(), raster.bytes.len() as u64))
        .collect();
    let mut bytes: u64 = inactive.iter().map(|(_, _, bytes)| bytes).sum();
    inactive.sort_unstable();
    let mut count = inactive.len();
    let max_inactive_count = MAX_RESIDENT_RASTERS - active.len();
    for (_, digest, size) in inactive {
        if bytes <= max_inactive_bytes && count <= max_inactive_count {
            break;
        }
        cache.remove(&digest);
        bytes -= size;
        count -= 1;
    }
    bytes
}

fn render_receipt(rendered: Rendered) -> QResult<String> {
    serde_json::to_string(&Receipt {
        frame: rendered.frame,
        settings: rendered.settings,
        pixel_digest: rendered.pixel_digest,
    })
    .map_err(|error| Error::new("render_error", error.to_string()))
}

fn check_export_size(width: u32, height: u32, format: ExportFormat) -> QResult<u64> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_EXPORT_PIXELS {
        return Err(memory_limit(
            "The full-resolution image exceeds the browser export pixel limit",
        )
        .field("resolution")
        .detail("width", width)
        .detail("height", height)
        .detail("max_pixels", MAX_EXPORT_PIXELS));
    }
    if format == ExportFormat::Jpeg && width.max(height) > u16::MAX as u32 {
        return Err(Error::new(
            "unsupported_dimensions",
            "JPEG dimensions must fit in 16 bits",
        )
        .field("resolution")
        .detail("width", width)
        .detail("height", height));
    }
    Ok(pixels)
}

/// Decode the RGB(A)8 PNG of a verified native preview, preserving its straight sRGB samples.
#[wasm_bindgen(js_name = decodePreview)]
pub fn decode_preview(bytes: &[u8], width: u32, height: u32) -> Result<Vec<u8>, JsError> {
    decode_native_preview(bytes, width, height).map_err(js_error)
}

fn decode_native_preview(bytes: &[u8], width: u32, height: u32) -> QResult<Vec<u8>> {
    let pixels = check_output_size(width, height)?;
    let invalid = |message: String| Error::new("invalid_preview", message).field("preview");
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(invalid(
            "Encoded native preview exceeds the browser byte limit".into(),
        ));
    }
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_ignore_text_chunk(true);
    let info = decoder
        .read_header_info()
        .map_err(|error| invalid(error.to_string()))?;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => 0,
    };
    if [info.width, info.height] != [width, height]
        || channels == 0
        || info.bit_depth != png::BitDepth::Eight
    {
        return Err(invalid(
            "Native preview dimensions or pixel layout differ from the index".into(),
        ));
    }
    let mut reader = decoder
        .read_info()
        .map_err(|error| invalid(error.to_string()))?;
    if reader.info().animation_control.is_some() || reader.info().trns.is_some() {
        return Err(invalid(
            "Native preview must be one RGB or RGBA frame".into(),
        ));
    }
    let mut bytes = vec![0; pixels as usize * channels];
    reader
        .next_frame(&mut bytes)
        .map_err(|error| invalid(error.to_string()))?;
    reader
        .finish()
        .map_err(|error| invalid(error.to_string()))?;
    if channels == 4 {
        Ok(bytes)
    } else {
        Ok(bytes
            .chunks_exact(3)
            .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
            .collect())
    }
}

fn check_output_size(width: u32, height: u32) -> QResult<u64> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_OUTPUT_PIXELS || width.max(height) > MAX_OUTPUT_DIMENSION {
        return Err(Error::new(
            "viewer_output_limit",
            "Preview dimensions exceed the browser limit",
        )
        .field("resolution")
        .detail("width", width)
        .detail("height", height)
        .detail("max_pixels", MAX_OUTPUT_PIXELS)
        .detail("max_dimension", MAX_OUTPUT_DIMENSION));
    }
    Ok(pixels)
}

fn parse_json<'a, T: Deserialize<'a>>(text: &'a str, field: &str) -> QResult<T> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(
            memory_limit("Preview metadata exceeds the browser byte limit")
                .field(field)
                .detail("max_bytes", MAX_MANIFEST_BYTES as u64),
        );
    }
    serde_json::from_str(text)
        .map_err(|error| Error::new("invalid_json", error.to_string()).field(field))
}

fn parse_manifest(text: &str) -> QResult<Manifest> {
    let manifest: Manifest = parse_json(text, "manifest")?;
    if manifest.version != MANIFEST_VERSION {
        return Err(Error::new(
            "unsupported_manifest",
            "The manifest version is unavailable",
        )
        .field("version")
        .detail("version", manifest.version));
    }
    if !manifest.revisions.contains_key(&manifest.head) {
        return Err(Error::new("invalid_manifest", "Head revision is missing").field("head"));
    }
    Ok(manifest)
}

fn memory_limit(message: &str) -> Error {
    Error::new("viewer_memory_limit", message)
}

fn js_error(error: Error) -> JsError {
    JsError::new(&serde_json::to_string(&error).unwrap_or_else(|_| error.to_string()))
}

#[cfg(test)]
mod tests {
    use quanta_core::{Alpha, Edit, InputDomain, Interpretation, Recipe, Revision};
    use serde_json::json;

    use super::*;

    fn source_identity(width: u32, height: u32, orientation: u8) -> SourceIdentity {
        SourceIdentity {
            digest: "01".repeat(32),
            plane: 0,
            interpretation: Interpretation {
                domain: InputDomain::DisplayReferred,
                width,
                height,
                orientation,
                bit_depth: 16,
                profile: "srgb-v1".into(),
                transfer: Transfer::Srgb,
                alpha: Alpha::Straight,
                decoder: "tiff".into(),
            },
        }
    }

    #[test]
    fn resolves_full_export_grid_for_an_unavailable_native_source() {
        let source = source_identity(7000, 5000, 6);
        let base = Revision::new(None, Recipe::new(source.clone()));
        let edits: Vec<Edit> = serde_json::from_value(json!([
            { "action": "insert", "node": {
                "id": "masked-exposure", "type": "exposure", "version": 1,
                "mask": "02".repeat(32), "params": { "ev": 0.25 }
            }},
            { "action": "insert", "node": {
                "id": "crop", "type": "crop", "version": 1,
                "params": { "x": 60, "y": 20, "width": 4200, "height": 6100 }
            }},
            { "action": "insert", "node": {
                "id": "turn", "type": "rotate", "version": 1,
                "params": { "degrees": 90 }
            }}
        ]))
        .unwrap();
        let candidate = Revision::new(Some(base.id.clone()), base.recipe.patch(&edits).unwrap());
        let mut manifest = json!({
            "version": MANIFEST_VERSION,
            "project_id": "a".repeat(64),
            "head": candidate.id,
            "source": { "identity": source },
            "revisions": { (base.id.clone()): base, (candidate.id.clone()): candidate }
        });
        let text = manifest.to_string();
        let base_size = resolve_export_dimensions(&text, &base.id).unwrap();
        assert_eq!((base_size.width, base_size.height), (5000, 7000));
        let size = resolve_export_dimensions(&text, &candidate.id).unwrap();
        assert_eq!((size.width, size.height), (6100, 4200));

        manifest["revisions"][&candidate.id]["recipe_digest"] = json!("changed");
        let error = resolve_export_dimensions(&manifest.to_string(), &candidate.id).err();
        assert_eq!(error.unwrap().code, "revision_digest_mismatch");
    }

    #[test]
    fn large_exports_keep_the_render_scratch_limit() {
        let source = source_identity(6000, 4000, 1);
        let base = Revision::new(None, Recipe::new(source.clone()));
        let manifest = parse_manifest(
            &json!({
                "version": MANIFEST_VERSION,
                "project_id": "a".repeat(64),
                "head": base.id,
                "source": { "identity": source },
                "revisions": { (base.id.clone()): base }
            })
            .to_string(),
        )
        .unwrap();
        let dependencies = Dependencies::new(&manifest, vec![], 16 * MAX_EXPORT_PIXELS, 0);
        let plan = base.recipe.resolve_plan().unwrap();
        assert!(
            dependencies
                .check_memory(&plan, MAX_EXPORT_PIXELS, false, true, 0)
                .is_ok()
        );
        assert_eq!(
            dependencies
                .check_memory(&plan, MAX_EXPORT_PIXELS, false, false, 0)
                .unwrap_err()
                .code,
            "viewer_memory_limit"
        );

        let edit: Edit = serde_json::from_value(json!({
            "action": "insert",
            "node": { "id": "sharpen", "type": "sharpen", "version": 1 }
        }))
        .unwrap();
        let sharpened = base.recipe.patch(&[edit]).unwrap().resolve_plan().unwrap();
        assert_eq!(
            dependencies
                .check_memory(&sharpened, MAX_EXPORT_PIXELS, false, true, 0)
                .unwrap_err()
                .code,
            "viewer_memory_limit"
        );
    }

    #[test]
    fn raster_admission_keeps_active_entries_and_evicts_oldest_inactive_by_bytes() {
        let raster = |last_used, bytes| ResidentRaster {
            bytes: vec![0; bytes],
            last_used,
        };
        let mut cache = [
            ("active".into(), raster(0, 12)),
            ("oldest".into(), raster(1, 8)),
            ("recent".into(), raster(3, 7)),
        ]
        .into_iter()
        .collect();
        let active = BTreeMap::from([("active".into(), 12), ("missing".into(), 8)]);
        assert_eq!(trim_rasters(&mut cache, &active, 7), 7);
        assert_eq!(
            cache.keys().map(String::as_str).collect::<Vec<_>>(),
            ["active", "recent"]
        );
    }
}
