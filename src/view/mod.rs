//! 整页组装：左侧插件侧栏 + 右侧主内容区。

pub(crate) mod content;
pub(crate) mod empty;
pub(crate) mod graph;
pub(crate) mod modal;
pub(crate) mod sidebar;
pub(crate) mod widgets;

use melody_plugin_sdk::{ui, Context, ViewNode};

use crate::model::{Hit, NoteMeta};
use crate::plugin::NotesPlugin;
use crate::store::search_notes;
use crate::view::empty::error_view;
use crate::view::graph::graph_node_limit;
use crate::view::sidebar::{sidebar_view, SidebarState};

impl NotesPlugin {
    /// 整页视图：左侧插件侧栏 + 右侧主内容区。
    pub(crate) fn render_body(&mut self, context: &Context) -> ViewNode {
        if let Err(error) = self.ensure_notes(context) {
            return error_view(context, &error);
        }
        let notes = self.snapshot_notes();
        // 选中的文档必须仍在磁盘上，否则回到「未选中」。
        if let Some(selected) = &self.selected {
            if !notes.iter().any(|note| &note.path == selected) {
                self.selected = None;
                self.editing = false;
                self.editor.clear();
                self.preview = None;
            }
        }
        let hits = if self.query.trim().is_empty() {
            Vec::new()
        } else {
            search_notes(context, &self.query, &notes, &mut self.contents)
        };
        self.render_page(context, &notes, &hits)
    }

    /// 纯视图构造：不碰文件系统枚举，只读设置与缓存（测试直接调它）。
    pub(crate) fn render_page(
        &mut self,
        context: &Context,
        notes: &[NoteMeta],
        hits: &[Hit],
    ) -> ViewNode {
        let sidebar = self.render_sidebar(notes, hits);
        let content = self.render_content(context, notes);
        ui::page(Some(sidebar), content)
    }

    /// 左侧插件侧栏：单行搜索 + 纯图标新建 + 目录树 / 命中列表。
    fn render_sidebar(&mut self, notes: &[NoteMeta], hits: &[Hit]) -> ViewNode {
        let state = SidebarState {
            query: &self.query,
            status: self.status.as_ref(),
            notes,
            selected: self.selected.as_deref(),
            expanded: &self.expanded,
            hits,
        };
        let sidebar = sidebar_view(&state);
        self.tree = sidebar.tree;
        self.hits = sidebar.hits;
        sidebar.view
    }

    /// 右侧主内容区：文档 / 空态概览 + 关联图 + 新建 Modal。
    fn render_content(&mut self, context: &Context, notes: &[NoteMeta]) -> ViewNode {
        let mut children = Vec::new();
        match self.selected.clone() {
            Some(path) => children.extend(self.render_document(context, notes, &path)),
            None => children.push(self.render_overview(context, notes)),
        }

        let limit = graph_node_limit(context);
        if context.setting_bool("show_graph") && !notes.is_empty() {
            children.push(self.render_graph(context, notes, limit));
        } else {
            self.graph.clear();
        }

        children.push(self.render_create_modal(notes));
        ui::vstack(children)
    }
}
