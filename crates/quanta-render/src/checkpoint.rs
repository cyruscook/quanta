use std::{
    collections::BTreeMap,
    mem::size_of,
    sync::{Arc, Mutex},
};

pub(crate) type WorkingPixels = Arc<Vec<[f32; 4]>>;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct CheckpointStats {
    pub hits: u64,
    pub misses: u64,
    pub resident_bytes: usize,
}

/// Holds disposable exact source-grid results. Adapters verify the source and raster
/// objects against their recorded digests before sharing a cache across requests.
pub struct CheckpointCache(Mutex<CacheState>);

struct CacheState {
    max_bytes: usize,
    clock: u64,
    stats: CheckpointStats,
    entries: BTreeMap<String, (u64, WorkingPixels)>,
}

impl CheckpointCache {
    pub fn new(max_bytes: usize) -> Self {
        Self(Mutex::new(CacheState {
            max_bytes,
            clock: 0,
            stats: CheckpointStats::default(),
            entries: BTreeMap::new(),
        }))
    }

    pub fn stats(&self) -> CheckpointStats {
        self.0.lock().unwrap().stats
    }

    pub fn clear(&self) {
        let mut state = self.0.lock().unwrap();
        state.entries.clear();
        state.stats.resident_bytes = 0;
    }

    pub fn set_max_bytes(&self, max_bytes: usize) {
        let mut state = self.0.lock().unwrap();
        state.max_bytes = max_bytes;
        state.evict_to(max_bytes);
    }

    pub(crate) fn get(&self, key: &str) -> Option<WorkingPixels> {
        let mut state = self.0.lock().unwrap();
        state.clock += 1;
        let clock = state.clock;
        if let Some((last_use, pixels)) = state.entries.get_mut(key) {
            *last_use = clock;
            let pixels = Arc::clone(pixels);
            state.stats.hits += 1;
            return Some(pixels);
        }
        state.stats.misses += 1;
        None
    }

    pub(crate) fn insert(&self, key: &str, pixels: WorkingPixels) {
        let mut state = self.0.lock().unwrap();
        let bytes = pixels.capacity() * size_of::<[f32; 4]>();
        if bytes > state.max_bytes || state.entries.contains_key(key) {
            return;
        }
        let retain = state.max_bytes - bytes;
        state.evict_to(retain);
        state.clock += 1;
        let clock = state.clock;
        state.entries.insert(key.to_owned(), (clock, pixels));
        state.stats.resident_bytes += bytes;
    }
}

impl CacheState {
    fn evict_to(&mut self, max_bytes: usize) {
        while self.stats.resident_bytes > max_bytes {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (time, _))| *time)
                .map(|(key, _)| key.clone())
                .expect("resident checkpoint has an entry");
            let (_, pixels) = self
                .entries
                .remove(&oldest)
                .expect("selected resident checkpoint");
            self.stats.resident_bytes -= pixels.capacity() * size_of::<[f32; 4]>();
        }
    }
}
