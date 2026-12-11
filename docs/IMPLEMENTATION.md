# Sessora 当前实现

## 运行结构

`dist/sessora` 是唯一的后端可执行文件。`native/` 中各个 Rust crate 分别负责命令行、守护进程、日志适配、SQLite 索引、MCP 和浏览器服务。Rust 内嵌 [网页资源](../native/sessora-ui/assets) 与 [数据库迁移](../native/sessora-store/sql)，发布构建无需 Node.js。

桌面启动器使用 `sessora ui --open`；操作命令通过本机 Unix socket 与同一个守护进程通信。`--direct` 查询直接以只读模式打开已有 SQLite 索引。MCP 握手与工具列表不会启动历史收录，首次工具查询才会连接中心。浏览器通过本机授权链接配对，凭据只对当前访问来源有效。

保留两个旧配置兼容入口。`dist/sessora-hook` 是指向同一个 Rust 程序的符号链接，已有 Codex 信任路径可继续使用。`bin/sessora.mjs` 只把旧 MCP 命令和参数转交给 Rust，供已有工具配置使用。新配置直接使用 Rust 程序。DSH 的宿主插件使用 JavaScript 注册事件和工具，通过本机 socket 请求 Rust 完成项目解析、读取、上下文裁剪、权限检查和活动记录。

## 会话与共享

- 日志来源覆盖 Codex、DSH、ZCode、Claude Code、Claude Desktop 和 Antigravity。来源支持重新发现和手动登记。自动监听配合低频对账，单个来源的读取错误独立显示。
- 日常界面为「对话与续聊」「连接 AI 工具」「设置」。支持按项目和来源筛选、正文搜索、原文分页、会话和消息链接、排除单段会话的共享，以及手动复制前情。工具记录按需展开。
- 一键接入只保存当前项目的配置，失败时只重试缺失项。保存配置、宿主授权和实际读取分别显示。Antigravity 可按明确项目查阅全局插件入口，DSH 另有按项目设置的历史共享权限。
- 「Agent 设置」的收录和读取开关独立生效，持久保存于 `agent-settings.json`。暂停收录会停止相应监听并跳过扫描，当前扫描结束后确认；恢复后检查遗漏的日志。暂停读取覆盖已有的带接收端身份的 MCP、Codex hook 和 DSH 原生历史入口。已送入对话的内容无法撤回。旧手动 MCP 若未声明接收端，须用新版配置接入才能受对应开关控制。

## 兼容与验收

以 schema 5 为当前索引版本，继续读取现有中心。Rust 保留历史数据库迁移与 DSH 旧共享策略导入。已收录会话、项目和设置随中心目录使用；备份与恢复支持收录开关和读取开关，恢复时生成新授权密钥。旧执行数据库作为已有用户数据保留；中心不会打开或恢复旧队列。

`pnpm check` 运行 Rust 构建、测试和收录基准。`pnpm bench:project` 用合成会话验证项目范围、正文分页和跨项目搜索隔离。`pnpm smoke:ui`、`pnpm smoke:markdown`、`pnpm perf:ui`、`pnpm scale:ui` 与 `pnpm audit:ui` 均访问同一套 Rust 服务代码，测试数据和截图与真实中心隔离。界面审计覆盖 116 个界面状态，共 464 项，空中心另有 16 项验证。
