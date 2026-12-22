// @author kongweiguang

//! Minimal monomorphized KPUI state and window config example (zero `'a` lifetimes, zero nested generics).

#![allow(clippy::print_stdout, reason = "CLI / example entry point")]

use kpui::prelude::*;

const KEY_ROOT: NodeKey = NodeKey::from_str("counter/root");
const KEY_LABEL: NodeKey = NodeKey::from_str("counter/label");

fn main() {
    let config = WindowConfig::new("KPUI Counter", Size::new(Px(640.0), Px(400.0)))
        .with_resizable(true)
        .with_custom_titlebar(true);

    let mut ui = SlotWriter::new();
    ui.container(KEY_ROOT, StyleId::DEFAULT, |ui| {
        ui.text(KEY_LABEL, "Count: 0");
    });

    if let Ok(chunk) = ui.finish()
        && let Some(root_slot) = chunk.slots().first()
    {
        println!(
            "KPUI initialized: title='{}', slots={}, slot_size={}B, key={:#x}",
            config.title(),
            chunk.slots().len(),
            size_of_val(root_slot),
            root_slot.key.0
        );
    }
}
