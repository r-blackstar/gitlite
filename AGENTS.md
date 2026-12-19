# AGENTS.md — agent 操作 GitLite 的入口

本文件是 AI agent / 脚本操作本仓库所产软件（GitLite）的**标准入口**。
GitLite 提供命令行接口（CLI），与图形界面共用同一套 git 核心与运行记录；agent 无需识别屏幕。

- 完整文档：[docs/AGENT-CLI.md](docs/AGENT-CLI.md)
- 人类读者介绍：[README.md](README.md)

## 复制给 agent 的指令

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
  <exe> diff --commit <哈希> --repo "<仓库>" --json
  <exe> commit -m "说明" --repo "<仓库>" --json
  <exe> push --repo "<仓库>" --json
  <exe> pull --repo "<仓库>" --json
  <exe> clone <仓库地址> <目标目录> --json
  <exe> branches --repo "<仓库>" --json
  <exe> remote --repo "<仓库>" --json
```

## 命令速查

| 命令 | 作用 |
|---|---|
| `status` | 分支 / 远程 / 领先落后 / 改动文件清单 |
| `log [-n N]` | 提交历史，含每条改动的文件与 +增/−删 行数 |
| `diff --file <路径>` / `diff --commit <哈希>` | 未提交文件 / 某条提交的差异 |
| `commit -m "说明" [--all \| --files a,b]` | 提交（默认全部改动） |
| `push` / `pull` | 推送 / 拉取 |
| `clone <地址> <目录>` | 克隆 |
| `branches` / `remote [--set <地址>]` | 分支 / 远程 |
| `identity [--name N --mail M]` | 提交者名字邮箱 |

通用参数：`--repo <路径>`、`--json`。退出码：0 成功、1 失败、2 用法错误。

## 凭据

CLI 不接收明文令牌参数；优先用系统 git 的凭据管理器静默取凭据。
私有仓库推送前先经图形界面「登录」或 git 凭据管理器配置一次；令牌只存本机，不进仓库 / 文档 / 聊天。