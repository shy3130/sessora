---
name: Sessora
description: 本机项目会话的安静阅读与共享中心
colors:
  canvas: "#f4f6f7"
  surface: "#fff"
  rail: "#e9efed"
  field: "#fafcfc"
  ink: "#202d32"
  ink-2: "#37474e"
  muted: "#596a73"
  line: "#d6dddf"
  line-soft: "#e9edef"
  line-strong: "#bfcacc"
  accent: "#236b58"
  accent-ink: "#194e41"
  accent-hover: "#195341"
  soft: "#e0eee7"
  brand-ink: "#203c32"
  warn-ink: "#805d24"
  warn-soft: "#faf7ee"
  danger: "#ad4551"
  danger-soft: "#f7ecee"
  on-strong: "#ffffff"
  scrim: "#172d2559"
  edge-shadow: "rgba(32,45,50,.12)"
  source-codex: "#d9e9df"
  source-dsh: "#e0e7f7"
  source-zcode: "#eae1f2"
  source-claude: "#f4e9e1"
  source-codex-ink: "#35614c"
  source-dsh-ink: "#475e91"
  source-zcode-ink: "#725782"
  source-claude-ink: "#805036"
typography:
  display:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "20px"
    fontWeight: 650
    lineHeight: "1.4"
    letterSpacing: "-0.025em"
  title:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "21px"
    fontWeight: 600
    lineHeight: "1.4"
    letterSpacing: "-0.025em"
  body:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "14px"
    fontWeight: 400
    lineHeight: "1.75"
    letterSpacing: "0em"
  label:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "11px"
    fontWeight: 500
    lineHeight: "1.6"
    letterSpacing: "0em"
  micro:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "10px"
    fontWeight: 500
    lineHeight: "1.6"
    letterSpacing: "0em"
  compact:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "13px"
    fontWeight: 400
    lineHeight: "1.7"
    letterSpacing: "0em"
  subhead:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "16px"
    fontWeight: 500
    lineHeight: "1.6"
    letterSpacing: "0em"
  heading:
    fontFamily: '-apple-system, BlinkMacSystemFont, "PingFang SC", "Segoe UI", sans-serif'
    fontSize: "18px"
    fontWeight: 600
    lineHeight: "1.45"
    letterSpacing: "-0.01em"
  mono:
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, monospace'
    fontSize: "12px"
    fontWeight: 400
    lineHeight: "1.75"
    letterSpacing: "0em"
rounded:
  xs: "4px"
  sm: "6px"
  md: "8px"
  lg: "10px"
  xl: "12px"
  pill: "999px"
components:
  button-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.surface}"
    rounded: "{rounded.sm}"
    padding: "7px 14px"
  button-primary-hover:
    backgroundColor: "{colors.accent-hover}"
    textColor: "{colors.surface}"
  button-quiet:
    backgroundColor: "transparent"
    textColor: "{colors.accent-ink}"
    rounded: "{rounded.sm}"
    padding: "6px 8px"
  chip-source-codex:
    backgroundColor: "{colors.source-codex}"
    textColor: "{colors.source-codex-ink}"
    rounded: "{rounded.pill}"
    padding: "1px 6px"
  dialog:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "20px 22px 22px"
---

## Overview

Sessora 是一个 Operate 型工作台：用户在这里选择项目、一键配置历史共享，并阅读本机 AI 会话。视觉目标只有一个——**让人安静地读完**：纸白色画布、单一绿色强调色、细发丝边框、没有渐变和装饰性阴影；信息靠字重、间距和留白分层，而不是靠更多颜色。

所有页面共用一套 workspace 主题（`:root[data-theme="workspace"]`）。基础令牌（画布、表面、文字、边框、强调色、圆角）只在 `:root` 定义一次，workspace 主题在其上补充表面色与状态色。`DESIGN.md` 的 token 是规范来源；本文描述这些 token 如何被使用。

## Colors

