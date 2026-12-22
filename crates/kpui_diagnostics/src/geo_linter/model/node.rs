// @author kongweiguang

//! Builder methods for one borrowed full-linter node record.

use super::{FocusBehavior, ScrollAxes, SemanticRole, TextBounds, TextOverflow, Visibility};
use kpui_types::{Affine2D, Edges, LocalNodeKey, NodeId, Px, Rect, SourceSite};

/// One borrowed node record supplied to a full-linter pass.
#[derive(Clone, Copy, Debug)]
pub struct LintNode<'a> {
    pub(crate) id: NodeId,
    pub(crate) parent: NodeId,
    pub(crate) local_key: LocalNodeKey,
    pub(crate) site: SourceSite,
    pub(crate) rect: Rect<Px>,
    pub(crate) transform: Affine2D,
    pub(crate) clip: Option<Rect<Px>>,
    pub(crate) role: SemanticRole,
    pub(crate) actionable: bool,
    pub(crate) visible: bool,
    pub(crate) disabled: bool,
    pub(crate) overscan: bool,
    pub(crate) modal_blocked: bool,
    pub(crate) plane: i32,
    pub(crate) hit_priority: i16,
    pub(crate) hit_slop: Edges<Px>,
    pub(crate) inline_link: bool,
    pub(crate) scroll_x: bool,
    pub(crate) scroll_y: bool,
    pub(crate) intentional_clip: bool,
    pub(crate) overlay: bool,
    pub(crate) text_bounds: Option<TextBounds>,
    pub(crate) text_overflow: TextOverflow,
    pub(crate) accessible_label: Option<&'a str>,
    pub(crate) text_content: Option<&'a str>,
    pub(crate) labelled_by: Option<NodeId>,
    pub(crate) focus: FocusBehavior,
}

impl<'a> LintNode<'a> {
    /// Creates a visible, non-interactive node with identity and local geometry.
    #[must_use]
    pub const fn new(
        id: NodeId,
        parent: NodeId,
        local_key: LocalNodeKey,
        rect: Rect<Px>,
        site: SourceSite,
    ) -> Self {
        Self {
            id,
            parent,
            local_key,
            site,
            rect,
            transform: Affine2D::IDENTITY,
            clip: None,
            role: SemanticRole::Generic,
            actionable: false,
            visible: true,
            disabled: false,
            overscan: false,
            modal_blocked: false,
            plane: 0,
            hit_priority: 0,
            hit_slop: Edges::all(Px(0.0)),
            inline_link: false,
            scroll_x: false,
            scroll_y: false,
            intentional_clip: false,
            overlay: false,
            text_bounds: None,
            text_overflow: TextOverflow::Clip,
            accessible_label: None,
            text_content: None,
            labelled_by: None,
            focus: FocusBehavior::None,
        }
    }

    /// Adds a clickable or otherwise actionable hit target.
    #[must_use]
    pub const fn actionable(mut self, enabled: bool) -> Self {
        self.actionable = enabled;
        self
    }

    /// Sets the complete world transform used for projection and hit geometry.
    #[must_use]
    pub const fn with_transform(mut self, transform: Affine2D) -> Self {
        self.transform = transform;
        self
    }

    /// Sets the clip rectangle applied to this node and its descendants.
    #[must_use]
    pub const fn with_clip(mut self, clip: Rect<Px>) -> Self {
        self.clip = Some(clip);
        self
    }

    /// Sets scrolling exemptions for a container's children.
    #[must_use]
    pub const fn scrollable(mut self, axes: ScrollAxes) -> Self {
        self.scroll_x = axes.horizontal();
        self.scroll_y = axes.vertical();
        self
    }

    /// Marks overflow as an intentional clipping boundary.
    #[must_use]
    pub const fn intentional_clip(mut self, value: bool) -> Self {
        self.intentional_clip = value;
        self
    }

    /// Marks a node as an overlay outside normal parent overflow checks.
    #[must_use]
    pub const fn overlay(mut self, value: bool) -> Self {
        self.overlay = value;
        self
    }

    /// Sets semantic role and action state together.
    #[must_use]
    pub const fn with_role(mut self, role: SemanticRole) -> Self {
        self.role = role;
        self
    }

    /// Sets paint plane and hit priority; unequal priorities are explicit overlap arbitration.
    #[must_use]
    pub const fn with_hit_routing(mut self, plane: i32, priority: i16) -> Self {
        self.plane = plane;
        self.hit_priority = priority;
        self
    }

    /// Sets additive hit slop before ancestor clipping.
    #[must_use]
    pub const fn with_hit_slop(mut self, slop: Edges<Px>) -> Self {
        self.hit_slop = slop;
        self
    }

    /// Sets whether the node is exposed to hit testing and accessibility.
    #[must_use]
    pub const fn with_visibility(mut self, visibility: Visibility) -> Self {
        self.visible = matches!(visibility, Visibility::Visible);
        self
    }

    /// Sets whether the node is disabled for interaction checks.
    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Marks a virtualized overscan node that is mounted outside the active viewport.
    #[must_use]
    pub const fn overscan(mut self, value: bool) -> Self {
        self.overscan = value;
        self
    }

    /// Marks a control blocked by the active modal layer.
    #[must_use]
    pub const fn modal_blocked(mut self, value: bool) -> Self {
        self.modal_blocked = value;
        self
    }

    /// Adds local text advance and ink bounds plus the declared overflow behavior.
    #[must_use]
    pub const fn with_text(mut self, bounds: TextBounds, overflow: TextOverflow) -> Self {
        self.text_bounds = Some(bounds);
        self.text_overflow = overflow;
        self
    }

    /// Adds explicit label, readable text, and an optional label reference.
    #[must_use]
    pub const fn with_accessibility(
        mut self,
        label: Option<&'a str>,
        text: Option<&'a str>,
        labelled_by: Option<NodeId>,
    ) -> Self {
        self.accessible_label = label;
        self.text_content = text;
        self.labelled_by = labelled_by;
        self
    }

    /// Sets keyboard focus behavior.
    #[must_use]
    pub const fn with_focus(mut self, behavior: FocusBehavior) -> Self {
        self.focus = behavior;
        self
    }

    /// Marks this target as an inline link for minimum-size exemption.
    #[must_use]
    pub const fn inline_link(mut self, value: bool) -> Self {
        self.inline_link = value;
        self
    }
}
