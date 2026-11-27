use std::path::{Path, PathBuf};

use quanta_core::{Error, Result};
use quanta_render::OutputProfile;
use quanta_store::Store;

use crate::{ExportRequest, ExportResult, RenderContext, Service};

impl Service {
    pub fn export(&self, request: ExportRequest) -> Result<ExportResult> {
        if request.settings.profile != OutputProfile::Srgb {
            return Err(
                Error::new("unsupported_profile", "Export currently supports sRGB")
                    .field("profile"),
            );
        }
        if let Some(field) = visual_field(&request) {
            return Err(Error::new(
                "invalid_request",
                "Mask visualizations are preview artifacts",
            )
            .field(field));
        }
        let store = Store::open(&request.document)?;
        let document = store.root().to_path_buf();
        let destination = resolve_destination(&request.destination)?;
        protect_store(&document, &destination)?;

        // Hold the same lock as relink so export's source protection uses the current locator.
        store.transact(|manifest| {
            let context = RenderContext::load(
                &store,
                manifest,
                &[&request.revision],
                &request.settings,
                None,
            )?;
            let rendered = context.render(manifest, &request.revision, &request.settings)?;
            protect_store(&document, &destination)?;
            let output = quanta_io::export(
                &manifest.source.locator,
                &destination,
                rendered.frame.width,
                rendered.frame.height,
                &rendered.pixels,
                &request.encoding,
            )?;
            Ok(ExportResult {
                document,
                revision: request.revision,
                frame: rendered.frame,
                settings: rendered.settings,
                pixel_digest: rendered.pixel_digest,
                output,
            })
        })
    }
}

fn visual_field(request: &ExportRequest) -> Option<&'static str> {
    if request.settings.overlay.is_some() {
        Some("overlay")
    } else if request.settings.coverage.is_some() {
        Some("coverage")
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
        if document_entry(document, path) {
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

fn document_entry(document: &Path, path: &Path) -> bool {
    path.strip_prefix(document)
        .ok()
        .and_then(|relative| relative.components().next())
        .and_then(|component| component.as_os_str().to_str())
        .is_some_and(|name| {
            [".lock", "manifest.json", "blobs", "cache"]
                .iter()
                .any(|protected| {
                    if cfg!(windows) {
                        name.eq_ignore_ascii_case(protected)
                    } else {
                        name == *protected
                    }
                })
        })
}
