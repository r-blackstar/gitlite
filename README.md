# GitLite

极简、便携、无黑箱的 Git 图形客户端。纯 Rust（[egui](https://github.com/emilk/egui)）编写，单文件可执行；面向 Git 新手，同时提供供脚本 / agent 调用的命令行接口。

## 简介

GitLite 把 Git 的日常操作收敛为三个动作：**选择仓库文件夹 → 勾选要提交的文件 → 写一句说明提交**。暂存区、上游、领先/落后等概念被翻译为直白文案，仅在需要时出现。

设计取向：

- **便携**：单文件可执行，配置 / 凭据 / 日志集中在程序目录 `data/`，不写注册表、不修改系统 git 配置，删除目录即卸载。
- **无黑箱**：每一次 git 调用的完整命令与原始输出都记录在「运行记录」中，可逐条核对。
- **克制的功能面**：只做日常必需（提交 / 历史 / 分支 / 拉取 / 推送 / 冲突提示），不暴露 rebase / stash / submodule 等高级概念。

## Agent / 脚本操作（复制即用）

新人或 agent 不必翻文档：把下面这段话补上两个路径后**整段复制给 agent** 即可开始操作。
agent 标准入口为仓库根 [AGENTS.md](AGENTS.md)，完整说明见 [docs/AGENT-CLI.md](docs/AGENT-CLI.md)。

```
请用 GitLite 的命令行接口帮我管理仓库，不要操作图形界面。
GitLite 可执行文件在：<GitLite.exe 的完整路径>
目标仓库在：<仓库文件夹的完整路径>

规则：
1. 每条命令都加 --repo "<仓库文件夹的完整路径>" 和 --json，便于你解析结果。
2. 先跑 status 看清分支 / 远程 / 改动文件，再决定下一步。
3. 提交用 commit -m "一句中文说明"；默认提交全部改动，如只提交部分用 --files a,b。
4. 提交后跑 push 推送；如落后先跑 pull。
5. 任何一步失败（退出码非 0 或 json.ok=false），把 error 原文告诉我，不要自行重试破坏性操作。
6. 不要在任何输出 / 文件里写入令牌或密码。

常用命令：
  <exe> status --repo "<仓库>" --json
  <exe> log -n 20 --repo "<仓库>" --json
  <exe> diff --file <相对路径> --repo "<仓库>" --json
  <exe> commit -m "说明" --repo "<仓库>" --json
  <exe> push --repo "<仓库>" --json
  <exe> pull --repo "<仓库>" --json
```

## 特性

- **更改 / 历史双视图**：更改视图列出未提交文件并勾选入本次提交；历史视图浏览提交记录。
- **底部动作栏**：写说明 → 提交 → 拉取 → 推送，整条动作链集中在窗口底部。
- **可读的 diff**：大工作区彩色差异，带旧/新行号与轻量语法高亮；每条提交直接显示改动文件清单与 +增/−删 行数。
- **访问条**：远程地址、上游领先/落后、凭据状态常驻一行。
- **自带 Git**：可内置便携 Git 或首次启动自动下载，目标机无需预装 Git。
- **凭据按主机共用**：同一主机的仓库共用一份登录信息；凭据仅存本机，界面与日志中打码。
- **命令行接口**：`status / log / diff / commit / push / pull / clone / branches / remote / identity`，支持 `--json`，与 GUI 共用同一套 git 核心。

## 界面预览

| 更改页 + 底部动作栏 | 历史详情 + 行号高亮 diff |
|---|---|
| ![更改页](docs/accept-v2.3/01-changes-bottombar.png) | ![历史详情](docs/accept-v2.3/04-history-detail-files.png) |

## 快速开始

1. 从 Releases 页面下载对应平台产物，命名规则 `GitLite-<版本>-<系统>-<架构>`（如 `GitLite-v2.3.1-windows-x86_64.exe`）。
2. 放入任意目录；如需内置 Git，将便携 Git 置于同级 `git/` 文件夹，或首次启动时在自检页自动下载。
3. 运行可执行文件。窗口标题与状态栏显示版本 / 架构 / 目标平台，便于问题定位。

## 命令行

```bash
gitlite status --repo /path/to/repo --json
gitlite log -n 10 --repo /path/to/repo --json
gitlite commit -m "说明" --repo /path/to/repo --json
gitlite push --repo /path/to/repo --json
```

完整子命令、参数与可复制指令见 [docs/AGENT-CLI.md](docs/AGENT-CLI.md)。

## 从源码构建

依赖：Rust stable（MSRV 见 `Cargo.toml`）。GUI 基于 eframe/egui（glow 后端），序列化用 serde/serde_json，无重型原生依赖。

```bash
cargo build                              # 调试构建
cargo build --release                    # 发布构建
cargo test                               # 单元 + 集成 + 无头 UI 测试
cargo clippy --all-targets -- -D warnings  # 零警告门禁
```

Windows 便携包与 Linux AppImage 的打包脚本见 `scripts/`。

## 项目结构

| 模块 | 职责 |
|---|---|
| `src/git.rs` | 唯一 git 执行器：调用、错误翻译、凭据读写、克隆与便携 Git 下载 |
| `src/model.rs` | 纯数据结构：Snapshot / FileChange / Commit / FileStat |
| `src/app.rs` | 状态与异步消息泵：轮询、防串仓、提交/推送/拉取动作 |
| `src/ui.rs` | 界面绘制：顶栏 / 访问条 / 侧栏 / 底部动作栏 / 工作区 / 弹层 |
| `src/highlight.rs` | 轻量语法高亮（字符扫描，无第三方 lexer） |
| `src/cli.rs` | 命令行子命令 + JSON 输出，复用 `git.rs` |
| `src/paths.rs` 等 | 数据目录 / 最近仓库 / 运行记录 / 配色 / 剪贴板 |

架构约定：界面只绘制不执行业务；所有 git 调用经统一执行器并记运行记录；UI 具备无头渲染测试（`ui.rs::layout_tests`）。

## 文档

- [docs/AGENT-CLI.md](docs/AGENT-CLI.md) — 命令行接口与可复制指令
- [docs/REDESIGN-v2.2.md](docs/REDESIGN-v2.2.md) — 界面布局设计
- [docs/E2E.md](docs/E2E.md) — 需真实服务端的端到端测试
- [docs/交付说明.md](docs/交付说明.md) — 开发交接与发版流程

## 许可

MITNC-1.0（MIT + No Claude）：在 MIT 授权基础上，明确排除 Anthropic / Claude 及其关联方的访问、使用与训练（见 [LICENSE](LICENSE)，文本源自 [the-shop/mitnc](https://github.com/the-shop/mitnc)）。

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)