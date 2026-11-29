use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use quanta_core::{Error, Frame, Result, sha256};
use quanta_io::ExportOptions;
use quanta_render::{OutputProfile, PIXEL_FORMAT, Rendered, write_packed_pixels};
use tempfile::NamedTempFile;

use crate::{PixelArtifact, PreviewArtifact};

pub fn pixels(document: &Path, rendered: &Rendered) -> Result<PixelArtifact> {
    let digest = &rendered.pixel_digest;
    Ok(PixelArtifact {
        path: artifact(document, digest, PIXEL_FORMAT, |writer| {
            write_packed_pixels(&rendered.pixels, writer)
        })?,
        digest: digest.clone(),
        format: PIXEL_FORMAT,
    })
}

pub fn output_preview(
    document: &Path,
    frame: &Frame,
    pixels: &[[f32; 4]],
    profile: OutputProfile,
) -> Result<Option<PreviewArtifact>> {
    let mut converted;
    let values = match profile {
        OutputProfile::Srgb => pixels,
        OutputProfile::LinearSrgb => {
            converted = pixels.to_vec();
            for pixel in &mut converted {
                for value in &mut pixel[..3] {
                    *value = linear_to_srgb(*value);
                }
            }
            &converted
        }
        OutputProfile::Working => return Ok(None),
    };
    preview(document, frame, values).map(Some)
}

pub fn preview(document: &Path, frame: &Frame, pixels: &[[f32; 4]]) -> Result<PreviewArtifact> {
    let bytes = quanta_io::encode(frame.width, frame.height, pixels, &ExportOptions::default())?;
    let digest = sha256(&bytes);
    Ok(PreviewArtifact {
        path: artifact(document, &digest, "png", |writer| writer.write_all(&bytes))?,
        digest,
        mime_type: "image/png",
        width: frame.width,
        height: frame.height,
        profile: "srgb-v1",
        frame: frame.id.clone(),
    })
}

/// Publish the receipt after the PNG and its manifest frame are both readable.
/// Each revision has an independent, atomically replaced receipt so concurrent
/// native renders never discard entries for other candidates.
pub fn index_preview(
    document: &Path,
    rendered: &Rendered,
    source_digest: &str,
    preview: &PreviewArtifact,
) -> Result<()> {
    let frame = &rendered.frame;
    // A project can be supplied by someone else. Only canonical identifiers
    // may be interpolated into cache filenames.
    if frame.revision.len() != 64 || !frame.revision.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::new(
            "invalid_revision",
            "Invalid preview revision ID",
        ));
    }
    let receipt = serde_json::json!({
        "version": 1,
        "revision": frame.revision,
        "renderer_version": rendered.settings.renderer_version,
        "source_digest": source_digest,
        "source_fingerprint": frame.source_fingerprint,
        "width": preview.width,
        "height": preview.height,
        "profile": preview.profile,
        "digest": preview.digest,
        "frame": frame.id,
    });
    let cache = document.join("cache");
    if !fs::symlink_metadata(&cache).map_err(cache_error)?.is_dir() {
        return Err(cache_error("Invalid preview cache directory"));
    }
    let mut temp = NamedTempFile::new_in(&cache).map_err(cache_error)?;
    serde_json::to_writer(temp.as_file_mut(), &receipt).map_err(cache_error)?;
    temp.persist(cache.join(format!("preview-{}.json", frame.revision)))
        .map_err(cache_error)?;
    Ok(())
}

fn artifact(
    document: &Path,
    digest: &str,
    suffix: &str,
    write: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> Result<PathBuf> {
    let cache = document.join("cache");
    fs::create_dir_all(&cache).map_err(cache_error)?;
    if !fs::symlink_metadata(&cache).map_err(cache_error)?.is_dir() {
        return Err(cache_error(
            "The artifact cache must be a directory within the document",
        ));
    }
    let path = cache.join(format!("{digest}.{suffix}"));
    let mut temp = NamedTempFile::new_in(&cache).map_err(cache_error)?;
    write(temp.as_file_mut()).map_err(cache_error)?;
    temp.persist(&path).map_err(cache_error)?;
    Ok(path)
}

fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn cache_error(error: impl ToString) -> Error {
    Error::new("cache_write_failed", error.to_string()).field("document")
}
