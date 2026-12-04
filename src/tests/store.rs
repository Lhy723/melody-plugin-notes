//! 搜索与正文缓存的单元测试。

use super::support::*;
use crate::model::{cached_contents, ContentCache};
use crate::store::search_with;

/// 缺陷 2：搜索复用扫描结果与正文缓存，同一批文件只读一次。
#[test]
fn search_reuses_the_scan_result_and_the_content_cache() {
    let notes = vec![note("a.md"), note("b.md"), note("c.md")];
    let mut cache = ContentCache::default();
    let mut loads = 0;
    let first = search_with(&notes, "正文", &mut cache, |note| {
        loads += 1;
        Ok(format!("正文在 {}", note.path))
    });
    assert_eq!(loads, notes.len(), "第一次搜索每篇读一次");
    assert_eq!(first.len(), notes.len());

    let second = search_with(&notes, "正文", &mut cache, |note| {
        loads += 1;
        Ok(format!("正文在 {}", note.path))
    });
    assert_eq!(loads, notes.len(), "第二次搜索必须全部命中缓存");
    assert_eq!(first, second);

    // 空查询不读正文，只按文件名列出（侧栏清空搜索框时的路径）。
    let list = search_with(&notes, "   ", &mut cache, |note| {
        loads += 1;
        Ok(note.path.clone())
    });
    assert_eq!(list.len(), notes.len());
    assert_eq!(loads, notes.len(), "空查询不应该读任何正文");

    // 文件变化（size 不同）后必须重读。
    let mut changed = notes.clone();
    if let Some(first) = changed.first_mut() {
        first.size = 999;
    }
    let _ = search_with(&changed, "正文", &mut cache, |note| {
        loads += 1;
        Ok(format!("正文在 {}", note.path))
    });
    assert_eq!(loads, notes.len() + 1, "只有变化的那篇需要重读");
}
#[test]
fn content_cache_is_keyed_by_size_and_can_be_cleared() {
    let mut cache = ContentCache::default();
    let mut loads = 0;
    let small = sized("a.md", 10);
    for _ in 0..3 {
        let text = cached_contents(&mut cache, &small, || {
            loads += 1;
            Ok("正文".to_string())
        });
        assert_eq!(text.as_deref(), Some("正文"));
    }
    assert_eq!(loads, 1, "同 size 必须命中缓存");
    assert!(cache.get("a.md", 10).is_some());
    assert!(cache.get("a.md", 11).is_none(), "size 变化即失效");

    cache.clear();
    assert!(cache.get("a.md", 10).is_none());
    // 读取失败不写缓存，也不会让搜索整体失败。
    let missing = sized("missing.md", 1);
    let mut failures = 0;
    let text = cached_contents(&mut cache, &missing, || {
        failures += 1;
        Err(melody_plugin_sdk::CapabilityError::new("io", "读不到"))
    });
    assert!(text.is_none());
    assert_eq!(failures, 1);
    let _ = cached_contents(&mut cache, &missing, || {
        failures += 1;
        Err(melody_plugin_sdk::CapabilityError::new("io", "读不到"))
    });
    assert_eq!(failures, 2, "失败结果不缓存，下次会重试");
}
