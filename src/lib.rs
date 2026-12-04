//! 示范插件 1：本地 Markdown 文档库（纯 Rust → `wasm32-unknown-unknown`）。
//!
//! 演示「插件可以是一个完整应用」这条主线；0.2.0 起按 `docs/18-PLUGIN-UI-V2-SPEC.md`
//! 把插件 UI 协议 V2 用起来：
//!
//! - **设置**：`plugin.toml` 里声明一个 `Path` 目录设置项（同时是 `fs` 授权根）、
//!   两个普通设置项与一个 `Number` 设置项（关联图节点数），宿主自动渲染设置页；
//! - **权限**：只声明 `fs_read` / `fs_write` / `kv`，所有文件访问都经由
//!   `host:fs`（宿主负责防路径穿越）；
//! - **独占布局**：返回 `ui::page(Some(sidebar), content)` —— Icon Rail 右侧的
//!   中间侧栏整块交给本插件（搜索 / 目录树 / 状态提示）；
//! - **递归文档库**：`host::fs::list` 递归扫描授权目录（最多 8 层、跳过隐藏
//!   目录、最多 200 篇 `.md`），按相对 POSIX 路径展示真实的文件夹树；
//! - **协议 V2**：`Spacer` 两端布局、纯图标 `Button`（tooltip + 尺寸档）、
//!   `Breadcrumb` 路径导航、`Presence` 双向显隐的状态条 / 空态提示、
//!   `Transition` 的文档切换与预览↔编辑淡入、`Modal` 新建文档、
//!   `Grid` 统计卡与最近文档、可点击 `Box`、只读 `Table`、`Accordion` 说明；
//! - **可编辑预览**：预览走宿主原生的 `markdown-preview` 高阶槽，「编辑」用
//!   `Textarea` + 「保存」经 `host:fs::write` 真实落盘；
//! - **能力总线**：导出 `notes.list` / `notes.search` / `notes.create` /
//!   `notes.read`，供宿主、`⌘K` 与其它插件（如 `melody.assistant`）调用。
//!
//! 所有 I/O 都走宿主能力，插件自己既不碰文件系统、也不持有任何后台线程；
//! 扫描结果与正文按 `(路径, 字节数)` 缓存，按键不再全量扫盘。
//!
//! ## 模块结构
//!
//! - `model`：数据与缓存（`NoteMeta` / `Hit` / `Status` / `ScanCache` / `ContentCache` / `Preview`）；
//! - `store`：`host:fs` 封装、递归扫描、搜索与新建文档；
//! - `text`：路径校验、文件名清洗、截断与 `[[wiki-link]]` 解析；
//! - `ids`：稳定节点 id 与「节点 id → 相对路径」映射；
//! - `tree`：目录树与协议 `TreeNode` 构造；
//! - `plugin`：插件状态、缓存失效、命令与 `Plugin` trait 实现；
//! - `events`：`UiEvent` → 插件状态变更；
//! - `view`：整页组装与各区域视图（侧栏 / 内容 / Modal / 关联图 / 空态）。

#![deny(unsafe_code)]

mod events;
mod ids;
mod model;
mod plugin;
mod store;
mod text;
mod tree;
mod view;

#[cfg(test)]
mod tests;

use melody_plugin_sdk::export_plugin;

use crate::plugin::NotesPlugin;

export_plugin!(NotesPlugin);
