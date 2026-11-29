use std::{
    collections::HashMap,
    env,
    fs::{self, File, FileTimes, OpenOptions},
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use quanta_core::{Error, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tempfile::Builder;

use crate::trace;

const MIB: u64 = 1024 * 1024;
const DISK_DEFAULT: u64 = 4 * 1024 * MIB;
const MAX_ENTRIES: usize = 8192;
const FREE_DISK_RESERVE: u64 = 256 * MIB;
const MAGIC: &[u8; 8] = b"QUANTA01";
const HEADER_LEN: u64 = 8 + 64 + 8 + 32;
const STAGING_PREFIX: &str = ".action-staging-";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Mode {
    Off,
    Reference,
    Memory,
    ReadOnly,
    WriteOnly,
    Enabled,
}

impl Mode {
    pub(crate) fn from_env() -> Self {
        match env::var("QUANTA_CACHE_MODE").as_deref() {
            Ok("off") => Self::Off,
            Ok("reference") => Self::Reference,
            Ok("memory") => Self::Memory,
            Ok("read-only") => Self::ReadOnly,
            Ok("write-only") => Self::WriteOnly,
            _ => Self::Enabled,
        }
    }

    pub(crate) fn memory_enabled(self) -> bool {
        !matches!(self, Self::Off | Self::Reference | Self::WriteOnly)
    }

    fn reads_disk(self) -> bool {
        matches!(self, Self::Enabled | Self::ReadOnly)
    }

    fn writes_disk(self) -> bool {
        matches!(self, Self::Enabled | Self::WriteOnly)
    }
}

pub(crate) fn memory_budget() -> usize {
    let default = physical_limit()
        .map(|bytes| (bytes / 8).min(2048 * MIB))
        .unwrap_or(256 * MIB);
    env_budget("QUANTA_MEMORY_CACHE_BYTES", default)
        .try_into()
        .unwrap_or(usize::MAX)
}

pub(crate) fn working_budget() -> u64 {
    let default = physical_limit()
        .map(|bytes| (bytes / 4).min(4096 * MIB))
        .unwrap_or(2048 * MIB);
    env_budget("QUANTA_WORKING_MEMORY_BYTES", default)
}

fn env_budget(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn physical_limit() -> Option<u64> {
    let host_bytes = fs::read_to_string("/proc/meminfo").ok().and_then(|data| {
        data.lines().find_map(|line| {
            line.strip_prefix("MemTotal:")?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        })
    });
    let cgroup_limit = [
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ]
    .into_iter()
    .filter_map(|path| fs::read_to_string(path).ok()?.trim().parse::<u64>().ok())
    .min();
    host_bytes.into_iter().chain(cgroup_limit).min()
}

#[derive(Debug)]
struct Resident<T> {
    value: Arc<T>,
    bytes: usize,
    used: u64,
}

#[derive(Debug)]
struct Flight<T> {
    result: Mutex<Option<Result<Arc<T>>>>,
    ready: Condvar,
}

#[derive(Debug)]
struct State<T> {
    values: HashMap<String, Resident<T>>,
    flights: HashMap<String, Arc<Flight<T>>>,
    bytes: usize,
    clock: u64,
}

#[derive(Debug)]
pub(crate) struct Memo<T> {
    budget: usize,
    state: Mutex<State<T>>,
}

impl<T> Memo<T> {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            state: Mutex::new(State {
                values: HashMap::new(),
                flights: HashMap::new(),
                bytes: 0,
                clock: 0,
            }),
        }
    }

    pub(crate) fn get_or_compute(
        &self,
        key: &str,
        compute: impl FnOnce() -> Result<T>,
        weight: impl FnOnce(&T) -> usize,
    ) -> Result<Arc<T>> {
        if self.budget == 0 {
            return compute().map(Arc::new);
        }
        let (flight, is_owner) = {
            let mut state = self.state.lock().unwrap();
            state.clock += 1;
            let clock = state.clock;
            if let Some(resident) = state.values.get_mut(key) {
                resident.used = clock;
                trace::record(|trace| trace.memory_hits += 1);
                return Ok(Arc::clone(&resident.value));
            }
            trace::record(|trace| trace.memory_misses += 1);
            if let Some(flight) = state.flights.get(key) {
                (Arc::clone(flight), false)
            } else {
                let flight = Arc::new(Flight {
                    result: Mutex::new(None),
                    ready: Condvar::new(),
                });
                state.flights.insert(key.to_owned(), Arc::clone(&flight));
                (flight, true)
            }
        };
        if !is_owner {
            let start = std::time::Instant::now();
            let result = flight
                .ready
                .wait_while(flight.result.lock().unwrap(), |value| value.is_none())
                .unwrap()
                .as_ref()
                .unwrap()
                .clone();
            trace::record(|trace| {
                trace.inflight_joins += 1;
                trace.inflight_wait_us += trace::micros(start.elapsed());
            });
            return result.or_else(|_| compute().map(Arc::new));
        }

        let mut guard = Producer {
            memo: self,
            key,
            flight,
            finished: false,
        };
        let result = compute();
        let bytes = result.as_ref().ok().map(weight).unwrap_or(0);
        let result = result.map(Arc::new);
        guard.finish(result.clone(), bytes);
        result
    }
}

struct Producer<'a, T> {
    memo: &'a Memo<T>,
    key: &'a str,
    flight: Arc<Flight<T>>,
    finished: bool,
}

