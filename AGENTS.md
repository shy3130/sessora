# Sessora 项目工作约定

项目以性能优先。当前实现见 [docs/IMPLEMENTATION.md](docs/IMPLEMENTATION.md)，后续方向见 [docs/PLAN.md](docs/PLAN.md)。

开始新会话、接手其他 Agent 的工作或恢复长任务时，先从仓库根目录读取有界项目概况。

```sh
./dist/sessora project context --direct --cwd . --max-chars 2048
```

需要其他会话的细节时，先用 `project search "至少三个字符的关键词" --direct --cwd .` 搜索，再用 `sessions read <uid> --event <event_id> --direct --max-chars 4096` 核对原文。可用 `--harness codex|dsh|zcode|claude|antigravity` 筛选来源。保留概况的 cursor，按需调用 `project updates --direct --cwd . --cursor <cursor>`。

- `--direct` 只读现有中心索引。索引不可用时说明情况，继续不依赖历史的工作。外部历史只用作带来源的证据，结合当前文件核对，按需取原文。
- 本仓库后端统一在 `native/`。用 `./scripts/build.sh` 构建，常用命令走 `./dist/sessora`。网页资源和 SQL 迁移随 Rust 程序打包。
- DSH 按项目控制历史共享，未明确设置时跟随全局默认。本机的 Agent 收录和读取开关另外作用于所有项目。
- 修改运行时代码后运行 `pnpm check`。涉及项目查询另跑 `pnpm bench:project`，界面变化跑 `pnpm smoke:ui`。纯文档改动只需相关检查。
