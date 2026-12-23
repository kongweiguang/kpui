// @author kongweiguang

//! Stable focus paths, tab order, roving navigation, focus traps, and remount restoration.

use std::collections::HashMap;

use kpui_types::{LocalNodeKey, NodeId, ScopeId, WindowId};

use crate::overlay::OverlayStack;

/// Persistent path to a focusable logical node within one mounted scope.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FocusPath {
    /// Scope that owns every path step.
    pub scope: ScopeId,
    /// Ordered dual-namespace keys from the scope root to the target.
    pub steps: Box<[LocalNodeKey]>,
}

impl FocusPath {
    /// Creates a focus path while preserving each key's namespace bit.
    #[must_use]
    pub fn new(scope: ScopeId, steps: impl Into<Box<[LocalNodeKey]>>) -> Self {
        Self {
            scope,
            steps: steps.into(),
        }
    }

    /// Returns the direct logical parent path, if this path has a step.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        if self.steps.is_empty() {
            return None;
        }
        Some(Self {
            scope: self.scope,
            steps: self.steps[..self.steps.len() - 1].into(),
        })
    }

    /// Returns whether this path is the root or a descendant of `root`.
    #[must_use]
    pub fn is_within(&self, root: &Self) -> bool {
        self.scope == root.scope
            && self.steps.len() >= root.steps.len()
            && self.steps.starts_with(&root.steps)
    }
}

/// Live handle paired with its remount-stable logical identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusTarget {
    /// Native window generation that owns the focus target.
    pub window: WindowId,
    /// Current generational node handle.
    pub live_node: NodeId,
    /// Stable scope and dual-namespace key path.
    pub canonical_path: FocusPath,
}

impl FocusTarget {
    /// Creates a target with explicit owning window and persistent node path.
    #[must_use]
    pub const fn new(window: WindowId, live_node: NodeId, canonical_path: FocusPath) -> Self {
        Self {
            window,
            live_node,
            canonical_path,
        }
    }
}

/// Keyboard participation policy for one registered focus target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusPolicy {
    /// Participates in sequential Tab navigation.
    TabStop,
    /// Participates in sequential and arrow-key group navigation.
    Roving,
    /// Can be focused explicitly but is skipped by keyboard cycling.
    ProgrammaticOnly,
}

/// Semantic kind for arrow-key roving groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusGroupKind {
    /// Toolbar controls.
    Toolbar,
    /// Tabs in one tab list.
    Tabs,
    /// Items in one menu.
    Menu,
    /// Items in one tree navigation group.
    Tree,
}

/// Root identity and semantic kind for a roving keyboard group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FocusGroup {
    /// Persistent path that contains the group.
    pub root: FocusPath,
    /// Keyboard interaction family.
    pub kind: FocusGroupKind,
}

/// Direction used by sequential and roving keyboard navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusDirection {
    /// Advance to the next target and wrap at the end.
    Forward,
    /// Advance to the previous target and wrap at the beginning.
    Backward,
}

/// Path root that constrains keyboard focus and background hit testing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusTrap {
    /// Persistent identity of the trapped subtree root.
    pub root: FocusPath,
}

impl FocusTrap {
    /// Creates a trap rooted at one persistent focus path.
    #[must_use]
    pub const fn new(root: FocusPath) -> Self {
        Self { root }
    }

    /// Returns whether a target belongs to the trapped subtree.
    #[must_use]
    pub fn contains(&self, target: &FocusTarget) -> bool {
        target.canonical_path.is_within(&self.root)
    }
}

#[derive(Clone, Debug)]
struct FocusRecord {
    target: FocusTarget,
    policy: FocusPolicy,
    group: Option<FocusGroup>,
    order: u64,
    enabled: bool,
    visible: bool,
}

/// Focus registry with O(1) live-handle and canonical-path lookups.
#[derive(Clone, Debug, Default)]
pub struct FocusNavigator {
    records: HashMap<NodeId, FocusRecord>,
    by_path: HashMap<FocusPath, NodeId>,
    return_stack: Vec<FocusTarget>,
    current: Option<NodeId>,
    next_order: u64,
}

