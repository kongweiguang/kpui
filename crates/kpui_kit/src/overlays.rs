// @author kongweiguang
#![deny(unsafe_code)]

//! Menu, modal, notification, and command-palette shells over retained slots.

use kpui_base::{KeyContextFlags, MenuItemBase, OverlayKind, OverlayStack};
use kpui_kernel::SlotWriter;
use kpui_types::{NodeKey, StyleId};

/// Visual severity for a transient notification.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastKind {
    /// Informational progress or completion.
    #[default]
    Info,
    /// Successful operation feedback.
    Success,
    /// Recoverable warning feedback.
    Warning,
    /// Failed operation feedback.
    Error,
}

/// A compact notification message with an explicit lifetime budget.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    message: String,
    kind: ToastKind,
    duration_ms: u32,
    dismissible: bool,
}

impl Toast {
    /// Creates an informational toast that remains until dismissed.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: ToastKind::Info,
            duration_ms: 0,
            dismissible: true,
        }
    }

    /// Sets visual severity.
    #[must_use]
    pub const fn with_kind(mut self, kind: ToastKind) -> Self {
        self.kind = kind;
        self
    }

    /// Sets an optional auto-dismiss duration in milliseconds.
    #[must_use]
    pub const fn with_duration_ms(mut self, duration_ms: u32) -> Self {
        self.duration_ms = duration_ms;
        self
    }

    /// Sets whether user dismissal is available.
    #[must_use]
    pub const fn with_dismissible(mut self, dismissible: bool) -> Self {
        self.dismissible = dismissible;
        self
    }

    /// Returns notification content.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns notification severity.
    #[must_use]
    pub const fn kind(&self) -> ToastKind {
        self.kind
    }

    /// Returns auto-dismiss duration, where zero means persistent.
    #[must_use]
    pub const fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    /// Returns whether user dismissal is enabled.
    #[must_use]
    pub const fn is_dismissible(&self) -> bool {
        self.dismissible
    }

    /// Emits the message as one styled retained text slot.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.text_styled(key, style, &self.message);
    }
}

/// Open menu with one stable active index and unstyled menu-item behavior records.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct Menu {
    items: Vec<String>,
    behaviors: Vec<MenuItemBase>,
    selected: Option<usize>,
    open: bool,
}

impl Menu {
    /// Creates a closed menu from owned item labels.
    #[must_use]
    pub fn new(items: Vec<String>) -> Self {
        let behaviors = items.iter().map(|_| MenuItemBase::new()).collect();
        Self {
            items,
            behaviors,
            selected: None,
            open: false,
        }
    }

    /// Sets visibility without changing the current selection.
    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    /// Returns whether the menu is visible.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Returns the active item index.
    #[must_use]
    pub const fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// Selects an existing item while the menu is open.
    pub fn select(&mut self, index: usize) -> bool {
        if !self.open || index >= self.items.len() {
            return false;
        }
        for (item_index, behavior) in self.behaviors.iter_mut().enumerate() {
            behavior.set_checkable(true);
            behavior.set_checked(item_index == index);
        }
        self.selected = Some(index);
        true
    }

    /// Advances the active row with wraparound and returns its new index.
    pub fn move_selection(&mut self, delta: isize) -> Option<usize> {
        if !self.open || self.items.is_empty() {
            return None;
        }
        let current = self.selected.unwrap_or(0) as isize;
        let count = self.items.len() as isize;
        let step = delta.rem_euclid(count);
        let next = if step >= count - current {
            step - (count - current)
        } else {
            current + step
        };
        self.select(next as usize).then_some(next as usize)
    }

    /// Emits every menu item as a styled text child when the menu is open.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        if !self.open {
            return;
        }
        writer.begin_container(key, style);
        for (index, item) in self.items.iter().enumerate() {
            writer.text_styled(key.child(index as u64 + 1), style, item);
        }
        writer.end();
    }
}

/// Modal content frame that keeps visibility and title in the owning application state.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModalShell {
    title: String,
    body: String,
    open: bool,
}

