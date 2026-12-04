//! 视图节点 id：稳定哈希生成，以及「节点 id ↔ 相对路径」映射查询。

/// FNV-1a 64 位哈希：把任意路径稳定映射成 ASCII 节点 id。
///
/// 用稳定哈希而不是遍历序号，节点 id 在增删文件后依然指向同一篇文档，
/// 展开态与选中态因此不会因为别的文件变动而串位。`Transition` 的 key
/// 也走这里 —— 中文路径直接当 key 会让整棵树校验失败。
pub(crate) fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub(crate) fn tree_node_id(kind: &str, path: &str) -> String {
    format!("{kind}-{}", fnv1a_hex(path))
}

/// 把视图节点 id 翻译回相对路径。
pub(crate) fn lookup(mapping: &[(String, String)], id: &str) -> Option<String> {
    mapping
        .iter()
        .find(|(candidate, _)| candidate == id)
        .map(|(_, path)| path.clone())
}

/// 在「id → 路径」映射里找出某个路径对应的节点 id（用于选中态）。
pub(crate) fn node_id_for(mapping: &[(String, String)], path: Option<&str>) -> Option<String> {
    let path = path?;
    mapping
        .iter()
        .find(|(_, candidate)| candidate == path)
        .map(|(id, _)| id.clone())
}