impl FocusNavigator {
    /// Creates an empty focus registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers or replaces a focus target and retains its logical namespace path.
    pub fn register(
        &mut self,
        target: FocusTarget,
        policy: FocusPolicy,
        group: Option<FocusGroup>,
    ) {
        if let Some(previous) = self.records.remove(&target.live_node)
            && previous.target.canonical_path != target.canonical_path
            && self.by_path.get(&previous.target.canonical_path) == Some(&target.live_node)
        {
            self.by_path.remove(&previous.target.canonical_path);
        }
        if let Some(previous) = self
            .by_path
            .insert(target.canonical_path.clone(), target.live_node)
            && previous != target.live_node
        {
            self.records.remove(&previous);
            if self.current == Some(previous) {
                self.current = None;
            }
        }
        let order = self.next_order;
        self.next_order = self.next_order.saturating_add(1);
        self.records.insert(
            target.live_node,
            FocusRecord {
                target,
                policy,
                group,
                order,
                enabled: true,
                visible: true,
            },
        );
    }

    /// Removes a target and clears focus when it was the current node.
    pub fn unregister(&mut self, node: NodeId) -> bool {
        let Some(record) = self.records.remove(&node) else {
            return false;
        };
        if self.by_path.get(&record.target.canonical_path) == Some(&node) {
            self.by_path.remove(&record.target.canonical_path);
        }
        if self.current == Some(node) {
            self.current = None;
        }
        true
    }

    /// Updates target availability, clearing current focus when disabled.
    pub fn set_enabled(&mut self, node: NodeId, enabled: bool) -> bool {
        let Some(record) = self.records.get_mut(&node) else {
            return false;
        };
        record.enabled = enabled;
        if !enabled && self.current == Some(node) {
            self.current = None;
        }
        true
    }

    /// Updates target visibility, clearing current focus when it becomes hidden.
    pub fn set_visible(&mut self, node: NodeId, visible: bool) -> bool {
        let Some(record) = self.records.get_mut(&node) else {
            return false;
        };
        record.visible = visible;
        if !visible && self.current == Some(node) {
            self.current = None;
        }
        true
    }

    /// Returns the registered target and its owning window for interaction routing.
    #[must_use]
    pub fn target(&self, node: NodeId) -> Option<&FocusTarget> {
        self.records.get(&node).map(|record| &record.target)
    }

    /// Clears keyboard focus without removing registered targets.
    pub fn clear_focus(&mut self) {
        self.current = None;
    }

    /// Focuses a registered target that is currently enabled.
    pub fn focus(&mut self, node: NodeId) -> Option<FocusTarget> {
        let record = self.records.get(&node)?;
        if !record.enabled || !record.visible {
            return None;
        }
        self.current = Some(node);
        Some(record.target.clone())
    }

    /// Returns the current target when it remains registered and enabled.
    #[must_use]
    pub fn current(&self) -> Option<&FocusTarget> {
        let node = self.current?;
        self.records
            .get(&node)
            .filter(|record| record.enabled && record.visible)
            .map(|record| &record.target)
    }

