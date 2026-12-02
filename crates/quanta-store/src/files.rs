use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use quanta_core::{Error, Result};
use sha2::{Digest, Sha256};

use crate::{is_digest, path_value, store_io_error, sync_directory};

#[cfg(not(unix))]
use std::fs;
#[cfg(not(unix))]
use tempfile::NamedTempFile;

// Native source and dependency payloads may be read into a single byte buffer.
pub(crate) const MAX_PAYLOAD: u64 = isize::MAX as u64;

pub(crate) fn object_path(root: &Path, digest: &str) -> Result<PathBuf> {
    if !is_digest(digest) {
        return Err(
            Error::new("invalid_digest", "Expected a lowercase SHA-256 digest").field("digest"),
        );
    }
    Ok(root
        .join("objects/sha256")
        .join(&digest[..2])
        .join(&digest[2..4])
        .join(digest))
}

pub(crate) fn open_blob(root: &Path, path: &Path, digest: &str) -> Result<File> {
    open_safe(root, path, false).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::new("blob_missing", "Dependency blob is missing").detail("digest", digest)
        } else {
            store_io_error(error, path)
        }
    })
}

pub(crate) fn read_blob(root: &Path, path: &Path, digest: &str, limit: u64) -> Result<Vec<u8>> {
    let file = open_blob(root, path, digest)?;
    let mut bytes = Vec::new();
    transfer_verified(file, digest, limit, path, &mut bytes)?;
    Ok(bytes)
}

pub(crate) fn transfer_verified(
    mut file: File,
    expected: &str,
    limit: u64,
    path: &Path,
    mut writer: impl Write,
) -> Result<u64> {
    let length = checked_length(&file, limit, path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut seen = 0;
    while let length @ 1.. = file
        .read(&mut buffer)
        .map_err(|e| store_io_error(e, path))?
    {
        seen += length as u64;
        if seen > limit {
            return Err(oversize(path, limit));
        }
        let chunk = &buffer[..length];
        hash.update(chunk);
        writer
            .write_all(chunk)
            .map_err(|e| store_io_error(e, path))?;
    }
    let observed = hex::encode(hash.finalize());
    if observed != expected {
        return Err(
            Error::new("blob_digest_mismatch", "Dependency blob digest differs")
                .detail("digest", expected)
                .detail("observed_digest", observed),
        );
    }
    if seen != length {
        return Err(
            Error::new("store_io", "File length changed while it was read")
                .detail("path", path_value(path))
                .detail("expected_length", length)
                .detail("observed_length", seen),
        );
    }
    Ok(seen)
}

pub(crate) fn checked_length(file: &File, limit: u64, path: &Path) -> Result<u64> {
    let metadata = file.metadata().map_err(|e| store_io_error(e, path))?;
    if !metadata.is_file() {
        return Err(
            Error::new("store_io", "Expected a regular file").detail("path", path_value(path))
        );
    }
    if metadata.len() > limit {
        return Err(oversize(path, limit));
    }
    Ok(metadata.len())
}

fn oversize(path: &Path, limit: u64) -> Error {
    Error::new(
        "object_too_large",
        "Document file exceeds the supported size",
    )
    .detail("path", path_value(path))
    .detail("limit", limit)
}

#[cfg(unix)]
pub(crate) fn open_safe(root: &Path, path: &Path, create_lock: bool) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open, openat};

    let relative = path.strip_prefix(root).map_err(io::Error::other)?;
    let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut directory = open(root, directory_flags, Mode::empty())?;
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        if let std::path::Component::Normal(name) = component {
            if components.peek().is_some() {
                directory = openat(&directory, name, directory_flags, Mode::empty())?;
            } else {
                let options = if create_lock {
                    OFlags::RDWR | OFlags::CREATE
                } else {
                    OFlags::RDONLY
                };
                let flags = options | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
                let file = File::from(openat(&directory, name, flags, Mode::RUSR | Mode::WUSR)?);
                if !file.metadata()?.is_file() {
                    return Err(io::Error::other("Expected a regular document file"));
                }
                return Ok(file);
            }
        } else {
            return Err(io::Error::other("Invalid document-relative path"));
        }
    }
    Err(io::Error::other("Missing document-relative file name"))
}

#[cfg(not(unix))]
pub(crate) fn open_safe(root: &Path, path: &Path, create_lock: bool) -> io::Result<File> {
    let relative = path.strip_prefix(root).map_err(io::Error::other)?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        if let std::path::Component::Normal(name) = component {
            current.push(name);
        } else {
            return Err(io::Error::other("Invalid document-relative path"));
        }
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_symlink() => {
                return Err(io::Error::other("Document paths cannot contain symlinks"));
            }
            Ok(_) => {}
            Err(error)
                if create_lock && current == path && error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .write(create_lock)
        .create(create_lock)
        .truncate(false)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular document file"));
    }
    Ok(file)
}

#[cfg(not(unix))]
fn ensure_directory(root: &Path, directory: &Path) -> Result<()> {
    let relative = directory
        .strip_prefix(root)
        .map_err(|error| store_io_error(io::Error::other(error), directory))?;
    let mut parent = root.to_path_buf();
    for name in relative.components() {
        if !matches!(name, std::path::Component::Normal(_)) {
            return Err(Error::new(
                "store_io",
                "Invalid document-relative directory",
            ));
        }
        let child = parent.join(name);
        match fs::create_dir(&child) {
            Ok(()) => sync_directory(&parent)?,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(store_io_error(error, &child)),
        }
        let metadata = fs::symlink_metadata(&child).map_err(|e| store_io_error(e, &child))?;
        if !metadata.is_dir() || metadata.is_symlink() {
            return Err(
                Error::new("store_io", "Document directories cannot be symlinks")
                    .detail("path", path_value(&child)),
            );
        }
        parent = child;
    }
    Ok(())
}

