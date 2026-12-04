//! 数据模型：文档元信息、搜索结果、状态提示与各类缓存。

use std::collections::BTreeMap;

use melody_plugin_sdk::CapabilityError;

/// 正文缓存最多保存多少篇文档（超出后整体清空，避免无上限增长）。
pub(crate) const MAX_CACHED_CONTENTS: usize = 128;

/// 「最近文档」保留的条数。
pub(crate) const MAX_RECENT_DOCS: usize = 4;

/// 一篇文档的元信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteMeta {
    /// 相对授权根的 POSIX 路径（如 `日记/2026-12.md`）。
    pub(crate) path: String,
    pub(crate) size: u64,
}

/// 一条搜索结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hit {
    pub(crate) path: String,
    pub(crate) snippet: String,
    pub(crate) score: u8,
}

/// 界面上的操作反馈。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Status {
    pub(crate) text: String,
    pub(crate) ok: bool,
}

impl Status {
    pub(crate) fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: true,
        }
    }

    pub(crate) fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: false,
        }
    }
}

/// 一次递归扫描的结果（按授权根缓存）。
#[derive(Debug, Clone, Default)]
pub(crate) struct ScanCache {
    pub(crate) root: String,
    pub(crate) notes: Vec<NoteMeta>,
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
pub(crate) struct ContentCache {
    entries: BTreeMap<String, CachedContent>,
}

impl ContentCache {
    pub(crate) fn get(&self, path: &str, size: u64) -> Option<&str> {
        self.entries
            .get(path)
            .filter(|entry| entry.size == size)
            .map(|entry| entry.contents.as_str())
    }

    pub(crate) fn store(&mut self, path: &str, size: u64, contents: &str) {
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

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

/// 缓存命中就复用，否则调用一次 `load` 并写回缓存。
pub(crate) fn cached_contents<F>(
    cache: &mut ContentCache,
    note: &NoteMeta,
    load: F,
) -> Option<String>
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
pub(crate) struct Preview {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) markdown: String,
}
