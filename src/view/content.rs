//! 主内容区：面包屑、文档页（预览 / 编辑）与空态概览。

use std::collections::BTreeSet;

use melody_plugin_sdk::{ui, ColorToken, Context, RadiusToken, Spacing, TransitionKind, ViewNode};

use crate::ids::fnv1a_hex;
use crate::model::{NoteMeta, MAX_RECENT_DOCS};
use crate::plugin::NotesPlugin;
use crate::text::{clip, dir_label, format_bytes, note_stem, parent_dir_label};
use crate::tree::directory_count;
use crate::view::graph::graph_node_limit;
use crate::view::widgets::{ghost_action, icon_action, surface_box, toolbar};

/// 面包屑视图 + 「item id → 目录路径」映射。
pub(crate) struct Crumbs {
    pub(crate) view: ViewNode,
    pub(crate) dirs: Vec<(String, String)>,
}

/// 把相对路径变成面包屑：`根目录 › 工作 › 从这里开始.md`。
///
/// 末级（文件名）由宿主渲染成不可点击；其余段点击后设置新建目标目录。
/// 协议上限 16 段，层级过深时丢掉中间层，保留根 + 末尾若干段。
pub(crate) fn breadcrumb_view(path: &str) -> Crumbs {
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

/// 「全部文档」表格最多渲染多少行（协议上限 200，这里按页面体积再收一档）。
pub(crate) const MAX_TABLE_ROWS: usize = 60;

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
pub(crate) fn notes_table(notes: &[NoteMeta]) -> ViewNode {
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
pub(crate) fn faq_accordion(open: &BTreeSet<String>) -> ViewNode {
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

/// 正文编辑框（`Textarea` + 工具条上的保存 / 取消按钮）。
pub(crate) fn editor_node(value: &str) -> ViewNode {
    ViewNode::Textarea {
        id: "notes.content.editor".to_string(),
        value: value.to_string(),
        label: None,
        placeholder: Some("在这里写 Markdown 正文…".to_string()),
        rows: 18,
    }
}

impl NotesPlugin {
    /// 单篇文档：面包屑工具条 + 淡入过渡包住的正文（预览 / 编辑）。
    pub(crate) fn render_document(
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
    pub(crate) fn render_overview(&mut self, context: &Context, notes: &[NoteMeta]) -> ViewNode {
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
}