impl<T> Producer<'_, T> {
    fn finish(&mut self, result: Result<Arc<T>>, bytes: usize) {
        let mut state = self.memo.state.lock().unwrap();
        if let Ok(value) = &result
            && bytes <= self.memo.budget
        {
            while bytes > self.memo.budget - state.bytes || state.values.len() >= MAX_ENTRIES {
                let Some(oldest) = state
                    .values
                    .iter()
                    .filter(|(_, resident)| Arc::strong_count(&resident.value) == 1)
                    .min_by_key(|(_, resident)| resident.used)
                    .map(|(key, _)| key.clone())
                else {
                    break;
                };
                state.bytes -= state.values.remove(&oldest).unwrap().bytes;
                trace::record(|trace| trace.memory_evictions += 1);
            }
            if bytes <= self.memo.budget - state.bytes && state.values.len() < MAX_ENTRIES {
                state.clock += 1;
                let used = state.clock;
                state.values.insert(
                    self.key.to_owned(),
                    Resident {
                        value: Arc::clone(value),
                        used,
                        bytes,
                    },
                );
                state.bytes += bytes;
            }
        }
        *self.flight.result.lock().unwrap() = Some(result);
        state.flights.remove(self.key);
        self.finished = true;
        self.flight.ready.notify_all();
    }
}

impl<T> Drop for Producer<'_, T> {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(
                Err(Error::new(
                    "render_failed",
                    "The shared evaluation worker stopped",
                )),
                0,
            );
        }
    }
}

