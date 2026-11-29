use std::{
    collections::VecDeque,
    fmt,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use quanta_core::{Error, Result};

use crate::trace;

const MAX_WAITERS: usize = 16;

#[derive(Clone, Default)]
pub(crate) struct Cancellation(Option<Arc<dyn Fn() -> bool + Send + Sync>>);

impl Cancellation {
    pub(crate) fn new(is_cancelled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(is_cancelled)))
    }

    fn check(&self) -> Result<()> {
        if self.0.as_ref().is_some_and(|is_cancelled| is_cancelled()) {
            trace::record(|trace| trace.queue_cancellations += 1);
            return Err(Error::new(
                "cancelled",
                "Evaluation was cancelled before admission",
            ));
        }
        Ok(())
    }
}

impl fmt::Debug for Cancellation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Cancellation")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct Queue {
    tickets: VecDeque<u64>,
    next: u64,
    reserved: u64,
    high_water: u64,
}

#[derive(Debug)]
pub(crate) struct Budget {
    limit: u64,
    queue: Mutex<Queue>,
    available: Condvar,
}

pub(crate) struct Reservation<'a> {
    budget: &'a Budget,
    bytes: u64,
}

impl Budget {
    pub(crate) fn new(limit: u64) -> Self {
        Self {
            limit,
            queue: Mutex::new(Queue::default()),
            available: Condvar::new(),
        }
    }

    pub(crate) fn reserve_import(&self, cancellation: &Cancellation) -> Result<Reservation<'_>> {
        // Import needs a decode before there is a trusted image shape for a weighted estimate.
        self.reserve(self.limit.max(1), cancellation)
    }

    pub(crate) fn reserve(
        &self,
        bytes: u64,
        cancellation: &Cancellation,
    ) -> Result<Reservation<'_>> {
        cancellation.check()?;
        let resource_limit = |message| {
            trace::record(|trace| trace.resource_rejections += 1);
            Error::new("resource_limit", message)
                .field("resolution")
                .detail("estimated_working_bytes", bytes)
                .detail("working_limit_bytes", self.limit)
        };
        if bytes > self.limit {
            return Err(resource_limit(
                "Evaluation exceeds the configured working memory budget",
            ));
        }

        let started = Instant::now();
        let mut queue = self.queue.lock().unwrap();
        let waiting = !queue.tickets.is_empty() || bytes > self.limit - queue.reserved;
        if waiting {
            if queue.tickets.len() >= MAX_WAITERS {
                return Err(resource_limit("The evaluation queue is full").retryable(true));
            }
            let ticket = queue.next;
            queue.next = queue.next.wrapping_add(1);
            queue.tickets.push_back(ticket);
            loop {
                if let Err(error) = cancellation.check() {
                    queue.tickets.retain(|queued| *queued != ticket);
                    self.available.notify_all();
                    return Err(error);
                }
                if queue.tickets.front() == Some(&ticket) && bytes <= self.limit - queue.reserved {
                    break;
                }
                queue = if cancellation.0.is_some() {
                    self.available
                        .wait_timeout(queue, Duration::from_millis(50))
                        .unwrap()
                        .0
                } else {
                    self.available.wait(queue).unwrap()
                };
            }
            queue.tickets.pop_front();
        }
        queue.reserved += bytes;
        queue.high_water = queue.high_water.max(queue.reserved);
        trace::record(|trace| {
            trace.working_reserved_bytes = bytes;
            trace.working_high_water_bytes = queue.high_water;
            if waiting {
                trace.reservation_wait_us += trace::micros(started.elapsed());
            }
        });
        if waiting {
            // The next request may also fit after the head is admitted.
            self.available.notify_all();
        }
        Ok(Reservation {
            budget: self,
            bytes,
        })
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.budget.queue.lock().unwrap().reserved -= self.bytes;
        self.budget.available.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::{Duration, Instant},
    };

    use super::{Budget, Cancellation};

    #[test]
    fn queued_work_keeps_arrival_order_and_releases_reservations() {
        let budget = Budget::new(16);
        let initial = budget.reserve(12, &Cancellation::default()).unwrap();
        let (first_started, first_ready) = mpsc::channel();
        let (first_release, first_proceed) = mpsc::channel();
        let (second_started, second_ready) = mpsc::channel();

        thread::scope(|threads| {
            let first_budget = &budget;
            threads.spawn(move || {
                let _permit = first_budget.reserve(16, &Cancellation::default()).unwrap();
                first_started.send(()).unwrap();
                first_proceed.recv_timeout(Duration::from_secs(5)).unwrap();
            });
            await_waiters(&budget, 1);
            threads.spawn(|| {
                let _permit = budget.reserve(4, &Cancellation::default()).unwrap();
                second_started.send(()).unwrap();
            });
            await_waiters(&budget, 2);
            assert!(second_ready.try_recv().is_err());
            drop(initial);
            first_ready.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(second_ready.try_recv().is_err());
            first_release.send(()).unwrap();
            second_ready.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        assert_eq!(budget.queue.lock().unwrap().reserved, 0);
        assert!(budget.reserve(17, &Cancellation::default()).is_err());
    }

    #[test]
    fn cancelled_waiter_leaves_the_queue_before_capacity_returns() {
        let budget = Budget::new(16);
        let admitted = budget.reserve(16, &Cancellation::default()).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let cancellation = Cancellation::new(move || flag.load(Ordering::Relaxed));
        let (exit, exited) = mpsc::channel();
        thread::scope(|threads| {
            threads.spawn(|| {
                let code = budget.reserve(1, &cancellation).err().unwrap().code;
                exit.send(code).unwrap();
            });
            await_waiters(&budget, 1);
            cancel.store(true, Ordering::Relaxed);
            assert_eq!(
                exited.recv_timeout(Duration::from_secs(5)).unwrap(),
                "cancelled"
            );
            assert!(budget.queue.lock().unwrap().tickets.is_empty());
            drop(admitted);
        });
    }

    fn await_waiters(budget: &Budget, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while budget.queue.lock().unwrap().tickets.len() < count {
            assert!(Instant::now() < deadline, "request did not queue");
            thread::yield_now();
        }
    }
}
