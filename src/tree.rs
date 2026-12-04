//! 目录树：把文档路径插进树、统计目录数、生成协议 `TreeNode`。

use std::collections::{BTreeMap, BTreeSet};

use melody_plugin_sdk::{ui, TreeNode};

use crate::ids::tree_node_id;
use crate::model::NoteMeta;
use crate::text::join_relative;

/// 目录树的中间结构（只在渲染时构造，不进入插件状态）。
#[derive(Debug, Default)]
pub(crate) struct DirTree {
    dirs: BTreeMap<String, DirTree>,
    files: Vec<String>,
}

pub(crate) fn insert_note_path(tree: &mut DirTree, path: &str) {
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

pub(crate) fn note_tree(notes: &[NoteMeta]) -> DirTree {
    let mut tree = DirTree::default();
    for note in notes {
        insert_note_path(&mut tree, &note.path);
    }
    tree
}

/// 目录数（统计卡用）：与文件树同一套去重口径。
pub(crate) fn directory_count(notes: &[NoteMeta]) -> usize {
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
pub(crate) fn all_dirs(notes: &[NoteMeta]) -> Vec<String> {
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

/// 把目录树转成协议里的 [`TreeNode`]，同时产出「节点 id → 相对路径」映射。
pub(crate) fn build_tree_nodes(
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
