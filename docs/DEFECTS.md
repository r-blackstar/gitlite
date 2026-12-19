# 缺陷与审查发现登记（DEFECTS）

> 载体说明：GitLite 是小项目，不上 issue 系统，本文件即缺陷跟踪载体。
> 每次审查后追加条目；发布前核对「已修复」是否都有验证方式。
> 条目按严重度分级：阻断 / 严重 / 一般；每条附回归验证方式。

## 状态图例
- ✅ 已修复（有回归验证）
- 🟡 部分修复 / 缓解中
- ⬜ 待排期

## 阻断级（4）

| 编号 | 域 | 现象 | 根因 | 修复 commit | 验证方式 | 状态 |
|---|---|---|---|---|---|---|
| G-P1 | 安全 | e2e 把真实令牌明文写进构建目录 `target/**/out/data/credentials` 且从不清理 | 数据目录固定在 exe 旁、e2e 无清理由 | 本轮 | `paths::data_dir` 支持 `GITLITE_DATA_DIR`；e2e 用临时目录 + `E2eCleanup` Drop 守卫；`find target -name credentials` 为空 | ✅ |
| G-P2 | 安全 | 旧版 exe 曾把完整 diff 补丁写入持久日志，无保留期 | show() 曾用 Mode::Always；日志无清理 | 本轮 | show/diff 改 Mode::Never（已在前轮）；新增 30 天日志保留期 `prune_old_logs` | ✅ |
| R-P1 | 兼容 | 高 DPI 下窗口按 1.0 落地再折半，`remember_window` 存折半值 → 每次重启缩小一半直至 400x300 | 未处理 DPI 时序 + 尺寸守卫过松（w≥400） | 本轮 | 首帧按 `inner_rect` 校正到 ≥780x520；保存守卫提到 780/520；main 恢复同样过滤 | ✅ |
| R-P2 | 兼容 | 窄窗口（<520pt）左 270 + 右 250 超窗宽，中栏被右面板遮挡 | 两栏 clamp 无总宽预算 | 本轮 | 先算预算再 clamp；右栏 <180pt 降级为双栏；440/520/590/780/1180 五档复验 | ✅ |

## 严重级（22）

| 编号 | 域 | 现象 | 状态 |
|---|---|---|---|
| S-P1 | 单元 | e2e 缺环境变量时静默跳过且计入「通过」统计 | ✅ 加 `#[ignore]`，改为 21 passed + 1 ignored；`--ignored` 单独触发 |
| S-P2 | 单元 | e2e 断言失败时远程仓库与临时目录永久泄漏 | ✅ `E2eCleanup` Drop 守卫 + 删除后 GET 复核 |
| K-P1 | 集成 | translate() 15 组关键词零锁定；git_env 未设 LC_ALL=C（本地化即静默降级） | ✅ 加 LC_ALL=C/LANG=C + `translate_snapshot` 21 条断言 |
| K-P2 | 集成 | 凭据「写入→git credential 读回」无日常集成测试 | ✅ `credential_roundtrip_via_real_git`（无网络，0.00s） |
| B-P1 | 验收 | 断网推送落兜底「操作没有完成」，新手无可执行下一步 | ✅ translate 新增网络错误分支（含「检查网络」hint）+ 5 条断言 |
| B-P2 | 验收 | 只读 403 被误诊为「要重新登录」→ 重登→只读实测通过→推送仍 403 死循环 | ✅ translate 403 拆为「权限不足」；app need_login 去掉 403 |
| B-P3 | 验收 | UI 层零自动化回归 | ⬜ 需引入 egui kittest 快照（评估中，见 docs/SMOKE.md 末节） |
| W-P1 | 保障 | 无 CI 门禁，回归集无触发点 | ⬜ 待选 CI 平台（GitHub Actions / 内部）后接入 |
| W-P2 | 保障 | 冒烟无资产，发版判定靠一次性截图 | 🟡 已沉淀 `docs/SMOKE.md` 11 步清单；S4-S9 待脚本化 |
| W-P3 | 保障 | GUI 层零自动化（已知窄窗缺陷测试全漏） | ⬜ 同 B-P3 |
| L-P1 | 可靠性 | 本地 git 操作无超时，网络盘场景 UI 永久卡死无恢复 | ✅ `run_mode_local` 统一 60s 超时，超时走杀树 + 明确提示 |
| L-P2 | 可靠性 | panic="abort" 无 hook，崩溃零现场 | ✅ main 装 panic hook 写 `data/logs/crash-*.log`（含 backtrace） |
| L-P3 | 可靠性 | Unix 组 kill 因未 setpgid 实则无效，孙进程泄漏 | ✅ spawn 前 `process_group(0)`；先杀树后杀主进程；taskkill 失败进日志 |
| G-P3 | 安全 | PortableGit 下载无哈希校验直接执行（供应链 RCE） | ✅ 取 GitHub digest + certutil 比对，不匹配删除拒执行 |
| G-P4 | 安全 | `ext::` 传输 scheme 放行 → 粘贴地址即 paste-to-RCE | ✅ valid_remote/clone 统一 scheme 白名单（https/http/ssh/git/file + scp/本地路径） |
| G-P5 | 安全 | redact 漏 query-token 与截断边界两场景 | ✅ 新增 `redact_query_secrets`（键边界校验）+ 先 redact 后 truncate |
| G-P6 | 安全 | Windows 凭据文件无 ACL 收敛 | 🟡 **决定不实现 ACL**：实测 `icacls` 账户名解析不可靠，`/inheritance:r` 在 grant 未生效时会把文件锁死（e2e 实测复现「文件在但读不了」）。改为文档提示（凭据目录勿放共享盘/U 盘）；根治需引 windows crate 或改凭据管理器（待排期） |
| H-P1 | 流程 | 缺陷跟踪无载体 | ✅ 本文件 |

