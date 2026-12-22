// @author kongweiguang

//! Immutable semantic node snapshots with sensitive values removed at construction.

use kpui_types::{NodeId, Px, Rect, Revision};

/// Semantic sensitivity flags retained independently from visible labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SemanticFlags(u16);

impl SemanticFlags {
    /// No special redaction or semantic behavior.
    pub const NONE: Self = Self(0);
    /// Text and value must be redacted before a snapshot is retained or serialized.
    pub const SENSITIVE: Self = Self(1 << 0);

    /// Returns whether all requested flags are present.
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }

    /// Returns a copy with one flag set or cleared.
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }
}

/// Stable semantic role name for compact dumps.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemanticRole {
    /// Generic node.
    #[default]
    Generic,
    /// Region or group.
    Region,
    /// Toolbar.
    Toolbar,
    /// Button.
    Button,
    /// Text label.
    Text,
    /// Text input.
    Textbox,
    /// Password input, always redacted.
    Password,
    /// Hyperlink.
    Link,
    /// Decorative node.
    Decoration,
}

impl SemanticRole {
    /// Returns the stable one-word role label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generic => "generic",
            Self::Region => "region",
            Self::Toolbar => "toolbar",
            Self::Button => "button",
            Self::Text => "text",
            Self::Textbox => "textbox",
            Self::Password => "password",
            Self::Link => "link",
            Self::Decoration => "decoration",
        }
    }
}

/// Persistent semantic node identity and user-facing attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticNode {
    id: NodeId,
    parent: NodeId,
    index: u32,
    role: SemanticRole,
    path: String,
    rect: Rect<Px>,
    label: Option<String>,
    text: Option<String>,
    value: Option<String>,
    flags: SemanticFlags,
    focused: bool,
    enabled: bool,
}

impl SemanticNode {
    /// Creates a semantic record with stable identity, path, and geometry.
    #[must_use]
    pub fn new(
        id: NodeId,
        parent: NodeId,
        index: u32,
        role: SemanticRole,
        path: impl Into<String>,
        rect: Rect<Px>,
    ) -> Self {
        Self {
            id,
            parent,
            index,
            role,
            path: path.into(),
            rect,
            label: None,
            text: None,
            value: None,
            flags: SemanticFlags::NONE,
            focused: false,
            enabled: true,
        }
    }

    /// Sets a computed accessible label.
    #[must_use]
    pub fn with_label(mut self, value: impl Into<String>) -> Self {
        self.label = Some(value.into());
        self
    }

    /// Sets readable descendant text.
    #[must_use]
    pub fn with_text(mut self, value: impl Into<String>) -> Self {
        self.text = Some(value.into());
        self
    }

    /// Sets the current control value.
    #[must_use]
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// Sets semantic sensitivity flags.
    #[must_use]
    pub const fn with_flags(mut self, flags: SemanticFlags) -> Self {
        self.flags = flags;
        self
    }

    /// Sets whether the node currently owns keyboard focus.
    #[must_use]
    pub const fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Sets whether the node can receive user interaction.
    #[must_use]
    pub const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Returns persistent node identity.
    #[must_use]
    pub const fn id(&self) -> NodeId {
        self.id
    }

    /// Returns parent identity.
    #[must_use]
    pub const fn parent(&self) -> NodeId {
        self.parent
    }

    /// Returns sibling position.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Returns semantic role.
    #[must_use]
    pub const fn role(&self) -> SemanticRole {
        self.role
    }

    /// Returns user-facing path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns local accessibility label if present.
    #[must_use]
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// Returns readable text if present.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Returns current value if present.
    #[must_use]
    pub fn value(&self) -> Option<&str> {
        self.value.as_deref()
    }

    /// Returns the geometry snapshot.
    #[must_use]
    pub const fn rect(&self) -> Rect<Px> {
        self.rect
    }

    /// Returns whether the node is sensitive or has a password role.
    #[must_use]
    pub const fn is_sensitive(&self) -> bool {
        self.flags.contains(SemanticFlags::SENSITIVE) || matches!(self.role, SemanticRole::Password)
    }

