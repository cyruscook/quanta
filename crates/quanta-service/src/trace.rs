use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use serde::Serialize;

thread_local! {
    static TRACE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

#[derive(Default, Serialize)]
pub(crate) struct Trace {
    pub command: &'static str,
    pub elapsed_us: u64,
    pub source_bytes: u64,
    pub source_verify_us: u64,
    pub blob_bytes: u64,
    pub compile_us: u64,
    pub requested_output_pixels: u64,
    pub planned_output_work_pixels: u64,
    pub planned_pointwise_regions: u64,
    pub planned_full_grid_roots: u64,
    pub decodes: u64,
    pub decode_us: u64,
    pub renders: u64,
    pub render_us: u64,
    pub measurements: u64,
    pub measure_us: u64,
    pub encodes: u64,
    pub encode_us: u64,
    pub memory_hits: u64,
    pub memory_misses: u64,
    pub memory_evictions: u64,
    pub disk_hits: u64,
    pub disk_misses: u64,
    pub disk_evictions: u64,
    pub disk_invalid: u64,
    pub disk_conflicts: u64,
    pub disk_errors: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub cache_dedup: u64,
    pub inflight_joins: u64,
    pub inflight_wait_us: u64,
    pub working_reserved_bytes: u64,
    pub working_high_water_bytes: u64,
    pub reservation_wait_us: u64,
    pub resource_rejections: u64,
    pub queue_cancellations: u64,
    pub artifact_dedup: u64,
    pub checkpoint_hits: u64,
    pub checkpoint_misses: u64,
    pub result: &'static str,
}

pub(crate) fn record(update: impl FnOnce(&mut Trace)) {
    TRACE.with_borrow_mut(|trace| {
        if let Some(trace) = trace {
            update(trace);
        }
    });
}

pub(crate) fn command<T>(
    name: &'static str,
    run: impl FnOnce() -> quanta_core::Result<T>,
) -> quanta_core::Result<T> {
    if std::env::var_os("QUANTA_TRACE").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return run();
    }
    TRACE.set(Some(Trace {
        command: name,
        ..Trace::default()
    }));
    let start = Instant::now();
    let result = run();
    if let Some(mut trace) = TRACE.take() {
        trace.elapsed_us = micros(start.elapsed());
        trace.result = if result.is_ok() { "ok" } else { "error" };
        if let Ok(line) = serde_json::to_string(&trace) {
            eprintln!("{line}");
        }
    }
    result
}

pub(crate) fn micros(duration: Duration) -> u64 {
    duration.as_micros().try_into().unwrap_or(u64::MAX)
}
