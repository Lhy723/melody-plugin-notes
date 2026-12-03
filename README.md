# melody-plugin-notes

Melody Alpha 插件：**本地文档库**（id `melody.notes`）。在宿主里管理一个本地 Markdown
知识库，纯 Rust 编译到 `wasm32-unknown-unknown`，通过 GitHub Releases 分发到插件市场。

## 功能

- **递归目录树**：扫描授权目录（最多 8 层、跳过隐藏目录、最多 200 篇 `.md`），按相对路径展示真实文件夹结构；
- **正文搜索**：按文件名与正文关键词搜索，返回命中片段；
- **新建文档**：按模板生成（`{title}` 会被替换），同名自动追加序号；
- **预览与编辑**：预览走宿主原生 Markdown 组件，编辑用 `Textarea` 经 `host:fs::write` 落盘；
- **关联图**：用 `[[wiki-link]]` 语法展示文档引用关系；
- **能力总线**：导出 `notes.list` / `notes.search` / `notes.create` / `notes.read`，供宿主 `⌘K` 与其它插件调用。

所有文件读写都经宿主能力（`host:fs`），插件自己不直接碰文件系统，也不起后台线程。

## 权限与设置

| 权限 | 说明 |
| --- | --- |
| `fs_read` / `fs_write` | 仅在用户选中的「文档目录」内读写 Markdown |
| `kv` | 记住上次选中的文档 |
| `http_domains` / `notifications` / `process_exec` / `bus_invoke` | 未使用 |

设置项：`root`（文档目录，同时是 fs 授权根）、`template`（新建模板）、`show_graph`（是否显示关联图）。

## 本地开发

```bash
rustup target add wasm32-unknown-unknown

cargo fmt --check
cargo clippy --target wasm32-unknown-unknown -- -D warnings
cargo test

cargo build --release --target wasm32-unknown-unknown
```

产物：`target/wasm32-unknown-unknown/release/melody_plugin_notes.wasm`。

调试时把它重命名为 `plugin.wasm`，和根目录的 `plugin.toml` 一起放进
`~/Library/Application Support/melody-alpha/plugins/melody.notes/`，重启宿主即可加载。

## 发版

1. 修改 `plugin.toml` 的 `version`（例如 `0.2.0`）并提交；
2. 打 tag 并推送：

   ```bash
   git tag v0.2.0
   git push origin v0.2.0
   ```

3. `.github/workflows/release.yml` 会依次执行：校验 tag 版本与 `plugin.toml` 一致 →
   `cargo build --release --target wasm32-unknown-unknown` → 打包成扁平结构的
   `melody.notes-<version>.zip`（仅 `plugin.toml` + `plugin.wasm`）→ 生成 `.sha256`
   → 创建 GitHub Release 并上传两个文件。

Release 说明里直接附带**上架条目 JSON**（`download_url` 与 `sha256` 已填好）。

本地预览打包（不发布）：

```bash
cargo build --release --target wasm32-unknown-unknown
python3 scripts/package.py --version 0.1.0
```

产出在 `dist/`：`.zip`、`.zip.sha256`、`index-entry.json`、`RELEASE_NOTES.md`。

## 上架到插件市场

把 Release 说明里的条目 JSON（或 `dist/index-entry.json`）追加到
[melody-alpha-plugins](https://github.com/Lhy723/melody-alpha-plugins) 的 `index.json` →
`plugins` 数组，更新 `updated_at`，提交后宿主「设置 → 插件 → 插件市场」刷新索引即可看到。

## 目录结构

```
Cargo.toml       独立 crate（cdylib），依赖 git 上的 melody-plugin-sdk
plugin.toml      插件清单：id / 权限 / 设置项 / 能力导出
src/lib.rs       插件实现与单元测试
scripts/package.py  打包 + sha256 + 上架条目（仅 Python 标准库）
.github/workflows/  ci.yml（格式/lint/测试）、release.yml（tag 发版）
```