    /// Cycles through `TabStop` and `Roving` targets, constrained by an optional trap.
    pub fn tab(
        &mut self,
        direction: FocusDirection,
        trap: Option<&FocusTrap>,
    ) -> Option<FocusTarget> {
        let active_roving = self.active_roving_by_group();
        let mut candidates: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                record.enabled
                    && record.visible
                    && match record.policy {
                        FocusPolicy::TabStop => true,
                        FocusPolicy::ProgrammaticOnly => false,
                        FocusPolicy::Roving => record.group.as_ref().is_none_or(|group| {
                            active_roving.get(group) == Some(&record.target.live_node)
                        }),
                    }
                    && trap.is_none_or(|active| active.contains(&record.target))
            })
            .collect();
        candidates.sort_by_key(|record| (record.order, record.target.live_node.raw()));
        let next = self.next_index(&candidates, direction)?;
        let target = candidates.get(next)?.target.clone();
        self.current = Some(target.live_node);
        Some(target)
    }

    /// Moves focus within one roving group and wraps at either end.
    pub fn move_roving(
        &mut self,
        group: &FocusGroup,
        direction: FocusDirection,
    ) -> Option<FocusTarget> {
        let mut candidates: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                record.enabled
                    && record.visible
                    && record.policy == FocusPolicy::Roving
                    && record.group.as_ref() == Some(group)
            })
            .collect();
        candidates.sort_by_key(|record| (record.order, record.target.live_node.raw()));
        let next = self.next_index(&candidates, direction)?;
        let target = candidates.get(next)?.target.clone();
        self.current = Some(target.live_node);
        Some(target)
    }

    /// Saves the current focus target for a later overlay return.
    pub fn push_return_target(&mut self) -> bool {
        let Some(target) = self.current().cloned() else {
            return false;
        };
        self.return_stack.push(target);
        true
    }

    /// Resolves and focuses the most precise still-live return target in its owning window.
    pub fn restore_return_target(
        &mut self,
        window: WindowId,
        overlays: &OverlayStack,
    ) -> Option<FocusTarget> {
        let target = self.return_stack.pop()?;
        self.restore(&target, window, overlays)
    }

    /// Restores a visible target in `window` that is not occluded by the active modal trap.
    ///
    /// If the remembered node is unavailable, its nearest eligible canonical ancestor wins.
    /// When a modal trap blocks the entire return path, focus falls back inside that trap.
    pub fn restore(
        &mut self,
        saved: &FocusTarget,
        window: WindowId,
        overlays: &OverlayStack,
    ) -> Option<FocusTarget> {
        if saved.window != window {
            return None;
        }
        if let Some(record) = self.records.get(&saved.live_node)
            && record.target.window == window
            && record.enabled
            && record.visible
            && overlays.allows_hit_test(&record.target.canonical_path)
        {
            self.current = Some(saved.live_node);
            return Some(record.target.clone());
        }
        let mut path = saved.canonical_path.clone();
        loop {
            if let Some(node) = self.by_path.get(&path).copied()
                && self.records.get(&node).is_some_and(|record| {
                    record.target.window == window
                        && record.enabled
                        && record.visible
                        && overlays.allows_hit_test(&record.target.canonical_path)
                })
            {
                self.current = Some(node);
                return self.records.get(&node).map(|record| record.target.clone());
            }
            let Some(parent) = path.parent() else {
                break;
            };
            path = parent;
        }
        if overlays.focus_trap().is_some() {
            return self.restore_first_visible_in_trap(window, overlays);
        }
        self.current = None;
        None
    }

    /// Chooses the first stable registered focus target allowed by the active modal trap.
    fn restore_first_visible_in_trap(
        &mut self,
        window: WindowId,
        overlays: &OverlayStack,
    ) -> Option<FocusTarget> {
        let mut candidates: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                record.target.window == window
                    && record.enabled
                    && record.visible
                    && overlays.allows_hit_test(&record.target.canonical_path)
            })
            .collect();
        candidates.sort_by_key(|record| (record.order, record.target.live_node.raw()));
        let target = candidates.first()?.target.clone();
        self.current = Some(target.live_node);
        Some(target)
    }

    /// Selects one Tab entry for each roving group, preferring its currently focused member.
    fn active_roving_by_group(&self) -> HashMap<FocusGroup, NodeId> {
        let mut active = HashMap::new();
        if let Some(record) = self.current.and_then(|node| self.records.get(&node))
            && record.enabled
            && record.visible
            && record.policy == FocusPolicy::Roving
            && let Some(group) = &record.group
        {
            active.insert(group.clone(), record.target.live_node);
        }
        let mut ordered: Vec<_> = self
            .records
            .values()
            .filter(|record| {
                record.enabled
                    && record.visible
                    && record.policy == FocusPolicy::Roving
                    && record.group.is_some()
            })
            .collect();
        ordered.sort_by_key(|record| (record.order, record.target.live_node.raw()));
        for record in ordered {
            if let Some(group) = &record.group {
                active
                    .entry(group.clone())
                    .or_insert(record.target.live_node);
            }
        }
        active
    }

    /// Picks the next candidate relative to current focus, using edge wrap when needed.
    fn next_index(&self, candidates: &[&FocusRecord], direction: FocusDirection) -> Option<usize> {
        if candidates.is_empty() {
            return None;
        }
        let current_index = candidates
            .iter()
            .position(|record| Some(record.target.live_node) == self.current);
        Some(match (direction, current_index) {
            (FocusDirection::Forward, Some(index)) => (index + 1) % candidates.len(),
            (FocusDirection::Backward, Some(index)) => {
                (index + candidates.len() - 1) % candidates.len()
            }
            (FocusDirection::Forward, None) => 0,
            (FocusDirection::Backward, None) => candidates.len() - 1,
        })
    }
}
