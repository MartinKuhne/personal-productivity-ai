//! Shared non-blocking min-heap timer for iced's default `ThreadPool` executor.
//!
//! iced 0.14 ships no `Task::later`, and its `iced::time` module is empty under
//! the default `thread-pool` backend (we deliberately do not enable
//! `iced/tokio`). Calling `std::thread::sleep` inside a `Task::future` pins a
//! worker thread of iced's small `ThreadPool` for the duration of the wait, so
//! rapid menu hovers can starve async work.
//!
//! This module replaces those sleeps with a single lazily spawned OS thread
//! parked on [`Condvar::wait_timeout`] over a min-heap of pending deadlines.
//! Callers await [`delay`], which yields immediately to the executor and is
//! woken when its deadline arrives — zero busy-waiting and zero blocked pool
//! threads ([FMD-060], [FMD-061]).
//!
//! Unit tests live in the sibling `timer_tests.rs` sidecar.

use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::task::{Context, Poll, Waker};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Thread name assigned to the shared global timer thread.
const GLOBAL_TIMER_THREAD_NAME: &str = "fastmd-ui-timer";

/// Process-wide timer instance, started lazily on the first non-zero [`delay`].
static GLOBAL_TIMER: LazyLock<Timer> = LazyLock::new(Timer::new);

/// Waits asynchronously for `duration` without blocking the calling executor thread.
///
/// A zero duration resolves immediately on the first poll without touching the
/// shared timer thread. Dropping the returned future before expiry cancels the
/// wake-up cleanly.
pub async fn delay(duration: Duration) {
    if duration.is_zero() {
        return;
    }
    GLOBAL_TIMER.delay(duration).await;
}

/// Shared state connecting a [`Delay`] future to its entry in the timer heap.
struct DelayState {
    done: bool,
    cancelled: bool,
    waker: Option<Waker>,
}

impl DelayState {
    /// Creates an unfinished, uncancelled timer state.
    fn pending() -> Self {
        Self {
            done: false,
            cancelled: false,
            waker: None,
        }
    }

    /// Marks the delay complete and extracts its waker, if still active.
    fn complete(&mut self) -> Option<Waker> {
        self.done = true;
        let waker = self.waker.take();
        if self.cancelled { None } else { waker }
    }
}

/// A single scheduled deadline in [`TimerQueue`].
struct TimerEntry {
    deadline: Instant,
    seq: u64,
    state: Arc<Mutex<DelayState>>,
}

impl PartialEq for TimerEntry {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline && self.seq == other.seq
    }
}

impl Eq for TimerEntry {}

impl PartialOrd for TimerEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TimerEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.deadline
            .cmp(&other.deadline)
            .then_with(|| self.seq.cmp(&other.seq))
    }
}

/// Decision computed by [`TimerQueue::poll_due`] for the worker thread.
enum NextAction {
    /// No pending entries remain; park indefinitely until notified.
    Idle,
    /// The earliest entry is still in the future; wait at most this long.
    Wait(Duration),
    /// One or more entries reached their deadline and should be completed.
    Fire(Vec<Arc<Mutex<DelayState>>>),
}

/// Pure min-heap scheduler state, testable with injected [`Instant`] values.
struct TimerQueue {
    heap: BinaryHeap<Reverse<TimerEntry>>,
    next_seq: u64,
    shutdown: bool,
}

impl TimerQueue {
    /// Creates an empty timer queue.
    fn new() -> Self {
        Self {
            heap: BinaryHeap::new(),
            next_seq: 0,
            shutdown: false,
        }
    }

    /// Inserts a deadline into the heap.
    ///
    /// Returns `true` when the new entry became the earliest deadline (or the
    /// heap was previously empty), signalling the worker thread to wake up and
    /// recompute its wait timeout.
    fn push(&mut self, deadline: Instant, state: Arc<Mutex<DelayState>>) -> bool {
        let earliest = self.heap.peek().map(|Reverse(entry)| entry.deadline);
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.heap.push(Reverse(TimerEntry {
            deadline,
            seq,
            state,
        }));
        earliest.is_none_or(|current| deadline < current)
    }

    /// Removes cancelled entries sitting at the head of the heap.
    fn prune_cancelled_head(&mut self) {
        while let Some(Reverse(entry)) = self.heap.peek() {
            let cancelled = entry
                .state
                .lock()
                .map(|state| state.cancelled)
                .unwrap_or(true);
            if cancelled {
                let _ = self.heap.pop();
            } else {
                break;
            }
        }
    }