- **画布与表面**：`canvas` 承载页面底色，`surface` 用于卡片、对话框与阅读器；`rail` 是左侧导航的浅灰绿，`field` 是输入/底部工具区的近白。
- **文字**：`ink` 用于正文与标题，`ink-2` 用于次级正文，`muted` 只用于注释、时间戳和说明（不再更浅）。
- **线条**：`line` 是默认发丝线，`line-soft` 用于同组内容之间的细分隔，`line-strong` 用于输入框和需要明确边界的控件。
- **强调**：`accent` 只用于主行动、当前选中态、焦点环和少量数据强调；`accent-ink` 是可读性更高的文字强调；`accent-hover` 只用于主按钮 hover。整页只允许一个强调色。
- **语义色**：`warn-ink` / `warn-soft` 表示需要注意但不阻塞的状态（临时目录提示、降级）；`danger` / `danger-soft` 只用于错误文案、危险动作、无效字段与危险 chip 的浅底。`on-strong` 是强调色/深色底上的文字色；`scrim` 是弹窗与选项面板的遮罩；`edge-shadow` 只用于可横向滚动区域的边缘提示。来源四色（codex / dsh / zcode / claude）是身份色，只出现在来源徽章和头像上，不参与布局强调。
- 不存在第二套「回退调色板」：`:root` 中的值就是 workspace 主题值；新增界面只使用 DESIGN.md 里的 token，不要写裸色值。

## Typography

- 只有一个字体家族：系统无衬线（`--sans`，含 PingFang SC），代码/路径/事件类型使用 `--mono`。
- 字号档：micro 10 / label 11 / mono 12 / compact 13 / body 14 / subhead 16 / heading 18 / display 20 / title 21。页面标题 21px/600（≤700 宽 18px）；阅读器标题 20px/650（≤700 宽 18px），最多两行截断；正文 14px/1.75、行宽 76ch；说明与元数据 11–13px。
- 数字一律 `font-variant-numeric: tabular-nums`（计数、时间、表格数字），避免跳动。
- 中文标点后不加空格；术语统一使用「会话 / 项目 / 接入 / 共享任务 / 历史共享」。

## Layout

- 桌面：左侧 68px 图标导航 + 目录栏（约 320px）+ 独立滚动的阅读区；两栏各自滚动，页头固定。
- ≤700px：单栏；目录与详情通过 `detail-open` 切换，返回按钮回到列表；底部安全区使用 `env(safe-area-inset-bottom)`。
- 阅读器左右留白 `--reader-pad: clamp(18px, 2.4vw, 42px)`；正文最大 76ch；所有可点击目标在窄屏 ≥44px。
- 8px 为主节奏（4/6/8/10/12/16/20/24/32 的实际间距均来自这一节奏），同组内容紧凑、组间留白更大。

## Elevation & Depth

扁平为主，层级用**色调 + 发丝线 + 极浅投影**表达，不用大阴影：

- `--shadow-nav`（导航选中）、`--shadow-float` / `--shadow-menu`（浮层、来源菜单）、`--shadow-sheet`（底部选项面板）、`--shadow-close`（粘性关闭按钮）、`--shadow-dialog`（模态）、`--shadow-toast`。
- 阴影一律低透明、带偏移与模糊；不使用零偏移彩色光晕。
- 弹窗背景 `--backdrop: #172d2559`。

## Shapes

- 半径：`--r-xs: 4px`（行内代码、微型标记）、`--r-sm: 6px`（按钮、输入框）、`--r-md: 8px`（卡片、浮层、提示条）、`--r-lg: 10px`、`--r-xl: 12px`（对话框）；来源徽章、头像可到 pill。
- 图标统一 1.6px 描边、圆头圆角；不在文字里使用 emoji 或 Unicode 图形代替图标。
- 用户消息气泡使用不对称圆角（左上小、其余大）区分方向；临时目录提示条使用虚线边框，表示“可折叠的临时状态”。

## Components

- **主按钮**：`accent` 底 + 白字，圆角 `--r-sm`；hover 用 `accent-hover`；disabled 透明度 .55；焦点环 2px `accent`、offset 3px。
- **安静按钮（quiet）**：透明底、`accent-ink` 字；hover 出现 `canvas` 底；不抢主行动。
- **目录行 / 项目行**：整行可点（会话行）或用行内动作（项目行）；选中态用 `soft` 底 + `accent-ink` 字；hover 用 `session-hover`；行内动作统一 44px 触控高度。
- **输入与表单**：`line-strong` 边框、`surface` 底；必填错误显示在表单底部 `role=alert`，字段 `aria-invalid` + 红边 + `aria-describedby`；原生浏览器气泡被关闭，文案走站内中文。
- **对话框**：原生 `<dialog>`，`aria-modal="true"`、标题 `aria-labelledby`；窄屏贴底 sheet（选项）或全宽卡片；关闭后焦点回到触发按钮。
- **启动横幅**：读取失败时显示在 topbar 与 workspace 之间，`role=alert`，带“重试”，单行不遮挡内容。

