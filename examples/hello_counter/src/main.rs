// @author kongweiguang

//! KPUI 最小单态化状态与窗口配置示例（零 `'a` 生命周期、零嵌套泛型）。

use kpui::prelude::*;

const KEY_ROOT: NodeKey = NodeKey::from_str("counter/root");

fn main() {
    let config = WindowConfig::new("KPUI Counter", Size::new(Px(640.0), Px(400.0)))
        .with_resizable(true)
        .with_custom_titlebar(true);
    let root_slot = Slot::new(KEY_ROOT, SlotKind::Container, StyleId(0));

    println!(
        "KPUI initialized: title='{}', slot_size={}B, key={:#x}",
        config.title(),
        size_of_val(&root_slot),
        root_slot.key.0
    );
}