impl ModalShell {
    /// Creates a closed modal shell with a title and body text.
    #[must_use]
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            open: false,
        }
    }

    /// Opens the visual shell.
    pub fn open(&mut self) {
        self.open = true;
    }

    /// Closes the visual shell.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Returns whether the modal content is visible.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Returns the modal title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Emits title and body as styled children while visible.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        if !self.open {
            return;
        }
        writer.begin_container(key, style);
        writer.text_styled(key.child(1), style, &self.title);
        writer.text_styled(key.child(2), style, &self.body);
        writer.end();
    }
}

/// Searchable command palette with a private context-menu overlay stack.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct CommandPaletteShell {
    query: String,
    results: Vec<String>,
    selected: Option<usize>,
    open: bool,
    overlays: OverlayStack,
}

impl CommandPaletteShell {
    /// Creates a closed command palette with no query or result rows.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens the palette and registers its dismissible overlay exactly once.
    pub fn open(&mut self) {
        if !self.open {
            let _ = self.overlays.push(OverlayKind::ContextMenu, None);
            self.open = true;
        }
    }

    /// Closes the palette and removes its private overlay entry.
    pub fn close(&mut self) {
        if self.open {
            let _ = self.overlays.handle_escape(KeyContextFlags::GLOBAL);
            self.open = false;
        }
    }

    /// Returns whether the palette is visible.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        self.open
    }

    /// Sets the current command query.
    pub fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        self.selected = None;
    }

    /// Replaces result labels and clears a selection outside the new range.
    pub fn set_results(&mut self, results: Vec<String>) {
        self.results = results;
        if self
            .selected
            .is_some_and(|index| index >= self.results.len())
        {
            self.selected = None;
        }
    }

    /// Returns the current command query.
    #[must_use]
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Returns the currently selected result label.
    #[must_use]
    pub fn selected_result(&self) -> Option<&str> {
        self.selected
            .and_then(|index| self.results.get(index))
            .map(String::as_str)
    }

    /// Moves selection to a valid result and returns that label.
    pub fn select(&mut self, index: usize) -> Option<&str> {
        if index >= self.results.len() {
            return None;
        }
        self.selected = Some(index);
        self.selected_result()
    }

    /// Emits the query and result rows through flat styled slots when open.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        if !self.open {
            return;
        }
        writer.begin_container(key, style);
        writer.text_styled(key.child(1), style, &self.query);
        for (index, result) in self.results.iter().enumerate() {
            writer.text_styled(key.child(index as u64 + 2), style, result);
        }
        writer.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercises modulo-first wrapping so extreme signed navigation steps cannot overflow.
    #[test]
    fn menu_selection_wraps_for_extreme_deltas() {
        let mut menu = Menu::new(vec!["Open".to_owned(), "Close".to_owned()]);
        menu.set_open(true);
        assert!(menu.select(1));
        assert_eq!(menu.move_selection(isize::MAX), Some(0));
        assert_eq!(menu.move_selection(isize::MIN), Some(0));
    }

    /// Checks selection and modal visibility changes while all shells emit valid flat slots.
    #[test]
    fn menu_modal_and_command_palette_emit_and_interact() {
        let style = StyleId::DEFAULT;
        let mut writer = SlotWriter::new();
        let mut menu = Menu::new(vec!["Open".to_owned(), "Close".to_owned()]);
        menu.set_open(true);
        assert!(menu.select(1));
        assert_eq!(menu.move_selection(1), Some(0));
        menu.emit(&mut writer, NodeKey::from_str("kit/menu"), style);
        let mut modal = ModalShell::new("Confirm", "Delete the selected file?");
        modal.open();
        modal.emit(&mut writer, NodeKey::from_str("kit/modal"), style);
        let mut palette = CommandPaletteShell::new();
        palette.open();
        palette.set_query("open");
        palette.set_results(vec!["Open File".to_owned()]);
        assert_eq!(palette.select(0), Some("Open File"));
        palette.emit(&mut writer, NodeKey::from_str("kit/palette"), style);
        palette.close();
        assert!(!palette.is_open());
        assert!(writer.finish().is_ok());
    }
}
