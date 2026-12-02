use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use quanta_core::{Error, Frame, Result, digest_json, sha256};
use quanta_io::{ExportColor, ExportFormat, ExportOptions, encoder_version_for_color};
use quanta_render::{OutputProfile, PIXEL_FORMAT, Rendered, pixel_digest, write_packed_pixels};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{
    PixelArtifact, PreviewArtifact,
    evaluation::{Engine, MAX_ENCODED_CACHE_BYTES},
    trace,
};

pub fn pixels(document: &Path, rendered: &Rendered) -> Result<PixelArtifact> {
    let digest = &rendered.pixel_digest;
    Ok(PixelArtifact {
        path: artifact(
            document,
            digest,
            PIXEL_FORMAT,
            rendered.pixels.len() as u64 * 16,
            |writer| write_packed_pixels(&rendered.pixels, writer),
        )?,
        digest: digest.clone(),
        format: PIXEL_FORMAT,
    })
}

pub fn output_preview(
    engine: &Engine,
    document: &Path,
    frame: &Frame,
    pixels: &[[f32; 4]],
    pixel_digest: &str,
    profile: OutputProfile,
) -> Result<Option<PreviewArtifact>> {
    if profile == OutputProfile::Working {
        return Ok(None);
    }
    let color = if profile == OutputProfile::DisplayP3 {
        ExportColor::DisplayP3
    } else {
        ExportColor::Srgb
    };
    let key = digest_json(&(
        "native-preview-v1",
        encoder_version_for_color(ExportFormat::Png, color),
        frame.width,
        frame.height,
        pixel_digest,
        profile,
    ));
    let disk_safe = engine.disk.outside(document);
    let bytes = engine.encoded.get_or_compute(
        &key,
        || {
            if disk_safe
                && let Some(bytes) =
                    engine
                        .disk
                        .read(&key, MAX_ENCODED_CACHE_BYTES, |reader, len| {
                            let bytes = read_encoded(reader, len)?;
                            if !matches_png(&bytes, frame) {
                                return Err(io::ErrorKind::InvalidData.into());
                            }
                            Ok(bytes)
                        })
            {
                return Ok(bytes);
            }
            let start = Instant::now();
            let mut converted;
            let values = if profile == OutputProfile::LinearSrgb {
                converted = pixels.to_vec();
                for pixel in &mut converted {
                    for value in &mut pixel[..3] {
                        *value = linear_to_srgb(*value);
                    }
                }
                &converted
            } else {
                pixels
            };
            let bytes = quanta_io::encode_with_color(
                frame.width,
                frame.height,
                values,
                &ExportOptions::default(),
                color,
            )?;
            trace::record(|trace| {
                trace.encodes += 1;
                trace.encode_us += trace::micros(start.elapsed());
            });
            if disk_safe && bytes.len() as u64 <= MAX_ENCODED_CACHE_BYTES {
                engine
                    .disk
                    .write(&key, bytes.len() as u64, |writer| writer.write_all(&bytes));
            }
            Ok(bytes)
        },
        |bytes| bytes.capacity() + 128,
    )?;
    let digest = sha256(&bytes);
    Ok(Some(PreviewArtifact {
        path: artifact(document, &digest, "png", bytes.len() as u64, |writer| {
            writer.write_all(&bytes)
        })?,
        digest,
        mime_type: "image/png",
        width: frame.width,
        height: frame.height,
        profile: if color == ExportColor::DisplayP3 {
            quanta_io::DISPLAY_P3
        } else {
            "srgb-v1"
        },
        frame: frame.id.clone(),
    }))
}

pub fn preview(
    engine: &Engine,
    document: &Path,
    frame: &Frame,
    pixels: &[[f32; 4]],
) -> Result<PreviewArtifact> {
    output_preview(
        engine,
        document,
        frame,
        pixels,
        &pixel_digest(pixels),
        OutputProfile::Srgb,
    )
    .map(Option::unwrap)
}

pub(crate) fn read_encoded(reader: &mut dyn Read, len: u64) -> io::Result<Vec<u8>> {
    let capacity = usize::try_from(len).map_err(|_| io::ErrorKind::InvalidData)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(capacity)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    reader.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn matches_png(bytes: &[u8], frame: &Frame) -> bool {
    bytes.get(..16) == Some(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
        && bytes.get(16..20) == Some(&frame.width.to_be_bytes())
        && bytes.get(20..24) == Some(&frame.height.to_be_bytes())
        && bytes.get(24..26) == Some(&[8, 6])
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
    let bytes = serde_json::to_vec(&receipt).map_err(cache_error)?;
    let path = cache.join(format!("preview-{}.json", frame.revision));
    if matches_digest(&path, &sha256(&bytes), bytes.len() as u64) {
        trace::record(|trace| trace.artifact_dedup += 1);
        return Ok(());
    }
    let mut temp = NamedTempFile::new_in(&cache).map_err(cache_error)?;
    temp.write_all(&bytes).map_err(cache_error)?;
    temp.persist(path).map_err(cache_error)?;
    Ok(())
}

fn artifact(
    document: &Path,
    digest: &str,
    suffix: &str,
    bytes: u64,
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
    if matches_digest(&path, digest, bytes) {
        trace::record(|trace| trace.artifact_dedup += 1);
        return Ok(path);
    }
    let mut temp = NamedTempFile::new_in(&cache).map_err(cache_error)?;
    write(temp.as_file_mut()).map_err(cache_error)?;
    match temp.persist_noclobber(&path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            if matches_digest(&path, digest, bytes) {
                trace::record(|trace| trace.artifact_dedup += 1);
            } else {
                // A stale or imported file may occupy the right name with unrelated bytes.
                error.file.persist(&path).map_err(cache_error)?;
            }
        }
        Err(error) => return Err(cache_error(error.error)),
    }
    Ok(path)
}

fn matches_digest(path: &Path, digest: &str, length: u64) -> bool {
    if !fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() == length)
    {
        return false;
    }
    let Ok(file) = fs::File::open(path) else {
        return false;
    };
    let mut file = file.take(length + 1);
    let mut hasher = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return format!("{:x}", hasher.finalize()) == digest,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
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
