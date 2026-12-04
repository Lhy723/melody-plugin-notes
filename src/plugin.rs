//! 插件主体：状态、缓存、命令与 `Plugin` trait 实现。

use std::collections::BTreeSet;

use melody_plugin_sdk::{host, CapabilityError, Context, Plugin, UiEvent, ViewNode};

use crate::ids::lookup;
use crate::model::{
    cached_contents, ContentCache, NoteMeta, Preview, ScanCache, Status, MAX_RECENT_DOCS,
};
use crate::store::{create_note, list_notes, read_note, require_root, search_notes, write_note};
use crate::text::{current_dir, dir_label, fit_preview, note_stem, wikilinks, MAX_EDITOR_CHARS};
use crate::view::graph::graph_nodes;
use crate::view::modal::{dest_from_value, dest_value, ROOT_DEST_VALUE};

/// 插件状态（宿主在 `plugin_start` 前建立，事件之间保持）。
#[derive(Debug, Clone, Default)]
pub(crate) struct NotesPlugin {
    pub(crate) query: String,
    pub(crate) draft: String,
    /// 当前选中的文档相对路径。
    pub(crate) selected: Option<String>,
    /// 是否打开「新建文档」模态框。
    pub(crate) creating: bool,
    /// 是否处于编辑模式。
    pub(crate) editing: bool,
    /// 编辑缓冲区（只在编辑模式有意义）。
    pub(crate) editor: String,
    /// 新建时的目标目录（`None` = 授权根目录）。
    pub(crate) modal_dest: Option<String>,
    /// 新建后是否直接进入编辑模式。
    pub(crate) create_edit: bool,
    /// 面包屑点选的「当前目录」：新建默认落在这里。
    pub(crate) focus_dir: Option<String>,
    /// 最近打开过的文档（最新在前）。
    pub(crate) recent: Vec<String>,
    /// 记忆展开的目录相对路径（切走再切回仍然展开）。
    pub(crate) expanded: BTreeSet<String>,
    /// 展开的「语法与用法」折叠项 id。
    pub(crate) faq: BTreeSet<String>,
    pub(crate) status: Option<Status>,
    /// 树节点 id → 相对路径。协议要求节点 id 只能是 ASCII，而路径可以任意，
    /// 因此每帧渲染时重建这张映射，事件回传的 id 在这里翻译成真实路径。
    pub(crate) tree: Vec<(String, String)>,
    /// 搜索列表项 id → 相对路径（同上）。
    pub(crate) hits: Vec<(String, String)>,
    /// 画布命中区 id → 相对路径（同上）。
    pub(crate) graph: Vec<(String, String)>,
    /// 面包屑 item id → 目录相对路径（空串 = 根目录）。
    pub(crate) crumbs: Vec<(String, String)>,
    /// 「最近文档」卡片 id → 相对路径。
    pub(crate) recent_cards: Vec<(String, String)>,
    /// 递归扫描缓存（键是授权根）。
    pub(crate) scan: Option<ScanCache>,
    /// 正文缓存（搜索 / 关联图 / 预览共用）。
    pub(crate) contents: ContentCache,
    /// 预览缓存（已截断）。
    pub(crate) preview: Option<Preview>,
}

impl NotesPlugin {
    pub(crate) fn snapshot_notes(&self) -> Vec<NoteMeta> {
        self.scan
            .as_ref()
            .map(|cache| cache.notes.clone())
            .unwrap_or_default()
    }

    /// 确保扫描缓存对当前授权根有效（换目录 / 手动刷新后失效）。
    pub(crate) fn ensure_notes(&mut self, context: &Context) -> Result<(), CapabilityError> {
        let root = require_root(context)?;
        let fresh = self.scan.as_ref().is_some_and(|cache| cache.root == root);
        if !fresh {
            let notes = list_notes(context)?;
            self.scan = Some(ScanCache { root, notes });
            self.invalidate_contents();
        }
        Ok(())
    }