    /// Pops all entries due at or before `now`, or returns how long to wait.
    fn poll_due(&mut self, now: Instant) -> NextAction {
        self.prune_cancelled_head();
        let mut due = Vec::new();
        while let Some(Reverse(entry)) = self.heap.peek() {
            if entry.deadline <= now {
                let Reverse(popped) = self.heap.pop().expect("peeked entry exists");
                due.push(popped.state);
            } else {
                break;
            }
        }
        if !due.is_empty() {
            return NextAction::Fire(due);
        }
        match self.heap.peek() {
            None => NextAction::Idle,
            Some(Reverse(entry)) => NextAction::Wait(entry.deadline.saturating_duration_since(now)),
        }
    }
}

/// Shared synchronization block owned by a [`Timer`] and its worker thread.
struct TimerInner {
    queue: Mutex<TimerQueue>,
    condvar: Condvar,
}

/// A single-thread min-heap timer driver.
///
/// The global instance behind [`delay`] lives for the lifetime of the process.
/// Callers needing isolated lifecycle control (such as unit tests) can build
/// their own instance via [`Timer::new`]; dropping it stops and joins its
/// worker thread cleanly.
pub struct Timer {
    inner: Arc<TimerInner>,
    worker: Option<JoinHandle<()>>,
}

impl Timer {
    /// Spawns a dedicated timer thread backed by a min-heap of deadlines.
    pub fn new() -> Self {
        let inner = Arc::new(TimerInner {
            queue: Mutex::new(TimerQueue::new()),
            condvar: Condvar::new(),
        });
        let worker_inner = Arc::clone(&inner);
        let worker = thread::Builder::new()
            .name(GLOBAL_TIMER_THREAD_NAME.to_string())
            .spawn(move || run_timer_loop(&worker_inner))
            .expect("spawn fastmd UI timer thread");
        Self {
            inner,
            worker: Some(worker),
        }
    }

    /// Schedules a future that resolves after `duration`.
    ///
    /// A zero duration returns an already-ready [`Delay`] without waking the
    /// worker thread.
    #[must_use]
    pub fn delay(&self, duration: Duration) -> Delay {
        if duration.is_zero() {
            return Delay { state: None };
        }
        let state = Arc::new(Mutex::new(DelayState::pending()));
        let deadline = Instant::now() + duration;
        let should_notify = {
            let mut queue = self.inner.queue.lock().expect("timer queue mutex poisoned");
            queue.push(deadline, Arc::clone(&state))
        };
        if should_notify {
            self.inner.condvar.notify_one();
        }
        Delay { state: Some(state) }
    }

    /// Returns the number of entries currently queued in the heap.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        let queue = self.inner.queue.lock().expect("timer queue mutex poisoned");
        queue.heap.len()
    }
}

impl Default for Timer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        {
            let mut queue = self.inner.queue.lock().expect("timer queue mutex poisoned");
            queue.shutdown = true;
        }
        self.inner.condvar.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Future returned by [`Timer::delay`].
pub struct Delay {
    /// `None` represents an immediate zero-duration delay.
    state: Option<Arc<Mutex<DelayState>>>,
}

impl Future for Delay {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(state) = &self.state else {
            return Poll::Ready(());
        };
        let mut guard = state.lock().expect("delay state mutex poisoned");
        if guard.done {
            Poll::Ready(())
        } else {
            guard.waker = Some(cx.waker().clone());
            Poll::Pending
        }
    }
}

impl Drop for Delay {
    fn drop(&mut self) {
        let Some(state) = &self.state else {
            return;
        };
        if let Ok(mut guard) = state.lock()
            && !guard.done
        {
            guard.cancelled = true;
            guard.waker.take();
        }
    }
}

/// Worker loop executed on the single timer thread.
fn run_timer_loop(inner: &TimerInner) {
    loop {
        let action = {
            let mut queue = inner.queue.lock().expect("timer queue mutex poisoned");
            if queue.shutdown {
                return;
            }
            match queue.poll_due(Instant::now()) {
                NextAction::Idle => {
                    drop(inner.condvar.wait(queue).expect("timer condvar poisoned"));
                    continue;
                }
                NextAction::Wait(timeout) => {
                    drop(
                        inner
                            .condvar
                            .wait_timeout(queue, timeout)
                            .expect("timer condvar poisoned"),
                    );
                    continue;
                }
                action @ NextAction::Fire(_) => action,
            }
        };

        // Wake outside the queue lock so a waker that schedules a new delay
        // cannot deadlock on `inner.queue`.
        if let NextAction::Fire(due) = action {
            for state in due {
                let waker = state.lock().ok().and_then(|mut guard| guard.complete());
                if let Some(waker) = waker {
                    waker.wake();
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "timer_tests.rs"]
mod tests;
