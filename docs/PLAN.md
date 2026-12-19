# GitLite（轻 Git）开发计划

> 目标：给完全不懂 Git 的人用的桌面 Git 客户端。双击打开 → 选文件夹 → 勾要提交的文件 → 写一句话 → 点提交。Windows 10+ 与主流 Linux 发行版都能跑，交付 `便携 exe` 与 `AppImage`。

---

## 一、先说三个结论

| 事项 | 结论 |
|---|---|
| 技术栈 | **Rust + egui/eframe 0.37**（crates.io 稳定版 0.37.0）。纯 Rust、无 WebView、无 Node 运行时，单文件可执行，交叉编译到 Windows 与打 AppImage 都最省事。 |
| 交付物 | `GitLite-Windows-x64.zip`（内含 `GitLite.exe`，解压即用）+ `GitLite-x86_64.AppImage`（`chmod +x` 双击即用）。 |

---

## 二、参考产品研究（借鉴什么、刻意不学什么）

| 产品 | 值得借鉴 | 刻意不学 |
|---|---|---|
| **GitHub Desktop** | ① 不把"暂存区"当必修课：列表里勾选 = 这次要提交的文件，底部一颗大按钮"Commit to main"；② 空状态就是三个动作（Clone / Create / Add local repo）；③ 报错用人话，且给出下一步按钮；④ 冲突时顶部黄条 + "在编辑器中打开" | Electron 体积（200MB+）、必须登录 GitHub 账号才能用 |
| **Fork** | 左"更改"右"历史 + diff"的双栏信息结构；分支切换器做成一个下拉胶囊；提交详情里直接看逐行 diff | 功能密度过高（rebase 交互、submodule、LFS 全暴露）、商业授权 |
| **Gittyup / GitAhead**（开源 C++/Qt） | 提交图与 diff 的排版参考；开源产品如何组织"仓库状态刷新"逻辑 | Qt 依赖链、仍需理解分支模型 |
| **Sourcetree** | —（反面教材） | 一屏 40 个按钮、术语直出（cherry-pick / stash / reflog）、新手第一次打开就懵 |
| **lazygit**（TUI） | 操作后立刻在状态栏给一行反馈 | 键盘流、纯终端 |

**提炼出的三条产品原则**

1. **三个动词**：选文件夹 → 勾文件 → 写一句话提交。其它能力都藏进二级入口。
2. **不出现 Git 术语**：index/stage/HEAD/origin/upstream 一律翻译成"待提交""当前分支""远程仓库"。
3. **失败必须可自救**：每个错误给"为什么 + 我现在该点什么"，而不是抛 git 原文。

---

## 三、功能范围

### P0（本次必做）

| 模块 | 能力 |
|---|---|
| 欢迎页 | 打开文件夹（内置目录选择器）、克隆仓库、新建仓库；首次使用显示"三步走"引导 |
| 仓库识别 | 自动向上查找 `.git`；不是仓库时提示"这里还不是 Git 仓库，要初始化吗" |
| 更改列表 | 文件状态标签（新增/修改/删除/冲突）、勾选=加入本次提交、单文件"放弃更改"（二次确认）、全选/全不选 |
| 提交 | 多行说明输入 + 大按钮"提交 N 个文件"；提交成功后清空并刷新 |
| 历史 | 最近 100 条提交列表（信息/作者/时间/短哈希），点击看详情：改动文件 + 彩色 diff |
| 分支 | 当前分支胶囊、切换分支、新建并切换 |
| 远程 | 拉取 / 推送（显示 ahead/behind 数字）、克隆（流式进度） |
| 冲突 | 顶部黄色警示条 + 冲突文件高亮 + "打开所在文件夹" |
| 设置 | git 可执行文件路径（自动探测）、提交用的用户名/邮箱、git 状态检测 |
| 兜底 | git 未安装时给出明确指引；所有 git 失败翻译为人话 + 建议动作 |

### P2（明确不做，避免变成 Sourcetree）

交互式 rebase、cherry-pick、stash 管理、submodule、LFS、Git Flow、多标签页、账号 OAuth 登录、SSH key 管理界面。

---

## 四、技术选型与理由

