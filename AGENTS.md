# 项目协作与发布规则

## Worktree 与分支

- 本仓库使用 `LLsetnow/BD2ModManager`。先用 `git remote -v` 核对远端，再获取最新的 `staging` 和 `main`。不要把上游仓库的同名分支当作本仓库的基线。
- 每个任务从最新的远端 `staging` 创建独立 Git worktree 并检出新的专属分支。分支名使用 `feat/<简述>`、`fix/<简述>` 或 `chore/<简述>`，简述采用 kebab-case。
- 将改动安全同步到原目录供本地验收，保留已有改动和未跟踪文件。验收通过、任务 PR 合入 `staging` 后，确认没有遗漏的提交和用户文件，再清理对应 worktree。

## GitHub 与合并

- 不使用 GitHub Actions，不新增、恢复或触发 `.github/workflows/` 中的工作流。所有测试、构建、签名和发布均在本地完成。
- **日常合并走任务分支 → `staging`。** 用户只要求「提交并合并」时，合入 `staging` 即完成，不合入 `main`，不发布 Release。开 PR 前将任务分支 rebase 到最新的远端 `staging`，复核差异和测试结果。
- **发布走 `staging` → `main`。** 每次用户要求将 `staging` 合入 `main`，该请求同时授权并要求发布一个新版本。完成合并、签名、发布和线上验证后再交付，无需另行等待发布指令。
- 两阶段都通过 PR，使用 merge commit 保留历史，禁止直接推送到 `staging` 或 `main`。禁止将任务分支直接合入 `main`，不得对共享分支强推或变基。
- 发布前检查两分支的共同祖先、独有提交和最终文件差异。若 `main` 有尚未同步的改动，通过 `main` → `staging` 的同步 PR 对齐并复测。发现范围不明的历史提交或冲突时先确认，避免把未验收内容带入发布。反向同步不触发发布。

## 发布与自动更新

1. 核对上一个正式 Release 及标签。用独立的 `chore/` 分支将新版本号和更新日志经 PR 合入 `staging`。同步 `package.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`src-tauri/tauri.conf.json`、`src/components/modals/WhatsNewModal.vue` 和全部 `src/locales/*.json` 的 `whatsNew` 词条。
2. 完成[本地验证](docs/game-update-modmanager-guide.md#构建与发布命令)，锁定已验收的 `staging` 提交。若任一分支有更新，重新核对差异和验证结果后再合并发布 PR。
3. 在合并后的 `main` 提交上构建 Windows x64 便携版、NSIS 和 MSI，使用本机发布凭据生成更新签名。私钥和密码不得进入仓库、日志或附件。将新标签指向该合并提交，发布为 GitHub 最新正式版。发布说明包含变更摘要、验证结果、合并方式和回退方法。
4. 同时上传便携版、两种安装包、各自的 `.sig` 和有效的 `latest.json`。核对清单中的版本、平台、下载地址和签名，确保与实际附件一致。发布后从 [应用内更新地址](https://github.com/LLsetnow/BD2ModManager/releases/latest/download/latest.json) 下载清单，核对附件摘要，并使用应用内公钥验证更新包。
5. 发布或验证失败时说明已完成的步骤，针对同一版本和合并提交修复并复验，避免重复合并、重复发版或覆盖已发布的标签。保留上一版安装包与回退路径。
