//! 目录树与新建目录选项的单元测试。

use std::collections::BTreeSet;

use super::support::*;
use crate::ids::tree_node_id;
use crate::tree::{
    all_dirs, build_tree_nodes, directory_count, insert_note_path, note_tree, DirTree,
};
use crate::view::modal::{dest_from_value, dest_options, dest_value};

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
    let dirs = all_dirs(&notes);
    assert_eq!(dirs, vec!["ArcMD", "ArcMD/插件", "日记"]);
    let options = dest_options(&dirs);
    assert_eq!(options.len(), 4, "根目录 + 三个子目录");
    assert_eq!(options[0].value, "root");
    assert_eq!(options[1].value, "dir:ArcMD");
    assert_eq!(dest_value(None), "root");
    assert_eq!(dest_value(Some("ArcMD/插件")).as_str(), "dir:ArcMD/插件");
    assert_eq!(
        dest_from_value("dir:ArcMD/插件").as_deref(),
        Some("ArcMD/插件")
    );
    assert_eq!(dest_from_value("root"), None);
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
