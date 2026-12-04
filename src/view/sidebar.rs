//! 插件侧栏：搜索框、状态条与目录树 / 命中列表。

use std::collections::BTreeSet;

use melody_plugin_sdk::{ui, ColorToken, ViewNode};

use crate::ids::node_id_for;
use crate::model::{Hit, NoteMeta, Status};
use crate::text::clip;
use crate::tree::{build_tree_nodes, note_tree};
use crate::view::widgets::icon_action;

/// 状态条 / 面包屑等短文案的截断长度（`Alert.title` 上限 256）。
const MAX_STATUS_CHARS: usize = 200;

/// 侧栏渲染输入的只读快照。
///
/// 把视图构造从宿主 `Context`（设置 / 文件系统）里解耦出来：侧栏只关心
/// 「当前插件状态 + 已经算好的文档列表」，因此可以纯函数单测。
pub(crate) struct SidebarState<'a> {
    pub(crate) query: &'a str,
    pub(crate) status: Option<&'a Status>,
    pub(crate) notes: &'a [NoteMeta],
    pub(crate) selected: Option<&'a str>,
    pub(crate) expanded: &'a BTreeSet<String>,
    pub(crate) hits: &'a [Hit],
}

/// 侧栏视图 + 两张「视图节点 id → 相对路径」映射。
pub(crate) struct SidebarView {
    pub(crate) view: ViewNode,
    pub(crate) tree: Vec<(String, String)>,
    pub(crate) hits: Vec<(String, String)>,
}

/// 侧栏的唯一构造入口：搜索框 + 纯图标新建 + 状态提示 + 干净的树 / 命中列表。
///
/// 新建表单已经搬进 `Modal`：侧栏不再常驻第二个输入框。
pub(crate) fn sidebar_view(state: &SidebarState<'_>) -> SidebarView {
    let mut children = vec![ui::hstack(vec![
        ui::input(
            "notes.query",
            state.query.to_string(),
            None,
            Some("搜索文档…"),
        ),
        ui::spacer(),
        icon_action("notes.create-toggle", "notebook", "新建文档"),
    ])];

    let status_visible = state.status.is_some();
    let alert = match state.status {
        Some(status) => ui::alert(
            clip(&status.text, MAX_STATUS_CHARS),
            None,
            if status.ok {
                ColorToken::Success
            } else {
                ColorToken::Danger
            },
        ),
        // 不可见时也要给一棵合法子树：`Presence` 退场动画期间仍会渲染 child。
        None => ui::alert("已就绪", None, ColorToken::Primary),
    };
    children.push(ui::presence("notes.status", status_visible, alert));
    children.push(ui::divider());

    let mut tree = Vec::new();
    let mut hits = Vec::new();
    if state.query.trim().is_empty() {
        let nodes = build_tree_nodes(&note_tree(state.notes), "", state.expanded, &mut tree);
        let selected_id = node_id_for(&tree, state.selected);
        if nodes.is_empty() {
            children.push(ui::empty(
                "目录里还没有 Markdown",
                Some("点右上角的新建按钮写第一篇"),
            ));
        } else {
            children.push(ui::tree("notes.tree", nodes, selected_id));
        }
    } else {
        let mut items = Vec::new();
        for (index, hit) in state.hits.iter().enumerate() {
            let id = format!("hit-{index}");
            hits.push((id.clone(), hit.path.clone()));
            items.push(ui::item(
                id,
                hit.path.clone(),
                (!hit.snippet.is_empty()).then_some(hit.snippet.as_str()),
                Some("file-text"),
            ));
        }
        let selected_id = node_id_for(&hits, state.selected);
        if items.is_empty() {
            children.push(ui::empty("没有匹配的文档", Some("换个关键词试试")));
        } else {
            let mut view = ui::list("notes.list", items);
            if let ViewNode::List { selected, .. } = &mut view {
                // 只标记仍在本列表里出现的条目：过滤后 `selected` 可能已经
                // 被筛掉，而宿主会拒绝「selected 不在 items 里」的视图。
                *selected = selected_id;
            }
            children.push(view);
        }
    }

    // 底部只留一句轻量计数，不再裸挂绝对路径长串。
    children.push(ui::muted(format!("共 {} 篇文档", state.notes.len())));

    SidebarView {
        view: ui::vstack_tight(children),
        tree,
        hits,
    }
}
