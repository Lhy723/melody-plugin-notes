//! 视图构造与整页组装的单元测试。

use std::collections::BTreeSet;

use super::support::*;
use crate::model::{Hit, NoteMeta, Status};
use crate::plugin::NotesPlugin;
use crate::text::parent_dir_label;
use crate::view::content::{breadcrumb_view, faq_accordion, notes_table, MAX_TABLE_ROWS};
use crate::view::graph::{graph_body, graph_node_limit, relation_canvas, GRAPH_NODE_LIMIT};
use crate::view::sidebar::{sidebar_view, SidebarState};
use melody_plugin_sdk::{SettingValue, Spacing, TransitionKind, ViewNode};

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
    let ok = Status::ok("已保存 a.md");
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

    let failed = Status::error("保存失败");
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
    assert!(transitions
        .iter()
        .all(|(key, kind)| { key.is_ascii() && !key.is_empty() && *kind == TransitionKind::Fade }));
}
/// Modal 打开态整页校验：`creating = true` 时 Modal 的 child 也参与 `validate()`，
/// 下拉框的 `selected` 必须命中某个选项，取消 / 创建按钮与预测路径都要在。
#[test]
fn open_create_modal_keeps_the_whole_page_valid() {
    let notes = vec![note("工作/a.md"), note("日记/2026-12.md")];
    let context = test_context(&[("root", SettingValue::Text("/tmp/notes".to_string()))]);
    let mut plugin = NotesPlugin {
        creating: true,
        draft: "周报 2026-W50".to_string(),
        focus_dir: Some("工作".to_string()),
        ..NotesPlugin::default()
    };
    let page = plugin.render_page(&context, &notes, &[]);
    match page.validate() {
        Ok(()) => {}
        Err(error) => panic!("Modal 打开态校验失败：{error}\n{page:?}"),
    }

    // Modal 必须处于打开状态。
    let mut modal_open = None;
    walk(&page, &mut |node| {
        if let ViewNode::Modal { id, open, .. } = node {
            if id == "notes.create-modal" {
                modal_open = Some(*open);
            }
        }
    });
    assert_eq!(modal_open, Some(true), "creating = true 时 Modal 必须打开");

    // 目标目录下拉框：selected 必须命中选项，且预选面包屑焦点目录。
    let mut dest = None;
    walk(&page, &mut |node| {
        if let ViewNode::Select {
            id,
            options,
            selected: value,
            ..
        } = node
        {
            if id == "notes.create.dest" {
                let values: Vec<String> =
                    options.iter().map(|option| option.value.clone()).collect();
                dest = Some((value.clone(), values));
            }
        }
    });
    match dest {
        Some((Some(value), values)) => {
            assert!(
                values.contains(&value),
                "selected 必须命中选项：{value} / {values:?}"
            );
            assert_eq!(value, "dir:工作", "新建目标目录应当预选焦点目录");
        }
        other => panic!("缺少可用的目标目录下拉框：{other:?}"),
    }

    // 表单控件 + 预测路径：Modal 打开时一个都不能少。
    let ids = control_ids(&page);
    for expected in [
        "notes.draft",
        "notes.create.dest",
        "notes.create.edit",
        "notes.create-cancel",
        "notes.create",
    ] {
        assert!(ids.contains(&expected.to_string()), "缺少 id：{expected}");
    }
    let labels = texts(&page);
    assert!(
        labels
            .iter()
            .any(|text| text == "将创建：工作/周报 2026-W50.md"),
        "预测路径必须按目标目录拼出来：{labels:?}"
    );
    assert_eq!(plugin.modal_dest.as_deref(), Some("工作"));
    // 顺带覆盖 `collect_texts` 的 `Table` 分支：表头与单元格都要进文案树。
    assert!(labels.iter().any(|text| text == "大小"), "表头必须被收集");
    assert!(labels.iter().any(|text| text == "12 B"), "单元格必须被收集");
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
    assert_eq!(rows, MAX_TABLE_ROWS);
}
#[test]
fn accordion_items_follow_the_plugin_state() {
    let empty = faq_accordion(&BTreeSet::new());
    let mut expanded = BTreeSet::new();
    expanded.insert("notes.content.faq.syntax".to_string());
    let opened = faq_accordion(&expanded);
    match (&empty, &opened) {
        (ViewNode::Accordion { items: closed, .. }, ViewNode::Accordion { items: open, .. }) => {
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
    assert_eq!(default, GRAPH_NODE_LIMIT);
    let clamped_high = graph_node_limit(&test_context(&[(
        "graph_nodes",
        SettingValue::Number(99.0),
    )]));
    assert_eq!(clamped_high, GRAPH_NODE_LIMIT);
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
        assert_eq!(rows.len(), MAX_TABLE_ROWS);
    }
}