## Do's and Don'ts

- **Do** 用既有 token；需要新颜色先加语义 token，而不是写十六进制。
- **Do** 保持 44px 触控目标、可见焦点环、`prefers-reduced-motion` 与 forced-colors 兜底。
- **Do** 空态说清楚“还没有 / 读不到 / 没有匹配”这三种不同情况，并给下一步动作。
- **Don't** 引入第二个强调色、渐变文字、玻璃拟态、卡片套卡片或装饰性状态点。
- **Don't** 用字号小于 11px 的正文；不要用灰色做“禁用感”的主要表达（用 opacity 或边框）。
- **Don't** 在标题上方加 eyebrow/小标签，也不要给标题配编号。

## 界面结构（2026-11-09 极简改造）

整体仍是同一套纸白绿色工作台主题，但信息层级收敛为「一页一件事」：顶部一条 header（品牌 + 项目共享 / 会话记录两个导航 + 本机连接状态 + 设置），页面标题与说明只在需要时出现；没有左侧全局导航栏，也不再用大标题和导语堆叠入口。

**项目共享（首页）**：左栏固定 264px 项目列表，每行是「项目名 + 共享状态 chip + N 段会话 + 路径」；临时目录项目默认折叠；「添加项目」是可展开表单。右侧是当前项目详情：项目名与路径、一个主按钮、一行状态回执、四个客户端状态行。主按钮随状态变化：开启共享 / 正在检查… / 正在开启共享… / 重试未完成的设置 / 查看会话记录（此时「复制继续工作提示」为次要按钮）/ 重新检查。客户端行 = 来源徽章 + 状态点 + 状态词 + 一行下一步；状态词固定为 已读取 / 已配置，等待首次读取 / 未开启 / 需要重试 / 状态未知。列表里的项目状态来自本地汇总（`integration.overview`，15 秒缓存），不逐个请求。

**会话记录**：左侧 304px 目录（项目筛选 + 来源筛选 + 搜索 + 按天分组的会话列表），右侧阅读区。每行会话本身是真实链接（可新标签打开），右侧常显「复制链接」图标按钮；阅读器头部固定「复制链接」和「更多」（搜索这段、重新读取、工具日志）。目录底部只有一行收录状态，来源异常时才出现「查看同步」链接。移动端单栏：列表 ↔ 阅读器，阅读时隐藏页面标题。

**设置**：单栏 820px，四个区块用发丝线分隔：来源与同步（来源行 + 最近同步任务折叠表 + 立即检查）、浏览器访问、使用帮助（弹窗）、关于。原「来源与同步」独立页并入此处，旧 `?view=status` 自动落到来源区块并聚焦标题。设置页不再放项目选择或客户端接入入口。

**链接**：正文/说明里的链接一律有下划线（1px，offset 3px）；行内动作使用 `link-action`；会话行和复制按钮是可见入口，不藏在「选项」里。

**组件与状态**：状态点（8px，connected=ok / saved=warn / none=line-strong / error=danger）、chip（同步正常、已共享、未开启等）、`link-action`、会话行 `session-open`（grid：来源字母块 / 标题 / 元信息 / 时间）、`.reader-tools`、`.catalog-foot`。所有页面共用 `core.js` 的 node/button/badge/icon/statusDot/chip 与 style.css 令牌。

**代码结构**：`native/sessora-ui/assets/` 拆为 `core.js`（共享 UI 套件与状态）、`app.js`（外壳、路由、SSE、授权）、`library.js`、`sharing.js`、`settings.js`；样式拆为 `style.css`（令牌 + 外壳 + 会话页 + Markdown）、`sharing.css`、`settings.css`。网页资源由 Rust 服务内嵌。

**响应式**：≤700px 时 header 折成品牌行 + 等宽导航行；项目列表变成横向可滚动卡片；设置与共享页单列；阅读器有「返回列表」。触控目标 ≥44px，保留 `prefers-reduced-motion` 与 forced-colors 兜底。
