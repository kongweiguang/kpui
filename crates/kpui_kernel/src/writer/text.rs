// @author kongweiguang

//! Default, styled, and formatted text emission into scope-owned bounded payload storage.

use super::SlotWriter;
use crate::slot::{Slot, SlotKind};
use core::fmt;
use kpui_types::{NodeKey, SourceSite, StyleId};

impl SlotWriter {
    /// Emits text using the default style.
    #[track_caller]
    pub fn text(&mut self, key: NodeKey, text: &str) {
        self.emit_text(key, StyleId::DEFAULT, text, SourceSite::capture());
    }

    /// Emits text using the requested style.
    #[track_caller]
    pub fn text_styled(&mut self, key: NodeKey, style: StyleId, text: &str) {
        self.emit_text(key, style, text, SourceSite::capture());
    }

    /// Compatibility spelling for styled text.
    #[track_caller]
    pub fn styled_text(&mut self, key: NodeKey, style: StyleId, text: &str) {
        self.text_styled(key, style, text);
    }

    /// Streams formatted text using the default style and bounded payload storage.
    #[track_caller]
    pub fn text_fmt(&mut self, key: NodeKey, args: fmt::Arguments<'_>) {
        self.emit_fmt(key, StyleId::DEFAULT, args, SourceSite::capture());
    }

    /// Streams formatted text using the requested style and bounded payload storage.
    #[track_caller]
    pub fn text_fmt_styled(&mut self, key: NodeKey, style: StyleId, args: fmt::Arguments<'_>) {
        self.emit_fmt(key, style, args, SourceSite::capture());
    }

    /// Emits a static descriptor without copying its string bytes.
    #[track_caller]
    pub fn text_static(&mut self, key: NodeKey, style: StyleId, text: &'static str) {
        if self.sticky_error.is_some() {
            return;
        }
        let slot_index = self.slots.len() as u32;
        match self.payloads.push_static(slot_index, text) {
            Ok(index) => {
                let mut slot = Slot::new(key, SlotKind::Text, style);
                slot.payload = index;
                let _ = self.push_slot_checked(slot, SourceSite::capture());
            }
            Err(error) => self.sticky_error = Some(error),
        }
    }

    /// Appends text bytes before linking their slot, preserving payload indexes on success.
    fn emit_text(&mut self, key: NodeKey, style: StyleId, text: &str, site: SourceSite) {
        if self.sticky_error.is_some() {
            return;
        }
        match self.payloads.push_str(text, site) {
            Ok(payload) => {
                let mut slot = Slot::new(key, SlotKind::Text, style);
                slot.payload = payload;
                let _ = self.push_slot_checked(slot, site);
            }
            Err(error) => self.sticky_error = Some(error),
        }
    }

    /// Streams formatted text directly through the scope payload's byte cap.
    fn emit_fmt(
        &mut self,
        key: NodeKey,
        style: StyleId,
        args: fmt::Arguments<'_>,
        site: SourceSite,
    ) {
        if self.sticky_error.is_some() {
            return;
        }
        match self.payloads.push_fmt(args, site) {
            Ok(payload) => {
                let mut slot = Slot::new(key, SlotKind::Text, style);
                slot.payload = payload;
                let _ = self.push_slot_checked(slot, site);
            }
            Err(error) => self.sticky_error = Some(error),
        }
    }
}