pub(crate) fn put_blob(
    root: &Path,
    path: &Path,
    digest: &str,
    fill: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    let parent = path.parent().expect("object path has a parent directory");
    match open_blob(root, path, digest) {
        Ok(file) => {
            transfer_verified(file, digest, MAX_PAYLOAD, path, io::sink())?;
            return sync_directory(parent);
        }
        Err(error) if error.code == "blob_missing" => {}
        Err(error) => return Err(error),
    }
    persist_first(root, path, fill, || {
        transfer_verified(
            open_blob(root, path, digest)?,
            digest,
            MAX_PAYLOAD,
            path,
            io::sink(),
        )
        .map(|_| ())
    })
}

#[cfg(not(unix))]
fn persist_first(
    root: &Path,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
    on_exists: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let parent = path.parent().expect("publication path has a parent");
    ensure_directory(root, parent)?;
    let mut file = NamedTempFile::new_in(parent).map_err(|e| store_io_error(e, parent))?;
    fill(file.as_file_mut())?;
    file.as_file()
        .sync_all()
        .map_err(|e| store_io_error(e, path))?;
    if let Err(error) = file.persist_noclobber(path) {
        if error.error.kind() != io::ErrorKind::AlreadyExists {
            return Err(store_io_error(error.error, path));
        }
        on_exists()?;
    }
    sync_directory(parent)
}

#[cfg(unix)]
fn persist_first(
    root: &Path,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
    on_exists: impl FnOnce() -> Result<()>,
) -> Result<()> {
    use rustix::fs::{AtFlags, linkat};

    let parent = path.parent().expect("publication path has a parent");
    let directory = open_directory(root, parent)?;
    let name = path.file_name().expect("publication path names a file");
    with_temp_file(&directory, path, fill, |temporary| {
        match linkat(&directory, temporary, &directory, name, AtFlags::empty()) {
            Ok(()) => Ok(()),
            Err(rustix::io::Errno::EXIST) => on_exists(),
            Err(error) => Err(store_io_error(error.into(), path)),
        }
    })?;
    directory.sync_all().map_err(|e| store_io_error(e, parent))
}

pub(crate) fn publish_root(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    replace_root(root, path, |file| {
        file.write_all(bytes).map_err(|e| store_io_error(e, path))
    })
}

pub(crate) fn publish_if_absent(root: &Path, path: &Path, bytes: &[u8]) -> Result<()> {
    persist_first(
        root,
        path,
        |file| file.write_all(bytes).map_err(|e| store_io_error(e, path)),
        || Ok(()),
    )
}

#[cfg(not(unix))]
fn replace_root(
    root: &Path,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    let mut file = NamedTempFile::new_in(root).map_err(|e| store_io_error(e, root))?;
    fill(file.as_file_mut())?;
    file.as_file()
        .sync_all()
        .map_err(|e| store_io_error(e, path))?;
    file.persist(path)
        .map_err(|error| store_io_error(error.error, path))?;
    sync_directory(root)
}

#[cfg(unix)]
fn replace_root(
    root: &Path,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    use rustix::fs::renameat;

    let parent = path.parent().expect("publication path has a parent");
    let directory = open_directory(root, parent)?;
    let name = path.file_name().expect("publication path names a file");
    with_temp_file(&directory, path, fill, |temporary| {
        renameat(&directory, temporary, &directory, name)
            .map_err(|error| store_io_error(error.into(), path))
    })?;
    directory.sync_all().map_err(|e| store_io_error(e, parent))
}

#[cfg(unix)]
fn open_directory(root: &Path, path: &Path) -> Result<File> {
    use rustix::fs::{Mode, OFlags, mkdirat, open, openat};

    let relative = path
        .strip_prefix(root)
        .map_err(|e| store_io_error(io::Error::other(e), path))?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut directory =
        File::from(open(root, flags, Mode::empty()).map_err(|e| store_io_error(e.into(), root))?);
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(Error::new(
                "store_io",
                "Invalid document-relative directory",
            ));
        };
        if let Err(error) = mkdirat(&directory, name, Mode::RUSR | Mode::WUSR | Mode::XUSR)
            && error != rustix::io::Errno::EXIST
        {
            return Err(store_io_error(error.into(), path));
        }
        let child = File::from(
            openat(&directory, name, flags, Mode::empty())
                .map_err(|e| store_io_error(e.into(), path))?,
        );
        directory.sync_all().map_err(|e| store_io_error(e, path))?;
        directory = child;
    }
    Ok(directory)
}

#[cfg(unix)]
fn with_temp_file(
    directory: &File,
    path: &Path,
    fill: impl FnOnce(&mut File) -> Result<()>,
    publish: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, openat, unlinkat};

    let mut entropy = [0; 16];
    getrandom::fill(&mut entropy).map_err(|error| {
        Error::new(
            "store_io",
            format!("Cannot generate a temporary file name: {error}"),
        )
    })?;
    let temporary = format!(".staging-{}", hex::encode(entropy));
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = File::from(
        openat(
            directory,
            temporary.as_str(),
            flags,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|error| store_io_error(error.into(), path))?,
    );
    let result = fill(&mut file)
        .and_then(|()| file.sync_all().map_err(|error| store_io_error(error, path)))
        .and_then(|()| publish(&temporary));
    let _ = unlinkat(directory, temporary.as_str(), AtFlags::empty());
    result
}