    /// Returns a copy with text and value redacted when sensitivity requires it.
    pub(crate) fn redacted(mut self) -> Self {
        if self.is_sensitive() {
            if self.text.is_some() {
                self.text = Some("[REDACTED]".to_owned());
            }
            if self.value.is_some() {
                self.value = Some("[REDACTED]".to_owned());
            }
            if self.label.is_some() {
                self.label = Some("[REDACTED]".to_owned());
            }
        }
        self
    }
}

/// Revision-stamped semantic tree whose nodes are redacted before being stored.
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticSnapshot {
    revision: Revision,
    nodes: Vec<SemanticNode>,
}

impl SemanticSnapshot {
    /// Constructs a snapshot and removes sensitive fields before it can escape.
    #[must_use]
    pub fn new(revision: Revision, nodes: Vec<SemanticNode>) -> Self {
        let nodes = nodes.into_iter().map(SemanticNode::redacted).collect();
        Self { revision, nodes }
    }

    /// Returns the snapshot revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns redacted semantic nodes in source order.
    #[must_use]
    pub fn nodes(&self) -> &[SemanticNode] {
        &self.nodes
    }

    /// Encodes a deterministic single-line `@rev` semantic snapshot.
    #[must_use]
    pub fn to_compact_string(&self) -> String {
        let mut output = format!("@{}", self.revision.0);
        for node in &self.nodes {
            let _ = std::fmt::Write::write_fmt(
                &mut output,
                format_args!(
                    "\n#{} {} {:?} {},{},{},{}",
                    node.id.raw(),
                    node.role.as_str(),
                    node.path,
                    node.rect.origin.x.0,
                    node.rect.origin.y.0,
                    node.rect.size.width.0,
                    node.rect.size.height.0
                ),
            );
            if let Some(label) = &node.label {
                output.push_str(&format!(" label={label:?}"));
            }
            if let Some(text) = &node.text {
                output.push_str(&format!(" text={text:?}"));
            }
            if let Some(value) = &node.value {
                output.push_str(&format!(" value={value:?}"));
            }
            if node.focused {
                output.push_str(" focused");
            }
            if !node.enabled {
                output.push_str(" disabled");
            }
        }
        output
    }
}

#[cfg(test)]
mod tests {
    use super::{SemanticFlags, SemanticNode, SemanticRole, SemanticSnapshot};
    use kpui_types::{NodeId, Rect, Revision};

    /// Ensures sensitive values are removed before snapshots can be retained or diffed.
    #[test]
    fn snapshot_redacts_sensitive_and_password_fields_before_retention() {
        let flagged = SemanticNode::new(
            NodeId::from_raw((1_u64 << 32) | 1),
            NodeId::INVALID,
            0,
            SemanticRole::Textbox,
            "root/token",
            Rect::from_xywh(0.0, 0.0, 10.0, 10.0),
        )
        .with_label("credential")
        .with_text("secret text")
        .with_value("secret value")
        .with_flags(SemanticFlags::SENSITIVE);
        let password = SemanticNode::new(
            NodeId::from_raw((1_u64 << 32) | 2),
            NodeId::INVALID,
            1,
            SemanticRole::Password,
            "root/password",
            Rect::from_xywh(0.0, 12.0, 10.0, 10.0),
        )
        .with_text("password text")
        .with_value("password value");
        let snapshot = SemanticSnapshot::new(Revision(8), vec![flagged, password]);
        assert_eq!(snapshot.nodes()[0].text(), Some("[REDACTED]"));
        assert_eq!(snapshot.nodes()[0].value(), Some("[REDACTED]"));
        assert_eq!(snapshot.nodes()[0].label(), Some("[REDACTED]"));
        assert_eq!(snapshot.nodes()[1].value(), Some("[REDACTED]"));
        let dump = snapshot.to_compact_string();
        assert!(!dump.contains("secret") && !dump.contains("password value"));
        assert!(dump.contains("[REDACTED]"));
    }
}
