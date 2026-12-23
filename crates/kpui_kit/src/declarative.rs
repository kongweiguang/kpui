// @author kongweiguang

//! Thin declarative `SlotWriter` extensions with caller-site diagnostics.

use kpui_kernel::{BoundAction, SlotWriter};
use kpui_types::{NodeKey, StyleId};

/// Ergonomic helpers that preserve the kernel writer's slot and payload contracts.
pub trait SlotWriterExt {
    /// Emits a vertical container and closes it after the body returns.
    #[track_caller]
    fn column(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self));

    /// Emits a horizontal stack container and closes it after the body returns.
    #[track_caller]
    fn hstack(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self));

    /// Emits one styled text leaf.
    #[track_caller]
    fn label(&mut self, key: NodeKey, style: StyleId, text: &str);

    /// Emits a container and label, then binds the action to the container slot.
    #[track_caller]
    fn button(&mut self, key: NodeKey, style: StyleId, label: &str, action: BoundAction);
}

impl SlotWriterExt for SlotWriter {
    #[track_caller]
    fn column(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.container(key, style, body);
    }

    #[track_caller]
    fn hstack(&mut self, key: NodeKey, style: StyleId, body: impl FnOnce(&mut Self)) {
        self.container(key, style, body);
    }

    #[track_caller]
    fn label(&mut self, key: NodeKey, style: StyleId, text: &str) {
        self.text_styled(key, style, text);
    }

    #[track_caller]
    fn button(&mut self, key: NodeKey, style: StyleId, label: &str, action: BoundAction) {
        self.container(key, style, |writer| {
            writer.text_styled(key.child(1), style, label);
        });
        self.on_click(action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_kernel::{ReduceError, Reducer, Registry, ValueState};
    use kpui_types::{NodeKey, RowKey, StyleId};

    /// Keeps the declarative surface thin while checking emitted hierarchy and action ownership.
    #[test]
    fn builders_emit_container_text_and_bound_action_slots() {
        let mut registry = Registry::new();
        let domain = registry
            .domain(
                ValueState(0_u64),
                reduce_value as Reducer<ValueState<u64>, u64>,
            )
            .unwrap();
        let route = registry.route(domain.mailbox(), decode_value).unwrap();
        let mut writer = SlotWriter::for_registry(registry.registry_id());
        writer.column(NodeKey::from_str("pd10/column"), StyleId::DEFAULT, |ui| {
            ui.hstack(NodeKey::from_str("pd10/hstack"), StyleId::DEFAULT, |ui| {
                ui.label(NodeKey::from_str("pd10/label"), StyleId::DEFAULT, "ready");
                ui.row(RowKey::new(77).unwrap(), StyleId::DEFAULT, |ui| {
                    ui.label(NodeKey::from_str("pd10/row-label"), StyleId::DEFAULT, "row");
                });
            });
            ui.button(
                NodeKey::from_str("pd10/button"),
                StyleId::DEFAULT,
                "save",
                route.bind(5_u64),
            );
        });
        let staged = writer.finish().unwrap();
        assert_eq!(staged.slots().len(), 7);
        assert_eq!(staged.action_count(), 1);
        assert_eq!(
            staged.slots()[0].kind,
            kpui_kernel::slot::SlotKind::Container as u16
        );
        assert_eq!(
            staged.slots()[2].kind,
            kpui_kernel::slot::SlotKind::Text as u16
        );
        assert_ne!(
            staged.slots()[3].flags & kpui_kernel::slot::SlotFlags::ROW_KEYED,
            0
        );
    }

    /// Decodes the built-in integer route payload for the builder test.
    fn decode_value(value: u64) -> u64 {
        value
    }

    /// Accepts the route action without mutating state during this slot-only test.
    fn reduce_value(
        _state: &mut ValueState<u64>,
        _message: u64,
        _tx: &mut kpui_kernel::Tx,
    ) -> Result<(), ReduceError> {
        Ok(())
    }
}
