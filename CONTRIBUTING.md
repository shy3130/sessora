# 参与 Sessora 贡献

感谢你关注并参与 Sessora。提交 Pull Request 前，请按本指南完成验证并签署贡献声明。

## 1. 开发与提交前验证

- 后端代码统一在 `native/`，使用 `./scripts/build.sh` 构建，常用命令通过 `./dist/sessora` 执行。
- 改动运行时代码后运行 `pnpm check`；涉及项目查询额外运行 `pnpm bench:project`；涉及网页界面改动运行 `pnpm smoke:ui`。纯文档改动只需运行相关检查（例如 `pnpm check:docs`）。
- 不要提交本机对话日志、数据库快照、密钥、授权 Token 或机器绝对路径。

## 2. 贡献许可与来源声明

本项目采用 **DCO（Developer Certificate of Origin）与贡献许可条款**：提交时声明代码来源合法，并授予项目维护者持续维护与分发该贡献所需的许可。

### 2.1 每次提交必须签署 DCO

所有 PR 提交都必须包含 `Signed-off-by` 尾注，声明该贡献由你本人创作或你有权按本项目条款提交，并同意本节的贡献许可条款：

```bash
git commit -s -m "fix(scope): 说明"
```

`-s` 会自动在提交信息末尾追加一行（姓名与邮箱须真实且与 Git 提交身份一致）：

```text
Signed-off-by: 你的名字 <you@example.com>
```

DCO 原文见 <https://developercertificate.org/>。未签署 `Signed-off-by` 的 PR 无法合入，仓库 CI 的 DCO 检查会自动拦截。

### 2.2 贡献许可条款

提交贡献（包括但不限于 PR、Patch、代码或文档提交）即表示你授予本项目维护者一项**永久、不可撤销、全球范围、非独占、免版税**的版权许可（含再许可权），允许维护者按项目当前协议（见 [`LICENSE`](LICENSE)）或在后续版本调整协议时使用、修改和分发你的贡献。

你仍然保留对自己贡献的版权与署名权；本条款不改变你的署名权，也不影响你独立使用、分发自己创作的贡献部分。

### 2.3 历史版本边界

- 已经以 MIT 协议公开发布的历史版本**永久保持 MIT**，不会被追溯撤销或修改；
- 后续版本若调整许可协议，仅适用于新发布的版本。

### 2.4 需要签署书面 CLA 的情形

出现以下情形时，仅靠 DCO 提交尾注不够，还需另行签署书面 CLA（个人 ICLA 或企业 CCLA）：

- 贡献属于你在雇主职责范围内完成的工作（须由雇主签署 CCLA）；
- 贡献涉及你本人或雇主持有的专利；
- 单次贡献体量较大，或对核心架构有实质性影响。

需要时维护者会在对应 PR 中提示并提供书面文本，签署记录在仓库外单独归档。

### 2.5 提交前自检清单

- [ ] 提交已使用 `git commit -s` 签署 DCO；
- [ ] `Signed-off-by` 中的姓名和邮箱真实，且与 Git 提交身份一致；
- [ ] 如贡献涉及职务作品或专利，已在 PR 中明确说明；
- [ ] 已运行与本次改动相对应的本地检查（如 `pnpm check`）。

---

## 3. Contribution Licensing & Provenance (English Summary)

This repository uses **DCO (Developer Certificate of Origin) and Contribution License**:

1. **DCO Sign-off**: Every commit in a Pull Request must include a `Signed-off-by: Name <email>` trailer (`git commit -s`), matching your real Git identity and affirming the [Developer Certificate of Origin](https://developercertificate.org/) as well as the contribution terms below. Unsigned PRs are blocked by CI.
2. **Contribution License**: By submitting a contribution, you grant the project maintainer a **perpetual, irrevocable, worldwide, non-exclusive, royalty-free** copyright license (including the right to sublicense) to use, modify, and distribute your contribution under the project's current license (see [`LICENSE`](LICENSE)) or under updated license terms in future versions.
3. **Copyright & Attribution Retention**: You retain copyright and attribution rights to your own contribution, and remain free to use your own contribution independently.
4. **Historical Boundary**: Past releases distributed under the MIT License remain permanently under MIT; any future license update applies only to newly released versions.
5. **Written CLA Triggers**: Contributions made within the scope of employment (requiring a corporate CCLA), involving patents held by you or your employer, or introducing substantial architectural changes require a formal written CLA upon the maintainer's request.
