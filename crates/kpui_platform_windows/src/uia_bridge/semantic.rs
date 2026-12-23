// @author kongweiguang

//! Immutable platform-owned UI Automation semantic snapshots and safe string projection.

use super::tree::UiaSemanticTreeBuilder;
use kpui_types::{DevicePx, NodeId, PopupId, Rect};
use std::collections::HashMap;
use std::ops::{BitOr, BitOrAssign};
use std::sync::Arc;

/// UI Automation roles supported by the native Windows provider.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UiaRole {
    Window,
    Region,
    Toolbar,
    Button,
    ToggleButton,
    CheckBox,
    TextBox,
    Menu,
    MenuItem,
    List,
    ListItem,
    Tab,
    TabItem,
    Dialog,
    Tooltip,
    Custom,
}

/// Compact semantic state flags shared by the native provider and safe tests.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct UiaFlags(u16);

impl UiaFlags {
    pub const FOCUSABLE: Self = Self(1 << 0);
    pub const ENABLED: Self = Self(1 << 1);
    pub const SENSITIVE: Self = Self(1 << 2);
    pub const OFFSCREEN: Self = Self(1 << 3);
    pub const EXPANDED: Self = Self(1 << 4);
    pub const CHECKED: Self = Self(1 << 5);

    /// Returns an empty flag set for nodes without any optional state.
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    /// Reports whether all bits in `other` are set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl BitOr for UiaFlags {
    type Output = Self;

    /// Combines independent semantic state flags.
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for UiaFlags {
    /// Adds semantic state flags without exposing the backing bits.
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// Platform-owned immutable semantic data for one retained UI element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UiaSemanticNode {
    pub(super) node_id: NodeId,
    pub(super) role: UiaRole,
    pub(super) name: String,
    pub(super) value: Option<String>,
    pub(super) bounds: Rect<DevicePx>,
    pub(super) flags: UiaFlags,
    pub(super) parent: Option<NodeId>,
    pub(super) children: Vec<NodeId>,
    pub(super) popup_id: Option<PopupId>,
}

impl UiaSemanticNode {
    /// Creates a node with empty optional value, flags, ancestry, and popup identity.
    #[must_use]
    pub fn new(
        node_id: NodeId,
        role: UiaRole,
        name: impl Into<String>,
        bounds: Rect<DevicePx>,
    ) -> Self {
        Self {
            node_id,
            role,
            name: name.into(),
            value: None,
            bounds,
            flags: UiaFlags::empty(),
            parent: None,
            children: Vec::new(),
            popup_id: None,
        }
    }

    /// Replaces the optional value while keeping sensitive data private at read time.
    #[must_use]
    pub fn with_value(mut self, value: Option<String>) -> Self {
        self.value = value;
        self
    }

    /// Replaces the semantic state flags.
    #[must_use]
    pub const fn with_flags(mut self, flags: UiaFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Sets the parent handle; tree construction validates the matching child edge.
    #[must_use]
    pub fn with_parent(mut self, parent: Option<NodeId>) -> Self {
        self.parent = parent;
        self
    }

    /// Sets child handles; tree construction validates identity and parent symmetry.
    #[must_use]
    pub fn with_children(mut self, children: Vec<NodeId>) -> Self {
        self.children = children;
        self
    }

    /// Associates this node with a native popup surface.
    #[must_use]
    pub const fn with_popup_id(mut self, popup_id: Option<PopupId>) -> Self {
        self.popup_id = popup_id;
        self
    }

    /// Returns the generational logical node identifier.
    #[must_use]
    pub const fn node_id(&self) -> NodeId {
        self.node_id
    }

    /// Returns the control role exposed as UIA `ControlType`.
    #[must_use]
    pub const fn role(&self) -> UiaRole {
        self.role
    }

    /// Returns the redacted-safe accessible name.
    #[must_use]
    pub fn name(&self) -> &str {
        if self.flags.contains(UiaFlags::SENSITIVE) {
            REDACTED_VALUE
        } else {
            &self.name
        }
    }

    /// Returns the redacted-safe UIA value, if the node has one.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        if self.flags.contains(UiaFlags::SENSITIVE) {
            Some(REDACTED_VALUE)
        } else {
            self.value.as_deref()
        }
    }

