//! 节点 id 生成的单元测试。

use crate::ids::fnv1a_hex;
use melody_plugin_sdk::TransitionKind;

/// 中文路径不能直接进 `Transition.key`：必须经过 FNV-1a 变成 ASCII。
#[test]
fn chinese_paths_produce_ascii_transition_keys() {
    let key = format!("doc-{}", fnv1a_hex("日记/2026-12 周报.md"));
    assert!(key.is_ascii(), "过渡 key 必须是 ASCII：{key}");
    assert!(key.chars().count() <= 128);
    let view = melody_plugin_sdk::ui::transition(
        key,
        TransitionKind::Fade,
        melody_plugin_sdk::ui::text("正文"),
    );
    assert!(view.validate().is_ok());

    // 直接拿中文当 key 会被协议拒绝 —— 这正是为什么要走哈希。
    let bad = melody_plugin_sdk::ui::transition(
        "日记/2026-12 周报.md",
        TransitionKind::Fade,
        melody_plugin_sdk::ui::text("正文"),
    );
    assert!(bad.validate().is_err());
}