## 一般级（28）

| 编号 | 域 | 现象 | 状态 |
|---|---|---|---|
| S-P3 | 单元 | 剪贴板两用例默认分支只调用不断言 | ⬜ |
| S-P4 | 单元 | translate/parse_branch/truncate 等 0 单测 | ✅ translate 21 条 + parse_branch 5 态 + truncate 边界 |
| S-P5 | 单元 | now_parts 手写日历零测试 | ✅ 抽 `parts_from_unix(secs)` 纯函数；补闰年/闰日/非闰年跨月/文件系统安全 3 个用例 |
| S-P6 | 单元 | safe_url/elide 0 测试 | ✅ ui.rs 两个测试模块用例 |
| S-P7 | 单元 | derive_name 防御分支无断言 | ⬜ |
| S-P8 | 单元 | paths 候选顺序无测试 | ✅ `bundled_candidates_order` |
| K-P3 | 集成 | GitHub API 解析零测试、curl 不查状态码 | ✅ `parse_release_body` 三态测试 + curl `-f` |
| K-P4 | 集成 | clone 与 runlog 集成无测试 | ⬜ 建议用本地 file:// 仓库做无网络集成 |
| K-P5 | 集成 | pump 与 translate 关键词双表漂移 | 🟡 已对齐 need_login 集合；结构性收敛（ErrKind 枚举）待排期 |
| K-P6 | 集成 | GitError/RunOutput 接口语义部分锁定 | ⬜ |
| B-P4 | 验收 | README「Esc 关闭弹窗」只对 2/6 弹窗成立 | ✅ README 口径修正 |
| B-P5 | 验收 | README「2 秒内」字面不可验收；E2E 变量未文档化 | ✅ 改「约 2 秒」+ `docs/E2E.md` |
| W-P4 | 保障 | e2e 复现变量未文档化、清理无校验 | ✅ `docs/E2E.md` + 清理后 GET 复核 |
| W-P5 | 保障 | 探索性测试未章程化 | ✅ `docs/EXPLORATORY.md` 3 条 charter |
| W-P6 | 保障 | translate 文案契约无单测 | ✅ 同 K-P1 |
| L-P4 | 性能 | 更改列表无虚拟化，大仓库帧时间推断 50-150ms | ⬜ 需性能基线数据后再改 ScrollArea::show_rows |
| L-P5 | 性能 | 运行记录窗口每帧整表 clone | ⬜ |
| L-P6 | 可靠性 | 凭据文件非原子写 | ✅ tmp+rename（save/clear 两处） |
| L-P7 | 可靠性 | 日志滚动 rename 失败被静默吞 | ✅ 失败写告警行进日志 |
| L-P8 | 性能 | 性能基线资产缺失 | ⬜ 见 docs 计划 |
| G-P7 | 安全 | open_url 经 cmd /c start 的未来注入风险 | ✅ 改 explorer + 注释限定常量 |
| R-P3 | 兼容 | 兼容矩阵未定义未执行 | 🟡 已建 `docs/COMPAT.md`（只写实测结论，含 X11 剪贴板等已知限制）；ARM64/macOS/多显示器待设备 |
| R-P4 | 无障碍 | accesskit 未启用，屏幕阅读器失明 | 🟡 已启用 eframe `accesskit` feature；自绘控件语义名称待补 |
| R-P5 | 兼容 | 中文宽度估算 6px/字失真 | ✅ `elide_to_width` 按字体实测宽度二分截断 |
| R-P6 | 无障碍 | 小字对比度不达 WCAG AA | ✅ FAINT/MUTED/SUCCESS/WARN 加深 |
| R-P7 | 可用性 | 可用性证据缺失 | ⬜ 需 5 人次新手任务测试（外部资源） |
| H-P2 | 流程 | v2.0.1/v2.0.2 发布说明断档 | ⬜ 下次发版补 docs/RELEASE-*.md |
| H-P3 | 流程 | README 系统 git 表述与代码矛盾 | ✅ |
| H-C1 | 代码 | Toast 字面量重复 11 处 | ⬜ 统一走 toast_fail helper |
| H-C2 | 代码 | 魔法数散布 | ✅ NET_TIMEOUT_SECS / PREVIEW_LIMIT / COMMIT_PATCH_LIMIT |
| H-C3 | 代码 | detail 面板每帧克隆大字符串 | ⬜ 需借用重构，收益随 L-P4 一起评估 |
| H-C4 | 代码 | 三套截断函数重复 | 🟡 宽度预算已统一为 `elide_to_width`；elide/elide_path 合并待排期 |
| H-C5 | 代码 | git_env 带副作用吞错 | ✅ 副作用移入 ensure_data_dir，git_env 变纯函数 |
| H-C6 | 代码 | load_config 吞解析错误静默重置 | ✅ 备份为 config.json.broken + stderr 说明 |
| H-C7 | 代码 | load_entries 死条件 | ✅ `is_dir()` 对失效符号链接已返回 false，删掉不可达分支 |

