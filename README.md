# GitLite

给**第一次用 Git 的人**准备的极简 Git 客户端。纯 Rust（[egui](https://github.com/emilk/egui)）编写，单文件可执行、便携、无黑箱。

核心思路只有三步：**选一个文件夹 → 勾选改了什么 → 写一句话，点提交**。其余概念（暂存区、上游、领先/落后）都被翻译成人话，藏在需要时才出现的地方。

## 功能一览

- **更改 / 历史** 两个视图：更改看未提交文件，历史看提交记录。
- **全宽底部动作栏**：写说明 → 提交 → 拉取 → 推送，整条动作链在底部一处完成。
- **大工作区 diff**：点文件 / 点提交看彩色差异，带行号与语法高亮；历史每条提交直接显示改了哪些文件、+增/−删 行数。
- **访问条常驻**：远程地址、上游领先/落后、凭据状态一行看全。
- **便携 + 无黑箱**：自带或自动下载便携 Git；每一次 git 操作的完整命令与原始输出都在「运行记录」里。
- **凭据按主机共用**：同一主机的仓库共用一份登录信息；令牌只存本机，不上云、不进日志。
- **命令行接口（CLI）**：agent / 脚本可不靠图形识别直接操控同一套核心，见 [docs/AGENT-CLI.md](docs/AGENT-CLI.md)。

## 运行

1. 下载对应平台的可执行文件（命名规则：`GitLite-<版本>-<系统>-<架构>`，如 `GitLite-v2.3.0-windows-x86_64.exe`）。
2. 把它放进一个文件夹；旁边放 `git/` 文件夹（便携 Git），或首次启动时在自检页点「自动下载便携 Git」。
3. 双击运行。配置 / 凭据 / 日志都在程序目录 `data/`，删掉目录即卸载，不写注册表、不碰系统 git 配置。

窗口标题与状态栏会显示版本与架构（如 `v2.3.0 · x86_64 · 64 位`），报障时截图即可定位。

## 开发

技术栈：Rust + eframe/egui（GUI）、serde/serde_json（配置与 CLI JSON）。不引重型依赖。

```bash
cargo build                 # 调试构建
cargo build --release       # 发布构建
cargo test                  # 单元 + 集成 + 无头 UI 测试
cargo clippy --all-targets -- -D warnings   # 零警告门禁
```

模块划分（`src/`）：

| 模块 | 职责 |
|---|---|
| `git.rs` | 唯一 git 执行器：所有 git 调用、错误翻译、凭据读写、克隆/下载便携 Git |
| `model.rs` | 纯数据结构：Snapshot / FileChange / Commit / FileStat |
| `app.rs` | 状态与异步消息泵：轮询、防串仓、提交/推送/拉取动作 |
| `ui.rs` | 全部界面绘制：顶栏 / 访问条 / 侧栏 / 底部动作栏 / 工作区 / 弹层 |
| `highlight.rs` | 轻量语法高亮（字符扫描，无第三方 lexer） |
| `cli.rs` | 命令行子命令 + JSON，复用 `git.rs` |
| `paths.rs` / `recent.rs` / `runlog.rs` / `theme.rs` / `clipboard.rs` | 数据目录 / 最近仓库 / 运行记录 / 配色 / 剪贴板 |

约定：

- **界面只画、不算**：业务逻辑都在 `git.rs` / `app.rs`，UI 不直接调 git。
- **无黑箱**：任何 git 调用走统一执行器并记运行记录；敏感输出（diff/凭据）不进日志。
- **凭据安全**：令牌明文存 `data/credentials`（与 git store 行为一致），界面/日志/URL 显示一律打码；勿放共享盘或网盘同步目录。
- **可测试**：UI 有无头渲染测试（`ui.rs::layout_tests`），断言控件存在与窄窗不越界；git 逻辑有单元测试。

打包 / 发版脚本在 `scripts/`（Windows 打包、发版门禁、Release 发布）。发布令牌等敏感配置放仓库根 `.env`（已 gitignore，不入库）。

## 文档

- [docs/AGENT-CLI.md](docs/AGENT-CLI.md)：让 agent 用命令行操控 GitLite（可复制指令）。
- [docs/REDESIGN-v2.2.md](docs/REDESIGN-v2.2.md)：界面重设计方案。
- [docs/E2E.md](docs/E2E.md)：需要真实服务端的端到端测试说明。

## 许可

MIT

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)