| 决策 | 选择 | 理由 |
|---|---|---|
| GUI | `eframe`/`egui` 0.37（glow 后端） | 纯 Rust，无 webview/Node 依赖；Windows 与 Linux 同一套代码；交叉编译到 `x86_64-pc-windows-gnu` 无 C++ 依赖 |
| Git 能力 | 调用系统 `git` CLI（`std::process::Command`） | 不引入 libgit2（C 依赖，交叉编译与打包都变复杂）；直接复用用户已有配置、凭据助手、SSH key；错误原文可翻译 |
| 文件选择 | 自研目录选择器（egui 绘制） | 避免 GTK3 / xdg-portal 依赖，AppImage 体积与故障面都更小；Windows 上也不依赖 COM 对话框 |
| 字体 | 内嵌 Noto Sans SC 子集（约 2MB）+ 等宽字体 | 保证任何机器上中文都不出现方块 |
| 错误类型 | 库层 `thiserror` + 入口 `anyhow` | 分层清晰，UI 只处理"给用户看的话" |
| 配置存储 | 自写 JSON 到系统配置目录 | 不引入额外 crate；无注册表、无隐藏目录污染 |

**核心不变量**：所有 git 调用都在后台线程执行，UI 线程永不阻塞；命令结果通过 channel 回传，主循环 `repaint` 驱动刷新。

---

## 五、架构

```
src/
  main.rs      入口：字体注入、窗口图标、视图尺寸
  app.rs       全局状态机、顶栏、Toast、设置弹窗、后台任务调度
  git.rs       git CLI 封装：执行/解析/错误翻译（唯一与 git 打交道的模块）
  model.rs     数据结构：FileChange / Commit / Branch / RepoState
  theme.rs     配色、字号、圆角、控件样式
  ui.rs        欢迎页、更改列表、提交区、历史与 diff、分支菜单、目录选择器
```

数据流：`UI 事件 → app.rs 派发命令 → 后台线程跑 git → 结果写入 AppState → 重新渲染`。

---

## 六、打包与分发

**Windows 便携包**
```
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
→ GitLite.exe（不写注册表、不装服务，解压即用）
→ zip: GitLite.exe + 使用说明.txt
```
- 用 `CREATE_NO_WINDOW` 派生 git 进程，避免每次操作闪黑框。
- 若目标机没装 Git：启动时检测并提示"下载 Git for Windows 便携版"，或把 PortableGit 放进程序目录（`git\bin\git.exe` 优先探测）。

**Linux AppImage**
```
cargo build --release
AppDir/{AppRun, gitlite.desktop, gitlite.png, usr/bin/gitlite, usr/lib/*}
appimagetool AppDir GitLite-x86_64.AppImage
```
- 只捆绑非系统级库（X11/xkbcommon/wayland-client），`libGL` 等依赖目标机驱动。

---

## 七、里程碑与验收

| 阶段 | 内容 | 验收标准 |
|---|---|---|
| M1 | 骨架：窗口、主题、字体、目录选择器 | Xvfb 截图中文正常、无方块 |
| M2 | 核心：状态解析、勾选暂存、提交、历史、diff | 在真实仓库上完成"改文件→提交→看到历史"全链路 |
| M3 | 远程：克隆/拉取/推送/分支/冲突提示 | 对本地 bare 远程仓库克隆、推送成功 |
| M4 | 打包 | exe 通过 `file` 校验为 PE32+；AppImage 可在容器内 extract 并启动 |
| M5 | 文档 | README + 使用说明（面向零基础） |

---

## 八、风险与对策

| 风险 | 对策 |
|---|---|
| 无头环境无法点鼠标验证 | 用 Xvfb + 软件渲染启动并截图逐屏核对；核心 Git 逻辑用命令行脚本对拍 |
| egui 0.37 API 变动（CornerRadius/Frame 等） | 以编译器报错为准逐个修，不猜 API |
| 交叉编译缺 mingw 运行时 | windows-gnu 默认静态链接 libgcc/winpthread，产物为单文件 |
| 仓库路径含中文/空格/以 `-` 开头 | 全程 `-z` 输出 + `--` 分隔符 + `core.quotepath=false` |
| 用户 git 版本过旧 | 启动检测 `git --version`，低于 2.23 提示升级 |
