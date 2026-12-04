//! 纯文本 / 路径工具的单元测试。

use crate::text::{
    clip, current_dir, file_name_for, fit_preview, format_bytes, is_markdown, note_stem, snippet,
    validate_relative_path, wikilinks, PREVIEW_PROPS_BUDGET,
};
use crate::view::modal::predicted_path;
use melody_plugin_sdk::ViewNode;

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