    /// 丢弃扫描 / 正文 / 预览缓存（下一次渲染重新扫盘）。
    pub(crate) fn invalidate_scan(&mut self) {
        self.scan = None;
        self.invalidate_contents();
    }

    fn invalidate_contents(&mut self) {
        self.contents.clear();
        self.preview = None;
    }

    pub(crate) fn set_status(&mut self, status: Status) {
        self.status = Some(status);
    }

    /// 读正文：命中缓存就不碰磁盘。
    fn read_cached(&mut self, context: &Context, note: &NoteMeta) -> Option<String> {
        cached_contents(&mut self.contents, note, || read_note(context, &note.path))
    }

    /// 预览正文（按 `(路径, 字节数)` 缓存，且已按 props 预算截断）。
    pub(crate) fn preview_for(&mut self, context: &Context, note: &NoteMeta) -> Option<String> {
        if let Some(cached) = &self.preview {
            if cached.path == note.path && cached.size == note.size {
                return Some(cached.markdown.clone());
            }
        }
        let contents = self.read_cached(context, note)?;
        let markdown = fit_preview(&contents);
        self.preview = Some(Preview {
            path: note.path.clone(),
            size: note.size,
            markdown: markdown.clone(),
        });
        Some(markdown)
    }

    /// 文档之间的 `[[wiki-link]]` 连线：`(from, to)` 下标对（双向去重）。
    ///
    /// 正文走共享缓存：一次按键最多重读改动过的文件。
    pub(crate) fn relation_links(
        &mut self,
        context: &Context,
        nodes: &[(String, String)],
        notes: &[NoteMeta],
    ) -> BTreeSet<(usize, usize)> {
        let mut links = BTreeSet::new();
        for (index, (_, path)) in nodes.iter().enumerate() {
            let Some(note) = notes.iter().find(|note| &note.path == path) else {
                continue;
            };
            let Some(contents) = self.read_cached(context, note) else {
                continue;
            };
            for target in wikilinks(&contents) {
                if let Some(other) = nodes
                    .iter()
                    .position(|(_, candidate)| note_stem(candidate) == target)
                {
                    if other != index {
                        links.insert((index.min(other), index.max(other)));
                    }
                }
            }
        }
        links
    }

    /// 关联图能画出多少条连线（统计卡用）。
    pub(crate) fn link_count(
        &mut self,
        context: &Context,
        notes: &[NoteMeta],
        limit: usize,
    ) -> usize {
        let nodes = graph_nodes(notes, limit);
        self.relation_links(context, &nodes, notes).len()
    }

    /// 打开一篇文档（预览模式，丢弃未保存的编辑缓冲）。
    pub(crate) fn open_note(&mut self, path: String) {
        self.editing = false;
        self.editor.clear();
        // 展开全部祖先目录：从搜索结果 / 关联画布 / 新建文档跳进来的文件
        // 必须在文件树里可见，否则「当前文档」和树对不上。
        let segments: Vec<&str> = path.split('/').collect();
        let mut prefix = String::new();
        for segment in segments.iter().take(segments.len().saturating_sub(1)) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(segment);
            self.expanded.insert(prefix.clone());
        }
        self.focus_dir = current_dir(&Some(path.clone()));
        // 最近打开：去重置顶，最多 4 条。
        self.recent.retain(|candidate| candidate != &path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(MAX_RECENT_DOCS);
        let _ = host::kv::set("last_selected", &path);
        self.selected = Some(path);
    }

    pub(crate) fn start_edit(&mut self, context: &Context) {
        self.start_edit_with(context, read_note);
    }

