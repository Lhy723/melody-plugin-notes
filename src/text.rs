//! 纯文本与路径工具：校验、清洗、截断、摘要、`[[wiki-link]]` 解析。

use melody_plugin_sdk::CapabilityError;

/// 文档名的最大字符数。
pub(crate) const MAX_NAME_CHARS: usize = 64;

/// Markdown 预览 props 的字节预算。
///
/// 协议上限是 64 KiB（`MAX_WIDGET_PROPS_BYTES`），这里留 4 KiB 余量给
/// JSON 外壳（`{"markdown":…,"wrap":true}`）与转义误差：中文正文按 UTF-8
/// 三字节计，超长文档必须先截断，否则整棵视图会被宿主拒绝渲染。
pub(crate) const PREVIEW_PROPS_BUDGET: usize = 60 * 1024;

/// 搜索框最多保留的字符数（`Input.value` 协议上限 16 K，按搜索场景收窄）。
pub(crate) const MAX_QUERY_CHARS: usize = 512;

/// 新建标题最多保留的字符数（标题最终会变成文件名，`file_name_for` 只取 64）。
pub(crate) const MAX_DRAFT_CHARS: usize = 120;

/// `Textarea.value` 的协议上限（`MAX_TEXT_LEN` 字符）：超过就无法渲染编辑器。
pub(crate) const MAX_EDITOR_CHARS: usize = 16 * 1024;

pub(crate) fn is_markdown(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(_, ext)| ext.eq_ignore_ascii_case("md"))
        == Some(true)
}

/// 校验一个相对授权根的安全路径。
///
/// 允许子目录（`日记/2026-12.md`），但严格拒绝绝对路径、反斜杠、`.` / `..`
/// 路径段、空路径段与隐藏段（`.` 开头）。宿主 `resolve_authorized_path` 还会
/// 再做一次防穿越校验，这里是更早、更清晰的拒绝。
pub(crate) fn validate_relative_path(
    path: &str,
    require_markdown: bool,
) -> Result<(), CapabilityError> {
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

pub(crate) fn join_relative(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

pub(crate) fn snippet(contents: &str, needle: &str) -> String {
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

/// 把用户输入的标题清洗成一个合法的文件名（不含任何路径分隔符）。
pub(crate) fn file_name_for(title: &str) -> Result<String, CapabilityError> {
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

/// 当前选中文档所在的目录（`None` = 根目录）。
pub(crate) fn current_dir(selected: &Option<String>) -> Option<String> {
    selected
        .as_ref()
        .and_then(|path| path.rsplit_once('/'))
        .map(|(dir, _)| dir.to_string())
}

/// 目录的展示名：根目录统一叫「根目录」。
pub(crate) fn dir_label(dir: &str) -> String {
    if dir.is_empty() {
        "根目录".to_string()
    } else {
        dir.to_string()
    }
}

/// 文档所在目录的展示名（根目录文档返回「根目录」）。
pub(crate) fn parent_dir_label(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir_label(dir),
        None => dir_label(""),
    }
}

/// 从 `[[wiki-link]]` 语法里抽取被引用的文档名（去掉 `.md` 后缀）。
pub(crate) fn wikilinks(contents: &str) -> Vec<String> {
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

/// 文档的「名字」部分（去掉目录与 `.md` 后缀），用于 `[[wiki-link]]` 匹配。
pub(crate) fn note_stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.strip_suffix(".md").unwrap_or(name)
}

/// 严格截断到 `max_chars` 个字符（不加省略号，保证不超过协议上限）。
pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// 按字符数截断（中文按字算），超长时补省略号。
pub(crate) fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = truncate_chars(text, max_chars);
    out.push('…');
    out
}

/// 人类可读的字节数（统计卡 / 角标 / 表格共用）。
pub(crate) fn format_bytes(bytes: u64) -> String {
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
pub(crate) fn fit_preview(contents: &str) -> String {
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
