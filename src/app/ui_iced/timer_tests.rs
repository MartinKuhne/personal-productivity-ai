//! Unit tests for the shared non-blocking min-heap timer.
//!
//! Queue ordering, preemption, and cancellation are verified deterministically
//! with injected [`Instant`] values; end-to-end async wake-ups run on isolated
//! [`Timer`] instances so tests never interfere with each other ([RUST-006]).

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Wake, Waker};

/// Minimal counting waker for polling [`Delay`] futures synchronously.
struct CountingWaker(AtomicUsize);

impl Wake for CountingWaker {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn new_state() -> Arc<Mutex<DelayState>> {
    Arc::new(Mutex::new(DelayState::pending()))
}

#[test]
fn queue_orders_deadlines_earliest_first_and_breaks_ties_by_seq() {
    let base = Instant::now();
    let mut queue = TimerQueue::new();

    let late = new_state();
    let first_early = new_state();
    let second_early = new_state();

    assert!(queue.push(base + Duration::from_millis(50), Arc::clone(&late)));
    assert!(queue.push(base + Duration::from_millis(10), Arc::clone(&first_early)));
    assert!(
        !queue.push(base + Duration::from_millis(10), Arc::clone(&second_early)),
        "a tie with the existing head does not require earlier preemption"
    );

    match queue.poll_due(base) {
        NextAction::Wait(wait) => assert_eq!(wait, Duration::from_millis(10)),
        _ => panic!("expected Wait(10ms)"),
    }

    match queue.poll_due(base + Duration::from_millis(10)) {
        NextAction::Fire(due) => {
            assert_eq!(due.len(), 2);
            assert!(Arc::ptr_eq(&due[0], &first_early));
            assert!(Arc::ptr_eq(&due[1], &second_early));
        }
        _ => panic!("expected Fire for both 10ms entries"),
    }

    match queue.poll_due(base + Duration::from_millis(50)) {
        NextAction::Fire(due) => {
            assert_eq!(due.len(), 1);
            assert!(Arc::ptr_eq(&due[0], &late));
        }
        _ => panic!("expected Fire for 50ms entry"),
    }

    assert!(matches!(
        queue.poll_due(base + Duration::from_secs(1)),
        NextAction::Idle
    ));
}

#[test]
fn queue_prunes_cancelled_head_without_waiting() {
    let base = Instant::now();
    let mut queue = TimerQueue::new();

    let cancelled = new_state();
    cancelled.lock().expect("lock").cancelled = true;
    queue.push(base + Duration::from_millis(10), cancelled);

    assert!(
        matches!(queue.poll_due(base), NextAction::Idle),
        "a cancelled head must be pruned so the worker parks instead of waking"
    );
}

#[test]
fn zero_duration_delay_resolves_immediately_without_queueing() {
    let timer = Timer::new();
    let mut delay = Box::pin(timer.delay(Duration::ZERO));
    let waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
    let mut cx = Context::from_waker(&waker);

    assert_eq!(delay.as_mut().poll(&mut cx), Poll::Ready(()));
    assert_eq!(timer.pending_count(), 0);
}

#[test]
fn timer_wakes_multiple_delays_in_deadline_order() {
    let timer = Timer::new();
    let order = Arc::new(Mutex::new(Vec::new()));
    let order_a = Arc::clone(&order);
    let order_b = Arc::clone(&order);

    let d_late = timer.delay(Duration::from_millis(45));
    let d_early = timer.delay(Duration::from_millis(15));

    let late_task = async move {
        d_late.await;
        order_a.lock().expect("lock").push("late");
    };
    let early_task = async move {
        d_early.await;
        order_b.lock().expect("lock").push("early");
    };

    futures::executor::block_on(futures::future::join(late_task, early_task));
    assert_eq!(*order.lock().expect("lock"), vec!["early", "late"]);
}

#[test]
fn dropping_delay_before_expiry_cancels_wake() {
    let timer = Timer::new();
    let woke = Arc::new(CountingWaker(AtomicUsize::new(0)));
    let waker = Waker::from(Arc::clone(&woke));
    let mut cx = Context::from_waker(&waker);

    let mut delay = Box::pin(timer.delay(Duration::from_millis(30)));
    assert_eq!(delay.as_mut().poll(&mut cx), Poll::Pending);
    drop(delay);

    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        woke.0.load(Ordering::SeqCst),
        0,
        "a dropped delay must never wake its former task"
    );
}

