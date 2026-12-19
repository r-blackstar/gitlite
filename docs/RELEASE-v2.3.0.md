# GitLite v2.3.0

本版本包含三项改进：同步动作链集中到底部动作栏；历史提交显示改动文件与增减行数、diff 增加行号与语法高亮；新增命令行接口（CLI）供脚本 / agent 调用。

## 亮点

- **全宽底部动作栏**：写说明 → 提交 → 拉取 → 推送 整条链在窗口底部一处完成，不再上下分散。
- **历史看得出「变了什么」**：每条提交直接显示改动文件清单与 +增/−删 行数；详情先列改动文件再读 diff。
- **代码页更好看**：diff 加旧/新行号槽、轻量语法高亮（注释/字符串/数字/关键字）、更清晰的增删配色与 +/- 记号。
- **命令行接口（CLI）**：`status / log / diff / commit / push / pull / clone / branches / remote / identity`，
  支持 `--json`，与界面共用同一套 git 核心与运行记录；agent 不用图形识别即可操控。见 `docs/AGENT-CLI.md`。

## 质量

- `cargo test` 53 通过 / 3 忽略；`clippy --all-targets -D warnings` 零警告。
- 新增无头 UI 断言：底部动作栏聚合提交/拉取/推送、历史改动文件清单。
- CLI 已对真实 Gitea 仓库做 clone / commit / push / pull / log / status / diff 端到端验证（临时分支，已清理）。

## 下载

- Windows 10/11 64 位：`GitLite-v2.3.0-windows-x86_64.exe`（便携；旁边放 `git/` 或首启自动下载）。

## 说明

- 便携：配置/凭据/日志在程序目录 `data/`；不写注册表、不碰系统 git 配置。
- 令牌明文存 `data/credentials`（与 git store 一致），勿放共享盘/网盘同步目录；详见 README 安全说明。