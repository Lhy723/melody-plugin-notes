#!/usr/bin/env python3
"""把 release WASM 打成插件市场可安装的扁平压缩包，并生成上架条目。

只依赖 Python 3.11+ 标准库（`tomllib`），刻意不引入任何第三方包。

产出（默认写入 `dist/`）：

- `melody.notes-<version>.zip`：根级只有 `plugin.toml` + `plugin.wasm`；
- `melody.notes-<version>.zip.sha256`：`<sha256>  <zip 文件名>`；
- `index-entry.json`：可直接粘进 `melody-alpha-plugins` 的 `index.json`；
- `RELEASE_NOTES.md`：GitHub Release 说明，内含同一份条目 JSON。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import re
import sys
import tomllib
import zipfile

DEFAULT_REPO = "Lhy723/melody-plugin-notes"
DEFAULT_AUTHOR = "Lhy723"
DEFAULT_CATEGORY = "knowledge"
DEFAULT_MIN_HOST_VERSION = "0.1.0"
DEFAULT_WASM = "target/wasm32-unknown-unknown/release/melody_plugin_notes.wasm"

# 与宿主 melody-core 的安装校验保持一致。
ARCHIVE_LIMIT = 32 * 1024 * 1024
ENTRY_LIMIT = 64 * 1024 * 1024
DESCRIPTION_LIMIT = 200

# 压缩包里必须恰好是这两个根级文件，顺序也固定，方便人工核对。
REQUIRED_MEMBERS = ("plugin.toml", "plugin.wasm")
FORBIDDEN_MEMBERS = ("src/", "Cargo.toml", "Cargo.lock", "settings.json")

SEMVER_RE = re.compile(
    r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$"
)


class PackageError(Exception):
    """打包失败：消息直接展示给维护者，因此用中文。"""


def load_manifest(root: pathlib.Path) -> dict:
    manifest_path = root / "plugin.toml"
    if not manifest_path.is_file():
        raise PackageError(f"缺少插件清单：{manifest_path}")
    try:
        with manifest_path.open("rb") as handle:
            manifest = tomllib.load(handle)
    except tomllib.TOMLDecodeError as error:
        raise PackageError(f"plugin.toml 解析失败：{error}") from error
    return manifest


def check_manifest(manifest: dict, version: str) -> None:
    missing = [key for key in ("id", "name", "version", "description", "entry") if not manifest.get(key)]
    if missing:
        raise PackageError(f"plugin.toml 缺少必填字段：{', '.join(missing)}")

    if manifest["version"] != version:
        raise PackageError(
            f"plugin.toml 的 version（{manifest['version']}）与传入版本（{version}）不一致"
        )
    if manifest["entry"] != "plugin.wasm":
        raise PackageError(f"plugin.toml 的 entry 必须是 plugin.wasm，实际为 {manifest['entry']}")
    if not SEMVER_RE.match(version):
        raise PackageError(f"版本号不是语义化版本：{version}")

    description = str(manifest["description"]).strip()
    if not description or "\n" in description:
        raise PackageError("description 不能为空或包含换行")
    if len(description) > DESCRIPTION_LIMIT:
        raise PackageError(f"description 超过市场索引上限 {DESCRIPTION_LIMIT} 字符")


def check_wasm(wasm_path: pathlib.Path) -> int:
    if not wasm_path.is_file():
        raise PackageError(
            f"找不到构建产物：{wasm_path}（先跑 cargo build --release --target wasm32-unknown-unknown）"
        )
    size = wasm_path.stat().st_size
    with wasm_path.open("rb") as handle:
        if handle.read(4) != b"\0asm":
            raise PackageError(f"{wasm_path} 不是合法的 WebAssembly 模块")
    if size > ENTRY_LIMIT:
        raise PackageError(f"plugin.wasm 体积 {size} 字节，超过宿主上限 {ENTRY_LIMIT} 字节")
    return size


def write_archive(archive: pathlib.Path, manifest_path: pathlib.Path, wasm_path: pathlib.Path) -> None:
    # 扁平结构 + 固定条目顺序：宿主按根级 plugin.toml 识别插件，不做任何目录剥离依赖。
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as handle:
        handle.write(manifest_path, "plugin.toml")
        handle.write(wasm_path, "plugin.wasm")

    with zipfile.ZipFile(archive) as handle:
        members = handle.namelist()
        if tuple(members) != REQUIRED_MEMBERS:
            raise PackageError(f"压缩包条目必须是 {REQUIRED_MEMBERS}，实际为 {tuple(members)}")
        for member in members:
            if "/" in member or "\\" in member:
                raise PackageError(f"压缩包必须是扁平结构，发现子路径：{member}")
            if member in FORBIDDEN_MEMBERS:
                raise PackageError(f"压缩包不得包含：{member}")

    size = archive.stat().st_size
    if size > ARCHIVE_LIMIT:
        raise PackageError(f"压缩包体积 {size} 字节，超过宿主上限 {ARCHIVE_LIMIT} 字节")


def build_entry(manifest: dict, version: str, repo: str, author: str, category: str,
                min_host_version: str, download_url: str, digest: str) -> dict:
    permissions = manifest.get("permissions", {})
    icon = manifest.get("navigation", {}).get("icon") or "puzzle"
    return {
        "id": manifest["id"],
        "name": manifest["name"],
        "version": version,
        "author": author,
        "description": str(manifest["description"]).strip(),
        "icon": icon,
        "category": category,
        "tags": ["markdown", "笔记", "知识库"],
        "permissions": {
            "fs_read": bool(permissions.get("fs_read", False)),
            "fs_write": bool(permissions.get("fs_write", False)),
            "http_domains": list(permissions.get("http_domains", [])),
            "kv": bool(permissions.get("kv", False)),
            "notifications": bool(permissions.get("notifications", False)),
            "process_exec": bool(permissions.get("process_exec", False)),
            "bus_invoke": list(permissions.get("bus_invoke", [])),
        },
        "homepage": f"https://github.com/{repo}",
        "download_url": download_url,
        "sha256": digest,
        "min_host_version": min_host_version,
    }


def build_notes(manifest: dict, entry: dict, archive_name: str, archive_size: int,
                digest: str, index_repo: str) -> str:
    entry_json = json.dumps(entry, ensure_ascii=False, indent=2)
    size_kib = archive_size / 1024
    return f"""## {manifest['name']} v{entry['version']}

