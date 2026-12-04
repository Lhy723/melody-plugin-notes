//! 事件处理的单元测试。

use super::support::*;
use crate::model::ScanCache;
use crate::plugin::NotesPlugin;
use crate::text::{MAX_DRAFT_CHARS, MAX_EDITOR_CHARS, MAX_QUERY_CHARS};
use crate::tree::all_dirs;
use crate::view::content::editor_node;
use crate::view::modal::dest_options;
use melody_plugin_sdk::SettingValue;

/// 缺陷 3：Modal 的取消 / 关闭只动视图状态，不写盘。
#[test]
fn modal_close_and_cancel_only_touch_view_state() {
    let context = test_context(&[("root", SettingValue::Text("/tmp/notes".to_string()))]);
    let mut plugin = NotesPlugin {
        creating: true,
        draft: "周报".to_string(),
        focus_dir: Some("工作".to_string()),
        scan: Some(ScanCache {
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
#[test]
fn modal_destination_always_matches_an_option() {
    let notes = vec![note("工作/a.md"), note("日记/b.md")];
    let options = dest_options(&all_dirs(&notes));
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
/// 编辑器 / 标题 / 搜索框都受协议文本上限约束，超长输入必须就地截断，
/// 否则整棵树校验失败 → 插件页 fault（与预览超限同一类缺陷）。
#[test]
fn oversized_inputs_are_clipped_to_the_protocol_limits() {
    let context = test_context(&[]);
    let mut plugin = NotesPlugin::default();

    let huge = "中".repeat(MAX_EDITOR_CHARS + 50);
    plugin.handle_event(
        &context,
        &melody_plugin_sdk::UiEvent::TextareaChanged {
            id: "notes.content.editor".to_string(),
            value: huge,
        },
    );
    assert_eq!(plugin.editor.chars().count(), MAX_EDITOR_CHARS);
    let view = melody_plugin_sdk::ui::page(None, editor_node(&plugin.editor));
    assert!(view.validate().is_ok(), "截断后的编辑器必须能通过校验");

    let long_title = "长".repeat(500);
    plugin.handle_event(
        &context,
        &melody_plugin_sdk::UiEvent::InputChanged {
            id: "notes.draft".to_string(),
            value: long_title,
        },
    );
    assert_eq!(plugin.draft.chars().count(), MAX_DRAFT_CHARS);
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
    assert_eq!(plugin.query.chars().count(), MAX_QUERY_CHARS);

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
/// `start_edit` 的长度闸门：超过 `MAX_EDITOR_CHARS` 的正文不进入编辑模式，
/// 正好等于上限的正文可以正常编辑。原生测试没有 `host:fs`，正文来源走注入桩
/// （生产路径固定传 `read_note`，行为不变）。
#[test]
fn edit_mode_refuses_notes_over_the_editor_limit() {
    const PATH: &str = "长文.md";
    const SIZE: u64 = 48 * 1024;
    let context = test_context(&[("root", SettingValue::Text("/tmp/notes".to_string()))]);
    let notes = vec![sized(PATH, SIZE)];
    let scan = || ScanCache {
        root: "/tmp/notes".to_string(),
        notes: notes.clone(),
    };

    // 边界 + 1：拒绝进入编辑。
    let mut plugin = NotesPlugin {
        selected: Some(PATH.to_string()),
        scan: Some(scan()),
        ..NotesPlugin::default()
    };
    let reads = std::cell::Cell::new(0usize);
    let oversized = "中".repeat(MAX_EDITOR_CHARS + 1);
    plugin.start_edit_with(&context, |_, path| {
        reads.set(reads.get() + 1);
        assert_eq!(path, PATH);
        Ok(oversized.clone())
    });

    // 只读一次正文；拒绝分支在任何写状态 / 写盘之前就返回（真去保存的话，
    // 状态会被「保存失败」覆盖），所以既不编辑、也不落盘。
    assert_eq!(reads.get(), 1, "只允许读一次正文");
    assert!(!plugin.editing, "超长正文不能进入编辑模式");
    assert!(plugin.editor.is_empty(), "编辑器缓冲必须保持为空");
    assert!(
        plugin.contents.get(PATH, SIZE).is_none(),
        "被拒绝的正文不能进正文缓存"
    );
    let oversized_count = (MAX_EDITOR_CHARS + 1).to_string();
    match plugin.status.as_ref() {
        Some(status) => {
            assert!(!status.ok, "超长正文必须以错误状态提示");
            assert!(status.text.contains(PATH), "{}", status.text);
            assert!(status.text.contains(&oversized_count), "{}", status.text);
            assert!(
                status.text.contains(&MAX_EDITOR_CHARS.to_string()),
                "{}",
                status.text
            );
        }
        None => panic!("超长正文必须给出错误提示"),
    }

    // 边界：正好 `MAX_EDITOR_CHARS` 字符可以编辑，并顺手刷新正文缓存。
    let limit = "中".repeat(MAX_EDITOR_CHARS);
    let mut plugin = NotesPlugin {
        selected: Some(PATH.to_string()),
        scan: Some(scan()),
        ..NotesPlugin::default()
    };
    plugin.start_edit_with(&context, |_, _| Ok(limit.clone()));
    assert!(plugin.editing, "上限内的正文必须能进入编辑模式");
    assert_eq!(plugin.editor.chars().count(), MAX_EDITOR_CHARS);
    assert!(plugin.status.is_none(), "正常进入编辑不该留下提示");
    assert_eq!(plugin.contents.get(PATH, SIZE), Some(limit.as_str()));
    let page = melody_plugin_sdk::ui::page(None, editor_node(&plugin.editor));
    match page.validate() {
        Ok(()) => {}
        Err(error) => panic!("上限内的正文必须能渲染：{error}"),
    }
}
