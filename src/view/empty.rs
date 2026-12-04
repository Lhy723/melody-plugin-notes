//! 错误 / 空态页面。

use melody_plugin_sdk::{ui, CapabilityError, Context, ViewNode};

pub(crate) fn error_view(context: &Context, error: &CapabilityError) -> ViewNode {
    ui::vstack(vec![
        ui::heading("本地文档库"),
        ui::empty(
            error.message().to_string(),
            Some("插件只在用户授权目录内读写；请检查设置里的目录与插件权限"),
        ),
        ui::muted(format!("错误码：{}", error.code())),
        ui::muted(format!("插件 id：{}", context.plugin_id)),
    ])
}
