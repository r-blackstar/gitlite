# GitLite v2.3.0 验收报告

> 验收日期：2026-12-19 · 环境：Windows 11 x86_64 实机 · 构建：`cargo build --release`
> 验收对象：v2.3 三项改进（全宽底部动作栏 / 历史改动可见 + diff 行号高亮 / CLI 命令行接口）。
> 方法：自动化测试 + 真实启动逐页截图 + CLI 对真实 Gitea 仓库端到端操作。
> 截图与演示仓库均使用不含个人/机器信息的中性路径。

## 一、自动化测试

| 项目 | 命令 | 结果 |
|---|---|---|
| 单元 + 集成 + 无头 UI | `cargo test` | **53 通过 · 0 失败 · 3 忽略**（忽略为需服务端 e2e） |
| 严格 lint | `cargo clippy --all-targets -- -D warnings` | **0 警告** |

新增/更新无头 UI 断言：
- `bottom_bar_groups_commit_pull_push`：提交/拉取/推送 三者都位于窗口底部动作栏内，且「推送」全窗只出现一处（顶栏不再重复）。
- `history_tab_shows_commits_and_changed_files`：历史详情含「改动了 N 个文件」清单与 +增 行数。
- 其余沿用 v2.2：导航/窄宽窗不越界/欢迎页/访问条。

## 二、CLI 端到端（真实 Gitea 仓库）

对真实远程仓库执行（临时分支 `cli-e2e-tmp`，验收后已删除远程分支与本地克隆）：

| 步骤 | 命令 | 结果 |
|---|---|---|
| 克隆 | `clone <url> <dir> --json` | ✅ ok=true |
| 设置提交者 | `identity --name … --mail … --json` | ✅ |
| 提交 | `commit -m "…" --json` | ✅ 返回提交哈希与统计 |
| 推送 | `push --json` | ✅ 新建远程分支并建立跟踪 |
| 拉取 | `pull --json` | ✅ Already up to date |
| 历史 | `log -n 2 --json` | ✅ 每条含 files[{path,added,deleted}] |
| 状态 | `status --json` | ✅ 分支/远程/领先落后/文件 |
| 差异 | `diff --commit HEAD --json` | ✅ 返回 unified diff（HEAD 自动解析为哈希） |
| 分支 | `branches --json` | ✅ |

凭据：走系统 git 凭据管理器（静默），CLI 不接收明文令牌参数。

## 三、逐页截图（实机）

截图存于 `docs/accept-v2.3/`，均为程序界面截图、使用中性演示路径（不含用户名/机器名/内网 IP 等敏感本地信息）。中文无方块、无遮挡。

| # | 页面 | 截图 | 验收要点 | 结论 |
|---|---|---|---|---|
| 1 | 更改页 + 底部动作栏 | [01-changes-bottombar.png](accept-v2.3/01-changes-bottombar.png) | 写说明+提交+拉取+推送 全在底部一条栏；顶栏无同步按钮；侧栏只留列表 | ✅ |
| 2 | 文件 diff（高亮） | [02-changes-diff-highlight.png](accept-v2.3/02-changes-diff-highlight.png) | 旧/新行号槽、+/- 记号、关键字/字符串着色、清晰增删底色 | ✅ |
| 3 | 历史列表（带统计） | [03-history-list-stats.png](accept-v2.3/03-history-list-stats.png) | 每条提交显示 +增 −删 · N 文件，不点进去也知变了什么 | ✅ |
| 4 | 历史详情（文件清单） | [04-history-detail-files.png](accept-v2.3/04-history-detail-files.png) | 「改动了 N 个文件」清单 + 行号高亮 diff | ✅ |
| 5 | 最小窗口 780×520 | [05-narrow-780.png](accept-v2.3/05-narrow-780.png) | 底部动作栏/侧栏/工作区完整不互挤 | ✅ |
| 6 | v2.3.1 底部栏（宽窗） | [06-bottombar-v231.png](accept-v2.3/06-bottombar-v231.png) | 加高留白不挤压；提交/拉取/推送同高加大；推送蓝底醒目 | ✅ |
| 7 | v2.3.2 设置页 agent 提示 | [07-settings-agent.png](accept-v2.3/07-settings-agent.png) | 打开设置即见指令块+「复制指令」；限高滚动不超窗；保存可见 | ✅ |
| 8 | v2.3.2 访问条/顶栏 | [08-access-strip.png](accept-v2.3/08-access-strip.png) | 凭据未保存=琥珀 chip+蓝底登录；未关联远程=红底醒目；顶栏描边按钮 | ✅ |

## 四、边界与未验证

- 语法高亮为轻量字符扫描（覆盖常见语言），非完整 lexer；极复杂嵌套字符串可能着色不精确。
- 多 DPI 仅覆盖本机缩放档；其它档由窄/宽窗无头测试兜底。
- 屏幕阅读器实机走查未做；accesskit 已启用、控件带可读名称。

## 五、结论

v2.3.0 三项改进均通过验收：测试全绿、clippy 零警告、CLI 真实往返通过、5 页实机截图核对通过，满足发布条件。