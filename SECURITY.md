# 安全政策 · Security Policy

## 安全边界说明

Sessora 是纯本机、单用户工具：

- 只在本地读取用户已授权的 AI 客户端日志并建立本地 SQLite 索引，不上传对话内容，不代理模型流量，也不收集账号与 API Key。
- 网页界面仅监听 `127.0.0.1`，并通过本机生成的配对凭据限制来源；守护进程使用本机 Unix socket（权限 `0600`）通信。

## 报告安全漏洞

如果你发现涉及跨项目数据越权读取、本地提权、XSS、CSRF、路径穿越或凭据泄露等安全问题，**请勿直接提交公开 Issue**。

请通过 GitHub 仓库的 **Security → Advisories → Report a vulnerability**（私密漏洞报告）提交，并尽量包含：

1. 漏洞影响范围与复现步骤；
2. 涉及的版本号与操作系统环境；
3. 可能的修复思路（可选）。

报告时请勿附带真实密钥、个人对话原文或包含敏感路径的本机数据库快照。维护者会在确认后尽快评估并发布修复版本。

---

## Security Policy (English)

Sessora is a local-only, single-user tool that reads authorized local AI client logs into a local SQLite index. It never uploads conversations, proxies model traffic, or collects API keys. The Web UI binds strictly to `127.0.0.1` with origin-scoped local auth tokens, and the daemon communicates over a user-only local Unix socket (`0600`).

### Reporting a Vulnerability

If you discover a security issue (such as cross-project data leakage, path traversal, XSS/CSRF in the local UI, or credential exposure), **please do not open a public issue**.

Instead, submit a private report via GitHub **Security → Advisories → Report a vulnerability** with:

1. Affected component and clear reproduction steps;
2. Sessora version and operating system;
3. Suggested fix or mitigation (optional).

Please redact any real secrets, personal transcripts, or local database snapshots before reporting.
