//! 文档关联图：`[[wiki-link]]` 连线画布与空态切换。

use std::collections::BTreeSet;

use melody_plugin_sdk::{ui, ColorToken, Context, DrawCmd, Point, RadiusToken, Spacing, ViewNode};

use crate::model::NoteMeta;
use crate::plugin::NotesPlugin;
use crate::text::note_stem;
use crate::view::widgets::surface_box;

/// 关联图最多画多少个文档节点（设置项 `graph_nodes` 的硬上限）。
pub(crate) const GRAPH_NODE_LIMIT: usize = 6;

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

/// 把前 N 篇文档 + 它们之间的 `[[链接]]` 画成一张小型关联图。
pub(crate) fn relation_canvas(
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
pub(crate) fn graph_body(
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

/// 关联图的节点列表：`(命中区 id, 相对路径)`。
pub(crate) fn graph_nodes(notes: &[NoteMeta], limit: usize) -> Vec<(String, String)> {
    notes
        .iter()
        .take(limit)
        .enumerate()
        .map(|(index, note)| (format!("graph-{index}"), note.path.clone()))
        .collect()
}

/// 关联图节点数设置：`graph_nodes`（1–6），缺省 6。
pub(crate) fn graph_node_limit(context: &Context) -> usize {
    let value = context
        .setting_number("graph_nodes")
        .filter(|value| value.is_finite())
        .unwrap_or(GRAPH_NODE_DEFAULT);
    value.round().clamp(1.0, GRAPH_NODE_LIMIT as f64) as usize
}

impl NotesPlugin {
    /// 关联图卡片（画布 + 说明 / 空态提示，靠 `Presence` 切换）。
    pub(crate) fn render_graph(
        &mut self,
        context: &Context,
        notes: &[NoteMeta],
        limit: usize,
    ) -> ViewNode {
        let nodes = graph_nodes(notes, limit);
        let links = self.relation_links(context, &nodes, notes);
        self.graph = nodes.clone();
        ui::card(
            "文档关联（[[wiki-link]]）",
            graph_body(&nodes, &links, self.selected.as_deref()),
        )
    }
}
