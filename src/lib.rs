//! 示范插件 1：本地 Markdown 文档库（纯 Rust → `wasm32-unknown-unknown`）。
//!
//! 演示「插件可以是一个完整应用」这条主线；0.2.0 起按 `docs/18-PLUGIN-UI-V2-SPEC.md`
//! 把插件 UI 协议 V2 用起来：
//!
//! - **设置**：`plugin.toml` 里声明一个 `Path` 目录设置项（同时是 `fs` 授权根）、
//!   两个普通设置项与一个 `Number` 设置项（关联图节点数），宿主自动渲染设置页；
//! - **权限**：只声明 `fs_read` / `fs_write` / `kv`，所有文件访问都经由
//!   `host:fs`（宿主负责防路径穿越）；
//! - **独占布局**：返回 `ui::page(Some(sidebar), content)` —— Icon Rail 右侧的
//!   中间侧栏整块交给本插件（搜索 / 目录树 / 状态提示）；
//! - **递归文档库**：`host::fs::list` 递归扫描授权目录（最多 8 层、跳过隐藏
//!   目录、最多 200 篇 `.md`），按相对 POSIX 路径展示真实的文件夹树；
//! - **协议 V2**：`Spacer` 两端布局、纯图标 `Button`（tooltip + 尺寸档）、
//!   `Breadcrumb` 路径导航、`Presence` 双向显隐的状态条 / 空态提示、
//!   `Transition` 的文档切换与预览↔编辑淡入、`Modal` 新建文档、
//!   `Grid` 统计卡与最近文档、可点击 `Box`、只读 `Table`、`Accordion` 说明；
//! - **可编辑预览**：预览走宿主原生的 `markdown-preview` 高阶槽，「编辑」用
//!   `Textarea` + 「保存」经 `host:fs::write` 真实落盘；
//! - **能力总线**：导出 `notes.list` / `notes.search` / `notes.create` /
//!   `notes.read`，供宿主、`⌘K` 与其它插件（如 `melody.assistant`）调用。
//!
//! 所有 I/O 都走宿主能力，插件自己既不碰文件系统、也不持有任何后台线程；
//! 扫描结果与正文按 `(路径, 字节数)` 缓存，按键不再全量扫盘。

#![deny(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use melody_plugin_sdk::{
    export_plugin, host, ui, ButtonStyle, CapabilityError, ColorToken, Context, ControlSize,
    DrawCmd, Plugin, Point, RadiusToken, Spacing, StackAlign, StackJustify, TransitionKind,
    TreeNode, UiEvent, ViewNode, ViewSelectOption,
};

/// 单次列举的文档数量上限（与宿主 `host:fs` 的列举上限对齐）。
const MAX_LISTED_NOTES: usize = 200;
/// 递归扫描的最大目录深度（根目录算第 0 层）。
const MAX_SCAN_DEPTH: usize = 8;
/// 搜索时最多读取多少个文档的内容。
const MAX_SEARCH_FILES: usize = 64;
/// 正文缓存最多保存多少篇文档（超出后整体清空，避免无上限增长）。
const MAX_CACHED_CONTENTS: usize = 128;
/// Markdown 预览 props 的字节预算。
///
/// 协议上限是 64 KiB（`MAX_WIDGET_PROPS_BYTES`），这里留 4 KiB 余量给
/// JSON 外壳（`{"markdown":…,"wrap":true}`）与转义误差：中文正文按 UTF-8
/// 三字节计，超长文档必须先截断，否则整棵视图会被宿主拒绝渲染。
const PREVIEW_PROPS_BUDGET: usize = 60 * 1024;
/// 关联图最多画多少个文档节点（设置项 `graph_nodes` 的硬上限）。
const GRAPH_NODE_LIMIT: usize = 6;
/// `graph_nodes` 设置项缺省值。
const GRAPH_NODE_DEFAULT: f64 = 6.0;
/// 关联图画布尺寸。
const CANVAS_WIDTH: f32 = 480.0;
const CANVAS_HEIGHT: f32 = 180.0;
/// 关联图节点的圆角与高度。
const GRAPH_NODE_RADIUS: f32 = 6.0;
const GRAPH_NODE_HEIGHT: f32 = 28.0;
/// 关联图节点文字字号（用于垂直居中计算）。
const GRAPH_LABEL_SIZE: f32 = 11.0;
/// 文档名的最大字符数。
const MAX_NAME_CHARS: usize = 64;
/// 「最近文档」保留的条数。
const MAX_RECENT_DOCS: usize = 4;
/// 「全部文档」表格最多渲染多少行（协议上限 200，这里按页面体积再收一档）。
const MAX_TABLE_ROWS: usize = 60;
/// 新建文档「目标目录」下拉框最多多少个选项（协议上限 64，根目录占 1 个）。
const MAX_MODAL_DIR_OPTIONS: usize = 64;
/// 状态条 / 面包屑等短文案的截断长度（`Alert.title` 上限 256）。
const MAX_STATUS_CHARS: usize = 200;
/// 搜索框最多保留的字符数（`Input.value` 协议上限 16 K，按搜索场景收窄）。
const MAX_QUERY_CHARS: usize = 512;
/// 新建标题最多保留的字符数（标题最终会变成文件名，`file_name_for` 只取 64）。
const MAX_DRAFT_CHARS: usize = 120;
/// `Textarea.value` 的协议上限（`MAX_TEXT_LEN` 字符）：超过就无法渲染编辑器。
const MAX_EDITOR_CHARS: usize = 16 * 1024;
/// 新建目录下拉框里「根目录」的选项值。
const ROOT_DEST_VALUE: &str = "root";
/// 新建目录下拉框里普通目录的选项值前缀。
const DIR_DEST_PREFIX: &str = "dir:";
/// 新建文档的默认模板（`{title}` 会被替换成标题）。
const DEFAULT_TEMPLATE: &str = "# {title}\n\n";

/// 一篇文档的元信息。
#[derive(Debug, Clone, PartialEq, Eq)]
struct NoteMeta {
    /// 相对授权根的 POSIX 路径（如 `日记/2026-12.md`）。
    path: String,
    size: u64,
}

/// 一条搜索结果。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    path: String,
    snippet: String,
    score: u8,
}

/// 界面上的操作反馈。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Status {
    text: String,
    ok: bool,
}

impl Status {
    fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: true,
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: false,
        }
    }
}

// ---------------------------------------------------------------------------
// 扫描 / 正文 / 预览缓存
// ---------------------------------------------------------------------------

/// 一次递归扫描的结果（按授权根缓存）。
#[derive(Debug, Clone, Default)]
struct ScanCache {
    root: String,
    notes: Vec<NoteMeta>,
}

/// 缓存下来的一篇正文。
#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedContent {
    size: u64,
    contents: String,
}

/// 正文缓存：键是相对路径，`size` 变化即视为新文件。
///
/// 搜索、关联图、预览共用同一份缓存：一次按键最多把改动过的文件重读一遍，
/// 没有改动时零磁盘 I/O。
#[derive(Debug, Clone, Default)]
struct ContentCache {
    entries: BTreeMap<String, CachedContent>,
}

impl ContentCache {
    fn get(&self, path: &str, size: u64) -> Option<&str> {
        self.entries
            .get(path)
            .filter(|entry| entry.size == size)
            .map(|entry| entry.contents.as_str())
    }

    fn store(&mut self, path: &str, size: u64, contents: &str) {
        // 条目数封顶：缓存只是加速层，清空重来不会影响正确性。
        if self.entries.len() >= MAX_CACHED_CONTENTS && !self.entries.contains_key(path) {
            self.entries.clear();
        }
        self.entries.insert(
            path.to_string(),
            CachedContent {
                size,
                contents: contents.to_string(),
            },
        );
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

/// 缓存命中就复用，否则调用一次 `load` 并写回缓存。
fn cached_contents<F>(cache: &mut ContentCache, note: &NoteMeta, load: F) -> Option<String>
where
    F: FnOnce() -> Result<String, CapabilityError>,
{
    if let Some(contents) = cache.get(&note.path, note.size) {
        return Some(contents.to_string());
    }
    match load() {
        Ok(contents) => {
            cache.store(&note.path, note.size, &contents);
            Some(contents)
        }
        Err(_) => None,
    }
}

/// 已按预算截断的预览正文（按 `(路径, 字节数)` 缓存）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Preview {
    path: String,
    size: u64,
    markdown: String,
}

/// 插件状态（宿主在 `plugin_start` 前建立，事件之间保持）。
#[derive(Debug, Clone, Default)]
struct NotesPlugin {
    query: String,
    draft: String,
    /// 当前选中的文档相对路径。
    selected: Option<String>,
    /// 是否打开「新建文档」模态框。
    creating: bool,
    /// 是否处于编辑模式。
    editing: bool,
    /// 编辑缓冲区（只在编辑模式有意义）。
    editor: String,
    /// 新建时的目标目录（`None` = 授权根目录）。
    modal_dest: Option<String>,
    /// 新建后是否直接进入编辑模式。
    create_edit: bool,
    /// 面包屑点选的「当前目录」：新建默认落在这里。
    focus_dir: Option<String>,
    /// 最近打开过的文档（最新在前）。
    recent: Vec<String>,
    /// 记忆展开的目录相对路径（切走再切回仍然展开）。
    expanded: BTreeSet<String>,
    /// 展开的「语法与用法」折叠项 id。
    faq: BTreeSet<String>,
    status: Option<Status>,
    /// 树节点 id → 相对路径。协议要求节点 id 只能是 ASCII，而路径可以任意，
    /// 因此每帧渲染时重建这张映射，事件回传的 id 在这里翻译成真实路径。
    tree: Vec<(String, String)>,
    /// 搜索列表项 id → 相对路径（同上）。
    hits: Vec<(String, String)>,
    /// 画布命中区 id → 相对路径（同上）。
    graph: Vec<(String, String)>,
    /// 面包屑 item id → 目录相对路径（空串 = 根目录）。
    crumbs: Vec<(String, String)>,
    /// 「最近文档」卡片 id → 相对路径。
    recent_cards: Vec<(String, String)>,
    /// 递归扫描缓存（键是授权根）。
    scan: Option<ScanCache>,
    /// 正文缓存（搜索 / 关联图 / 预览共用）。
    contents: ContentCache,
    /// 预览缓存（已截断）。
    preview: Option<Preview>,
}

// ---------------------------------------------------------------------------
// 路径与文档操作（全部经由 `host:fs`）
// ---------------------------------------------------------------------------

fn is_markdown(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        == Some(true)
}

/// 把设置里的目录解析成 `host:fs` 的授权根下标（换目录后不会读写到旧根）。
fn fs_root(context: &Context) -> Result<usize, CapabilityError> {
    let configured = require_root(context)?;
    host::fs::root_index(&configured).map_err(|error| CapabilityError::from_host(&error))
}

fn require_root(context: &Context) -> Result<String, CapabilityError> {
    let root = context.setting_text("root").trim().to_string();
    if root.is_empty() {
        return Err(CapabilityError::new(
            "no_directory",
            "请先在「设置 → 插件 → 本地文档库」里选择文档目录",
        ));
    }
    Ok(root)
}

/// 校验一个相对授权根的安全路径。
///
/// 允许子目录（`日记/2026-12.md`），但严格拒绝绝对路径、反斜杠、`.` / `..`
/// 路径段、空路径段与隐藏段（`.` 开头）。宿主 `resolve_authorized_path` 还会
/// 再做一次防穿越校验，这里是更早、更清晰的拒绝。
fn validate_relative_path(path: &str, require_markdown: bool) -> Result<(), CapabilityError> {
    if path.is_empty() {
        return Err(CapabilityError::bad_params("文档路径不能为空"));
    }
    if path.starts_with('/') {
        return Err(CapabilityError::bad_params("文档路径必须是相对路径"));
    }
    if path.contains('\\') {
        return Err(CapabilityError::bad_params("文档路径不能包含反斜杠"));
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err(CapabilityError::bad_params("文档路径不能包含空路径段"));
        }
        if segment == "." || segment == ".." {
            return Err(CapabilityError::bad_params(
                "文档路径不能包含 `.` / `..` 路径段",
            ));
        }
        if segment.starts_with('.') {
            return Err(CapabilityError::bad_params(
                "文档路径不能包含隐藏目录或隐藏文件",
            ));
        }
    }
    if require_markdown && !is_markdown(path) {
        return Err(CapabilityError::bad_params("只支持 Markdown 文档（`.md`）"));
    }
    Ok(())
}