#[derive(Debug)]
pub(crate) struct DiskCache {
    root: Option<PathBuf>,
    mode: Mode,
    budget: u64,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct CacheReport {
    pub entries: usize,
    pub bytes: u64,
    pub remove_entries: usize,
    pub remove_bytes: u64,
    pub invalid: usize,
    pub quarantined: bool,
}

impl DiskCache {
    pub(crate) fn from_env(mode: Mode) -> Self {
        let root = env::var_os("QUANTA_CACHE_DIR")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                #[cfg(windows)]
                let base = env::var_os("LOCALAPPDATA").map(PathBuf::from);
                #[cfg(not(windows))]
                let base = env::var_os("XDG_CACHE_HOME")
                    .filter(|path| !path.is_empty())
                    .map(PathBuf::from)
                    .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
                base.map(|base| base.join("quanta").join("actions-v1"))
            });
        Self {
            root,
            mode,
            budget: env_budget("QUANTA_DISK_CACHE_BYTES", DISK_DEFAULT),
        }
    }

    pub(crate) fn outside(&self, document: &Path) -> bool {
        if !self.mode.reads_disk() && !self.mode.writes_disk() {
            return false;
        }
        let Some(root) = &self.root else {
            return false;
        };
        root.is_absolute()
            && !root.starts_with(document)
            && root
                .ancestors()
                .find_map(|ancestor| {
                    let canonical = ancestor.canonicalize().ok()?;
                    let tail = root.strip_prefix(ancestor).ok()?;
                    Some(!canonical.join(tail).starts_with(document))
                })
                .unwrap_or(false)
    }

    pub(crate) fn allows(&self, bytes: u64) -> bool {
        self.budget >= bytes.saturating_add(HEADER_LEN)
            && (self.mode.reads_disk() || self.mode.writes_disk())
            && self.root.is_some()
    }

    pub(crate) fn read<T>(
        &self,
        key: &str,
        max_bytes: u64,
        read: impl FnOnce(&mut dyn Read, u64) -> io::Result<T>,
    ) -> Option<T> {
        self.read_verified(key, max_bytes, read)
            .map(|(result, _)| result)
    }

    pub(crate) fn read_verified<T>(
        &self,
        key: &str,
        max_bytes: u64,
        read: impl FnOnce(&mut dyn Read, u64) -> io::Result<T>,
    ) -> Option<(T, [u8; 32])> {
        if !self.mode.reads_disk() || self.budget == 0 {
            return None;
        }
        let root = match self.open_root(false) {
            Ok(root) => root,
            Err(error) => {
                trace::record(|trace| {
                    if error.kind() == io::ErrorKind::NotFound {
                        trace.disk_misses += 1;
                    } else {
                        trace.disk_errors += 1;
                    }
                });
                return None;
            }
        };
        if root.join(".conflict").exists() {
            trace::record(|trace| trace.disk_conflicts += 1);
            return None;
        }
        let path = root.join(format!("{key}.result"));
        match read_result(&path, key, max_bytes.min(self.budget), read) {
            Ok((result, digest, bytes)) => {
                if self.mode.writes_disk() {
                    touch(&path);
                }
                trace::record(|trace| {
                    trace.disk_hits += 1;
                    trace.disk_read_bytes += bytes;
                });
                Some((result, digest))
            }
            Err(error) => {
                trace::record(|trace| {
                    if error.kind() == io::ErrorKind::NotFound {
                        trace.disk_misses += 1;
                    } else {
                        trace.disk_invalid += 1;
                    }
                });
                None
            }
        }
    }

    pub(crate) fn write(
        &self,
        key: &str,
        bytes: u64,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) {
        if !self.mode.writes_disk() || !self.allows(bytes) {
            return;
        }
        if self.publish(key, bytes, write).is_err() {
            trace::record(|trace| trace.disk_errors += 1);
        }
    }

    fn publish(
        &self,
        key: &str,
        bytes: u64,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        use std::io::{Seek, SeekFrom};

        let root = self.open_root(true)?;
        let path = root.join(format!("{key}.result"));
        let conflict = root.join(".conflict");
        let _lock = lock(&root)?;
        cleanup_staging(&root)?;
        if conflict.exists() {
            return Ok(());
        }
        match read_result(&path, key, self.budget, |reader, _| {
            io::copy(reader, &mut io::sink())
        }) {
            Ok((_, existing, _)) => {
                let mut writer = HashingWriter::new(io::sink());
                write(&mut writer)?;
                let (written, digest) = writer.finish();
                if written != bytes {
                    return Err(invalid());
                }
                if existing == digest {
                    trace::record(|trace| trace.cache_dedup += 1);
                } else {
                    OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&conflict)?;
                    let _ = fs::remove_file(&path);
                    trace::record(|trace| trace.disk_conflicts += 1);
                }
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => fs::remove_file(&path)?,
        }
        prune(
            &root,
            self.budget - HEADER_LEN - bytes,
            MAX_ENTRIES - 1,
            false,
        )?;
        if available_bytes(&root).is_some_and(|available| {
            available.saturating_sub(FREE_DISK_RESERVE) < bytes.saturating_add(HEADER_LEN)
        }) {
            return Ok(());
        }
        let mut temporary = Builder::new().prefix(STAGING_PREFIX).tempfile_in(&root)?;
        temporary.write_all(MAGIC)?;
        temporary.write_all(key.as_bytes())?;
        temporary.write_all(&bytes.to_le_bytes())?;
        temporary.write_all(&[0; 32])?;
        let mut writer = HashingWriter::new(temporary.as_file_mut());
        write(&mut writer)?;
        let (written, digest) = writer.finish();
        if written != bytes {
            return Err(invalid());
        }
        temporary.seek(SeekFrom::Start(HEADER_LEN - 32))?;
        temporary.write_all(&digest)?;
        temporary.as_file().sync_all()?;

        temporary
            .persist_noclobber(&path)
            .map_err(|error| error.error)?;
        trace::record(|trace| trace.disk_write_bytes += HEADER_LEN + bytes);
        Ok(())
    }

    pub(crate) fn stats(&self, verify: bool) -> io::Result<CacheReport> {
        let Some(root) = self.existing_root()? else {
            return Ok(CacheReport::default());
        };
        let mut report = CacheReport {
            quarantined: root.join(".conflict").exists(),
            ..CacheReport::default()
        };
        for (_, bytes, path) in entries(&root)? {
            report.entries += 1;
            report.bytes += bytes;
            if verify {
                let key = path.file_stem().unwrap().to_str().unwrap();
                if read_result(&path, key, bytes, |reader, _| {
                    io::copy(reader, &mut io::sink())
                })
                .is_err()
                {
                    report.invalid += 1;
                }
            }
        }
        Ok(report)
    }

    pub(crate) fn prune(&self, dry_run: bool, clear: bool) -> io::Result<CacheReport> {
        let Some(root) = self.existing_root()? else {
            return Ok(CacheReport::default());
        };
        let _lock = lock(&root)?;
        if !dry_run {
            cleanup_staging(&root)?;
        }
        let report = prune(
            &root,
            if clear { 0 } else { self.budget },
            if clear { 0 } else { MAX_ENTRIES },
            dry_run,
        )?;
        if clear && !dry_run && root.join(".conflict").is_file() {
            fs::remove_file(root.join(".conflict"))?;
        }
        Ok(report)
    }

    fn existing_root(&self) -> io::Result<Option<PathBuf>> {
        match self.open_root(false) {
            Ok(root) => Ok(Some(root)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn open_root(&self, create: bool) -> io::Result<PathBuf> {
        let path = self.root.as_ref().ok_or(io::ErrorKind::NotFound)?;
        if !path.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        if create && !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || !private(&metadata) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(path.clone())
    }
}

fn cleanup_staging(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with(STAGING_PREFIX)
            && entry.file_type()?.is_file()
        {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn private(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        // geteuid takes no arguments and returns the process's effective user ID.
        let user = unsafe { libc::geteuid() };
        metadata.uid() == user && metadata.mode() & 0o077 == 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        true
    }
}

fn available_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::{ffi::CString, mem::MaybeUninit, os::unix::ffi::OsStrExt};

        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut stats = MaybeUninit::<libc::statvfs>::uninit();
        // The path is NUL-terminated and statvfs initializes stats on success.
        if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0 {
            return None;
        }
        let stats = unsafe { stats.assume_init() };
        #[allow(clippy::unnecessary_cast)]
        Some((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn lock(root: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(root.join(".lock"))?;
    file.lock()?;
    Ok(file)
}

fn entries(root: &Path) -> io::Result<Vec<(SystemTime, u64, PathBuf)>> {
    let mut entries = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some((key, "result")) = name.to_str().and_then(|name| name.rsplit_once('.')) else {
            continue;
        };
        if !is_digest(key) || !entry.file_type()?.is_file() {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        entries.push((
            metadata.modified().unwrap_or(UNIX_EPOCH),
            metadata.len(),
            entry.path(),
        ));
    }
    Ok(entries)
}

fn prune(
    root: &Path,
    max_bytes: u64,
    max_entries: usize,
    dry_run: bool,
) -> io::Result<CacheReport> {
    let mut entries = entries(root)?;
    let mut remaining_bytes = entries.iter().map(|(_, bytes, _)| *bytes).sum::<u64>();
    let mut remaining_entries = entries.len();
    let mut report = CacheReport {
        entries: remaining_entries,
        bytes: remaining_bytes,
        ..CacheReport::default()
    };
    entries.sort_unstable();
    for (_, bytes, path) in entries {
        if remaining_bytes <= max_bytes && remaining_entries <= max_entries {
            break;
        }
        if !dry_run {
            fs::remove_file(path)?;
            trace::record(|trace| trace.disk_evictions += 1);
        }
        remaining_bytes -= bytes;
        remaining_entries -= 1;
        report.remove_entries += 1;
        report.remove_bytes += bytes;
    }
    Ok(report)
}

fn read_result<T>(
    path: &Path,
    key: &str,
    max_bytes: u64,
    read: impl FnOnce(&mut dyn Read, u64) -> io::Result<T>,
) -> io::Result<(T, [u8; 32], u64)> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || !private(&metadata) {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    let mut reader = BufReader::new(&file);
    let mut magic = [0; 8];
    reader.read_exact(&mut magic)?;
    let mut recorded_key = [0; 64];
    reader.read_exact(&mut recorded_key)?;
    let mut payload_length = [0; 8];
    reader.read_exact(&mut payload_length)?;
    let bytes = u64::from_le_bytes(payload_length);
    let mut digest = [0; 32];
    reader.read_exact(&mut digest)?;
    if magic != *MAGIC
        || recorded_key != key.as_bytes()
        || bytes > max_bytes
        || bytes.checked_add(HEADER_LEN) != Some(length)
    {
        return Err(invalid());
    }
    let mut reader = HashingReader {
        inner: reader.take(bytes),
        hash: Sha256::new(),
    };
    let result = read(&mut reader, bytes)?;
    if reader.inner.limit() != 0 || digest != <[u8; 32]>::from(reader.hash.finalize()) {
        return Err(invalid());
    }
    Ok((result, digest, length))
}

fn touch(path: &Path) {
    // Approximate recency without making each cache hit a metadata write.
    if fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age.as_secs() >= 120)
        && let Ok(file) = File::open(path)
    {
        let _ = file.set_times(FileTimes::new().set_modified(SystemTime::now()));
    }
}

fn is_digest(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid action cache entry")
}

struct HashingReader<R> {
    inner: R,
    hash: Sha256,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.hash.update(&buffer[..count]);
        Ok(count)
    }
}

struct HashingWriter<W> {
    inner: W,
    hash: Sha256,
    bytes: u64,
}

impl<W> HashingWriter<W> {
    fn new(inner: W) -> Self {
        Self {
            inner,
            hash: Sha256::new(),
            bytes: 0,
        }
    }

    fn finish(self) -> (u64, [u8; 32]) {
        (self.bytes, self.hash.finalize().into())
    }
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(buffer)?;
        self.hash.update(&buffer[..count]);
        self.bytes += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    use super::Memo;

    #[test]
    fn concurrent_readers_join_one_producer() {
        let cache = Memo::new(32);
        let (started, ready) = mpsc::channel();
        let (release, proceed) = mpsc::channel();
        thread::scope(|threads| {
            let owner = threads.spawn(|| {
                cache
                    .get_or_compute(
                        "action",
                        move || {
                            started.send(()).unwrap();
                            proceed.recv().unwrap();
                            Ok(42)
                        },
                        |_| 4,
                    )
                    .unwrap()
            });
            ready.recv().unwrap();
            let joined = threads.spawn(|| {
                cache
                    .get_or_compute("action", || panic!("joined an existing producer"), |_| 4)
                    .unwrap()
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let waiting = {
                    let state = cache.state.lock().unwrap();
                    std::sync::Arc::strong_count(&state.flights["action"]) >= 3
                };
                if waiting || Instant::now() >= deadline {
                    release.send(()).unwrap();
                    assert!(waiting, "the second renderer did not join in time");
                    break;
                }
                thread::yield_now();
            }
            assert!(std::sync::Arc::ptr_eq(
                &owner.join().unwrap(),
                &joined.join().unwrap()
            ));
        });
    }

    #[test]
    fn admission_stays_bounded_and_keeps_leased_values() {
        let cache = Memo::new(4);
        let first = cache.get_or_compute("first", || Ok(1), |_| 4).unwrap();
        cache.get_or_compute("second", || Ok(2), |_| 4).unwrap();
        {
            let state = cache.state.lock().unwrap();
            assert!(state.values.contains_key("first"));
            assert!(!state.values.contains_key("second"));
            assert_eq!(state.bytes, 4);
        }
        drop(first);
        cache.get_or_compute("second", || Ok(2), |_| 4).unwrap();
        let state = cache.state.lock().unwrap();
        assert!(!state.values.contains_key("first"));
        assert!(state.values.contains_key("second"));
        assert_eq!(state.bytes, 4);
    }
}
