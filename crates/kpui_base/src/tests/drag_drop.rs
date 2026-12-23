// @author kongweiguang

use kpui_platform::PointerButton;
use kpui_types::{NodeId, Point, Px, WindowId};

use crate::{DragCancelReason, DragDropCoordinator, DragKind};

/// Builds valid stable handles for drag transaction tests.
fn handles() -> (WindowId, NodeId) {
    (
        WindowId::from_raw((2_u64 << 32) | 1),
        NodeId::from_raw((1_u64 << 32) | 19),
    )
}

/// Starts, updates, commits, and aborts internal drag transactions.
#[test]
fn drag_drop_coordinator_commits_and_cancels_every_abort_path() {
    let (window, owner) = handles();
    let origin = Point::new(Px(2.0), Px(3.0));
    let mut coordinator = DragDropCoordinator::new();
    assert!(
        coordinator
            .begin(
                window,
                owner,
                PointerButton::Primary,
                DragKind::Panel,
                origin
            )
            .is_some()
    );
    assert!(coordinator.update(Point::new(Px(12.0), Px(13.0))));
    let commit = coordinator.commit_button(PointerButton::Primary);
    assert!(commit.is_some());
    let committed = commit.unwrap_or_else(|| panic!("matching button should commit"));
    assert_eq!(committed.kind, DragKind::Panel);
    assert_eq!(committed.end, Point::new(Px(12.0), Px(13.0)));
    assert!(!coordinator.is_active());

    assert!(
        coordinator
            .begin(
                window,
                owner,
                PointerButton::Primary,
                DragKind::Splitter,
                origin
            )
            .is_some()
    );
    assert!(coordinator.pointer_capture_lost(window));
    assert!(!coordinator.is_active());

    assert!(
        coordinator
            .begin(
                window,
                owner,
                PointerButton::Primary,
                DragKind::Panel,
                origin
            )
            .is_some()
    );
    assert!(coordinator.unmount(owner));
    assert!(!coordinator.is_active());

    assert!(
        coordinator
            .begin(
                window,
                owner,
                PointerButton::Primary,
                DragKind::Panel,
                origin
            )
            .is_some()
    );
    assert!(coordinator.set_enabled(owner, false));
    assert!(!coordinator.is_active());

    assert!(
        coordinator
            .begin(
                window,
                owner,
                PointerButton::Primary,
                DragKind::Panel,
                origin
            )
            .is_some()
    );
    assert!(coordinator.cancel(DragCancelReason::Escape));
    assert!(!coordinator.is_active());
}

/// Commits host-provided files at their latest tracked pointer location.
#[test]
fn external_file_drop_tracks_and_commits_files() {
    let (window, _) = handles();
    let mut coordinator = DragDropCoordinator::new();
    assert!(coordinator.begin_external_files(
        window,
        [String::from("one.txt"), String::from("two.txt")],
        Point::new(Px(1.0), Px(2.0)),
    ));
    assert!(coordinator.update(Point::new(Px(4.0), Px(5.0))));
    let dropped = coordinator.commit_external_files();
    assert!(dropped.is_some());
    let result = dropped.unwrap_or_else(|| panic!("active external drop should commit"));
    assert_eq!(result.files.len(), 2);
    assert_eq!(result.position, Point::new(Px(4.0), Px(5.0)));
    assert!(!coordinator.is_active());
}