fn join_relative(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// 递归扫描 `rel` 目录，收集 `.md` 文档的相对路径。
///
/// 隐藏目录 / 隐藏文件一律跳过（`.git`、`.obsidian`、`.DS_Store`）；子目录
/// 读取失败只跳过该目录，不让整次列举失败（权限问题不应该白屏）。
fn scan_dir(
    root: usize,
    rel: &str,
    depth: usize,
    notes: &mut Vec<NoteMeta>,
) -> Result<(), CapabilityError> {
    if depth > MAX_SCAN_DEPTH || notes.len() >= MAX_LISTED_NOTES {
        return Ok(());
    }
    let entries = match host::fs::list(root, rel) {
        Ok(entries) => entries,
        Err(error) if rel.is_empty() => return Err(CapabilityError::from_host(&error)),
        Err(_) => return Ok(()),
    };
    for entry in entries {
        if notes.len() >= MAX_LISTED_NOTES {
            return Ok(());
        }
        if entry.name.starts_with('.') {
            continue;
        }
        let path = join_relative(rel, &entry.name);
        if entry.is_dir {
            scan_dir(root, &path, depth + 1, notes)?;
        } else if is_markdown(&entry.name) {
            notes.push(NoteMeta {
                path,
                size: entry.size,
            });
        }
    }
    Ok(())
}

fn list_notes(context: &Context) -> Result<Vec<NoteMeta>, CapabilityError> {
    let root = fs_root(context)?;
    let mut notes = Vec::new();
    scan_dir(root, "", 0, &mut notes)?;
    notes.sort_by(|left, right| left.path.cmp(&right.path));
    notes.truncate(MAX_LISTED_NOTES);
    Ok(notes)
}

fn read_note(context: &Context, path: &str) -> Result<String, CapabilityError> {
    validate_relative_path(path, true)?;
    let root = fs_root(context)?;
    host::fs::read(root, path).map_err(|error| CapabilityError::from_host(&error))
}

fn write_note(context: &Context, path: &str, contents: &str) -> Result<(), CapabilityError> {
    validate_relative_path(path, true)?;
    let root = fs_root(context)?;
    host::fs::write(root, path, contents).map_err(|error| CapabilityError::from_host(&error))
}

fn snippet(contents: &str, needle: &str) -> String {
    let lowered = contents.to_lowercase();
    let Some(index) = lowered.find(needle) else {
        return String::new();
    };
    let lead: usize = lowered[..index]
        .chars()
        .rev()
        .take(24)
        .map(char::len_utf8)
        .sum();
    let begin = index.saturating_sub(lead);
    contents
        .get(begin..)
        .unwrap_or_default()
        .chars()
        .take(96)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 搜索主体：`load` 决定正文从哪里来（生产走 `host:fs`，测试注入假数据）。
///
/// 扫描结果由调用方传进来（不再自己递归列目录），正文走共享缓存 ——
/// 这是「每次按键全量扫盘」的正面修复。
fn search_with<F>(
    notes: &[NoteMeta],
    query: &str,
    cache: &mut ContentCache,
    mut load: F,
) -> Vec<Hit>
where
    F: FnMut(&NoteMeta) -> Result<String, CapabilityError>,
{
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return notes
            .iter()
            .map(|note| Hit {
                path: note.path.clone(),
                snippet: String::new(),
                score: 1,
            })
            .collect();
    }
    let mut hits = Vec::new();
    for note in notes.iter().take(MAX_SEARCH_FILES) {
        let path_hit = note.path.to_lowercase().contains(&needle);
        // 单个文档读失败（超大 / 非 UTF-8）不应让整次搜索失败，跳过即可。
        let contents = cached_contents(cache, note, || load(note)).unwrap_or_default();
        let body_hit = contents.to_lowercase().contains(&needle);
        if path_hit || body_hit {
            hits.push(Hit {
                path: note.path.clone(),
                snippet: if body_hit {
                    snippet(&contents, &needle)
                } else {
                    String::new()
                },
                score: if path_hit { 3 } else { 1 },
            });
        }
    }
    hits.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.path.cmp(&right.path))
    });
    hits
}

fn search_notes(
    context: &Context,
    query: &str,
    notes: &[NoteMeta],
    cache: &mut ContentCache,
) -> Vec<Hit> {
    search_with(notes, query, cache, |note| read_note(context, &note.path))
}

/// 把用户输入的标题清洗成一个合法的文件名（不含任何路径分隔符）。
fn file_name_for(title: &str) -> Result<String, CapabilityError> {
    let cleaned: String = title
        .trim()
        .chars()
        .filter(|character| {
            !character.is_control()
                && !matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        })
        .take(MAX_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    if cleaned.is_empty() {
        return Err(CapabilityError::bad_params("标题不能为空"));
    }
    Ok(if is_markdown(cleaned) {
        cleaned.to_string()
    } else {
        format!("{cleaned}.md")
    })
}

/// 在 `dir`（`None` = 根目录）里挑一个不冲突的路径。
fn unique_path(root: usize, dir: Option<&str>, name: String) -> Result<String, CapabilityError> {
    let join = |file: &str| match dir {
        Some(dir) => join_relative(dir, file),
        None => file.to_string(),
    };
    let exists = |candidate: &str| -> Result<bool, CapabilityError> {
        host::fs::exists(root, candidate).map_err(|error| CapabilityError::from_host(&error))
    };
    let first = join(&name);
    if !exists(&first)? {
        return Ok(first);
    }
    let stem = name.strip_suffix(".md").unwrap_or(&name);
    for index in 2..=99u32 {
        let candidate = join(&format!("{stem}-{index}.md"));
        if !exists(&candidate)? {
            return Ok(candidate);
        }
    }
    Err(CapabilityError::new(
        "too_many_duplicates",
        "同名文档超过 99 个，请换一个标题",
    ))
}

fn template_for(context: &Context, title: &str) -> String {
    let template = context.setting_text("template");
    let template = if template.trim().is_empty() {
        DEFAULT_TEMPLATE.to_string()
    } else {
        template
    };
    template.replace("{title}", title.trim())
}

/// 新建一篇文档；`dir` 为 `None` 时建在授权根目录。
fn create_note(
    context: &Context,
    dir: Option<&str>,
    title: &str,
    body: Option<&str>,
) -> Result<NoteMeta, CapabilityError> {
    let root = fs_root(context)?;
    let dir = dir.map(str::trim).filter(|dir| !dir.is_empty());
    if let Some(dir) = dir {
        validate_relative_path(dir, false)?;
    }
    let path = unique_path(root, dir, file_name_for(title)?)?;
    let contents = match body {
        Some(body) if !body.trim().is_empty() => body.to_string(),
        _ => template_for(context, title),
    };
    write_note(context, &path, &contents)?;
    Ok(NoteMeta {
        path,
        size: contents.len() as u64,
    })
}

/// 当前选中文档所在的目录（`None` = 根目录）。
fn current_dir(selected: &Option<String>) -> Option<String> {
    selected
        .as_ref()
        .and_then(|path| path.rsplit_once('/'))
        .map(|(dir, _)| dir.to_string())
}

/// 目录的展示名：根目录统一叫「根目录」。
fn dir_label(dir: &str) -> String {
    if dir.is_empty() {
        "根目录".to_string()
    } else {
        dir.to_string()
    }
}

/// 文档所在目录的展示名（根目录文档返回「根目录」）。
fn parent_dir_label(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir_label(dir),
        None => dir_label(""),
    }
}

// ---------------------------------------------------------------------------
// 递归文件树
// ---------------------------------------------------------------------------

/// 目录树的中间结构（只在渲染时构造，不进入插件状态）。
#[derive(Debug, Default)]
struct DirTree {
    dirs: BTreeMap<String, DirTree>,
    files: Vec<String>,
}

fn insert_note_path(tree: &mut DirTree, path: &str) {
    let mut cursor = tree;
    let mut segments = path.split('/').peekable();
    while let Some(segment) = segments.next() {
        if segments.peek().is_none() {
            cursor.files.push(segment.to_string());
            return;
        }
        cursor = cursor.dirs.entry(segment.to_string()).or_default();
    }
}

fn note_tree(notes: &[NoteMeta]) -> DirTree {
    let mut tree = DirTree::default();
    for note in notes {
        insert_note_path(&mut tree, &note.path);
    }
    tree
}

/// 目录数（统计卡用）：与文件树同一套去重口径。
fn directory_count(notes: &[NoteMeta]) -> usize {
    fn walk(tree: &DirTree, total: &mut usize) {
        for child in tree.dirs.values() {
            *total += 1;
            walk(child, total);
        }
    }
    let mut total = 0;
    walk(&note_tree(notes), &mut total);
    total
}

/// 全部目录的相对路径（按路径排序，新建下拉框用）。
fn all_dirs(notes: &[NoteMeta]) -> Vec<String> {
    fn walk(tree: &DirTree, prefix: &str, out: &mut Vec<String>) {
        for (name, child) in &tree.dirs {
            let path = join_relative(prefix, name);
            out.push(path.clone());
            walk(child, &path, out);
        }
    }
    let mut out = Vec::new();
    walk(&note_tree(notes), "", &mut out);
    out.sort();
    out
}

/// FNV-1a 64 位哈希：把任意路径稳定映射成 ASCII 节点 id。
///
/// 用稳定哈希而不是遍历序号，节点 id 在增删文件后依然指向同一篇文档，
/// 展开态与选中态因此不会因为别的文件变动而串位。`Transition` 的 key
/// 也走这里 —— 中文路径直接当 key 会让整棵树校验失败。
fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn tree_node_id(kind: &str, path: &str) -> String {
    format!("{kind}-{}", fnv1a_hex(path))
}

/// 把目录树转成协议里的 [`TreeNode`]，同时产出「节点 id → 相对路径」映射。
fn build_tree_nodes(
    tree: &DirTree,
    prefix: &str,
    expanded: &BTreeSet<String>,
    mapping: &mut Vec<(String, String)>,
) -> Vec<TreeNode> {
    let mut nodes = Vec::new();
    for (name, child) in &tree.dirs {
        let path = join_relative(prefix, name);
        let id = tree_node_id("dir", &path);
        let open = expanded.contains(&path);
        let children = build_tree_nodes(child, &path, expanded, mapping);
        mapping.push((id.clone(), path));
        nodes.push(ui::tree_node(
            id,
            name.clone(),
            Some(if open { "folder-open" } else { "folder" }),
            open,
            children,
        ));
    }
    let mut files = tree.files.clone();
    files.sort();
    for name in files {
        let path = join_relative(prefix, &name);
        let id = tree_node_id("file", &path);
        mapping.push((id.clone(), path));
        nodes.push(ui::tree_node(
            id,
            name,
            Some("file-text"),
            false,
            Vec::new(),
        ));
    }
    nodes
}

// ---------------------------------------------------------------------------
// 关联关系画布
// ---------------------------------------------------------------------------

