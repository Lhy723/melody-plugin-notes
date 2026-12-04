//! 能力总线参数解析的单元测试。

use crate::plugin::{query_param, title_param};

#[test]
fn capability_params_accept_objects_and_bare_strings() {
    assert_eq!(
        query_param(&serde_json::json!({ "query": "rust" })).as_deref(),
        Some("rust")
    );
    assert_eq!(
        query_param(&serde_json::json!("rust")).as_deref(),
        Some("rust")
    );
    assert_eq!(
        title_param(&serde_json::json!({ "name": "周报" })).as_deref(),
        Some("周报")
    );
    assert!(title_param(&serde_json::json!({})).is_none());
}
