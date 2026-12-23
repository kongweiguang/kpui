// @author kongweiguang

//! Generational UIA window state, immutable snapshot publication, and bounded invoke actions.

use super::semantic::UiaSemanticTree;
use kpui_types::{NodeId, WindowId};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

static GLOBAL_REGISTRY: OnceLock<UiaRegistry> = OnceLock::new();

#[cfg(windows)]
use super::com::ComProvider;

/// Fixed error outcomes for stale windows, snapshots, and bounded action delivery.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiaRegistryError {
    InvalidWindow,
    Disconnected,
    QueueFull,
}

/// Registry that owns window states but allocates native providers only for `WM_GETOBJECT`.
pub struct UiaRegistry {
    windows: Mutex<HashMap<WindowId, Arc<UiaWindowState>>>,
    invoke_capacity: usize,
}

impl Default for UiaRegistry {
    /// Uses a bounded 256-action per-window queue for unattended invoke bursts.
    fn default() -> Self {
        Self::with_invoke_capacity(256)
    }
}

impl fmt::Debug for UiaRegistry {
    /// Reports registry size without exposing mutable window or COM bookkeeping.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let windows = lock_recover(&self.windows);
        formatter
            .debug_struct("UiaRegistry")
            .field("live_windows", &windows.len())
            .field("invoke_capacity", &self.invoke_capacity)
            .finish()
    }
}

impl UiaRegistry {
    /// Returns the process-wide registry queried by the native `WM_GETOBJECT` route.
    #[must_use]
    pub fn global() -> &'static Self {
        GLOBAL_REGISTRY.get_or_init(Self::default)
    }

    /// Creates a registry with a finite per-window invoke action limit.
    #[must_use]
    pub fn with_invoke_capacity(invoke_capacity: usize) -> Self {
        Self {
            windows: Mutex::new(HashMap::new()),
            invoke_capacity,
        }
    }

    /// Publishes an immutable semantic tree for a defined generational window handle.
    pub fn publish_semantic_tree(
        &self,
        window: WindowId,
        tree: Arc<UiaSemanticTree>,
    ) -> Result<(), UiaRegistryError> {
        if !window.is_defined() {
            return Err(UiaRegistryError::InvalidWindow);
        }
        let state = self.get_or_create_state(window);
        state.publish(tree)
    }

    /// Removes a window state, disconnects active COM providers, and drops its snapshot.
    pub fn disconnect_window(&self, window: WindowId) -> bool {
        let state = lock_recover(&self.windows).remove(&window);
        if let Some(state) = state {
            state.disconnect();
            true
        } else {
            false
        }
    }

    /// Drains queued logical invoke actions for a live window.
    pub fn take_invoke_actions(&self, window: WindowId) -> Vec<(WindowId, NodeId)> {
        self.window_state(window)
            .map_or_else(Vec::new, |state| state.take_invoke_actions())
    }

    /// Returns a live window state for safe diagnostics and provider integration.
    #[must_use]
    pub fn window_state(&self, window: WindowId) -> Option<Arc<UiaWindowState>> {
        let windows = lock_recover(&self.windows);
        windows
            .get(&window)
            .filter(|state| state.matches(window))
            .cloned()
    }

    /// Returns the cumulative native provider allocation count for a window in unit tests.
    #[cfg(test)]
    pub(super) fn provider_allocation_count(&self, window: WindowId) -> usize {
        self.window_state(window)
            .map_or(0, |state| state.provider_allocations())
    }

    /// Lazily creates the root provider and forwards `WM_GETOBJECT` to the UIA runtime.
    #[cfg(windows)]
    pub fn on_wm_getobject(
        &self,
        window: WindowId,
        hwnd: isize,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        let Some(state) = self.window_state(window) else {
            return 0;
        };
        super::com::on_wm_getobject(&state, hwnd as _, wparam, lparam)
    }

    /// Returns or creates state for the exact packed generation, never for a recycled slot.
    fn get_or_create_state(&self, window: WindowId) -> Arc<UiaWindowState> {
        let mut windows = lock_recover(&self.windows);
        windows
            .entry(window)
            .or_insert_with(|| Arc::new(UiaWindowState::new(window, self.invoke_capacity)))
            .clone()
    }
}

/// Shared state referenced weakly by external COM providers after window destruction.
pub struct UiaWindowState {
    window: WindowId,
    generation: u32,
    disconnected: AtomicBool,
    contents: Mutex<WindowContents>,
    invoke_capacity: usize,
    #[cfg(windows)]
    providers: Mutex<Vec<Weak<ComProvider>>>,
    #[cfg(test)]
    provider_allocations: std::sync::atomic::AtomicUsize,
}

struct WindowContents {
    snapshot: Option<Arc<UiaSemanticTree>>,
    invoke_actions: VecDeque<(WindowId, NodeId)>,
}

impl fmt::Debug for UiaWindowState {
    /// Shows the generation and disconnection state without exposing semantic values.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UiaWindowState")
            .field("window", &self.window)
            .field("generation", &self.generation)
            .field("disconnected", &self.is_disconnected())
            .finish_non_exhaustive()
    }
}

