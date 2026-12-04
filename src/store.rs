//! 文件系统存取：`host:fs` 封装、递归扫描、搜索、创建文档。

use melody_plugin_sdk::{host, CapabilityError, Context};

use crate::model::{cached_contents, ContentCache, Hit, NoteMeta};
use crate::text::{file_name_for, is_markdown, join_relative, snippet, validate_relative_path};

/// 单次列举的文档数量上限（与宿主 `host:fs` 的列举上限对齐）。
pub(crate) const MAX_LISTED_NOTES: usize = 200;

/// 递归扫描的最大目录深度（根目录算第 0 层）。
pub(crate) const MAX_SCAN_DEPTH: usize = 8;

/// 搜索时最多读取多少个文档的内容。
pub(crate) const MAX_SEARCH_FILES: usize = 64;

/// 新建文档的默认模板（`{title}` 会被替换成标题）。
pub(crate) const DEFAULT_TEMPLATE: &str = "# {title}\n\n";

/// 把设置里的目录解析成 `host:fs` 的授权根下标（换目录后不会读写到旧根）。
pub(crate) fn fs_root(context: &Context) -> Result<usize, CapabilityError> {
    let configured = require_root(context)?;
    host::fs::root_index(&configured).map_err(|error| CapabilityError::from_host(&error))
}

pub(crate) fn require_root(context: &Context) -> Result<String, CapabilityError> {
    let root = context.setting_text("root").trim().to_string();
    if root.is_empty() {
        return Err(CapabilityError::new(
            "no_directory",
            "请先在「设置 → 插件 → 本地文档库」里选择文档目录",
        ));
    }
    Ok(root)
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

pub(crate) fn list_notes(context: &Context) -> Result<Vec<NoteMeta>, CapabilityError> {
    let root = fs_root(context)?;
    let mut notes = Vec::new();
    scan_dir(root, "", 0, &mut notes)?;
    notes.sort_by(|left, right| left.path.cmp(&right.path));
    notes.truncate(MAX_LISTED_NOTES);
    Ok(notes)
}

pub(crate) fn read_note(context: &Context, path: &str) -> Result<String, CapabilityError> {
    validate_relative_path(path, true)?;
    let root = fs_root(context)?;
    host::fs::read(root, path).map_err(|error| CapabilityError::from_host(&error))
}

pub(crate) fn write_note(
    context: &Context,
    path: &str,
    contents: &str,
) -> Result<(), CapabilityError> {
    validate_relative_path(path, true)?;
    let root = fs_root(context)?;
    host::fs::write(root, path, contents).map_err(|error| CapabilityError::from_host(&error))
}

/// 搜索主体：`load` 决定正文从哪里来（生产走 `host:fs`，测试注入假数据）。
///
/// 扫描结果由调用方传进来（不再自己递归列目录），正文走共享缓存 ——
/// 这是「每次按键全量扫盘」的正面修复。
pub(crate) fn search_with<F>(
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

pub(crate) fn search_notes(
    context: &Context,
    query: &str,
    notes: &[NoteMeta],
    cache: &mut ContentCache,
) -> Vec<Hit> {
    search_with(notes, query, cache, |note| read_note(context, &note.path))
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
pub(crate) fn create_note(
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
