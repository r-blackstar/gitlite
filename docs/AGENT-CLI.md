# 让 agent 操控 GitLite（命令行接口）

GitLite 除了图形界面，还提供**命令行接口（CLI）**：agent / 脚本不用识别屏幕、不用点按钮，
直接跑命令就能完成「看状态 → 提交 → 推送 / 拉取 → 看历史 / 差异」。
CLI 与图形界面**共用同一套 git 核心和同一份运行记录**，所以 agent 做的每一步，
在界面「运行记录」里同样看得到（无黑箱）。

> 本文所有路径都是占位符，请替换成你自己电脑上的实际路径。
> **不要**把任何令牌 / 密码写进本文、脚本或提交记录；凭据配置见文末「凭据」一节。

## 一、把这段话直接复制给 agent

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

## 二、命令速查

| 命令 | 作用 |
|---|---|
| `status` | 分支 / 远程 / 领先落后 / 改动文件清单 |
| `log [-n N]` | 提交历史，**含每条改动的文件与 +增/−删 行数** |
| `diff --file <路径>` | 某个未提交文件的差异 |
| `diff --commit <哈希>` | 某条提交的差异（等同 `show`） |
| `commit -m "说明" [--all \| --files a,b]` | 勾选并提交（默认全部改动） |
| `push` / `pull` | 推送当前分支 / 拉取更新 |
| `clone <地址> <目录>` | 克隆仓库 |
| `branches` | 列出分支 |
| `remote [--set <地址>]` | 查看 / 关联远程 |
| `identity [--name N --mail M]` | 查看 / 设置提交者名字邮箱 |
| `help` / `--version` | 帮助 / 版本 |

通用参数：`--repo <路径>`（默认当前目录或上次打开的仓库）、`--json`（结构化输出）。
退出码：0 成功、1 失败、2 用法错误。

## 三、JSON 输出示例

`status --json`：

```json
{
  "ok": true,
  "branch": "main",
  "upstream": "origin/main",
  "ahead": 1,
  "behind": 0,
  "remote_url": "https://github.com/you/proj.git",
  "has_commits": true,
  "files": [ { "path": "src/main.rs", "state": "修改" } ]
}
```

`log --json` 的每条提交带 `files: [{ "path", "added", "deleted" }]`，
agent 据此就能回答「这条提交改了哪些文件、各改了多少行」。

## 四、凭据（重要）

- CLI **不接收明文令牌参数**，避免令牌进命令行历史 / 日志。
- CLI 优先使用**系统 git**（其凭据管理器可在无界面时静默取凭据）；没有系统 git 才回退便携 git。
- 推送 / 拉取私有仓库前，先任选一种方式配置一次凭据：
  1. 打开 GitLite 图形界面 → 访问条「登录」→ 填用户名 + 令牌 → 保存；或
  2. 用 git 自带的凭据管理器（`git credential approve` / 系统凭据存储）。
- 配置好后 CLI 与界面共用同一份登录信息，之后无需再填。
- 令牌只存在本机凭据存储 / 程序 `data/credentials`，**不要**写进仓库、文档或聊天。

## 五、给 agent 的最小工作流示例

```
status --json          # 看清现状
commit -m "修复登录按钮" --json
push --json            # 若报错提示未登录，先按第四节配置凭据
log -n 5 --json        # 确认提交已存在
```

[![](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)