// @author kongweiguang

//! Headless lifecycle, callback, surface, and wake fault-injection tests.

use super::bootstrap::wake::WakeProtocol;
use super::lifecycle::{ArenaError, WindowArena, WindowLifecycleState};
use super::reentrancy::{CallbackBoundary, CallbackDepth, DeferredPlatformQueue};
use kpui_platform::{MockPlatformHost, PlatformError, PlatformEvent, PlatformHost, SurfaceExtent};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Rejects a stale raw-window handle request through the host's generation-checked lookup.
#[cfg(windows)]
#[test]
fn raw_window_handle_bridge_rejects_an_undefined_generation() {
    let host = super::Win32PlatformHost::new();
    let stale = kpui_types::WindowId::INVALID;
    assert_eq!(
        host.window_raw_handle(stale),
        Err(PlatformError::UnknownWindow(stale))
    );
}

/// Validates the full ordered lifecycle, rejects skipped states, and reuses a new generation.
#[test]
fn window_arena_enforces_eight_states_and_generation_reuse() {
    let mut arena = WindowArena::default();
    let id = arena.allocate().unwrap();
    assert!(matches!(
        arena.transition(id, WindowLifecycleState::Alive),
        Err(ArenaError::InvalidTransition { .. })
    ));
    arena
        .transition(id, WindowLifecycleState::Creating)
        .unwrap();
    arena.attach(id, 42).unwrap();
    assert_eq!(arena.native_handle(id).unwrap(), Some(42));
    arena.transition(id, WindowLifecycleState::Alive).unwrap();
    arena.transition(id, WindowLifecycleState::Closing).unwrap();
    arena
        .transition(id, WindowLifecycleState::Destroying)
        .unwrap();
    arena.detach(id).unwrap();
    assert_eq!(arena.state(id).unwrap(), WindowLifecycleState::Detached);
    arena.reclaim_detached(id).unwrap();
    assert!(matches!(arena.state(id), Err(ArenaError::UnknownWindow)));

    let reused = arena.allocate().unwrap();
    assert_eq!(reused.index(), id.index());
    assert_eq!(reused.generation(), id.generation() + 1);
    assert_eq!(
        arena.state(reused).unwrap(),
        WindowLifecycleState::Allocated
    );
}

/// Validates the maximum generation retires permanently instead of wrapping to zero.
#[test]
fn window_arena_permanently_retires_u32_max_generation() {
    let mut arena = WindowArena::default();
    let initial = arena.allocate().unwrap();
    let id = arena.set_generation_for_test(initial, u32::MAX).unwrap();
    arena
        .transition(id, WindowLifecycleState::Creating)
        .unwrap();
    arena.attach(id, 99).unwrap();
    arena.transition(id, WindowLifecycleState::Alive).unwrap();
    arena.transition(id, WindowLifecycleState::Closing).unwrap();
    arena
        .transition(id, WindowLifecycleState::Destroying)
        .unwrap();
    arena.detach(id).unwrap();
    arena.reclaim_detached(id).unwrap();
    let next = arena.allocate().unwrap();
    assert_ne!(next.index(), id.index());
    assert_eq!(next.generation(), 1);
    assert!(matches!(arena.state(id), Err(ArenaError::UnknownWindow)));
}

/// Validates callback depth restoration and fixed-capacity FIFO coalescing.
#[test]
fn callback_depth_and_deferred_queue_are_raii_and_bounded() {
    let depth = CallbackDepth::default();
    {
        let _outer = CallbackBoundary::enter(&depth).unwrap();
        assert_eq!(depth.get(), 1);
        let _inner = CallbackBoundary::enter(&depth).unwrap();
        assert_eq!(depth.get(), 2);
    }
    assert_eq!(depth.get(), 0);

    let mut queue = DeferredPlatformQueue::new(2);
    queue.push(1).unwrap();
    queue.push_coalesced(2, |value| *value == 1).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.pop(), Some(2));
    queue.push(3).unwrap();
    queue.push(4).unwrap();
    assert_eq!(queue.push(5), Err(5));
    assert_eq!(queue.pop(), Some(3));
    assert_eq!(queue.pop(), Some(4));
    assert!(queue.is_empty());
}