/// 从 `[[wiki-link]]` 语法里抽取被引用的文档名（去掉 `.md` 后缀）。
fn wikilinks(contents: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = contents;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let target = after[..end].trim();
        if !target.is_empty() {
            links.push(target.trim_end_matches(".md").to_string());
        }
        rest = &after[end + 2..];
    }
    links
}

/// 把视图节点 id 翻译回相对路径。
fn lookup(mapping: &[(String, String)], id: &str) -> Option<String> {
    mapping
        .iter()
        .find(|(candidate, _)| candidate == id)
        .map(|(_, path)| path.clone())
}

/// 文档的「名字」部分（去掉目录与 `.md` 后缀），用于 `[[wiki-link]]` 匹配。
fn note_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

/// 把前 N 篇文档 + 它们之间的 `[[链接]]` 画成一张小型关联图。
fn relation_canvas(
    nodes: &[(String, String)],
    selected: Option<&str>,
    links: &BTreeSet<(usize, usize)>,
) -> Vec<DrawCmd> {
    if nodes.is_empty() {
        return Vec::new();
    }
    let columns = nodes.len().min(3);
    let rows = nodes.len().div_ceil(columns);
    let cell_width = CANVAS_WIDTH / columns as f32;
    let cell_height = CANVAS_HEIGHT / rows as f32;
    let centers: Vec<Point> = (0..nodes.len())
        .map(|index| Point {
            x: cell_width * (index % columns) as f32 + cell_width / 2.0,
            y: cell_height * (index / columns) as f32 + cell_height / 2.0,
        })
        .collect();

    let mut commands = Vec::new();
    for (from, to) in links {
        let (Some(from), Some(to)) = (centers.get(*from), centers.get(*to)) else {
            continue;
        };
        commands.push(DrawCmd::Line {
            from: *from,
            to: *to,
            color: ColorToken::Border,
            width: 1.0,
            hit_id: None,
        });
    }
    for (index, (hit_id, path)) in nodes.iter().enumerate() {
        let Some(center) = centers.get(index) else {
            continue;
        };
        let width = (cell_width - 24.0).clamp(60.0, 132.0);
        let x = (center.x - width / 2.0).clamp(0.0, CANVAS_WIDTH - width);
        let y = (center.y - GRAPH_NODE_HEIGHT / 2.0).clamp(0.0, CANVAS_HEIGHT - GRAPH_NODE_HEIGHT);
        let active = selected == Some(path.as_str());
        commands.push(DrawCmd::Rect {
            x,
            y,
            width,
            height: GRAPH_NODE_HEIGHT,
            fill: Some(ColorToken::Surface),
            stroke: Some(if active {
                ColorToken::Primary
            } else {
                ColorToken::Border
            }),
            corner_radius: GRAPH_NODE_RADIUS,
            hit_id: Some(hit_id.clone()),
        });
        // 文字垂直居中：按字号估算行高（`size * 1.4`），而不是偏上贴边。
        let label_height = GRAPH_LABEL_SIZE * 1.4;
        commands.push(DrawCmd::Text {
            position: Point {
                x: x + 8.0,
                y: y + (GRAPH_NODE_HEIGHT - label_height) / 2.0,
            },
            text: note_stem(path).chars().take(14).collect(),
            color: if active {
                ColorToken::Primary
            } else {
                ColorToken::Foreground
            },
            size: GRAPH_LABEL_SIZE,
            hit_id: None,
        });
    }
    commands
}

/// 关联图区域：画布与「还没有连线」两种状态靠 `Presence` 双向切换。
///
/// 外层 `Box` 负责视觉底托（内边距 / 圆角 / 描边 / `surface` 底色），
/// 画布本身与说明文字一起放在可见的那个 `Presence` 里。
fn graph_body(
    nodes: &[(String, String)],
    links: &BTreeSet<(usize, usize)>,
    selected: Option<&str>,
) -> ViewNode {
    let has_links = !links.is_empty();
    let canvas = ui::vstack_tight(vec![
        ui::canvas(
            "notes.content.graph",
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            relation_canvas(nodes, selected, links),
        ),
        ui::muted("点击节点可打开对应文档；连线表示 A 文档里引用了 B 文档"),
    ]);
    let hint =
        ui::muted("目录里还没有 [[wiki-link]] 引用；在任意文档里写下 [[另一篇]] 就会出现在这里");
    surface_box(
        None,
        Spacing::Sm,
        RadiusToken::Lg,
        false,
        ui::vstack_tight(vec![
            ui::presence("notes.content.graph-canvas", has_links, canvas),
            ui::presence("notes.content.graph-empty", !has_links, hint),
        ]),
    )
}

// ---------------------------------------------------------------------------
// 视图原语（协议 V2 语义糖）
// ---------------------------------------------------------------------------

/// 纯图标按钮：`label` 留空 + `icon` + `tooltip`，尺寸走 `ControlSize`。
fn icon_action(id: &str, icon: &str, tooltip: &str) -> ViewNode {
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
fn ghost_action(id: &str, label: &str) -> ViewNode {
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
fn labeled_select(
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
    }
}

/// 通用容器：`surface` 底色 + 1px 描边（可点击时带 id）。
fn surface_box(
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
        clickable,
        child: Box::new(child),
    }
}

/// 两端对齐的横向行（面包屑 / 工具条）。
fn toolbar(children: Vec<ViewNode>) -> ViewNode {
    ViewNode::HStack {
        gap: Spacing::Sm,
        align: StackAlign::Center,
        justify: StackJustify::Start,
        wrap: false,
        children,
    }
}

/// 严格截断到 `max_chars` 个字符（不加省略号，保证不超过协议上限）。
fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// 按字符数截断（中文按字算），超长时补省略号。
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = truncate_chars(text, max_chars);
    out.push('…');
    out
}

