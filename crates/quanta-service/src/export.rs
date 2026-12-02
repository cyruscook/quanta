use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use quanta_core::{Error, Result, digest_json};
use quanta_io::{
    ExportColor, PreparedExport, encoder_version_for_color, protect_export_original,
    validate_export_destination,
};
use quanta_render::OutputProfile;
use quanta_store::SourceStorage;

use crate::{
    ExportRequest, ExportResult, Service, artifacts, evaluation::MAX_ENCODED_CACHE_BYTES,
    is_managed_path, trace,
};

impl Service {
    pub fn export(&self, request: ExportRequest) -> Result<ExportResult> {
        if request.settings.proof.is_some() {
            return Err(Error::new(
                "invalid_request",
                "Print proof is a preview-only simulation",
            )
            .field("proof"));
        }
        let color = match request.settings.profile {
            OutputProfile::Srgb => ExportColor::Srgb,
            OutputProfile::LinearSrgb => ExportColor::DisplayLinearSrgb,
            OutputProfile::DisplayP3 => ExportColor::DisplayP3,
            OutputProfile::Working => {
                return Err(
                    Error::new("unsupported_profile", "Export requires an output profile")
                        .field("profile"),
                );
            }
        };
        quanta_io::validate_color_encoding(&request.encoding, color)?;
        if let Some(field) = visual_field(&request) {
            return Err(Error::new(
                "invalid_request",
                if field == "background" {
                    "Preview backdrops are only available for review"
                } else {
                    "Mask visualizations are preview artifacts"
                },
            )
            .field(field));
        }
        let (store, manifest) = self.open_snapshot(&request.document)?;
        let document = store.root().to_path_buf();
        let destination = resolve_destination(&request.destination)?;
        let original = match &manifest.source_storage {
            SourceStorage::Managed { provenance, .. } => provenance.as_deref(),
            SourceStorage::Linked { locator } => Some(locator.as_path()),
        };
        let guard = |path: &Path| {
            protect_store(&document, path)?;
            if let Some(original) = original {
                protect_export_original(original, path)?;
            }
            Ok(())
        };
        guard(&destination)?;

        let context = self.evaluation_for(
            &store,
            &manifest,
            &[&request.revision],
            &request.settings,
            None,
            crate::evaluation::Work::Export,
        )?;
        let rendered = context.render(&request.revision, &request.settings)?;
        let source = store.source_path_from(&manifest)?;
        validate_export_destination(&source, &destination, request.encoding.replace)?;
        let mut encoding = request.encoding.clone();
        encoding.replace = false;
        let (width, height) = (rendered.frame.width, rendered.frame.height);
        let key = digest_json(&(
            "native-encoded-export-v1",
            encoder_version_for_color(encoding.format, color),
            match color {
                ExportColor::Srgb => "srgb",
                ExportColor::DisplayP3 => quanta_io::DISPLAY_P3,
                ExportColor::SceneLinearSrgb => "scene-linear-srgb",
                ExportColor::DisplayLinearSrgb => "display-linear-srgb",
            },
            width,
            height,
            rendered.pixel_digest.as_str(),
            &encoding,
        ));
        let disk_safe = self.engine.disk.outside(&document);
        let prepared = self.engine.exports.get_or_compute(
            &key,
            || {
                if disk_safe
                    && let Some(bytes) = self.engine.disk.read(
                        &key,
                        MAX_ENCODED_CACHE_BYTES,
                        artifacts::read_encoded,
                    )
                    && let Ok(prepared) = PreparedExport::validate(
                        bytes,
                        width,
                        height,
                        &rendered.pixels,
                        &encoding,
                        color,
                    )
                {
                    return Ok(prepared);
                }
                let start = Instant::now();
                let prepared =
                    PreparedExport::encode(width, height, &rendered.pixels, &encoding, color)?;
                trace::record(|trace| {
                    trace.encodes += 1;
                    trace.encode_us += trace::micros(start.elapsed());
                });
                let bytes = prepared.bytes();
                if disk_safe && bytes.len() as u64 <= MAX_ENCODED_CACHE_BYTES {
                    self.engine
                        .disk
                        .write(&key, bytes.len() as u64, |writer| writer.write_all(bytes));
                }
                Ok(prepared)
            },
            |prepared| prepared.bytes().len() + 1024,
        )?;
        let staged = prepared.stage(&source, &destination, request.encoding.replace)?;
        let output = store.guard_source(&manifest, || staged.publish(guard))?;
        Ok(ExportResult {
            document,
            revision: request.revision,
            frame: rendered.frame.clone(),
            settings: rendered.settings.clone(),
            pixel_digest: rendered.pixel_digest.clone(),
            output,
        })
    }
}

fn visual_field(request: &ExportRequest) -> Option<&'static str> {
    if request.settings.overlay.is_some() {
        Some("overlay")
    } else if request.settings.coverage.is_some() {
        Some("coverage")
    } else if request.settings.background.is_some() {
        Some("background")
    } else {
        None
    }
}

fn resolve_destination(destination: &Path) -> Result<PathBuf> {
    let name = destination.file_name().ok_or_else(|| {
        Error::new("invalid_destination", "Export destination must name a file")
            .field("destination")
    })?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = parent
        .canonicalize()
        .map_err(|error| Error::new("export_io", error.to_string()).field("destination"))?;
    Ok(parent.join(name))
}

fn protect_store(document: &Path, destination: &Path) -> Result<()> {
    let existing = destination.canonicalize().ok();
    for path in std::iter::once(destination).chain(existing.as_deref()) {
        if is_managed_path(document, path) {
            return Err(Error::new(
                "protected_destination",
                "The destination overlaps files managed by the document store",
            )
            .field("destination")
            .detail("destination", destination.display().to_string()));
        }
    }
    Ok(())
}
