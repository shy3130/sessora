# 连接 AI 工具

在 Sessora 选择「连接 AI 工具」和项目，再选择「一键连上常用工具」或单项连接。已有设置会合并保留。客户端首次加载时按提示确认，开启后在同一项目的对话里要求查阅近期历史、搜索某个决定，或打开原文。

| 工具 | 首次连接后的操作 |
| --- | --- |
| Codex | 在 `/hooks` 中检查并信任项目 hook，重新打开该项目的对话。 |
| DSH | 重新加载 Sessora 插件或重启 DSH。在连接页开启该项目的历史共享，可自动获得简短上下文，也可调用 `sessora_search` 和 `sessora_read`。 |
| ZCode | 重载 MCP 或重新打开当前项目的对话。 |
| Claude Desktop | 完全退出并重开，在连接器里确认对应项目的 Sessora 服务。 |
| Claude Code | 在项目根目录重新进入 Claude Code，允许 `.mcp.json` 中的 Sessora 服务。包含本机路径的配置适合排除出版本控制。 |
| Antigravity | 启用 Sessora 本机插件。查询时明确要读取的项目。 |

在「设置 → Agent 设置」可以暂停特定工具的收录或读取。读取暂停后，一键连接会跳过该工具。DSH 还可通过下面的命令管理项目共享。

```sh
./dist/sessora project sharing --cwd /你的项目目录
./dist/sessora project sharing on --cwd /你的项目目录
./dist/sessora project sharing off --cwd /你的项目目录
./dist/sessora project sharing inherit --cwd /你的项目目录
```

## 手动读取和接入

```sh
./dist/sessora project context --direct --cwd /你的项目目录 --max-chars 2048
./dist/sessora project search '相关关键词' --direct --cwd /你的项目目录
./dist/sessora sessions read <uid> --event <event_id> --direct --max-chars 4096
./dist/sessora project updates --direct --cwd /你的项目目录 --cursor <游标>
```

`doctor --print-config --project <项目编号>` 输出各客户端的只读 MCP 命令。`live config --cwd <项目目录> --harness <工具>` 查看原生接入配置。新版命令会声明接收端身份，便于中心按工具对读取生效。旧手动 MCP 连接若没有接收端身份，可以换用新版配置。

启动终端会话前设置 `SESSORA_OFF=1`，可临时跳过该窗口的 Codex 或 DSH 自动注入。工具宿主仍负责会话本身与权限。