## 第二轮复审（2026-11-14，v2.0.2 修复后再测，78 条 = 阻断 6 / 严重 24 / 一般 48）

> 特点：**新发现几乎都是第一轮修复自己引入的**——修完必须再测一遍，否则修法本身就是新缺陷。

| 编号 | 域 | 现象 | 根因 | 验证方式 | 状态 |
|---|---|---|---|---|---|
| 2-P1 | 集成 | 403 分流形同虚设：`RPC failed; HTTP 403` 先被网络分支吃掉 | translate 里网络关键词排在权限之前 | 分支顺序重排为 认证→权限→代理→连接；`translate_snapshot` 加 403/407 双断言 | ✅ |
| 2-P2 | 可靠性 | 600s 网络超时套在写操作上，超时后残留 `.git/index.lock`，后续提交全报错 | 超时策略未区分读写 | 本地写操作走 `run_mode_local`（120s）；超时后 `try_wait` + 3s grace + 清理 index.lock | ✅ |
| 2-P3 | 验收 | `Msg::Data` 一律清 loading，轮询返回会把用户操作的「正在推送」提前抹掉 | 消息不带来源 | `Job { Poll, User, Verify }`；只复位自己来源的忙碌标志；推送用 sticky toast | ✅ |
| 2-P4 | 兼容 | `elide_to_width` 删掉的 6px 快速路径又被写回，中文宽字仍按 6px 估算 | 合并冲突式回归 | 改用 `layout_no_wrap` 实测宽度二分；`elide_by_measure` 纯函数 + 单测 | ✅ |
| 2-P5 | 单元 | e2e「缺依赖就 return」反模式复发，空跑计入 passed | 与第一轮 S-P1 同因 | 改 `#[ignore]`；`find_system_git` 兜底；必跑断言用 `expect` | ✅ |
| 2-P6 | 流程 | 发布脚本可以在测试红灯/工作区脏/复用旧 tag 的情况下把产物传上去，产物与源码无法对应 | 无发版门禁 | `scripts/gate.ps1`（干净→test→clippy -D warnings→版本与 tag 一致），`release.sh` 第 0 步强制调用并校验 `HEAD == rev-list -n1 TAG` | ✅ |
| 2-S1 | 单元 | `redact_query_secrets` 用 `to_lowercase` 做偏移，`ẞ` 等字符变长后 `s[..pos]` 越界 panic | 小写化改变了字节长度 | 改 `to_ascii_lowercase` | ✅ |
| 2-S2 | 安全 | `is_secret_key` 后缀匹配把 `notoken`/`tokenizer` 误判为敏感键，日志被过度打码后难以排查 | 无词边界 | camelCase 前缀白名单 + `-`/`_` 分段判定 | ✅ |
| 2-S3 | 安全 | 凭据文件在 Unix 上是 0644，同机其他用户可读 | 未设 mode | `write_private()` → `mode(0o600)` | ✅ |
| 2-S4 | 安全 | PortableGit digest 取不到时**放行**执行 | fail-open | 改 fail-closed：拿不到 SHA256 就拒绝安装并报错 | ✅ |
| 2-S5 | 安全 | 资产名未校验，`../` 可逃出下载目录 | 直接拼路径 | `valid_asset_name()` 字符白名单 + 拒绝 `..` + 长度上限 | ✅ |
| 2-S6 | 单元 | 断言写在清理之后，失败时读到的是空文件（`helper 必须用引号包住路径，实际：（空）`） | 清理与断言顺序颠倒 | 清理交给 `DataDirGuard` 的 Drop，断言前置；真实往返 0.62s 通过 | ✅ |
| 2-S7 | 可靠性 | `Child::wait()` 在不可中断 IO 上可永久阻塞，杀树后仍假死 | 用阻塞 wait 等子进程 | 改 `try_wait` 轮询 + grace，**绝不 join 读线程** | ✅ |
| 2-S8 | 兼容 | `elide_path(s, 0)` 在 `max - 1` 上 usize 下溢 panic | 无 0 边界 | 显式 `max == 0` 早返回 + `saturating_sub`；新增 `elide_path_edges` 用例 | ✅ |
| 2-G1 | 流程 | 发布说明从 v2.0.1 起断档（H-P2 未修） | 无强制步骤 | `release.sh` 已支持说明文件；本轮补 `docs/RELEASE-v2.0.3.md` | ✅ |
| 2-D1 | 文档 | 凭据明文存放、日志打码范围、下载校验策略都没写进 README | 安全说明缺位 | README 新增「六、安全说明」；新增 `docs/COMPAT.md` | ✅ |

