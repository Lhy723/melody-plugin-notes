//! 测试共用的构造器与视图树遍历工具。

use std::collections::BTreeSet;

use crate::model::NoteMeta;
use crate::view::sidebar::{sidebar_view, SidebarState};
use melody_plugin_sdk::{SettingValue, SettingsValues, ViewNode};

pub(super) fn note(path: &str) -> NoteMeta {
    NoteMeta {
        path: path.to_string(),
        size: 12,
    }
}
pub(super) fn sized(path: &str, size: u64) -> NoteMeta {
    NoteMeta {
        path: path.to_string(),
        size,
    }
}
/// 构造一个只带设置的 `Context`（原生测试里宿主能力一律返回错误）。
pub(super) fn test_context(settings: &[(&str, SettingValue)]) -> melody_plugin_sdk::Context {
    let mut values = SettingsValues::new();
    for (key, value) in settings {
        values.insert((*key).to_string(), value.clone());
    }
    melody_plugin_sdk::Context {
        plugin_id: "melody.notes".to_string(),
        kind: "render".to_string(),
        settings: values,
        payload: serde_json::Value::Null,
    }
}
/// 收集视图树里所有带 id 的控件（含 V2 的容器 / 浮层 / 动效节点）。
pub(super) fn control_ids(view: &ViewNode) -> Vec<String> {
    let mut ids = Vec::new();
    collect_control_ids(view, &mut ids);
    ids
}
fn collect_control_ids(view: &ViewNode, ids: &mut Vec<String>) {
    match view {
        ViewNode::VStack { children, .. }
        | ViewNode::HStack { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                collect_control_ids(child, ids);
            }
        }
        ViewNode::Split { first, second, .. } => {
            collect_control_ids(first, ids);
            collect_control_ids(second, ids);
        }
        ViewNode::Scroll { child, .. } | ViewNode::Card { child, .. } => {
            collect_control_ids(child, ids)
        }
        ViewNode::Box { id, child, .. } => {
            if let Some(id) = id {
                ids.push(id.clone());
            }
            collect_control_ids(child, ids);
        }
        ViewNode::Transition { child, .. } => collect_control_ids(child, ids),
        ViewNode::Presence { id, child, .. } | ViewNode::Modal { id, child, .. } => {
            ids.push(id.clone());
            collect_control_ids(child, ids);
        }
        ViewNode::Accordion { id, items } => {
            ids.push(id.clone());
            for item in items {
                collect_control_ids(&item.content, ids);
            }
        }
        ViewNode::Page {
            sidebar, content, ..
        } => {
            if let Some(sidebar) = sidebar {
                collect_control_ids(sidebar, ids);
            }
            collect_control_ids(content, ids);
        }
        ViewNode::Button { id, .. }
        | ViewNode::Input { id, .. }
        | ViewNode::Textarea { id, .. }
        | ViewNode::Switch { id, .. }
        | ViewNode::Checkbox { id, .. }
        | ViewNode::Select { id, .. }
        | ViewNode::Slider { id, .. }
        | ViewNode::Breadcrumb { id, .. }
        | ViewNode::Tabs { id, .. }
        | ViewNode::List { id, .. }
        | ViewNode::Tree { id, .. }
        | ViewNode::Pagination { id, .. }
        | ViewNode::Widget { id, .. }
        | ViewNode::Canvas { id, .. } => ids.push(id.clone()),
        _ => {}
    }
}
/// 收集视图树里所有展示文案（含 Alert / Breadcrumb / 折叠项标题）。
pub(super) fn texts(view: &ViewNode) -> Vec<String> {
    let mut texts = Vec::new();
    collect_texts(view, &mut texts);
    texts
}
fn collect_texts(view: &ViewNode, out: &mut Vec<String>) {
    match view {
        ViewNode::Text { content, .. } | ViewNode::Badge { label: content, .. } => {
            out.push(content.clone())
        }
        ViewNode::VStack { children, .. }
        | ViewNode::HStack { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                collect_texts(child, out);
            }
        }
        ViewNode::Split { first, second, .. } => {
            collect_texts(first, out);
            collect_texts(second, out);
        }
        ViewNode::Scroll { child, .. } | ViewNode::Card { child, .. } => collect_texts(child, out),
        ViewNode::Box { child, .. } | ViewNode::Transition { child, .. } => {
            collect_texts(child, out)
        }
        ViewNode::Presence { child, .. } | ViewNode::Modal { child, .. } => {
            collect_texts(child, out)
        }
        ViewNode::Accordion { items, .. } => {
            for item in items {
                out.push(item.title.clone());
                collect_texts(&item.content, out);
            }
        }
        ViewNode::Breadcrumb { items, .. } => {
            for item in items {
                out.push(item.label.clone());
            }
        }
        ViewNode::Table { headers, rows } => {
            out.extend(headers.iter().cloned());
            for row in rows {
                out.extend(row.iter().cloned());
            }
        }
        ViewNode::Alert {
            title, description, ..
        } => {
            out.push(title.clone());
            if let Some(description) = description {
                out.push(description.clone());
            }
        }
        ViewNode::Empty { title, description } => {
            out.push(title.clone());
            if let Some(description) = description {
                out.push(description.clone());
            }
        }
        ViewNode::Textarea { value, .. } | ViewNode::Input { value, .. } => out.push(value.clone()),
        ViewNode::Page {
            sidebar, content, ..
        } => {
            if let Some(sidebar) = sidebar {
                collect_texts(sidebar, out);
            }
            collect_texts(content, out);
        }
        _ => {}
    }
}
/// 取出某个 `Presence` 节点（用于断言显隐状态）。
pub(super) fn presence<'a>(view: &'a ViewNode, id: &str) -> Option<(&'a str, bool, &'a ViewNode)> {
    let mut found = None;
    walk(view, &mut |node| {
        if found.is_none() {
            if let ViewNode::Presence {
                id: node_id,
                visible,
                child,
            } = node
            {
                if node_id == id {
                    found = Some((node_id.as_str(), *visible, child.as_ref()));
                }
            }
        }
    });
    found
}
pub(super) fn walk<'a>(view: &'a ViewNode, visit: &mut impl FnMut(&'a ViewNode)) {
    visit(view);
    match view {
        ViewNode::VStack { children, .. }
        | ViewNode::HStack { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                walk(child, visit);
            }
        }
        ViewNode::Split { first, second, .. } => {
            walk(first, visit);
            walk(second, visit);
        }
        ViewNode::Scroll { child, .. }
        | ViewNode::Card { child, .. }
        | ViewNode::Box { child, .. }
        | ViewNode::Transition { child, .. }
        | ViewNode::Presence { child, .. }
        | ViewNode::Modal { child, .. } => walk(child, visit),
        ViewNode::Accordion { items, .. } => {
            for item in items {
                walk(&item.content, visit);
            }
        }
        ViewNode::Page {
            sidebar, content, ..
        } => {
            if let Some(sidebar) = sidebar {
                walk(sidebar, visit);
            }
            walk(content, visit);
        }
        _ => {}
    }
}
pub(super) fn sidebar_for(notes: &[NoteMeta], expanded: &BTreeSet<String>) -> ViewNode {
    sidebar_view(&SidebarState {
        query: "",
        status: None,
        notes,
        selected: None,
        expanded,
        hits: &[],
    })
    .view
}