/// 人类可读的字节数（统计卡 / 角标 / 表格共用）。
fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= MIB {
        format!("{:.1} MB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// 单个字符在 `serde_json` 序列化后的最大字节数。
///
/// 普通字符按 UTF-8 长度算；双引号 / 反斜杠会转义成两字节，控制字符最长
/// 转义成 `\u00XX`（六字节）。按上界累加才能保证截断后的 props 一定达标。
fn escaped_len(character: char) -> usize {
    match character {
        '"' | '\\' => 2,
        '\u{0}'..='\u{1f}' => 6,
        _ => character.len_utf8(),
    }
}

/// 把正文裁到 [`PREVIEW_PROPS_BUDGET`] 以内（按 JSON 转义后的字节数计）。
///
/// 中文正文三个字节一个字：旧实现的 24 000 字符约 72 KB，超过 Widget props
/// 的 64 KiB 上限，整棵树会被宿主拒绝渲染 —— 这里改成按字节预算截断。
fn fit_preview(contents: &str) -> String {
    let mut used = 0;
    let mut out = String::new();
    for character in contents.chars() {
        let cost = escaped_len(character);
        if used + cost > PREVIEW_PROPS_BUDGET {
            break;
        }
        used += cost;
        out.push(character);
    }
    out
}

/// 目录下拉框的选项值：根目录是 `root`，其余是 `dir:<相对路径>`。
fn dest_value(dest: Option<&str>) -> String {
    match dest {
        None => ROOT_DEST_VALUE.to_string(),
        Some(dir) => format!("{DIR_DEST_PREFIX}{dir}"),
    }
}

/// 从下拉框的选项值还原目标目录（`None` = 根目录）。
fn dest_from_value(value: &str) -> Option<String> {
    value
        .strip_prefix(DIR_DEST_PREFIX)
        .map(str::to_string)
        .filter(|dir| !dir.is_empty())
}

/// 新建下拉框的选项：根目录 + 全部子目录（最多 [`MAX_MODAL_DIR_OPTIONS`] 个）。
fn dest_options(dirs: &[String]) -> Vec<ViewSelectOption> {
    let mut options = vec![ui::select_option(ROOT_DEST_VALUE, dir_label(""))];
    for dir in dirs.iter().take(MAX_MODAL_DIR_OPTIONS.saturating_sub(1)) {
        options.push(ui::select_option(
            format!("{DIR_DEST_PREFIX}{dir}"),
            dir.clone(),
        ));
    }
    options
}

/// 新建文档的预测路径说明（不落盘，只做提示）。
fn predicted_path(dest: Option<&str>, draft: &str) -> String {
    if draft.trim().is_empty() {
        return "填写标题后这里会显示将要创建的路径".to_string();
    }
    match file_name_for(draft) {
        Ok(name) => {
            let path = match dest {
                Some(dir) => join_relative(dir, &name),
                None => name,
            };
            format!("将创建：{path}")
        }
        Err(error) => error.message().to_string(),
    }
}

// ---------------------------------------------------------------------------
// 面包屑
// ---------------------------------------------------------------------------

/// 面包屑视图 + 「item id → 目录路径」映射。
struct Crumbs {
    view: ViewNode,
    dirs: Vec<(String, String)>,
}

/// 把相对路径变成面包屑：`根目录 › 工作 › 从这里开始.md`。
///
/// 末级（文件名）由宿主渲染成不可点击；其余段点击后设置新建目标目录。
/// 协议上限 16 段，层级过深时丢掉中间层，保留根 + 末尾若干段。
fn breadcrumb_view(path: &str) -> Crumbs {
    let segments: Vec<&str> = path.split('/').collect();
    let (file, dirs) = match segments.split_last() {
        Some((file, dirs)) => (*file, dirs),
        None => (path, &[][..]),
    };
    let mut mapping: Vec<(String, String)> = vec![("crumb-root".to_string(), String::new())];
    let mut items = vec![ui::breadcrumb_item("crumb-root", dir_label(""))];
    let keep = dirs.len().min(13);
    let start = dirs.len() - keep;
    for (index, dir) in dirs.iter().enumerate().skip(start) {
        let dir_path = dirs[..=index].join("/");
        let id = format!("crumb-{}", fnv1a_hex(&dir_path));
        mapping.push((id.clone(), dir_path));
        items.push(ui::breadcrumb_item(id, clip(dir, 120)));
    }
    items.push(ui::breadcrumb_item("crumb-file", clip(file, 120)));
    Crumbs {
        view: ui::breadcrumb("notes.crumbs", items),
        dirs: mapping,
    }
}

// ---------------------------------------------------------------------------
// 侧栏
// ---------------------------------------------------------------------------

/// 侧栏渲染输入的只读快照。
///
/// 把视图构造从宿主 `Context`（设置 / 文件系统）里解耦出来：侧栏只关心
/// 「当前插件状态 + 已经算好的文档列表」，因此可以纯函数单测。
struct SidebarState<'a> {
    query: &'a str,
    status: Option<&'a Status>,
    notes: &'a [NoteMeta],
    selected: Option<&'a str>,
    expanded: &'a BTreeSet<String>,
    hits: &'a [Hit],
}

/// 侧栏视图 + 两张「视图节点 id → 相对路径」映射。
struct SidebarView {
    view: ViewNode,
    tree: Vec<(String, String)>,
    hits: Vec<(String, String)>,
}

/// 在「id → 路径」映射里找出某个路径对应的节点 id（用于选中态）。
fn node_id_for(mapping: &[(String, String)], path: Option<&str>) -> Option<String> {
    let path = path?;
    mapping
        .iter()
        .find(|(_, candidate)| candidate == path)
        .map(|(id, _)| id.clone())
}

/// 侧栏的唯一构造入口：搜索框 + 纯图标新建 + 状态提示 + 干净的树 / 命中列表。
///
/// 新建表单已经搬进 `Modal`：侧栏不再常驻第二个输入框。
fn sidebar_view(state: &SidebarState<'_>) -> SidebarView {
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

// ---------------------------------------------------------------------------
// 新建文档 Modal / 空态概览
// ---------------------------------------------------------------------------

/// 统计卡：大数字 + 说明。
fn stat_card(value: usize, label: &str) -> ViewNode {
    surface_box(
        None,
        Spacing::Sm,
        RadiusToken::Md,
        false,
        ui::vstack_tight(vec![ui::section(value.to_string()), ui::muted(label)]),
    )
}

/// 「全部文档」只读表格（无事件、3 列、最多 [`MAX_TABLE_ROWS`] 行）。
fn notes_table(notes: &[NoteMeta]) -> ViewNode {
    let rows: Vec<Vec<String>> = notes
        .iter()
        .take(MAX_TABLE_ROWS)
        .map(|note| {
            vec![
                note_stem(&note.path).to_string(),
                parent_dir_label(&note.path),
                format_bytes(note.size),
            ]
        })
        .collect();
    ui::table(vec!["文档", "目录", "大小"], rows)
}

/// 「语法与用法」折叠面板（全插件唯一一处 `Accordion`）。
fn faq_accordion(open: &BTreeSet<String>) -> ViewNode {
    let syntax = "notes.content.faq.syntax";
    let usage = "notes.content.faq.usage";
    ui::accordion(
        "notes.content.faq",
        vec![
            ui::accordion_item(
                syntax,
                "Markdown 语法",
                open.contains(syntax),
                ui::vstack_tight(vec![
                    ui::muted(
                        "标题 `#`、粗体 `**`、斜体 `*`、列表 `-`、引用 `>`、行内代码 `` ` ``",
                    ),
                    ui::muted("`[[另一篇文档]]` 会被识别成文档关联，出现在「文档关联」画布里"),
                ]),
            ),
            ui::accordion_item(
                usage,
                "使用技巧",
                open.contains(usage),
                ui::vstack_tight(vec![
                    ui::muted("顶部搜索框按文件名与正文搜索，命中片段直接列在侧栏"),
                    ui::muted("面包屑点目录段可切换「新建文档」的目标目录，文件名一段不可点"),
                    ui::muted("「重新扫描」用于同步在别的编辑器里新增 / 删除的文件"),
                ]),
            ),
        ],
    )
}

// ---------------------------------------------------------------------------
// 视图
// ---------------------------------------------------------------------------

/// 正文编辑框（`Textarea` + 工具条上的保存 / 取消按钮）。
fn editor_node(value: &str) -> ViewNode {
    ViewNode::Textarea {
        id: "notes.content.editor".to_string(),
        value: value.to_string(),
        label: None,
        placeholder: Some("在这里写 Markdown 正文…".to_string()),
        rows: 18,
    }
}

impl NotesPlugin {
    /// 整页视图：左侧插件侧栏 + 右侧主内容区。
    fn render_body(&mut self, context: &Context) -> ViewNode {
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
    fn render_page(&mut self, context: &Context, notes: &[NoteMeta], hits: &[Hit]) -> ViewNode {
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

    /// 单篇文档：面包屑工具条 + 淡入过渡包住的正文（预览 / 编辑）。
    fn render_document(
        &mut self,
        context: &Context,
        notes: &[NoteMeta],
        path: &str,
    ) -> Vec<ViewNode> {
        let note = notes.iter().find(|note| note.path == path).cloned();
        let size = note.as_ref().map(|note| note.size).unwrap_or(0);
        let crumbs = breadcrumb_view(path);
        self.crumbs = crumbs.dirs;

        let mut header = vec![
            crumbs.view,
            ui::badge(format_bytes(size), ColorToken::Muted),
            ui::spacer(),
        ];
        if self.editing {
            header.push(ghost_action("notes.content.cancel", "取消"));
            header.push(icon_action("notes.content.save", "circle-check", "保存"));
        } else {
            header.push(icon_action("notes.content.edit", "scroll-text", "编辑"));
        }
        header.push(icon_action(
            "notes.content.refresh",
            "clock",
            "重新扫描目录",
        ));

        let mode = if self.editing { "edit" } else { "read" };
        let body = if self.editing {
            ui::vstack_tight(vec![
                editor_node(&self.editor),
                ui::muted("改动只有点「保存」后才会写回磁盘"),
            ])
        } else {
            match note {
                Some(note) => match self.preview_for(context, &note) {
                    Some(markdown) => ui::markdown_preview("notes.content.preview", markdown),
                    None => ui::error_text(format!("读取 {path} 失败：文件可能已被移动或删除")),
                },
                None => ui::error_text("这篇文档不在当前目录里，试试重新扫描"),
            }
        };
        // 外层按文档、内层按模式：切文档只播一次淡入，切模式也只播一次。
        let body = ui::transition(
            mode,
            TransitionKind::Fade,
            ui::transition(
                format!("doc-{}", fnv1a_hex(path)),
                TransitionKind::Fade,
                body,
            ),
        );

        vec![toolbar(header), ui::divider(), body]
    }

    /// 未选中文档时的概览：统计卡 + 最近文档 + 全部文档表格 + 说明 + 新建入口。
    fn render_overview(&mut self, context: &Context, notes: &[NoteMeta]) -> ViewNode {
        let limit = graph_node_limit(context);
        let links = self.link_count(context, notes, limit);
        let mut children = vec![
            ui::presence(
                "notes.content.empty",
                notes.is_empty(),
                ui::empty(
                    "目录里还没有 Markdown",
                    Some("点「新建文档」写下第一篇；已有一批文档时从下面的「全部文档」里挑一篇"),
                ),
            ),
            ui::grid(
                3,
                Spacing::Sm,
                vec![
                    stat_card(notes.len(), "文档"),
                    stat_card(directory_count(notes), "目录"),
                    stat_card(links, "关联"),
                ],
            ),
        ];

        let mut recent_cards = Vec::new();
        let recent: Vec<&NoteMeta> = self
            .recent
            .iter()
            .filter_map(|path| notes.iter().find(|note| &note.path == path))
            .take(MAX_RECENT_DOCS)
            .collect();
        let cards: Vec<ViewNode> = recent
            .iter()
            .map(|note| {
                let id = format!("notes.content.recent-{}", fnv1a_hex(&note.path));
                recent_cards.push((id.clone(), note.path.clone()));
                surface_box(
                    Some(&id),
                    Spacing::Sm,
                    RadiusToken::Md,
                    true,
                    ui::vstack_tight(vec![
                        ui::text(note_stem(&note.path).to_string()),
                        ui::muted(parent_dir_label(&note.path)),
                    ]),
                )
            })
            .collect();
        self.recent_cards = recent_cards;
        if !cards.is_empty() {
            children.push(ui::section("最近文档"));
            children.push(ui::grid(2, Spacing::Sm, cards));
        }

        children.push(ui::section("全部文档"));
        children.push(notes_table(notes));
        children.push(faq_accordion(&self.faq));
        children.push(ui::hstack(vec![
            ui::spacer(),
            icon_action("notes.content.refresh", "clock", "重新扫描目录"),
            ui::primary_button("notes.content.create", "新建文档"),
        ]));
        ui::vstack(children)
    }

    /// 关联图卡片（画布 + 说明 / 空态提示，靠 `Presence` 切换）。
    fn render_graph(&mut self, context: &Context, notes: &[NoteMeta], limit: usize) -> ViewNode {
        let nodes = graph_nodes(notes, limit);
        let links = self.relation_links(context, &nodes, notes);
        self.graph = nodes.clone();
        ui::card(
            "文档关联（[[wiki-link]]）",
            graph_body(&nodes, &links, self.selected.as_deref()),
        )
    }

    /// 新建文档 Modal：标题 + 目标目录 + 「创建后立即编辑」+ 预测路径 + 取消 / 创建。
    ///
    /// 宿主渲染层没有 `Esc`，所以必须给出显式「取消」；关闭按钮与遮罩点击
    /// 都会回传 `ModalClosed`，两条路径都清状态。
    fn render_create_modal(&mut self, notes: &[NoteMeta]) -> ViewNode {
        let options = dest_options(&all_dirs(notes));
        let values: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let selected = self.resolve_dest(&values);
        let predicted = predicted_path(self.modal_dest.as_deref(), &self.draft);
        let body = ui::vstack_tight(vec![
            ui::input(
                "notes.draft",
                self.draft.clone(),
                Some("标题"),
                Some("例如：周报 2026-W12"),
            ),
            labeled_select(
                "notes.create.dest",
                "目标目录",
                "根目录",
                options,
                &selected,
            ),
            ui::checkbox("notes.create.edit", "创建后立即进入编辑", self.create_edit),
            ui::muted(predicted),
            ui::hstack(vec![
                ui::spacer(),
                ui::ghost_button("notes.create-cancel", "取消"),
                ui::primary_button("notes.create", "创建"),
            ]),
        ]);
        ui::modal("notes.create-modal", self.creating, "新建文档", body)
    }

    // -----------------------------------------------------------------------
    // 状态与缓存
    // -----------------------------------------------------------------------

    fn snapshot_notes(&self) -> Vec<NoteMeta> {
        self.scan
            .as_ref()
            .map(|cache| cache.notes.clone())
            .unwrap_or_default()
    }

    /// 确保扫描缓存对当前授权根有效（换目录 / 手动刷新后失效）。
    fn ensure_notes(&mut self, context: &Context) -> Result<(), CapabilityError> {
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
    fn invalidate_scan(&mut self) {
        self.scan = None;
        self.invalidate_contents();
    }

    fn invalidate_contents(&mut self) {
        self.contents.clear();
        self.preview = None;
    }

    fn set_status(&mut self, status: Status) {
        self.status = Some(status);
    }

    /// 读正文：命中缓存就不碰磁盘。
    fn read_cached(&mut self, context: &Context, note: &NoteMeta) -> Option<String> {
        cached_contents(&mut self.contents, note, || read_note(context, &note.path))
    }

    /// 预览正文（按 `(路径, 字节数)` 缓存，且已按 props 预算截断）。
    fn preview_for(&mut self, context: &Context, note: &NoteMeta) -> Option<String> {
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
    fn relation_links(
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
    fn link_count(&mut self, context: &Context, notes: &[NoteMeta], limit: usize) -> usize {
        let nodes = graph_nodes(notes, limit);
        self.relation_links(context, &nodes, notes).len()
    }

    /// 打开一篇文档（预览模式，丢弃未保存的编辑缓冲）。
    fn open_note(&mut self, path: String) {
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

    fn start_edit(&mut self, context: &Context) {
        let Some(path) = self.selected.clone() else {
            return;
        };
        match read_note(context, &path) {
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

    fn save_edit(&mut self, context: &Context) {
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
    fn open_create(&mut self) {
        self.modal_dest = self
            .focus_dir
            .clone()
            .or_else(|| current_dir(&self.selected));
        self.creating = true;
    }

    fn close_create(&mut self) {
        self.creating = false;
        self.draft.clear();
    }

    fn create(&mut self, context: &Context) {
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
    fn resolve_dest(&mut self, values: &[String]) -> String {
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
    fn focus_from_crumb(&mut self, item_id: &str) {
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

/// 关联图的节点列表：`(命中区 id, 相对路径)`。
fn graph_nodes(notes: &[NoteMeta], limit: usize) -> Vec<(String, String)> {
    notes
        .iter()
        .take(limit)
        .enumerate()
        .map(|(index, note)| (format!("graph-{index}"), note.path.clone()))
        .collect()
}

/// 关联图节点数设置：`graph_nodes`（1–6），缺省 6。
fn graph_node_limit(context: &Context) -> usize {
    let value = context
        .setting_number("graph_nodes")
        .filter(|value| value.is_finite())
        .unwrap_or(GRAPH_NODE_DEFAULT);
    value.round().clamp(1.0, GRAPH_NODE_LIMIT as f64) as usize
}

fn error_view(context: &Context, error: &CapabilityError) -> ViewNode {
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

// ---------------------------------------------------------------------------
// 事件
// ---------------------------------------------------------------------------

impl NotesPlugin {
    fn handle_event(&mut self, context: &Context, event: &UiEvent) {
        match event {
            UiEvent::InputChanged { id, value } if id == "notes.query" => {
                // 输入框的 value 会回到视图里，超过协议上限会让整棵树校验失败。
                self.query = truncate_chars(value, MAX_QUERY_CHARS);
            }
            UiEvent::InputChanged { id, value } if id == "notes.draft" => {
                self.draft = truncate_chars(value, MAX_DRAFT_CHARS);
            }
            UiEvent::TextareaChanged { id, value } if id == "notes.content.editor" => {
                let clipped = truncate_chars(value, MAX_EDITOR_CHARS);
                if clipped.chars().count() < value.chars().count() {
                    self.set_status(Status::error(format!(
                        "编辑器最多 {MAX_EDITOR_CHARS} 字符，超出部分已截断；更长请用外部编辑器"
                    )));
                }
                self.editor = clipped;
            }
            UiEvent::ButtonClick { id } if id == "notes.create-toggle" => self.open_create(),
            UiEvent::ButtonClick { id } if id == "notes.content.create" => self.open_create(),
            UiEvent::ButtonClick { id } if id == "notes.create-cancel" => self.close_create(),
            UiEvent::ButtonClick { id } if id == "notes.create" => self.create(context),
            UiEvent::ButtonClick { id } if id == "notes.content.edit" => self.start_edit(context),
            UiEvent::ButtonClick { id } if id == "notes.content.save" => self.save_edit(context),
            UiEvent::ButtonClick { id } if id == "notes.content.cancel" => {
                self.editing = false;
                self.editor.clear();
                self.status = None;
            }
            UiEvent::ButtonClick { id } if id == "notes.content.refresh" => {
                self.invalidate_scan();
                self.set_status(Status::ok("已重新扫描目录"));
            }
            UiEvent::ModalClosed { id } if id == "notes.create-modal" => self.close_create(),
            UiEvent::CheckboxChanged { id, checked } if id == "notes.create.edit" => {
                self.create_edit = *checked;
            }
            UiEvent::SelectChanged { id, value } if id == "notes.create.dest" => {
                self.modal_dest = dest_from_value(value);
            }
            UiEvent::BreadcrumbClick { id, item_id } if id == "notes.crumbs" => {
                self.focus_from_crumb(item_id);
            }
            UiEvent::AccordionToggled {
                id,
                item_id,
                expanded,
            } if id == "notes.content.faq" => {
                if *expanded {
                    self.faq.insert(item_id.clone());
                } else {
                    self.faq.remove(item_id);
                }
            }
            UiEvent::BoxClick { id } => {
                if let Some(path) = lookup(&self.recent_cards, id) {
                    self.open_note(path);
                }
            }
            UiEvent::ListItemSelected { id, item_id } if id == "notes.list" => {
                if let Some(path) = lookup(&self.hits, item_id) {
                    self.open_note(path);
                }
            }
            UiEvent::TreeNodeSelected { id, node_id } if id == "notes.tree" => {
                if let Some(path) = lookup(&self.tree, node_id) {
                    self.open_note(path);
                }
            }
            UiEvent::TreeNodeToggled {
                id,
                node_id,
                expanded,
            } if id == "notes.tree" => {
                if let Some(path) = lookup(&self.tree, node_id) {
                    if *expanded {
                        self.expanded.insert(path);
                    } else {
                        self.expanded.remove(&path);
                    }
                }
            }
            UiEvent::CanvasClick {
                id,
                hit_id: Some(hit_id),
            } if id == "notes.content.graph" => {
                if let Some(path) = lookup(&self.graph, hit_id) {
                    self.open_note(path);
                }
            }
            _ => {}
        }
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
fn query_param(params: &serde_json::Value) -> Option<String> {
    if let Some(text) = params.as_str() {
        return Some(text.to_string());
    }
    ["query", "q", "keyword"]
        .into_iter()
        .find_map(|key| params.get(key).and_then(serde_json::Value::as_str))
        .map(str::to_string)
}

/// 能力参数里的标题：`{"title": …}` / `{"name": …}` / 裸字符串。
fn title_param(params: &serde_json::Value) -> Option<String> {
    if let Some(text) = params.as_str() {
        return Some(text.to_string());
    }
    ["title", "name"]
        .into_iter()
        .find_map(|key| params.get(key).and_then(serde_json::Value::as_str))
        .map(str::to_string)
}

export_plugin!(NotesPlugin);

#[cfg(test)]
mod tests {
    use super::{
        breadcrumb_view, build_tree_nodes, cached_contents, clip, current_dir, dest_options,
        dest_value, directory_count, faq_accordion, file_name_for, fit_preview, format_bytes,
        graph_body, graph_node_limit, insert_note_path, is_markdown, note_stem, note_tree,
        notes_table, parent_dir_label, predicted_path, query_param, relation_canvas, search_with,
        sidebar_view, snippet, title_param, tree_node_id, validate_relative_path, wikilinks,
        ContentCache, DirTree, Hit, NoteMeta, NotesPlugin, SidebarState, PREVIEW_PROPS_BUDGET,
    };
    use melody_plugin_sdk::{SettingValue, SettingsValues, Spacing, TransitionKind, ViewNode};
    use std::collections::BTreeSet;

    fn note(path: &str) -> NoteMeta {
        NoteMeta {
            path: path.to_string(),
            size: 12,
        }
    }

    fn sized(path: &str, size: u64) -> NoteMeta {
        NoteMeta {
            path: path.to_string(),
            size,
        }
    }

    /// 构造一个只带设置的 `Context`（原生测试里宿主能力一律返回错误）。
    fn test_context(settings: &[(&str, SettingValue)]) -> melody_plugin_sdk::Context {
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
    fn control_ids(view: &ViewNode) -> Vec<String> {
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
            ViewNode::Scroll { child } | ViewNode::Card { child, .. } => {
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
            ViewNode::Page { sidebar, content } => {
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
    fn texts(view: &ViewNode) -> Vec<String> {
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
            ViewNode::Scroll { child } | ViewNode::Card { child, .. } => collect_texts(child, out),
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
            ViewNode::Textarea { value, .. } | ViewNode::Input { value, .. } => {
                out.push(value.clone())
            }
            ViewNode::Page { sidebar, content } => {
                if let Some(sidebar) = sidebar {
                    collect_texts(sidebar, out);
                }
                collect_texts(content, out);
            }
            _ => {}
        }
    }

    /// 取出某个 `Presence` 节点（用于断言显隐状态）。
    fn presence<'a>(view: &'a ViewNode, id: &str) -> Option<(&'a str, bool, &'a ViewNode)> {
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

    fn walk<'a>(view: &'a ViewNode, visit: &mut impl FnMut(&'a ViewNode)) {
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
            ViewNode::Scroll { child }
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
            ViewNode::Page { sidebar, content } => {
                if let Some(sidebar) = sidebar {
                    walk(sidebar, visit);
                }
                walk(content, visit);
            }
            _ => {}
        }
    }

    fn sidebar_for(notes: &[NoteMeta], expanded: &BTreeSet<String>) -> ViewNode {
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

    #[test]
    fn markdown_names_are_recognised_case_insensitively() {
        assert!(is_markdown("a.md"));
        assert!(is_markdown("A.MD"));
        assert!(!is_markdown("a.txt"));
        assert!(!is_markdown("md"));
        assert_eq!(note_stem("日报.md"), "日报");
        assert_eq!(note_stem("日记/2026-12.md"), "2026-12");
        assert_eq!(note_stem("日报"), "日报");
    }

    #[test]
    fn file_names_are_sanitised_into_flat_markdown() {
        assert_eq!(
            file_name_for("  周报 2026-W12  ").ok().as_deref(),
            Some("周报 2026-W12.md")
        );
        assert_eq!(file_name_for("a/b\\c.md").ok().as_deref(), Some("abc.md"));
        assert_eq!(
            file_name_for("...hidden").ok().as_deref(),
            Some("hidden.md")
        );
        assert!(file_name_for("   ").is_err());
        assert!(file_name_for("///").is_err());
    }

    #[test]
    fn relative_sub_paths_are_accepted_but_unsafe_ones_rejected() {
        // 安全的多级相对路径。
        for path in ["a.md", "日记/2026-12.md", "projects/melody/notes/壳层.md"] {
            assert!(
                validate_relative_path(path, true).is_ok(),
                "应当接受：{path}"
            );
        }
        // 目录（新建文档时用来定位目标目录）不要求 `.md` 后缀。
        assert!(validate_relative_path("日记/2026", false).is_ok());

        for path in [
            "",
            "/etc/passwd",
            "../secret.md",
            "日记/../../secret.md",
            "./a.md",
            "日记//a.md",
            "日记\\a.md",
            ".obsidian/a.md",
            "日记/.hidden.md",
            "a.txt",
            "日记/a",
        ] {
            assert!(
                validate_relative_path(path, true).is_err(),
                "应当拒绝：{path}"
            );
        }
    }

    #[test]
    fn nested_paths_build_a_real_folder_tree() {
        let notes = vec![
            note("ArcMD/壳层.md"),
            note("ArcMD/插件/规范.md"),
            note("日记/2026-12.md"),
            note("root.md"),
        ];
        let mut expanded = BTreeSet::new();
        expanded.insert("ArcMD".to_string());
        let mut mapping = Vec::new();
        let nodes = build_tree_nodes(&note_tree(&notes), "", &expanded, &mut mapping);

        // 目录在前、文件在后；根目录下两个文件夹 + 一篇 root.md。
        let labels: Vec<String> = nodes.iter().map(|node| node.label.clone()).collect();
        assert_eq!(labels, vec!["ArcMD", "日记", "root.md"]);

        let arcmd = &nodes[0];
        assert!(arcmd.expanded, "展开态必须来自记忆集合");
        assert_eq!(arcmd.icon.as_deref(), Some("folder-open"));
        assert_eq!(
            arcmd
                .children
                .iter()
                .map(|node| node.label.as_str())
                .collect::<Vec<_>>(),
            vec!["插件", "壳层.md"]
        );
        // 未展开的目录仍带完整子树（渲染器只按 expanded 决定是否画出来）。
        let diary = &nodes[1];
        assert!(!diary.expanded);
        assert_eq!(diary.children.len(), 1);

        // 映射覆盖全部目录与文件，且 id 唯一、全为 ASCII。
        assert_eq!(mapping.len(), 7);
        let ids: BTreeSet<&String> = mapping.iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), mapping.len());
        assert!(mapping.iter().all(|(id, _)| id.is_ascii()));
        assert!(mapping.iter().any(|(_, path)| path == "ArcMD/插件/规范.md"));
        // 稳定哈希：同一路径的 id 不随遍历顺序变化。
        assert_eq!(
            tree_node_id("file", "ArcMD/壳层.md"),
            tree_node_id("file", "ArcMD/壳层.md")
        );
        assert_ne!(
            tree_node_id("file", "a.md"),
            tree_node_id("dir", "a.md"),
            "目录与文件必须落在不同 id 空间"
        );

        // 统计卡与新建目录下拉框共用同一套目录口径。
        assert_eq!(directory_count(&notes), 3);
        let dirs = super::all_dirs(&notes);
        assert_eq!(dirs, vec!["ArcMD", "ArcMD/插件", "日记"]);
        let options = dest_options(&dirs);
        assert_eq!(options.len(), 4, "根目录 + 三个子目录");
        assert_eq!(options[0].value, "root");
        assert_eq!(options[1].value, "dir:ArcMD");
        assert_eq!(dest_value(None), "root");
        assert_eq!(dest_value(Some("ArcMD/插件")).as_str(), "dir:ArcMD/插件");
        assert_eq!(
            super::dest_from_value("dir:ArcMD/插件").as_deref(),
            Some("ArcMD/插件")
        );
        assert_eq!(super::dest_from_value("root"), None);
    }

    #[test]
    fn empty_tree_and_flat_tree_are_handled() {
        let mut empty = DirTree::default();
        let mut mapping = Vec::new();
        assert!(build_tree_nodes(&empty, "", &BTreeSet::new(), &mut mapping).is_empty());
        assert!(mapping.is_empty());

        insert_note_path(&mut empty, "a.md");
        insert_note_path(&mut empty, "b.md");
        let nodes = build_tree_nodes(&empty, "", &BTreeSet::new(), &mut mapping);
        assert_eq!(
            nodes
                .iter()
                .map(|node| node.label.as_str())
                .collect::<Vec<_>>(),
            vec!["a.md", "b.md"]
        );
    }

    #[test]
    fn current_directory_follows_the_selected_note() {
        assert_eq!(current_dir(&None), None);
        assert_eq!(
            current_dir(&Some("root.md".to_string())),
            None,
            "根目录文档的新建目标就是根目录"
        );
        assert_eq!(
            current_dir(&Some("ArcMD/插件/规范.md".to_string())).as_deref(),
            Some("ArcMD/插件")
        );
    }

    #[test]
    fn wikilinks_are_extracted_and_tolerate_broken_syntax() {
        assert_eq!(
            wikilinks("见 [[日报]] 与 [[周报.md]]，还有 [[ ]]"),
            vec!["日报".to_string(), "周报".to_string()]
        );
        assert!(wikilinks("没有链接").is_empty());
        assert!(wikilinks("[[未闭合").is_empty());
    }

    #[test]
    fn snippets_are_character_safe() {
        let contents = "标题\n\n这是一段很长的中文正文，用来验证搜索结果的片段不会切断 UTF-8。";
        let found = snippet(contents, "中文正文");
        assert!(found.contains("中文正文"));
        // 片段是「命中位置前后若干字符」，再做空白归一，长度必须有上限。
        assert!(found.chars().count() <= 96, "片段过长：{found}");
        // 不存在的关键词不产生片段。
        assert_eq!(snippet(contents, "不存在的词"), "");
        assert_eq!(snippet("abc", "zzz"), "");
    }

    #[test]
    fn capability_params_accept_objects_and_bare_strings() {
        assert_eq!(
            query_param(&serde_json::json!({ "query": "rust" })).as_deref(),
            Some("rust")
        );
        assert_eq!(
            query_param(&serde_json::json!("rust")).as_deref(),
            Some("rust")
        );
        assert_eq!(
            title_param(&serde_json::json!({ "name": "周报" })).as_deref(),
            Some("周报")
        );
        assert!(title_param(&serde_json::json!({})).is_none());
    }

    #[test]
    fn breadcrumbs_map_every_directory_and_keep_the_file_last() {
        let crumbs = breadcrumb_view("工作/2026/周报.md");
        let labels = texts(&crumbs.view);
        assert_eq!(labels, vec!["根目录", "工作", "2026", "周报.md"]);
        assert_eq!(crumbs.dirs.len(), 3);
        // 根目录 → 空串（回到授权根），目录 → 真实相对路径。
        assert_eq!(crumbs.dirs[0].1, "");
        assert!(crumbs.dirs.iter().any(|(_, dir)| dir == "工作/2026"));
        // item id 必须全为 ASCII（中文路径不能直接当 id）。
        assert!(crumbs.dirs.iter().all(|(id, _)| id.is_ascii()));
        // 末级只作为展示，不在「可点击目录」映射里。
        assert!(crumbs.dirs.iter().all(|(id, _)| id != "crumb-file"));
        assert!(crumbs.view.validate().is_ok(), "面包屑必须能通过协议校验");

        // 层级超过 16 段时被裁到上限内，且仍保留末级文件名。
        let deep = format!("{}/deep.md", vec!["层"; 30].join("/"));
        let deep_crumbs = breadcrumb_view(&deep);
        let deep_labels = texts(&deep_crumbs.view);
        assert_eq!(deep_labels.len(), 15, "根目录 + 13 层目录 + 文件名");
        assert_eq!(
            deep_labels.last().map(String::as_str),
            Some("deep.md"),
            "末级必须保留文件名"
        );
        assert!(deep_crumbs.view.validate().is_ok());
    }

    #[test]
    fn sidebar_is_a_search_box_plus_icon_button_and_status_presence() {
        let notes = vec![note("工作/从这里开始.md")];
        let expanded = BTreeSet::new();
        let view = sidebar_for(&notes, &expanded);
        let ids = control_ids(&view);
        assert!(ids.contains(&"notes.query".to_string()), "搜索框常驻");
        assert!(ids.contains(&"notes.create-toggle".to_string()));
        // 新建表单已经搬进 Modal：侧栏不再出现输入框与创建按钮。
        assert!(!ids.contains(&"notes.draft".to_string()), "{ids:?}");
        assert!(!ids.contains(&"notes.create".to_string()), "{ids:?}");
        assert!(ids.contains(&"notes.status".to_string()));
        // 没有状态时 `Presence` 不可见，但子树仍然合法。
        let (_, visible, _) = presence(&view, "notes.status").unwrap_or(("", true, &view));
        assert!(!visible, "没有状态时不显示提示条");
        assert!(view.validate().is_ok());

        // 侧栏的图标按钮是纯图标 + tooltip，尺寸走 Sm。
        let mut icon = None;
        walk(&view, &mut |node| {
            if let ViewNode::Button {
                id,
                label,
                icon: name,
                tooltip,
                size,
                ..
            } = node
            {
                if id == "notes.create-toggle" {
                    icon = Some((label.clone(), name.clone(), tooltip.clone(), *size));
                }
            }
        });
        assert_eq!(
            icon,
            Some((
                String::new(),
                Some("notebook".to_string()),
                Some("新建文档".to_string()),
                melody_plugin_sdk::ControlSize::Sm,
            ))
        );
    }

    #[test]
    fn status_alert_switches_between_success_and_danger() {
        let notes = vec![note("a.md")];
        let expanded = BTreeSet::new();
        let ok = super::Status::ok("已保存 a.md");
        let view = sidebar_view(&SidebarState {
            query: "",
            status: Some(&ok),
            notes: &notes,
            selected: None,
            expanded: &expanded,
            hits: &[],
        });
        let (_, visible, child) =
            presence(&view.view, "notes.status").unwrap_or(("", false, &view.view));
        assert!(visible, "有状态时必须显示提示条");
        match child {
            ViewNode::Alert { tone, title, .. } => {
                assert_eq!(*tone, melody_plugin_sdk::ColorToken::Success);
                assert_eq!(title, "已保存 a.md");
            }
            other => panic!("状态条必须是 Alert，得到 {}", other.kind()),
        }

        let failed = super::Status::error("保存失败");
        let view = sidebar_view(&SidebarState {
            query: "",
            status: Some(&failed),
            notes: &notes,
            selected: None,
            expanded: &expanded,
            hits: &[],
        });
        let (_, _, child) = presence(&view.view, "notes.status").unwrap_or(("", false, &view.view));
        match child {
            ViewNode::Alert { tone, .. } => {
                assert_eq!(*tone, melody_plugin_sdk::ColorToken::Danger)
            }
            other => panic!("状态条必须是 Alert，得到 {}", other.kind()),
        }
    }

    #[test]
    fn sidebar_footer_is_a_light_count_without_absolute_paths() {
        let notes = vec![note("a.md"), note("b.md")];
        let expanded = BTreeSet::new();
        let view = sidebar_for(&notes, &expanded);
        let texts = texts(&view);
        assert!(
            texts.iter().any(|text| text == "共 2 篇文档"),
            "侧栏底部应当只展示轻量计数：{texts:?}"
        );
        for text in texts {
            assert!(!text.contains("授权目录"), "侧栏不应当裸挂调试行：{text}");
            assert!(!text.starts_with('/'), "侧栏不应当裸挂绝对路径：{text}");
        }
    }

    #[test]
    fn graph_body_switches_between_canvas_and_hint_by_presence() {
        let nodes = vec![
            ("graph-0".to_string(), "a.md".to_string()),
            ("graph-1".to_string(), "b.md".to_string()),
        ];
        let no_links = BTreeSet::new();
        let quiet = graph_body(&nodes, &no_links, None);
        let ids = control_ids(&quiet);
        assert!(ids.contains(&"notes.content.graph-empty".to_string()));
        assert!(ids.contains(&"notes.content.graph-canvas".to_string()));
        let (_, canvas_visible, _) =
            presence(&quiet, "notes.content.graph-canvas").unwrap_or(("", true, &quiet));
        let (_, hint_visible, _) =
            presence(&quiet, "notes.content.graph-empty").unwrap_or(("", false, &quiet));
        assert!(!canvas_visible, "没有连线时不挂载画布");
        assert!(hint_visible, "没有连线时显示提示");
        assert!(texts(&quiet).iter().any(|text| text.contains("wiki-link")));

        let mut links = BTreeSet::new();
        links.insert((0usize, 1usize));
        let drawn = graph_body(&nodes, &links, Some("a.md"));
        assert!(control_ids(&drawn).contains(&"notes.content.graph".to_string()));
        let (_, canvas_visible, _) =
            presence(&drawn, "notes.content.graph-canvas").unwrap_or(("", false, &drawn));
        let (_, hint_visible, _) =
            presence(&drawn, "notes.content.graph-empty").unwrap_or(("", true, &drawn));
        assert!(canvas_visible);
        assert!(!hint_visible);
        assert!(drawn.validate().is_ok());
    }

    #[test]
    fn graph_node_labels_are_vertically_centered() {
        let nodes = vec![
            ("graph-0".to_string(), "a.md".to_string()),
            ("graph-1".to_string(), "b.md".to_string()),
        ];
        let mut links = BTreeSet::new();
        links.insert((0usize, 1usize));
        let commands = relation_canvas(&nodes, Some("a.md"), &links);
        assert_eq!(
            commands.len(),
            1 + nodes.len() * 2,
            "一条连线 + 每个节点一个矩形与一段文字"
        );

        let mut rect: Option<(f32, f32)> = None;
        let mut checked = 0;
        for command in &commands {
            match command {
                melody_plugin_sdk::DrawCmd::Rect { y, height, .. } => rect = Some((*y, *height)),
                melody_plugin_sdk::DrawCmd::Text { position, size, .. } => {
                    let Some((top, height)) = rect else {
                        continue;
                    };
                    let centered = top + (height - size * 1.4) / 2.0;
                    assert!(
                        (position.y - centered).abs() < 0.01,
                        "节点文字必须按字号垂直居中"
                    );
                    checked += 1;
                }
                _ => {}
            }
        }
        assert_eq!(checked, nodes.len());
    }

    #[test]
    fn hit_results_keep_their_own_ids() {
        // 搜索态下侧栏展示命中列表，树映射必须清空（否则事件会串到旧树上）。
        let notes = vec![note("a.md")];
        let expanded = BTreeSet::new();
        let hits = vec![Hit {
            path: "a.md".to_string(),
            snippet: "正文".to_string(),
            score: 3,
        }];
        let view = sidebar_view(&SidebarState {
            query: "a",
            status: None,
            notes: &notes,
            selected: Some("a.md"),
            expanded: &expanded,
            hits: &hits,
        });
        assert!(view.tree.is_empty());
        assert_eq!(view.hits.len(), 1);
        assert!(control_ids(&view.view).contains(&"notes.list".to_string()));
    }

    // -----------------------------------------------------------------------
    // V2 契约 / 缺陷修复
    // -----------------------------------------------------------------------

    /// 编译期契约：SDK 必须已经带上 V2 构造器，产物必须能通过协议校验。
    #[test]
    fn sdk_exposes_the_plugin_ui_v2_contract() {
        let view = melody_plugin_sdk::ui::page(
            Some(melody_plugin_sdk::ui::vstack(vec![
                melody_plugin_sdk::ui::hstack(vec![
                    melody_plugin_sdk::ui::heading("文档库"),
                    melody_plugin_sdk::ui::spacer(),
                    melody_plugin_sdk::ui::icon_button("contract.new", "notebook"),
                ]),
                melody_plugin_sdk::ui::presence(
                    "contract.status",
                    true,
                    melody_plugin_sdk::ui::alert(
                        "已保存",
                        None,
                        melody_plugin_sdk::ColorToken::Success,
                    ),
                ),
                melody_plugin_sdk::ui::tree("contract.tree", Vec::new(), None),
            ])),
            melody_plugin_sdk::ui::vstack(vec![
                melody_plugin_sdk::ui::breadcrumb(
                    "contract.crumbs",
                    vec![
                        melody_plugin_sdk::ui::breadcrumb_item("contract.root", "根目录"),
                        melody_plugin_sdk::ui::breadcrumb_item("contract.file", "a.md"),
                    ],
                ),
                melody_plugin_sdk::ui::grid(
                    3,
                    Spacing::Sm,
                    vec![
                        melody_plugin_sdk::ui::clickable_box(
                            "contract.card",
                            Spacing::Sm,
                            melody_plugin_sdk::RadiusToken::Md,
                            melody_plugin_sdk::ui::text("卡片"),
                        ),
                        melody_plugin_sdk::ui::skeleton(
                            Some(40.0),
                            12.0,
                            melody_plugin_sdk::RadiusToken::Sm,
                        ),
                        melody_plugin_sdk::ui::avatar("星音", 24.0),
                    ],
                ),
                melody_plugin_sdk::ui::table(vec!["文档"], vec![vec!["a.md"]]),
                melody_plugin_sdk::ui::accordion(
                    "contract.faq",
                    vec![melody_plugin_sdk::ui::accordion_item(
                        "contract.faq.one",
                        "说明",
                        false,
                        melody_plugin_sdk::ui::text("内容"),
                    )],
                ),
                melody_plugin_sdk::ui::transition(
                    "contract-a",
                    TransitionKind::Fade,
                    melody_plugin_sdk::ui::modal(
                        "contract.modal",
                        false,
                        "新建",
                        melody_plugin_sdk::ui::vstack(vec![
                            melody_plugin_sdk::ui::checkbox("contract.check", "启用", true),
                            melody_plugin_sdk::ui::select(
                                "contract.select",
                                None,
                                vec![melody_plugin_sdk::ui::select_option("root", "根目录")],
                                Some("root"),
                            ),
                        ]),
                    ),
                ),
            ]),
        );
        match view.validate() {
            Ok(()) => {}
            Err(error) => panic!("V2 契约视图校验失败：{error}"),
        }
    }

    /// 缺陷 1：中文正文按字节截断，3 万字也必须落在 Widget props 预算内。
    #[test]
    fn preview_of_thirty_thousand_chinese_chars_stays_within_the_props_budget() {
        let body = "中".repeat(30_000);
        let markdown = fit_preview(&body);
        assert!(
            markdown.chars().count() < 30_000,
            "超长正文必须被截断，实际 {}",
            markdown.chars().count()
        );
        assert!(
            markdown.len() <= PREVIEW_PROPS_BUDGET,
            "截断后仍超过预算：{} 字节",
            markdown.len()
        );

        let node = melody_plugin_sdk::ui::markdown_preview("notes.content.preview", markdown);
        let ViewNode::Widget { props, .. } = &node else {
            panic!("markdown-preview 必须是 widget");
        };
        let encoded = serde_json::to_vec(props).unwrap_or_default();
        assert!(
            encoded.len() <= 64 * 1024,
            "props 序列化后 {} 字节，超过 64 KiB",
            encoded.len()
        );
        assert!(node.validate().is_ok(), "截断后的预览必须能通过校验");

        // 转义字符同样按上界计算：全是引号 / 换行也不能超。
        let escaped = "\"\n".repeat(20_000);
        let markdown = fit_preview(&escaped);
        let node = melody_plugin_sdk::ui::markdown_preview("notes.content.preview", markdown);
        assert!(node.validate().is_ok());
        // 短正文原样保留。
        assert_eq!(fit_preview("# 标题\n\n正文"), "# 标题\n\n正文");
    }

    /// 缺陷 2：搜索复用扫描结果与正文缓存，同一批文件只读一次。
    #[test]
    fn search_reuses_the_scan_result_and_the_content_cache() {
        let notes = vec![note("a.md"), note("b.md"), note("c.md")];
        let mut cache = ContentCache::default();
        let mut loads = 0;
        let first = search_with(&notes, "正文", &mut cache, |note| {
            loads += 1;
            Ok(format!("正文在 {}", note.path))
        });
        assert_eq!(loads, notes.len(), "第一次搜索每篇读一次");
        assert_eq!(first.len(), notes.len());

        let second = search_with(&notes, "正文", &mut cache, |note| {
            loads += 1;
            Ok(format!("正文在 {}", note.path))
        });
        assert_eq!(loads, notes.len(), "第二次搜索必须全部命中缓存");
        assert_eq!(first, second);

        // 空查询不读正文，只按文件名列出（侧栏清空搜索框时的路径）。
        let list = search_with(&notes, "   ", &mut cache, |note| {
            loads += 1;
            Ok(note.path.clone())
        });
        assert_eq!(list.len(), notes.len());
        assert_eq!(loads, notes.len(), "空查询不应该读任何正文");

        // 文件变化（size 不同）后必须重读。
        let mut changed = notes.clone();
        if let Some(first) = changed.first_mut() {
            first.size = 999;
        }
        let _ = search_with(&changed, "正文", &mut cache, |note| {
            loads += 1;
            Ok(format!("正文在 {}", note.path))
        });
        assert_eq!(loads, notes.len() + 1, "只有变化的那篇需要重读");
    }

    #[test]
    fn content_cache_is_keyed_by_size_and_can_be_cleared() {
        let mut cache = ContentCache::default();
        let mut loads = 0;
        let small = sized("a.md", 10);
        for _ in 0..3 {
            let text = cached_contents(&mut cache, &small, || {
                loads += 1;
                Ok("正文".to_string())
            });
            assert_eq!(text.as_deref(), Some("正文"));
        }
        assert_eq!(loads, 1, "同 size 必须命中缓存");
        assert!(cache.get("a.md", 10).is_some());
        assert!(cache.get("a.md", 11).is_none(), "size 变化即失效");

        cache.clear();
        assert!(cache.get("a.md", 10).is_none());
        // 读取失败不写缓存，也不会让搜索整体失败。
        let missing = sized("missing.md", 1);
        let mut failures = 0;
        let text = cached_contents(&mut cache, &missing, || {
            failures += 1;
            Err(melody_plugin_sdk::CapabilityError::new("io", "读不到"))
        });
        assert!(text.is_none());
        assert_eq!(failures, 1);
        let _ = cached_contents(&mut cache, &missing, || {
            failures += 1;
            Err(melody_plugin_sdk::CapabilityError::new("io", "读不到"))
        });
        assert_eq!(failures, 2, "失败结果不缓存，下次会重试");
    }

    /// 缺陷 3：Modal 的取消 / 关闭只动视图状态，不写盘。
    #[test]
    fn modal_close_and_cancel_only_touch_view_state() {
        let context = test_context(&[("root", SettingValue::Text("/tmp/notes".to_string()))]);
        let mut plugin = NotesPlugin {
            creating: true,
            draft: "周报".to_string(),
            focus_dir: Some("工作".to_string()),
            scan: Some(super::ScanCache {
                root: "/tmp/notes".to_string(),
                notes: vec![note("工作/a.md")],
            }),
            ..NotesPlugin::default()
        };

        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::ModalClosed {
                id: "notes.create-modal".to_string(),
            },
        );
        assert!(!plugin.creating, "关闭按钮 / 遮罩点击必须关掉 Modal");
        assert!(plugin.draft.is_empty(), "关闭时必须清掉标题草稿");
        assert_eq!(
            plugin.snapshot_notes().len(),
            1,
            "开关 Modal 不能让扫描缓存失效（也就是不碰磁盘）"
        );

        // 打开 Modal 同样只改视图状态，并把目标目录预设成面包屑选中的目录。
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::ButtonClick {
                id: "notes.create-toggle".to_string(),
            },
        );
        assert!(plugin.creating);
        assert_eq!(plugin.modal_dest.as_deref(), Some("工作"));
        assert_eq!(plugin.snapshot_notes().len(), 1);

        plugin.creating = true;
        plugin.draft = "周报".to_string();
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::ButtonClick {
                id: "notes.create-cancel".to_string(),
            },
        );
        assert!(!plugin.creating, "取消按钮必须关掉 Modal");
        assert!(plugin.draft.is_empty());

        // 其它浮层的关闭事件不能误伤本插件的 Modal。
        plugin.creating = true;
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::ModalClosed {
                id: "other.modal".to_string(),
            },
        );
        assert!(plugin.creating);
    }

    /// 真实页面（生产构造路径）：侧栏 + 内容区 + Modal + 关联图必须整体合法。
    #[test]
    fn real_page_builds_a_valid_v2_tree() {
        let notes = vec![
            note("工作/从这里开始.md"),
            sized("工作/2026/周报.md", 2048),
            note("日记/2026-12.md"),
        ];
        let context = test_context(&[("root", SettingValue::Text("/tmp/notes".to_string()))]);
        let mut plugin = NotesPlugin::default();
        let page = plugin.render_page(&context, &notes, &[]);
        match page.validate() {
            Ok(()) => {}
            Err(error) => panic!("真实页面校验失败：{error}\n{page:?}"),
        }
        let ids = control_ids(&page);
        let unique: BTreeSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "全树 id 必须唯一：{ids:?}");
        for expected in [
            "notes.query",
            "notes.create-toggle",
            "notes.status",
            "notes.content.empty",
            "notes.create-modal",
            "notes.draft",
            "notes.create.dest",
            "notes.create.edit",
            "notes.create",
            "notes.create-cancel",
            "notes.content.faq",
            "notes.content.create",
        ] {
            assert!(ids.contains(&expected.to_string()), "缺少 id：{expected}");
        }
        // 空态用 Grid 统计卡 + 只读 Table 替掉了单个 Empty。
        let mut grids = 0;
        let mut tables = 0;
        walk(&page, &mut |node| match node {
            ViewNode::Grid { .. } => grids += 1,
            ViewNode::Table { .. } => tables += 1,
            _ => {}
        });
        assert!(grids >= 1, "概览必须有统计卡网格");
        assert_eq!(tables, 1, "只做一张「全部文档」只读表");

        // 打开一篇文档：面包屑 + 过渡 + 工具条必须齐全。
        plugin.selected = Some("工作/2026/周报.md".to_string());
        // 预置正文缓存：原生测试里没有 `host:fs`，顺带验证预览走的是缓存。
        plugin
            .contents
            .store("工作/2026/周报.md", 2048, "# 周报\n\n本周进展");
        let page = plugin.render_page(&context, &notes, &[]);
        match page.validate() {
            Ok(()) => {}
            Err(error) => panic!("文档页校验失败：{error}"),
        }
        let ids = control_ids(&page);
        for expected in [
            "notes.crumbs",
            "notes.content.edit",
            "notes.content.refresh",
            "notes.content.preview",
        ] {
            assert!(ids.contains(&expected.to_string()), "缺少 id：{expected}");
        }
        let mut transitions = Vec::new();
        walk(&page, &mut |node| {
            if let ViewNode::Transition { key, kind, .. } = node {
                transitions.push((key.clone(), *kind));
            }
        });
        assert_eq!(transitions.len(), 2, "文档 + 模式两层过渡");
        assert!(transitions.iter().all(|(key, kind)| {
            key.is_ascii() && !key.is_empty() && *kind == TransitionKind::Fade
        }));
    }

    /// 面包屑点目录段：切换新建目标目录并展开祖先；点根目录回到授权根。
    #[test]
    fn breadcrumb_click_moves_the_destination_directory() {
        let notes = vec![note("工作/2026/周报.md")];
        let context = test_context(&[]);
        let mut plugin = NotesPlugin {
            selected: Some("工作/2026/周报.md".to_string()),
            ..NotesPlugin::default()
        };
        let page = plugin.render_page(&context, &notes, &[]);
        assert!(page.validate().is_ok(), "面包屑页面必须合法");

        let crumb = plugin
            .crumbs
            .iter()
            .find(|(_, dir)| dir == "工作")
            .map(|(id, _)| id.clone());
        let Some(crumb) = crumb else {
            panic!("面包屑里必须有「工作」这一级：{:?}", plugin.crumbs)
        };
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::BreadcrumbClick {
                id: "notes.crumbs".to_string(),
                item_id: crumb,
            },
        );
        assert_eq!(plugin.focus_dir.as_deref(), Some("工作"));
        assert!(plugin.expanded.contains("工作"), "祖先目录必须展开");
        assert_eq!(plugin.modal_dest.as_deref(), Some("工作"));

        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::BreadcrumbClick {
                id: "notes.crumbs".to_string(),
                item_id: "crumb-root".to_string(),
            },
        );
        assert_eq!(plugin.focus_dir, None);
        assert_eq!(plugin.modal_dest, None);

        // 别的面包屑 / 未知段不产生影响。
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::BreadcrumbClick {
                id: "other.crumbs".to_string(),
                item_id: "crumb-root".to_string(),
            },
        );
        assert_eq!(plugin.focus_dir, None);

        // 弹窗表单：下拉改目录、勾选框改状态，都不触发创建。
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::SelectChanged {
                id: "notes.create.dest".to_string(),
                value: "dir:工作/2026".to_string(),
            },
        );
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::CheckboxChanged {
                id: "notes.create.edit".to_string(),
                checked: true,
            },
        );
        assert_eq!(plugin.modal_dest.as_deref(), Some("工作/2026"));
        assert!(plugin.create_edit);
        assert!(!plugin.creating, "改表单不应该顺手打开或关闭 Modal");
    }

    /// 关联图卡片：开关打开时走缓存算连线，画布靠 `Presence` 显隐。
    #[test]
    fn graph_card_uses_cached_contents_and_stays_valid() {
        let notes = vec![note("a.md"), note("b.md")];
        let context = test_context(&[
            ("root", SettingValue::Text("/tmp/notes".to_string())),
            ("show_graph", SettingValue::Bool(true)),
            ("graph_nodes", SettingValue::Number(2.0)),
        ]);
        let mut plugin = NotesPlugin::default();
        // 预置正文：`[[b]]` 指向同目录的 b.md，应当连出一条线。
        plugin.contents.store("a.md", 12, "见 [[b]]");
        plugin.contents.store("b.md", 12, "没有链接");
        let page = plugin.render_page(&context, &notes, &[]);
        match page.validate() {
            Ok(()) => {}
            Err(error) => panic!("关联图页面校验失败：{error}"),
        }
        assert!(control_ids(&page).contains(&"notes.content.graph".to_string()));
        let (_, canvas_visible, _) =
            presence(&page, "notes.content.graph-canvas").unwrap_or(("", false, &page));
        assert!(canvas_visible, "有 wiki-link 时必须显示画布");
        assert_eq!(plugin.graph.len(), 2, "graph_nodes=2 只画两个节点");

        // 关掉设置开关后整张卡片消失。
        let off = test_context(&[
            ("root", SettingValue::Text("/tmp/notes".to_string())),
            ("show_graph", SettingValue::Bool(false)),
        ]);
        let page = plugin.render_page(&off, &notes, &[]);
        assert!(!control_ids(&page).contains(&"notes.content.graph".to_string()));
        assert!(plugin.graph.is_empty(), "关掉关联图时必须清空命中映射");
    }

    /// 中文路径不能直接进 `Transition.key`：必须经过 FNV-1a 变成 ASCII。
    #[test]
    fn chinese_paths_produce_ascii_transition_keys() {
        let key = format!("doc-{}", super::fnv1a_hex("日记/2026-12 周报.md"));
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

    #[test]
    fn modal_destination_always_matches_an_option() {
        let notes = vec![note("工作/a.md"), note("日记/b.md")];
        let options = dest_options(&super::all_dirs(&notes));
        let values: Vec<String> = options.iter().map(|option| option.value.clone()).collect();

        // 目录还在：保留用户选择。
        let mut plugin = NotesPlugin {
            modal_dest: Some("工作".to_string()),
            ..NotesPlugin::default()
        };
        assert_eq!(plugin.resolve_dest(&values), "dir:工作");

        // 目录被删掉：回落到根目录，而不是产生一个非法 selected。
        let mut plugin = NotesPlugin {
            modal_dest: Some("已删除的目录".to_string()),
            ..NotesPlugin::default()
        };
        assert_eq!(plugin.resolve_dest(&values), "root");
        assert_eq!(plugin.modal_dest, None);

        // 没有任何子目录时，根目录永远是合法选项。
        let only_root = dest_options(&[]);
        assert_eq!(only_root.len(), 1);
        let mut plugin = NotesPlugin::default();
        assert_eq!(plugin.resolve_dest(&["root".to_string()]), "root");
    }

    #[test]
    fn overview_lists_recent_documents_and_the_full_table() {
        let notes: Vec<NoteMeta> = (0..70)
            .map(|index| sized(&format!("工作/文档-{index}.md"), 1024))
            .collect();
        let context = test_context(&[]);
        let mut plugin = NotesPlugin {
            recent: vec!["工作/文档-3.md".to_string(), "工作/文档-1.md".to_string()],
            ..NotesPlugin::default()
        };
        let page = plugin.render_page(&context, &notes, &[]);
        assert!(page.validate().is_ok());

        // 最近文档卡片：可点击 Box + 稳定 id。
        assert_eq!(plugin.recent_cards.len(), 2);
        assert!(plugin
            .recent_cards
            .iter()
            .all(|(id, _)| id.starts_with("notes.content.recent-") && id.is_ascii()));
        let ids = control_ids(&page);
        for (id, _) in &plugin.recent_cards {
            assert!(ids.contains(id), "最近文档卡片必须渲染出来：{id}");
        }

        // 表格最多 60 行，避免一屏塞 200 行。
        let mut rows = 0;
        walk(&page, &mut |node| {
            if let ViewNode::Table { rows: table, .. } = node {
                rows = rows.max(table.len());
            }
        });
        assert_eq!(rows, super::MAX_TABLE_ROWS);
    }

    #[test]
    fn accordion_items_follow_the_plugin_state() {
        let empty = faq_accordion(&BTreeSet::new());
        let mut expanded = BTreeSet::new();
        expanded.insert("notes.content.faq.syntax".to_string());
        let opened = faq_accordion(&expanded);
        match (&empty, &opened) {
            (
                ViewNode::Accordion { items: closed, .. },
                ViewNode::Accordion { items: open, .. },
            ) => {
                assert_eq!(closed.len(), 2);
                assert!(!closed[0].expanded);
                assert!(open[0].expanded);
                assert!(!open[1].expanded);
            }
            _ => panic!("语法说明必须是 Accordion"),
        }
        assert!(empty.validate().is_ok());
        assert!(opened.validate().is_ok());
    }

    #[test]
    fn graph_node_limit_reads_the_number_setting() {
        let default = graph_node_limit(&test_context(&[]));
        assert_eq!(default, super::GRAPH_NODE_LIMIT);
        let clamped_high = graph_node_limit(&test_context(&[(
            "graph_nodes",
            SettingValue::Number(99.0),
        )]));
        assert_eq!(clamped_high, super::GRAPH_NODE_LIMIT);
        let clamped_low = graph_node_limit(&test_context(&[(
            "graph_nodes",
            SettingValue::Number(-3.0),
        )]));
        assert_eq!(clamped_low, 1);
        let mid = graph_node_limit(&test_context(&[("graph_nodes", SettingValue::Number(3.0))]));
        assert_eq!(mid, 3);
    }

    #[test]
    fn table_rows_carry_the_parent_directory() {
        let notes = vec![note("a.md"), sized("工作/2026/周报.md", 2048)];
        let table = notes_table(&notes);
        match &table {
            ViewNode::Table { headers, rows } => {
                assert_eq!(
                    headers,
                    &["文档".to_string(), "目录".to_string(), "大小".to_string()]
                );
                assert_eq!(rows[0], vec!["a", "根目录", "12 B"]);
                assert_eq!(rows[1], vec!["周报", "工作/2026", "2.0 KB"]);
            }
            other => panic!("全部文档必须是 Table，得到 {}", other.kind()),
        }
        assert!(table.validate().is_ok());
        assert_eq!(parent_dir_label("a.md"), "根目录");
        assert_eq!(parent_dir_label("工作/2026/周报.md"), "工作/2026");
        // 超过 60 行时只渲染前 60 行（协议上限 200，页面体积再收一档）。
        let many: Vec<NoteMeta> = (0..90)
            .map(|index| sized(&format!("文档-{index}.md"), 1))
            .collect();
        if let ViewNode::Table { rows, .. } = notes_table(&many) {
            assert_eq!(rows.len(), super::MAX_TABLE_ROWS);
        }
    }

    #[test]
    fn text_helpers_stay_short_and_readable() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(clip("短文案", 10), "短文案");
        assert_eq!(clip("abcdef", 3), "abc…");
        assert_eq!(predicted_path(None, "周报"), "将创建：周报.md");
        assert_eq!(
            predicted_path(Some("工作"), "周报.md"),
            "将创建：工作/周报.md"
        );
        assert_eq!(
            predicted_path(None, "  "),
            "填写标题后这里会显示将要创建的路径"
        );
        assert_eq!(predicted_path(None, "..."), "标题不能为空");
    }

    /// 编辑器 / 标题 / 搜索框都受协议文本上限约束，超长输入必须就地截断，
    /// 否则整棵树校验失败 → 插件页 fault（与预览超限同一类缺陷）。
    #[test]
    fn oversized_inputs_are_clipped_to_the_protocol_limits() {
        let context = test_context(&[]);
        let mut plugin = NotesPlugin::default();

        let huge = "中".repeat(super::MAX_EDITOR_CHARS + 50);
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::TextareaChanged {
                id: "notes.content.editor".to_string(),
                value: huge,
            },
        );
        assert_eq!(plugin.editor.chars().count(), super::MAX_EDITOR_CHARS);
        let view = melody_plugin_sdk::ui::page(None, super::editor_node(&plugin.editor));
        assert!(view.validate().is_ok(), "截断后的编辑器必须能通过校验");

        let long_title = "长".repeat(500);
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::InputChanged {
                id: "notes.draft".to_string(),
                value: long_title,
            },
        );
        assert_eq!(plugin.draft.chars().count(), super::MAX_DRAFT_CHARS);
        assert!(
            melody_plugin_sdk::ui::input("notes.draft", plugin.draft.clone(), None, None)
                .validate()
                .is_ok()
        );

        let long_query = "q".repeat(4000);
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::InputChanged {
                id: "notes.query".to_string(),
                value: long_query,
            },
        );
        assert_eq!(plugin.query.chars().count(), super::MAX_QUERY_CHARS);

        // 普通输入原样保留。
        plugin.handle_event(
            &context,
            &melody_plugin_sdk::UiEvent::InputChanged {
                id: "notes.draft".to_string(),
                value: "周报".to_string(),
            },
        );
        assert_eq!(plugin.draft, "周报");
    }
}
