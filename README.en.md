<div align="center">

<p><img src="docs/brand/sessora-logo.svg" alt="Sessora" height="54"></p>

Connect your local AI coding conversations by project—switch tools without losing decisions or verbatim context.

[![Version: v0.0.1](https://img.shields.io/badge/Version-v0.0.1-203c32?style=flat-square)](./native/Cargo.toml)
[![License: MIT](https://img.shields.io/badge/License-MIT-203c32?style=flat-square)](./LICENSE)
[![Rust](https://img.shields.io/badge/Rust-Single_Binary-58744a?style=flat-square)](./native/Cargo.toml)
[![Local-Only](https://img.shields.io/badge/Data-Local_Only-3b5c4f?style=flat-square)](./docs/IMPLEMENTATION.md)
[![DCO: Signed-off-by](https://img.shields.io/badge/DCO-Required-4a6258?style=flat-square)](./CONTRIBUTING.md)

[简体中文](./README.md) · **English**

</div>

<p align="center">
  <img src="docs/brand/sessora-overview-en.svg" alt="Sessora local read-only workflow: zero process injection, zero traffic proxying, zero risk-control exposure" width="100%">
</p>

<table width="100%">
  <tr>
    <td width="33%" valign="top">
      <strong>Zero Injection · Zero Ban Risk</strong><br><br>
      Never injects into client processes, patches binaries, proxies LLM traffic, or touches accounts and API keys—reads local logs only and serves bounded history via official MCP or native extensions.
    </td>
    <td width="33%" valign="top">
      <strong>Per-Project Search · Verbatim Proof</strong><br><br>
      Automatically groups sessions from 6 AI clients with full-text search and paginated transcript inspection, plus single-session share exclusion and per-tool switches.
    </td>
    <td width="33%" valign="top">
      <strong>Single Rust Binary · Local-Only</strong><br><br>
      CLI, daemon, MCP server, and embedded Web UI compile into one binary with zero Node.js runtime dependency; data never leaves your machine.
    </td>
  </tr>
</table>

## Quick Start

### macOS Installer (Recommended)

Download **`Sessora-*-macos-universal.dmg`** (supports both Apple Silicon and Intel) from [GitHub Releases](https://github.com/shy3130/sessora/releases), drag **`Sessora.app`** into **Applications**, and launch it normally.

> **First-launch note**: Releases are not Apple-notarized yet. If macOS Gatekeeper blocks the first launch, go to **System Settings → Privacy & Security → Open Anyway** (or run `xattr -dr com.apple.quarantine /Applications/Sessora.app`).

### Build from Source

Requires Rust and Cargo (building and running Sessora does **not** require Node.js; macOS is the primary verified platform).

```sh
./scripts/build.sh
./dist/sessora ui --open
```

On macOS, you can also run `./scripts/package-macos.sh` to build `dist/Sessora.app` and a `.dmg` locally, or double-click **打开 Sessora.command**.

- **Sessions & Continuation**: Filter and search history by project, source, or keyword, verify verbatim transcripts, or copy context manually.
- **Connect AI Tools**: Save read-only client configs for the selected project only (never bulk-enables unrelated projects).
- **Settings → Agent Settings**: Independently pause ingesting new sessions or reading shared history per tool.

## Supported Tools

| Client | Activation After Setup |
| --- | --- |
| Codex | Review and trust the project hook under `/hooks`, then reopen the project session. |
| DSH | Reload the Sessora plugin or restart DSH; enable project sharing for automatic bounded context or call `sessora_search` / `sessora_read`. |
| ZCode | Reload MCP or reopen the current project session. |
| Claude Desktop | Fully quit and relaunch the app, then approve the project's Sessora connector. |
| Claude Code | Re-enter Claude Code at the project root and allow the Sessora MCP entry in `.mcp.json`. |
| Antigravity | Enable the local Sessora plugin and specify the target project when querying. |

See [docs/CONNECT.md](docs/CONNECT.md) (in Chinese) for full setup details and manual configurations.

<details>
<summary><strong>Read-Only CLI Queries</strong></summary>

```sh
./dist/sessora project context --direct --cwd /path/to/project --max-chars 2048
./dist/sessora project search 'keyword' --direct --cwd /path/to/project
```

`--direct` opens the existing local SQLite index in read-only mode (keep the daemon running for continuous index updates). Set `SESSORA_OFF=1` in a shell to temporarily skip automatic context injection.

</details>

<details>
<summary><strong>Development &amp; Verification Commands (Contributors)</strong></summary>

```sh
sh scripts/cargo.sh test --workspace
```

Browser verification scripts require Node.js 24.13+ and pnpm:

- `pnpm check`: Checks design tokens, copy, and docs, builds the Rust binary, and runs workspace tests and the ingest benchmark.
- `pnpm bench:project`: Benchmarks Rust project queries and cross-project isolation.
- `pnpm smoke:ui`: Verifies UI views and the DSH host plugin against an isolated Rust hub.
- `pnpm audit:ui`: Audits 116 UI states across 4 widths (464 checks); `pnpm audit:first-run` verifies the empty hub (16 checks).
- `pnpm smoke:markdown`, `pnpm perf:ui`, `pnpm scale:ui`: Verify Markdown rendering, responsiveness, and 1,200-session scale.

</details>

---

[Connect Guide](docs/CONNECT.md) · [Implementation](docs/IMPLEMENTATION.md) · [Roadmap](docs/PLAN.md) · [Design Tokens](DESIGN.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)

Licensed under [MIT License](LICENSE) · Pull requests welcome (commits must be DCO-signed with `git commit -s`).