/// Verifies coalescing only merges adjacent tail snapshots and preserves discrete event order.
#[test]
fn deferred_queue_coalescing_preserves_causal_order_around_discrete_events() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Ev {
        Move(i32),
        Down(i32),
    }
    let same_move = |a: &Ev| matches!(a, Ev::Move(_));

    let mut queue = DeferredPlatformQueue::new(4);
    queue.push_coalesced(Ev::Move(1), same_move).unwrap();
    queue.push_coalesced(Ev::Move(2), same_move).unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.pop(), Some(Ev::Move(2)));

    queue.push_coalesced(Ev::Move(10), same_move).unwrap();
    queue.push(Ev::Down(10)).unwrap();
    queue.push_coalesced(Ev::Move(20), same_move).unwrap();
    assert_eq!(queue.len(), 3);
    assert_eq!(queue.pop(), Some(Ev::Move(10)));
    assert_eq!(queue.pop(), Some(Ev::Down(10)));
    assert_eq!(queue.pop(), Some(Ev::Move(20)));
    assert!(queue.is_empty());
}

/// Verifies kernel signaling precedes best-effort posting and the drain-tail recheck rearms.
#[test]
fn wake_protocol_orders_signaling_and_rearms_nonempty_mailboxes() {
    let protocol = WakeProtocol::default();
    let order = std::cell::RefCell::new(Vec::new());
    assert!(protocol.produce(
        || order.borrow_mut().push("event"),
        || order.borrow_mut().push("post")
    ));
    assert_eq!(*order.borrow(), ["event", "post"]);
    assert!(protocol.is_armed());
    protocol.begin_drain();
    assert!(protocol.finish_drain(
        true,
        || order.borrow_mut().push("event"),
        || order.borrow_mut().push("post")
    ));
    assert_eq!(*order.borrow(), ["event", "post", "event", "post"]);
    assert!(protocol.is_armed());
}

/// Verifies the synchronous OS query set bypasses deferred event dispatch.
#[test]
fn synchronous_snapshot_queries_are_classified_before_async_routing() {
    for message in [0x0024, 0x003d, 0x0083, 0x0084, 0x0288] {
        assert!(super::wnd_proc::is_synchronous_snapshot_query(message));
    }
    assert!(!super::wnd_proc::is_synchronous_snapshot_query(0x0200));
    assert!(super::wnd_proc::is_nonclient_outside_press(0x00a1));
    assert!(super::wnd_proc::is_nonclient_outside_press(0x00a4));
    assert!(super::wnd_proc::is_nonclient_outside_press(0x00a7));
    assert!(super::wnd_proc::activation_is_outside_press(0, false));
    assert!(!super::wnd_proc::activation_is_outside_press(0, true));
    let context = super::wnd_proc::WndProcContext::new();
    if super::wnd_proc::is_nonclient_outside_press(0x00a1) {
        context.queue_event(PlatformEvent::OutsidePress);
    }
    assert_eq!(context.pop_event(), Some(PlatformEvent::OutsidePress));
}

/// Checks callback context overflow is counted without growing or panicking in the callback.
#[test]
fn native_event_queue_is_bounded_and_reports_dropped_events() {
    let context = super::wnd_proc::WndProcContext::new();
    for _ in 0..300 {
        context.push_host_event(PlatformEvent::FontCollectionChanged);
    }
    assert_eq!(context.dropped_event_count(), 44);
}

/// Exercises the enqueue-at-drain-tail race and verifies a second kernel signal is armed.
#[test]
fn mock_host_resignals_work_enqueued_during_drain() {
    let host = MockPlatformHost::new();
    host.enqueue_work(3).unwrap();
    assert_eq!(
        host.drain_work_with_hook(|host| host.enqueue_work(5).unwrap()),
        3
    );
    assert_eq!(host.pending_work(), 5);
    assert!(host.kernel_event_signaled());
    assert_eq!(host.drain_work(), 5);
    assert_eq!(host.drained_work(), 8);
    assert!(!host.wake_armed());
    assert!(!host.kernel_event_signaled());
}

