# melody-plugin-notes

Melody Alpha 插件：**本地文档库**（id `melody.notes`）。在宿主里管理一个本地 Markdown
知识库，纯 Rust 编译到 `wasm32-unknown-unknown`，通过 GitHub Releases 分发到插件市场。

## 功能

- **递归目录树**：扫描授权目录（最多 8 层、跳过隐藏目录、最多 200 篇 `.md`），按相对路径展示真实文件夹结构；
- **正文搜索**：按文件名与正文关键词搜索，返回命中片段；
- **新建文档**：弹窗里选标题与目标目录，按模板生成（`{title}` 会被替换），同名自动追加序号；
- **预览与编辑**：预览走宿主原生 Markdown 组件，编辑用 `Textarea` 经 `host:fs::write` 落盘；
- **关联图**：用 `[[wiki-link]]` 语法展示文档引用关系；
- **能力总线**：导出 `notes.list` / `notes.search` / `notes.create` / `notes.read`，供宿主 `⌘K` 与其它插件调用。

所有文件读写都经宿主能力（`host:fs`），插件自己不直接碰文件系统，也不起后台线程。
扫描结果与正文按 `(相对路径, 字节数)` 缓存，打字搜索不再每次全量扫盘。

## 已知边界

- **搜索只读前 64 篇正文**（`MAX_SEARCH_FILES = 64`）：目录树仍按 200 篇扫描，但全文检索
  按路径顺序只读取前 64 篇，靠后的文档只有文件名能命中；
- **正文 / 预览缓存的键是 `(相对路径, 字节数)`**：外部编辑器改了正文但字节数恰好不变时，
  缓存不会失效，需要在工具条点「重新扫描」才能看到新内容；
- **单篇正文超过 16 K 字符时拒绝进入编辑**：`Textarea` 有协议上限，超长文档进编辑器会
  截断丢数据，所以直接提示改用外部编辑器；
- **「取消」不清「创建后立即进入编辑」勾选**：新建弹窗只清标题草稿，勾选作为偏好保留。

## 插件 UI 协议 V2（0.2.0 起）

0.2.0 按宿主 [`docs/18-PLUGIN-UI-V2-SPEC.md`](https://github.com/Lhy723/melody-alpha/blob/main/docs/18-PLUGIN-UI-V2-SPEC.md)
把 V2 能力用到实际界面上（不是演示，每个都有真实用途）：

| 能力 | 落点 |
| --- | --- |
| `Spacer` | 侧栏「搜索框 ← → 新建按钮」与文档工具条的两端布局 |
| `Button.icon` / `tooltip` / `size` | 侧栏新建（`notebook`，Sm），工具条编辑（`scroll-text`）/ 保存（`circle-check`）/ 重新扫描（`clock`）纯图标按钮 |
| `Breadcrumb` | 文档工具条的路径导航；点目录段切换「新建文档」目标目录并展开祖先，文件名一段不可点 |
| `Presence` | 侧栏状态条、空目录提示、关联图的「画布 ↔ 无连线提示」双向显隐 |
| `Transition` | 切换文档（`doc-<fnv1a>`）与预览 ↔ 编辑（`read` / `edit`）各一层淡入 |
| `Modal` | 新建文档：标题 + 目标目录下拉 + 「创建后立即编辑」+ 预测路径 + 取消 / 创建 |
| `Grid` | 空态的三张统计卡（文档 / 目录 / 关联）与两列「最近文档」 |
| `Box`（可点击） | 「最近文档」整卡点击打开；关联图外层 `surface` 底托 |
| `Table` | 空态的「全部文档」只读表（3 列，最多 60 行） |
| `Accordion` | 「语法与用法」说明，展开态由插件回写 |
| `Alert` | 状态条本体（成功 `success` / 失败 `danger`） |
| `Checkbox` / `Select` | 新建弹窗的「创建后立即编辑」与「目标目录」 |
| `Number` 设置项 | 关联图节点数 `graph_nodes`（1–6，默认 6） |

有意**没有**用的：`Pagination` / `Slider` / `Avatar` / `Skeleton` / `HStack.wrap` /
嵌套 `Page` / 内容区 `Scroll`（宿主已经提供滚动容器）—— 表格没有分页需求，
侧栏 240px 放不下网格，用不上就不硬凑。

> **兼容性**：0.2.0 的视图树里有 V2 节点，需要**含 PL-18 的宿主**
> （`melody-alpha` ≥ `cb7c5d7`）。旧宿主不在兼容承诺内（协议规范 §2）：
> 它会拒绝渲染未知节点而不是降级。注意宿主当前的 crate 版本号仍是 `0.1.0`，
> 所以市场条目里的 `min_host_version` **无法**区分 V1 / V2 宿主，升级顺序只能是
> 「先更新宿主，再安装 0.2.0」。

## 权限与设置

| 权限 | 说明 |
| --- | --- |
| `fs_read` / `fs_write` | 仅在用户选中的「文档目录」内读写 Markdown |
| `kv` | 记住上次选中的文档 |
| `http_domains` / `notifications` / `process_exec` / `bus_invoke` | 未使用 |

设置项：`root`（文档目录，同时是 fs 授权根）、`template`（新建模板）、
`show_graph`（是否显示关联图）、`graph_nodes`（关联图最多画几个节点，1–6，默认 6）。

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
python3 scripts/package.py --version 0.2.0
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