    /// Returns the physical screen rectangle used by UIA hit testing.
    #[must_use]
    pub const fn bounds(&self) -> Rect<DevicePx> {
        self.bounds
    }

    /// Returns the current semantic state flags.
    #[must_use]
    pub const fn flags(&self) -> UiaFlags {
        self.flags
    }

    /// Returns the parent node handle, if one exists.
    #[must_use]
    pub const fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Returns child node handles in visual stacking order.
    #[must_use]
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// Returns the owning popup ID for beyond-window popup elements.
    #[must_use]
    pub const fn popup_id(&self) -> Option<PopupId> {
        self.popup_id
    }
}

/// Stable redaction text used for every UIA string property of a sensitive node.
pub const REDACTED_VALUE: &str = "[REDACTED]";

/// Structural errors rejected before a semantic snapshot becomes visible to COM.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiaTreeError {
    UndefinedNodeId,
    DuplicateNodeId,
    RootMissing,
    InvalidBounds,
    MissingParent,
    ParentMismatch,
    DuplicateChild,
    UnreachableNode,
    PopupMissing,
    PopupRootMismatch,
    PopupAnchorMissing,
    PopupAlreadyAttached,
    PopupBoundsOverflow,
}

/// Immutable validated semantic snapshot queried by all providers for one window.
#[derive(Clone, Debug)]
pub struct UiaSemanticTree {
    pub(super) root: NodeId,
    pub(super) nodes: HashMap<NodeId, UiaSemanticNode>,
}

impl UiaSemanticTree {
    /// Returns the root handle of this validated snapshot.
    #[must_use]
    pub const fn root(&self) -> NodeId {
        self.root
    }

    /// Looks up one node without exposing mutable snapshot storage.
    #[must_use]
    pub fn node(&self, node_id: NodeId) -> Option<&UiaSemanticNode> {
        self.nodes.get(&node_id)
    }

    /// Returns a new immutable snapshot with one detached popup attached to an anchor.
    pub fn attach_popup_subtree(
        &self,
        popup: &Self,
        popup_id: PopupId,
        anchor_node: NodeId,
        popup_bounds: Rect<DevicePx>,
    ) -> Result<Arc<Self>, UiaTreeError> {
        let mut builder = UiaSemanticTreeBuilder {
            root: self.root,
            nodes: self.nodes.clone(),
        };
        for node in popup.nodes.values().cloned() {
            builder.insert(node)?;
        }
        builder.attach_popup_subtree(popup_id, anchor_node, popup_bounds)?;
        builder.build()
    }

    /// Finds the deepest live semantic element at a physical desktop coordinate.
    #[must_use]
    pub fn hit_test_screen_point(&self, x: f64, y: f64) -> Option<NodeId> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let mut pending = vec![(self.root, 0_usize)];
        let mut best: Option<(NodeId, usize, i64)> = None;
        while let Some((node_id, depth)) = pending.pop() {
            let Some(node) = self.nodes.get(&node_id) else {
                continue;
            };
            if contains(node.bounds, x, y) {
                let area =
                    i64::from(node.bounds.size.width.0) * i64::from(node.bounds.size.height.0);
                if best.is_none_or(|(_, best_depth, best_area)| {
                    depth > best_depth || (depth == best_depth && area < best_area)
                }) {
                    best = Some((node_id, depth, area));
                }
            }
            for child in &node.children {
                pending.push((*child, depth.saturating_add(1)));
            }
        }
        best.map(|(node_id, _, _)| node_id)
    }

    /// Retains the earlier name for callers that already use element-oriented hit testing.
    #[must_use]
    pub fn element_from_point(&self, x: f64, y: f64) -> Option<NodeId> {
        self.hit_test_screen_point(x, y)
    }
}

/// Checks half-open physical screen bounds without overflowing `i32` edge arithmetic.
fn contains(bounds: Rect<DevicePx>, x: f64, y: f64) -> bool {
    let left = i64::from(bounds.origin.x.0);
    let top = i64::from(bounds.origin.y.0);
    let right = left + i64::from(bounds.size.width.0);
    let bottom = top + i64::from(bounds.size.height.0);
    x >= left as f64 && x < right as f64 && y >= top as f64 && y < bottom as f64
}