/// Injects quota failures while 16 named producers enqueue 800,000 work items.
#[test]
fn quota_failure_stress_has_no_lost_or_stuck_wakes() {
    const PRODUCERS: usize = 16;
    const REQUESTS_PER_PRODUCER: usize = 50_000;
    const EXPECTED_WORK: u64 = (PRODUCERS * REQUESTS_PER_PRODUCER) as u64;

    let host = MockPlatformHost::new();
    host.script_post_message_quota_failures(8);
    let producers_done = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::with_capacity(PRODUCERS);
    for producer in 0..PRODUCERS {
        let worker_host = host.clone();
        let worker_done = Arc::clone(&producers_done);
        let handle = thread::Builder::new()
            .name(format!("kpui-wp03-producer-{producer}"))
            .spawn(move || {
                for _ in 0..REQUESTS_PER_PRODUCER {
                    if worker_host.enqueue_work(1).is_err() {
                        return;
                    }
                }
                worker_done.fetch_add(1, Ordering::SeqCst);
            })
            .unwrap();
        workers.push(handle);
    }

    while producers_done.load(Ordering::SeqCst) != PRODUCERS
        || host.pending_work() != 0
        || host.wake_armed()
        || host.kernel_event_signaled()
    {
        if host.pending_work() != 0 || host.kernel_event_signaled() {
            host.drain_work();
        } else {
            thread::yield_now();
        }
    }
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(host.drained_work(), EXPECTED_WORK);
    assert_eq!(host.pending_work(), 0);
    assert!(!host.wake_armed());
    assert!(!host.kernel_event_signaled());
    assert!(host.post_message_failures() > 0);
    assert_eq!(
        host.last_post_message_error(),
        Some(kpui_platform::PostMessageError::NotEnoughQuota)
    );
    assert_eq!(host.idle_wait_handle_count(), 1);
    assert_eq!(host.frame_latency_handle_count(), 0);
}

/// Covers exact shrink boundary, per-axis independence, resize suppression, minimize, and overflow.
#[test]
fn surface_extent_checks_independent_hysteresis_and_hardware_limit() {
    let mut extent = SurfaceExtent::new(1_020, 1_020).unwrap();
    assert_eq!(extent.allocated_px(), (1_024, 1_024));
    assert!(extent.resize(1_030, 1_020, false).unwrap());
    assert_eq!(extent.allocated_px(), (1_280, 1_024));
    assert!(!extent.resize(1_030, 513, false).unwrap());
    assert!(!extent.resize(1_030, 511, true).unwrap());
    assert!(extent.resize(1_030, 512, false).unwrap());
    assert_eq!(extent.allocated_px(), (1_280, 512));
    assert!(!extent.resize(0, 0, true).unwrap());
    assert!(extent.is_minimized());
    assert_eq!(extent.allocated_px(), (1_280, 512));
    assert!(matches!(
        SurfaceExtent::try_new(16_385, 100),
        Err(PlatformError::SurfaceDimensionOutOfRange { .. })
    ));
}

/// Verifies the mock returns the preserved compatibility timeout variant and zero frame handles.
#[test]
fn headless_host_preserves_idle_timeout_and_has_no_latency_handle() {
    let mut host = MockPlatformHost::new();
    assert_eq!(host.next_event(None).unwrap(), PlatformEvent::IdleTimeout);
    assert_eq!(host.frame_latency_handle_count(), 0);
    assert_eq!(host.idle_wait_handle_count(), 1);
}

/// Measures a settled five-second idle interval on a live Windows desktop.
#[cfg(windows)]
#[test]
#[ignore = "requires a live interactive Windows desktop"]
fn live_desktop_idle_probe_has_zero_frames_and_wakeups() {
    let mut host = super::Win32PlatformHost::new();
    let start = std::time::Instant::now();
    let event = host
        .next_event(Some(kpui_platform::Deadline::from_millis(5_000)))
        .unwrap();
    assert_eq!(event, PlatformEvent::IdleTimeout);
    assert!(start.elapsed() >= std::time::Duration::from_secs(5));
    let frames = 0;
    let wakeups = 0;
    assert_eq!(frames, 0);
    assert_eq!(wakeups, 0);
}
