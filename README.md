<div align="center">

<p><img src="docs/brand/sessora-logo.svg" alt="Sessora" height="54"></p>

在本地把多个 AI 编程工具的对话按项目串起来——换工具继续写代码，直接查决定、核原文。

[![Version: v0.0.1](https://img.shields.io/badge/Version-v0.0.1-203c32?style=flat-square)](./native/Cargo.toml)
[![License: MIT](https://img.shields.io/badge/License-MIT-203c32?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Single_Binary-58744a?style=flat-square)](./native/Cargo.toml)
[![Local-Only](https://img.shields.io/badge/Data-Local_Only-3b5c4f?style=flat-square)](./docs/IMPLEMENTATION.md)
[![DCO: Signed-off-by](https://img.shields.io/badge/DCO-Required-4a6258?style=flat-square)](./CONTRIBUTING.md)

**简体中文** · [English](./README.en.md)

</div>

<p align="center">
  <img src="docs/brand/sessora-overview.svg" alt="Sessora 本机只读工作流：零进程注入、不代理流量、不触发平台风控" width="100%">
</p>

<table width="100%">
  <tr>
    <td width="33%" valign="top">
      <strong>零注入 · 不触发风控</strong><br><br>
      不注入客户端进程，不修改程序，不拦截或代理模型请求，不碰账号与 API Key；只读本机日志，通过官方 MCP 或原生扩展按需返回原文。
    </td>
    <td width="33%" valign="top">
      <strong>按项目检索 · 原文可核对</strong><br><br>
      自动归组 6 款 AI 工具对话，支持关键词全文检索与原文分页核对；单段敏感会话可排除共享，各工具收录与读取独立开关。
    </td>
    <td width="33%" valign="top">
      <strong>单文件 Rust · 纯本机运行</strong><br><br>
      CLI、守护进程、MCP 与内嵌网页服务打进单个二进制，构建与运行零 Node.js 依赖，索引与配置永不离开本机。
    </td>
  </tr>
</table>

## 快速开始

### macOS 安装包（推荐）

前往 [GitHub Releases](https://github.com/shy3130/sessora/releases) 下载 **`Sessora-*-macos-universal.dmg`**（同时支持 Apple Silicon 与 Intel），打开后将 **`Sessora.app`** 拖入「应用程序」文件夹即可双击启动。

> **首次打开提示**：当前安装包暂未经过 Apple 开发者公证。如 macOS 提示“无法验证开发者”，请打开「系统设置 → 隐私与安全性」点击 **仍要打开**（或在终端执行 `xattr -dr com.apple.quarantine /Applications/Sessora.app`）。

### 从源码构建

需要 Rust 与 Cargo（构建和运行 Sessora 本身**无需 Node.js**；主要验证环境为 macOS）。

```sh
./scripts/build.sh
./dist/sessora ui --open
```

macOS 也可运行 `./scripts/package-macos.sh` 在本地生成 `dist/Sessora.app` 与 `.dmg` 安装包，或直接双击 **打开 Sessora.command** 启动。

- **对话与续聊**：按项目、来源和关键词检索历史，分页核对原文或手工复制前情。
- **连接 AI 工具**：仅为当前选中项目配置只读历史接入，不批量开启其他项目。
- **设置 → Agent 设置**：按工具分别暂停收录新会话或暂停读取共享历史。

## 支持的工具

| 工具 | 首次接入后的启用方式 |
| --- | --- |
| Codex | 在 `/hooks` 中检查并信任项目 hook，重新打开该项目对话。 |
| DSH | 重载 Sessora 插件或重启 DSH；开启项目共享后可自动注入简短上下文或调用 `sessora_search` / `sessora_read`。 |
| ZCode | 重载 MCP 或重新打开当前项目对话。 |
| Claude Desktop | 完全退出并重开，在连接器中确认对应项目的 Sessora 服务。 |
| Claude Code | 在项目根目录重新进入 Claude Code，允许 `.mcp.json` 中的 Sessora 服务。 |
| Antigravity | 启用 Sessora 本机插件，查询时明确指定要读取的项目。 |

详细接入方式与手动配置见 [完整连接说明](docs/CONNECT.md)。

<details>
<summary><strong>命令行只读查询（CLI）</strong></summary>

```sh
./dist/sessora project context --direct --cwd /你的项目目录 --max-chars 2048
./dist/sessora project search '相关关键词' --direct --cwd /你的项目目录
```

`--direct` 以只读模式直接读取现有本机 SQLite 索引（保持索引更新需运行中心）。终端启动前设置 `SESSORA_OFF=1` 可临时跳过自动上下文注入。

</details>

<details>
<summary><strong>开发与验证命令（贡献者）</strong></summary>

```sh
sh scripts/cargo.sh test --workspace
```

浏览器验证脚本需要 Node.js 24.13+ 和 pnpm：

- `pnpm check`：检查设计令牌、文案和文档，构建 Rust 程序并运行测试及收录基准。
- `pnpm bench:project`：测量 Rust 项目查询与作用域隔离性能。
- `pnpm smoke:ui`：使用隔离的 Rust 中心验证界面与 DSH 宿主插件。
- `pnpm audit:ui`：在四个宽度运行 116 个界面状态，共 464 项；`pnpm audit:first-run` 验证空中心，共 16 项。
- `pnpm smoke:markdown`、`pnpm perf:ui`、`pnpm scale:ui`：验证 Markdown、交互响应与 1,200 段会话规模。

</details>

---

[连接说明](docs/CONNECT.md) · [实现说明](docs/IMPLEMENTATION.md) · [产品方向](docs/PLAN.md) · [界面规范](DESIGN.md) · [贡献指南](CONTRIBUTING.md) · [安全说明](SECURITY.md)

采用 [MIT License](LICENSE) 开源 · 欢迎提交 PR（提交需使用 `git commit -s` 签署 DCO）。