    /// [`Self::start_edit`] 的可注入版本：正文从哪里来由调用方决定。
    ///
    /// 原生测试没有 `host:fs`，只有把「读正文」换成桩，才能覆盖
    /// 「超长正文拒绝进入编辑模式」这条分支；生产路径固定传 [`read_note`]。
    pub(crate) fn start_edit_with<F>(&mut self, context: &Context, read: F)
    where
        F: FnOnce(&Context, &str) -> Result<String, CapabilityError>,
    {
        let Some(path) = self.selected.clone() else {
            return;
        };
        match read(context, &path) {
            Ok(contents) => {
                // `Textarea.value` 有 16 K 字符上限：超长文档进编辑器会让整棵树
                // 校验失败（整页 fault），而且截断后再保存就是静默丢数据，
                // 所以直接拒绝进入编辑模式并说明原因。
                if contents.chars().count() > MAX_EDITOR_CHARS {
                    self.set_status(Status::error(format!(
                        "{path} 有 {} 字符，超过插件内编辑器的 {MAX_EDITOR_CHARS} 字符上限，请用外部编辑器修改",
                        contents.chars().count()
                    )));
                    return;
                }
                // 编辑器必须拿到磁盘上的最新正文，同时顺手刷新缓存。
                if let Some(note) = self
                    .scan
                    .as_ref()
                    .and_then(|cache| cache.notes.iter().find(|note| note.path == path))
                    .cloned()
                {
                    self.contents.store(&note.path, note.size, &contents);
                }
                self.editor = contents;
                self.editing = true;
                self.status = None;
            }
            Err(error) => self.set_status(Status::error(format!("读取 {path} 失败：{error}"))),
        }
    }

    pub(crate) fn save_edit(&mut self, context: &Context) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        match write_note(context, &path, &self.editor) {
            Ok(()) => {
                self.editing = false;
                // 体积变了：扫描结果与正文缓存一起失效。
                self.invalidate_scan();
                self.set_status(Status::ok(format!("已保存 {path}")));
            }
            Err(error) => self.set_status(Status::error(format!("保存 {path} 失败：{error}"))),
        }
    }

    /// 打开「新建文档」Modal，并把目标目录预设为当前焦点目录。
    pub(crate) fn open_create(&mut self) {
        self.modal_dest = self
            .focus_dir
            .clone()
            .or_else(|| current_dir(&self.selected));
        self.creating = true;
    }

    pub(crate) fn close_create(&mut self) {
        self.creating = false;
        self.draft.clear();
    }

    pub(crate) fn create(&mut self, context: &Context) {
        let draft = self.draft.clone();
        let dir = self.modal_dest.clone();
        match create_note(context, dir.as_deref(), &draft, None) {
            Ok(note) => {
                // 创建成功后关 Modal、清输入、缓存失效（新文件必须出现）。
                self.creating = false;
                self.draft.clear();
                self.query.clear();
                self.invalidate_scan();
                self.set_status(Status::ok(format!("已创建 {}", note.path)));
                self.open_note(note.path);
                if self.create_edit {
                    self.start_edit(context);
                }
            }
            Err(error) => self.set_status(Status::error(error.message().to_string())),
        }
    }

    /// 保证下拉框的 `selected` 永远命中某个选项（Modal 关闭时 child 也参与校验）。
    pub(crate) fn resolve_dest(&mut self, values: &[String]) -> String {
        let candidate = self
            .modal_dest
            .clone()
            .or_else(|| self.focus_dir.clone())
            .or_else(|| current_dir(&self.selected));
        let value = dest_value(candidate.as_deref());
        let value = if values.contains(&value) {
            value
        } else {
            ROOT_DEST_VALUE.to_string()
        };
        self.modal_dest = dest_from_value(&value);
        value
    }

    /// 面包屑点击：切换新建目标目录，并展开该目录的祖先。
    pub(crate) fn focus_from_crumb(&mut self, item_id: &str) {
        let Some(dir) = lookup(&self.crumbs, item_id) else {
            return;
        };
        if !dir.is_empty() {
            let mut prefix = String::new();
            for segment in dir.split('/') {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(segment);
                self.expanded.insert(prefix.clone());
            }
        }
        self.focus_dir = if dir.is_empty() { None } else { Some(dir) };
        self.modal_dest = self.focus_dir.clone();
        self.set_status(Status::ok(format!(
            "新建文档将放到：{}",
            dir_label(self.focus_dir.as_deref().unwrap_or(""))
        )));
    }
}