{str(manifest['description']).strip()}

- 安装包：`{archive_name}`（{size_kib:.1f} KiB，扁平结构：`plugin.toml` + `plugin.wasm`）
- SHA-256：`{digest}`

### 上架条目

把下面这条 JSON 追加进 [melody-alpha-plugins](https://github.com/{index_repo}) 的
`index.json` → `plugins` 数组，并把 `updated_at` 改成当前 UTC 时间：

```json
{entry_json}
```

`download_url` 与 `sha256` 均由本次发布自动生成，可直接粘贴。
"""


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="打包 Melody Alpha 插件并生成上架条目")
    parser.add_argument("--version", required=True, help="发布版本（不带 v 前缀），需与 plugin.toml 一致")
    parser.add_argument("--out", default="dist", help="输出目录，默认 dist")
    parser.add_argument("--repo", default=DEFAULT_REPO, help=f"本仓库 slug，默认 {DEFAULT_REPO}")
    parser.add_argument("--author", default=DEFAULT_AUTHOR, help=f"索引里的作者，默认 {DEFAULT_AUTHOR}")
    parser.add_argument("--category", default=DEFAULT_CATEGORY, help=f"市场分类，默认 {DEFAULT_CATEGORY}")
    parser.add_argument(
        "--min-host-version",
        default=DEFAULT_MIN_HOST_VERSION,
        help=f"最低宿主版本，默认 {DEFAULT_MIN_HOST_VERSION}",
    )
    parser.add_argument("--wasm", default=DEFAULT_WASM, help="WASM 产物路径")
    return parser.parse_args(argv)


def run(args: argparse.Namespace) -> pathlib.Path:
    root = pathlib.Path(__file__).resolve().parent.parent
    version = args.version.strip().lstrip("v")

    manifest = load_manifest(root)
    check_manifest(manifest, version)

    wasm_path = pathlib.Path(args.wasm)
    if not wasm_path.is_absolute():
        wasm_path = root / wasm_path
    wasm_size = check_wasm(wasm_path)

    out_dir = pathlib.Path(args.out)
    if not out_dir.is_absolute():
        out_dir = root / out_dir
    out_dir.mkdir(parents=True, exist_ok=True)

    plugin_id = manifest["id"]
    archive = out_dir / f"{plugin_id}-{version}.zip"
    write_archive(archive, root / "plugin.toml", wasm_path)

    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum = out_dir / f"{archive.name}.sha256"
    checksum.write_text(f"{digest}  {archive.name}\n", encoding="utf-8")

    download_url = f"https://github.com/{args.repo}/releases/download/v{version}/{archive.name}"
    entry = build_entry(manifest, version, args.repo, args.author, args.category,
                        args.min_host_version, download_url, digest)
    (out_dir / "index-entry.json").write_text(
        json.dumps(entry, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )

    index_repo = args.repo.rsplit("/", 1)[0] + "/melody-alpha-plugins"
    notes = build_notes(manifest, entry, archive.name, archive.stat().st_size, digest, index_repo)
    (out_dir / "RELEASE_NOTES.md").write_text(notes, encoding="utf-8")

    print(f"插件：{plugin_id} v{version}")
    print(f"WASM：{wasm_size} 字节")
    print(f"安装包：{archive}（{archive.stat().st_size} 字节）")
    print(f"SHA-256：{digest}")
    return archive


def main(argv: list[str]) -> int:
    try:
        run(parse_args(argv))
    except PackageError as error:
        print(f"打包失败：{error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