impl UiaWindowState {
    /// Creates an empty state whose invoke queue is reserved to a fixed capacity.
    fn new(window: WindowId, invoke_capacity: usize) -> Self {
        Self {
            window,
            generation: window.generation(),
            disconnected: AtomicBool::new(false),
            contents: Mutex::new(WindowContents {
                snapshot: None,
                invoke_actions: VecDeque::with_capacity(invoke_capacity),
            }),
            invoke_capacity,
            #[cfg(windows)]
            providers: Mutex::new(Vec::new()),
            #[cfg(test)]
            provider_allocations: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Returns the packed generational window handle owned by this state.
    #[must_use]
    pub const fn window_id(&self) -> WindowId {
        self.window
    }

    /// Returns the generation captured when this state was created.
    #[must_use]
    pub const fn generation(&self) -> u32 {
        self.generation
    }

    /// Reports whether window destruction has made every provider call unavailable.
    #[must_use]
    pub fn is_disconnected(&self) -> bool {
        self.disconnected.load(Ordering::Acquire)
    }

    /// Returns the latest snapshot only while the exact window generation remains live.
    #[must_use]
    pub fn latest_snapshot(&self) -> Option<Arc<UiaSemanticTree>> {
        if self.is_disconnected() {
            return None;
        }
        let contents = lock_recover(&self.contents);
        if self.is_disconnected() {
            return None;
        }
        contents.snapshot.clone()
    }

    /// Confirms that a node remains present in the current generation's live snapshot.
    #[must_use]
    pub fn contains_node(&self, node_id: NodeId) -> bool {
        self.current_tree(node_id).is_some()
    }

    /// Publishes a replacement tree only while the window has not entered destruction.
    fn publish(&self, tree: Arc<UiaSemanticTree>) -> Result<(), UiaRegistryError> {
        let mut contents = lock_recover(&self.contents);
        if self.is_disconnected() || !self.matches(self.window) {
            return Err(UiaRegistryError::Disconnected);
        }
        contents.snapshot = Some(tree);
        Ok(())
    }

    /// Atomically checks liveness and appends one logical invoke action within the queue bound.
    pub(super) fn enqueue_invoke(&self, node_id: NodeId) -> Result<(), UiaRegistryError> {
        let mut contents = lock_recover(&self.contents);
        if self.is_disconnected()
            || !self.matches(self.window)
            || contents
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| snapshot.node(node_id).is_none())
        {
            return Err(UiaRegistryError::Disconnected);
        }
        if contents.invoke_actions.len() >= self.invoke_capacity {
            return Err(UiaRegistryError::QueueFull);
        }
        contents.invoke_actions.push_back((self.window, node_id));
        Ok(())
    }

    /// Takes queued invokes without running user code inside a native UIA callback.
    fn take_invoke_actions(&self) -> Vec<(WindowId, NodeId)> {
        lock_recover(&self.contents)
            .invoke_actions
            .drain(..)
            .collect()
    }

    /// Disconnects providers before dropping the last retained semantic snapshot reference.
    fn disconnect(&self) {
        if self.disconnected.swap(true, Ordering::AcqRel) {
            return;
        }
        #[cfg(windows)]
        super::com::disconnect_providers(self);
        let mut contents = lock_recover(&self.contents);
        contents.snapshot = None;
        contents.invoke_actions.clear();
    }

    /// Captures the latest tree only when both the node and its generation are still valid.
    pub(super) fn current_tree(&self, node_id: NodeId) -> Option<Arc<UiaSemanticTree>> {
        if self.is_disconnected() || !self.matches(self.window) {
            return None;
        }
        let contents = lock_recover(&self.contents);
        let tree = contents.snapshot.as_ref()?;
        if self.is_disconnected() || tree.node(node_id).is_none() {
            return None;
        }
        Some(Arc::clone(tree))
    }

    /// Confirms that a provider's packed handle still identifies this exact generation.
    pub(super) fn matches(&self, window: WindowId) -> bool {
        self.window == window && self.generation == window.generation() && window.is_defined()
    }

    /// Records a native COM object only after lazy provider construction has begun.
    #[cfg(windows)]
    pub(super) fn track_provider(&self, provider: Weak<ComProvider>) {
        lock_recover(&self.providers).push(provider);
    }

    /// Returns active providers while pruning objects whose COM reference count reached zero.
    #[cfg(windows)]
    pub(super) fn take_active_providers(&self) -> Vec<Arc<ComProvider>> {
        let mut providers = lock_recover(&self.providers);
        let active: Vec<Arc<ComProvider>> = providers.iter().filter_map(Weak::upgrade).collect();
        providers.clear();
        active
    }

    /// Increments test accounting at the exact point a COM provider object is allocated.
    #[cfg(test)]
    pub(super) fn record_provider_allocation(&self) {
        self.provider_allocations.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns test-only provider allocation accounting without changing lazy runtime behavior.
    #[cfg(test)]
    fn provider_allocations(&self) -> usize {
        self.provider_allocations.load(Ordering::Relaxed)
    }
}

/// Recovers poisoned bookkeeping locks because callbacks only mutate bounded internal values.
pub(super) fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