impl Plugin for NotesPlugin {
    fn on_start(&mut self, _context: &Context) {
        if let Ok(Some(path)) = host::kv::get("last_selected") {
            self.recent = vec![path.clone()];
            self.selected = Some(path);
        }
    }

    fn render(&mut self, context: &Context) -> ViewNode {
        self.render_body(context)
    }

    fn dispatch(&mut self, context: &Context, event: &UiEvent) -> Option<ViewNode> {
        self.handle_event(context, event);
        Some(self.render_body(context))
    }

    fn on_settings_changed(&mut self, context: &Context) -> Option<ViewNode> {
        // 目录 / 模板 / 关联图节点数都可能变：扫描与正文缓存一并失效。
        self.invalidate_scan();
        Some(self.render_body(context))
    }

    fn invoke(
        &mut self,
        context: &Context,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, CapabilityError> {
        use serde_json::json;
        match method {
            "notes.list" => {
                self.ensure_notes(context)?;
                let notes = self.snapshot_notes();
                Ok(json!({
                    "directory": require_root(context)?,
                    "notes": notes
                        .iter()
                        .map(|note| json!({ "name": note.path, "size": note.size }))
                        .collect::<Vec<_>>(),
                    "count": notes.len(),
                }))
            }
            "notes.search" => {
                let query = query_param(params).ok_or_else(|| {
                    CapabilityError::bad_params("notes.search 需要参数 {\"query\": \"…\"}")
                })?;
                self.ensure_notes(context)?;
                let notes = self.snapshot_notes();
                let hits = search_notes(context, &query, &notes, &mut self.contents);
                Ok(json!({
                    "query": query,
                    "hits": hits
                        .iter()
                        .map(|hit| json!({
                            "name": hit.path,
                            "snippet": hit.snippet,
                            "score": hit.score,
                        }))
                        .collect::<Vec<_>>(),
                    "count": hits.len(),
                }))
            }
            "notes.create" => {
                let title = title_param(params).ok_or_else(|| {
                    CapabilityError::bad_params("notes.create 需要参数 {\"title\": \"…\"}")
                })?;
                let body = params
                    .get("content")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string);
                let note = create_note(context, None, &title, body.as_deref())?;
                self.invalidate_scan();
                self.open_note(note.path.clone());
                self.set_status(Status::ok(format!("已创建 {}", note.path)));
                Ok(json!({
                    "name": note.path,
                    "bytes": note.size,
                    "directory": require_root(context)?,
                }))
            }
            "notes.read" => {
                let name = params
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| {
                        CapabilityError::bad_params("notes.read 需要参数 {\"name\": \"…\"}")
                    })?;
                let contents = read_note(context, name)?;
                Ok(json!({
                    "name": name,
                    "contents": contents,
                    "bytes": contents.len(),
                }))
            }
            other => Err(CapabilityError::unknown_method(other)),
        }
    }
}

/// 能力参数里的查询词：允许 `{"query": "x"}`、`{"q": "x"}` 或裸字符串 `"x"`。
pub(crate) fn query_param(params: &serde_json::Value) -> Option<String> {
    if let Some(text) = params.as_str() {
        return Some(text.to_string());
    }
    ["query", "q", "keyword"]
        .into_iter()
        .find_map(|key| params.get(key).and_then(serde_json::Value::as_str))
        .map(str::to_string)
}

/// 能力参数里的标题：`{"title": …}` / `{"name": …}` / 裸字符串。
pub(crate) fn title_param(params: &serde_json::Value) -> Option<String> {
    if let Some(text) = params.as_str() {
        return Some(text.to_string());
    }
    ["title", "name"]
        .into_iter()
        .find_map(|key| params.get(key).and_then(serde_json::Value::as_str))
        .map(str::to_string)
}