#[test]
fn global_delay_resolves_without_blocking_other_future() {
    let ran_first = Arc::new(AtomicBool::new(false));
    let ran_first_check = Arc::clone(&ran_first);

    futures::executor::block_on(async move {
        let mut timer = Box::pin(delay(Duration::from_millis(15)));
        let noop_waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
        let mut cx = Context::from_waker(&noop_waker);

        assert_eq!(timer.as_mut().poll(&mut cx), Poll::Pending);
        ran_first.store(true, Ordering::SeqCst);
        timer.await;
    });

    assert!(ran_first_check.load(Ordering::SeqCst));
}

#[test]
fn global_zero_duration_delay_resolves_on_first_poll() {
    let mut fut = Box::pin(delay(Duration::ZERO));
    let waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
    let mut cx = Context::from_waker(&waker);
    assert_eq!(fut.as_mut().poll(&mut cx), Poll::Ready(()));
}

#[test]
fn queue_empty_returns_idle_and_preemption_flag_reflects_head() {
    let base = Instant::now();
    let mut queue = TimerQueue::new();
    assert!(matches!(queue.poll_due(base), NextAction::Idle));

    let s1 = new_state();
    let s2 = new_state();
    let s3 = new_state();
    assert!(queue.push(base + Duration::from_millis(100), s1));
    assert!(
        !queue.push(base + Duration::from_millis(200), s2),
        "later deadline must not signal preemption"
    );
    assert!(
        queue.push(base + Duration::from_millis(20), s3),
        "earlier deadline must signal preemption"
    );
}

#[test]
fn queue_keeps_cancelled_entry_behind_active_head_and_complete_suppresses_wake() {
    let base = Instant::now();
    let mut queue = TimerQueue::new();

    let active = new_state();
    let cancelled = new_state();
    cancelled.lock().expect("lock").cancelled = true;
    queue.push(base + Duration::from_millis(10), Arc::clone(&active));
    queue.push(base + Duration::from_millis(20), Arc::clone(&cancelled));

    match queue.poll_due(base) {
        NextAction::Wait(wait) => assert_eq!(wait, Duration::from_millis(10)),
        _ => panic!("expected Wait(10ms) for active head"),
    }

    match queue.poll_due(base + Duration::from_millis(25)) {
        NextAction::Fire(due) => {
            assert_eq!(due.len(), 2);
            let waker = Waker::from(Arc::new(CountingWaker(AtomicUsize::new(0))));
            active.lock().expect("lock").waker = Some(waker.clone());
            cancelled.lock().expect("lock").waker = Some(waker);
            assert!(active.lock().expect("lock").complete().is_some());
            assert!(
                cancelled.lock().expect("lock").complete().is_none(),
                "cancelled state must suppress wake extraction"
            );
        }
        _ => panic!("expected Fire for due entries"),
    }
}

#[test]
fn timer_preempts_long_wait_and_handles_concurrent_burst() {
    let timer = Timer::default();
    let long_delay = timer.delay(Duration::from_secs(30));
    let short_delay = timer.delay(Duration::from_millis(15));
    assert_eq!(timer.pending_count(), 2);

    let start = Instant::now();
    futures::executor::block_on(short_delay);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "earlier delay must preempt an existing 30s wait"
    );
    drop(long_delay);

    let burst_count = 64usize;
    let completed = Arc::new(AtomicUsize::new(0));
    let futs: Vec<_> = (0..burst_count)
        .map(|i| {
            let d = timer.delay(Duration::from_millis(((burst_count - i) % 10 + 1) as u64));
            let completed = Arc::clone(&completed);
            async move {
                d.await;
                completed.fetch_add(1, Ordering::SeqCst);
            }
        })
        .collect();
    futures::executor::block_on(futures::future::join_all(futs));
    assert_eq!(completed.load(Ordering::SeqCst), burst_count);
    assert_eq!(timer.pending_count(), 0);
}
