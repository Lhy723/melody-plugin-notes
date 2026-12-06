//! 通用视图原语（协议 V2 语义糖）。

use melody_plugin_sdk::{
    ButtonStyle, ColorToken, ControlSize, RadiusToken, Spacing, StackAlign, StackJustify, ViewNode,
    ViewSelectOption,
};

/// 纯图标按钮：`label` 留空 + `icon` + `tooltip`，尺寸走 `ControlSize`。
pub(crate) fn icon_action(id: &str, icon: &str, tooltip: &str) -> ViewNode {
    ViewNode::Button {
        id: id.to_string(),
        label: String::new(),
        style: ButtonStyle::Ghost,
        disabled: false,
        icon: Some(icon.to_string()),
        tooltip: Some(tooltip.to_string()),
        loading: false,
        size: ControlSize::Sm,
    }
}

/// 工具条上的文字按钮（与 `Sm` 图标按钮同高，24px）。
pub(crate) fn ghost_action(id: &str, label: &str) -> ViewNode {
    ViewNode::Button {
        id: id.to_string(),
        label: label.to_string(),
        style: ButtonStyle::Ghost,
        disabled: false,
        icon: None,
        tooltip: None,
        loading: false,
        size: ControlSize::Sm,
    }
}

/// 带上方标签的下拉框（`ui::select` 不带 label，这里补一个）。
pub(crate) fn labeled_select(
    id: &str,
    label: &str,
    placeholder: &str,
    options: Vec<ViewSelectOption>,
    selected: &str,
) -> ViewNode {
    ViewNode::Select {
        id: id.to_string(),
        label: Some(label.to_string()),
        placeholder: Some(placeholder.to_string()),
        options,
        selected: Some(selected.to_string()),
        disabled: false,
        compact: false,
        prefix: None,
    }
}

/// 通用容器：`surface` 底色 + 1px 描边（可点击时带 id）。
pub(crate) fn surface_box(
    id: Option<&str>,
    padding: Spacing,
    radius: RadiusToken,
    clickable: bool,
    child: ViewNode,
) -> ViewNode {
    ViewNode::Box {
        id: id.map(str::to_string),
        padding,
        radius,
        background: Some(ColorToken::Surface),
        border: Some(ColorToken::Border),
        max_width: None,
        width: None,
        max_height: None,
        fill: false,
        clickable,
        context_menu: Vec::new(),
        accept_drops: false,
        child: Box::new(child),
    }
}

/// 两端对齐的横向行（面包屑 / 工具条）。
pub(crate) fn toolbar(children: Vec<ViewNode>) -> ViewNode {
    ViewNode::HStack {
        gap: Spacing::Sm,
        align: StackAlign::Center,
        justify: StackJustify::Start,
        wrap: false,
        fill: false,
        children,
    }
}