第二轮仍在排期的高价值项：UI 层 kittest 自动化（B-P3/W-P3）、CI 接入（W-P1）、`ErrKind` 枚举替代关键词双表（K-P5）、更改列表虚拟化（L-P4）。

## 第三轮（v2.1.0：新增「最近仓库列表」+ 布局整改 + 架构级评审）

> 新功能本身带来了一批"跨仓库状态"问题：一个仓库一份状态变成 N 份之后，
> 所有"没带仓库归属的异步结果/弹窗/缓存"都会变成串仓风险。

| 编号 | 类别 | 现象 | 根因 | 修法 | 状态 |
|---|---|---|---|---|---|
| 3-1 | 阻断 | 空路径被当成当前目录：`last_repo` 为空时 `PathBuf::from("")` 拼出相对 `.git`，"打开"了程序自己的源码目录，还把空路径当 git 工作目录（Windows `os error 123`） | boot 回退链没有过滤空串；`join(".git")` 对空路径是相对路径 | boot 过滤空串 + 要求 `is_dir()`；`load_repo` 拒绝空/非目录 | ✅ |
| 3-2 | 阻断 | 确认框跨仓库执行：在 A 仓库点「放弃改动」后立刻切到 B，确认框仍在，点确定就把 B 的改动丢了 | `Confirm` 不带仓库归属 | `Confirm.from: Option<Origin>` + `confirm_window` 用 `is_origin` 作废；切仓也直接清空 | ✅ |
| 3-3 | 严重 | `Msg::Committed` 是唯一没带归属的仓库级消息：提交慢完成时会把新仓库的 loading 清掉并刷新成"已提交" | 契约不一致 | 补 `Origin` 并校验 | ✅ |
| 3-4 | 严重 | 切走再切回同一仓库（A→B→A）时，第一次 A 的慢结果仍被当成当前 | 只比路径 | 引入 `load_epoch`，`Origin{root, epoch}` 双条件校验（Data/DataLight/Done/Err/Diff/FileDiff/Committed 全覆盖） | ✅ |
| 3-5 | 严重 | 移除最近仓库后重启它又回来了 | `forget_recent` 只改 `recent`，没清 `last_repo` | 同时清 `last_repo`；boot 改为以 recent 为准、last_repo 兜底 | ✅ |
| 3-6 | 严重 | 12 条最近记录在 520 高的最小窗口里超出屏幕，底部「打开其他文件夹」点不到 | 菜单无高度约束 | 限高 `screen*0.55` 的 ScrollArea | ✅ |
| 3-7 | 严重 | 「修改远程地址」在只有 upstream 的仓库上会新增 origin，之后推送目标变得不可预测 | 写死 `remote add origin` | 已有远程则 `set-url` 改实际在用的那个 | ✅ |
| 3-8 | 严重 | 多远程仓库「解除关联」后提示"已解除远程关联"，实际只删了一个 | 文案与实际不符 | `remove_remote` 返回 (名字, 剩余数)，提示写明 | ✅ |
| 3-9 | 严重 | 远程地址里写死用户名（`https://user@host/...`）与保存的账号不同时，表现为"我保存了却说没权限" | 未识别地址内嵌用户 | `remote_user()` + 面板黄色提示 | ✅ |
| 3-10 | 一般 | 切仓库瞬间提交历史/分支残留上一个仓库 | 这两个是独立字段，未在 `load_repo` 清 | 清空 + 分支显示「读取中…」 | ✅ |
| 3-11 | 一般 | 切仓库瞬间远程显示「未关联」、凭据显示「未保存」（异步刷新未回） | 空 Snapshot 直接上屏 | 用最近仓库缓存的远程预填 `snap.remote_url` | ✅ |
| 3-12 | 一般 | 点「当前仓库」会重新加载，冲掉正在写的提交说明 | 未判重 | `open_recent` 同仓只 `refresh()` | ✅ |
| 3-13 | 一般 | 780 宽时状态栏路径与版本号文字重叠 | 左侧未按剩余宽度截断 | 按 `available-330` 预算截断，完整路径进 hover | ✅ |
| 3-14 | 一般 | 欢迎页「最近打开」卡片里的「×」被画到卡片边框外 | 行宽预算只留了 24pt | 予留 40pt；名称按像素截断；× 给 20×20 点击区 | ✅ |
| 3-15 | 一般 | `credential_keys` 与 `has_credential_for` 两套解析逻辑会各自演化 | 重复实现 | 抽出 `parse_credential_line` 共用，测试锁一致性 | ✅ |
| 3-16 | 一般 | 凭据行整段是编码令牌时会被当成账号显示 | 未要求 userinfo 含冒号 | `split_once(':')` 必须有用户名 | ✅ |
| 3-17 | 一般 | 同一主机共用凭据这件事对用户不可见，容易误以为每仓一份 | 无展示 | 面板显示「主机 · 账号 · 列表里另有 N 个仓库共用」；保存后 toast 也说明 | ✅ |
| 3-18 | 一般 | 多远程仓库里藏一个 `ext::` 远程可绕过安全检查 | `ensure_remote_safe` 只看默认远程 | 遍历校验全部远程 | ✅ |
| 3-19 | 一般 | 「先测一下能不能连上」传入的地址未校验协议 | 只校验仓库里的远程 | `verify_login` 对入参再校验一次 | ✅ |
| 3-20 | 一般 | 两个 GitLite 同时运行时写配置会抢同一个临时文件 | tmp 名固定 | tmp 名带 pid | ✅ |
| 3-21 | 一般 | 外部编辑过 `config.json` 的空路径/重复项会进列表 | 未清洗 | `recent::sanitize()`（去空、按归一去重、保留最近一次、截断） | ✅ |
| 3-22 | 一般 | 顶栏长仓库名/分支名会把右侧按钮挤掉 | 按字符数截断 | 按像素 `elide_to_width` 截断 | ✅ |
| 3-23 | 一般 | 顶栏所有按钮平铺、主次不分；仓库切换多占一个按钮 | 布局未分组 | 仓库名本身做切换入口；主操作（分支/拉取/推送）紧跟仓库名；低频入口靠右纯文字 | ✅ |
| 3-24 | 一般 | 三栏标题没有分隔线，视觉上分不清区块 | 无 | `panel_header` + `hairline` 统一标题与下划线 | ✅ |

仍未做：`CloneDone` 是否越权跳转（保留"显示克隆结果"）、多远程推送目标选择器、`push -u` 之后 `snap.upstream` 的即时更新。

## 未实测维度（不作为通过依据）
性能基线 · 依赖漏洞扫描（cargo-audit 未装）· 变异测试（cargo-mutants 未装）· 无障碍实机走查 · 多 DPI 实机复测 · Unix kill_tree 实机演练。
