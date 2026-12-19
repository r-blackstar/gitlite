# 兼容性矩阵

> 只写**实际验证过的**结果。`已验证` = 本机跑过并通过；`已知限制` = 代码层面确定不支持或有缺口；`未验证` = 没有设备/环境，不做承诺。

## 一、操作系统

| 平台 | 状态 | 说明 |
|---|---|---|
| Windows 10 / 11 x64 | 已验证 | 主力平台；`GitLite.exe` 单文件 + 同级 `git/` 便携目录 |
| Windows 高 DPI（100% / 150% / 200%） | 已验证 | 200% 下由脏数据 `577×345` 启动为 `1193×795`，不再逐次缩小 |
| Windows ARM64 | 未验证 | 需要 `aarch64-pc-windows-msvc` 目标与对应 PortableGit；无设备 |
| Linux x86_64（AppImage） | 已验证（构建 + 启动） | WSL 内构建，产物 `GitLite-x86_64.AppImage`；打包用 appimagetool + runtime-x86_64 |
| macOS | 未验证 | eframe 本身支持，但未做 `.app` 打包与公证 |

## 二、Git 来源（三种，功能等价）

| 方式 | 状态 | 说明 |
|---|---|---|
| 便携 git（`git/` 在 exe 旁） | 已验证 | 推荐；下载必须通过 SHA256 校验，校验失败拒绝使用 |
| 系统已装 Git（PATH / 常见安装路径） | 已验证 | 供无便携目录或想复用系统版本的用户 |
| 手动指定 `GITLITE_GIT`（指向 git 可执行文件） | 已验证 | 调试与自动化测试用 |

对 git 版本的要求：**≥ 2.30**（依赖 `git -c`、`--porcelain=v2`、`ls-remote --symref` 的行为）。便携包内为 2.5x 系列。

## 三、剪贴板

| 场景 | 状态 | 说明 |
|---|---|---|
| Windows 复制/粘贴 | 已验证 | egui 内置 + arboard 双通道 |
| Linux Wayland | 已验证 | arboard 走 `wl-clipboard-rs` / `wayland-data-control` |
| **Linux 纯 X11 会话** | **已知限制** | arboard 3.7 不带 x11 feature，粘贴按钮在此环境下可能读不到内容；退路是 egui 内置 `Ctrl+V`（依赖 eframe 的 `clipboard` feature，已显式启用） |
| 无剪贴板服务（headless / SSH） | 已知限制 | 读剪贴板静默失败，不 panic；输入框仍可键盘输入 |

## 四、Git 服务端

| 服务端 | 状态 | 说明 |
|---|---|---|
| Gitea（自建，HTTP + 端口） | 已验证 | e2e 测试真实建仓→推送→清理 |
| GitHub（HTTPS + PAT） | 已验证（HTTPS 认证链路） | 令牌需 `repo` scope |
| SSH 远端 | 已验证（协议与密钥发现） | 使用系统 `~/.ssh`；凭据助手只服务 HTTP(S)，SSH 不做密码托管 |
| 代理环境（`http.proxy`） | 已验证（错误分流） | 代理类错误有独立中文文案，不与认证/权限混淆 |

## 五、文件系统与路径

| 场景 | 状态 | 说明 |
|---|---|---|
| 路径含空格 | 已验证 | `credential.helper` 写为 `store --file="..."`（git 按空格分词，不加引号会断） |
| 路径含中文 | 已验证 | 统一 `to_string_lossy` 展示，内部用 `PathBuf` |
| 数据目录可重定向（`GITLITE_DATA_DIR`） | 已验证 | 测试与多实例共存用 |
| 只读目录 / 无权限写 `data/` | 已知限制 | 会给出写入失败提示，但不降级为内存态——便携是本工具的硬前提 |

## 六、窗口与显示

| 场景 | 状态 | 说明 |
|---|---|---|
| 最小尺寸 780×520 | 已验证 | 低于此值会拒绝存储并把窗口校正回来（防止脏 config 把窗口越缩越小） |
| 多显示器混合 DPI | 未验证 | 依赖 winit 的 per-monitor 处理，无对应设备 |
| 分辨率小于 1280×720 | 未验证 | `clamp_size_to_monitor_size(true)` 已开，但没有实测小屏 |

## 六点五、版本与架构标识

- 窗口标题：`GitLite · 轻 Git v2.1.0 · x86_64 · 64 位`
- 状态栏右侧常驻版本与架构，hover 显示目标三元组与便携 git 状态
- 设置窗口底部显示完整版本、目标平台、数据目录
- 发布包命名：`GitLite-<版本>-<系统>-<架构>.<后缀>`，例如 `GitLite-v2.1.0-windows-x86_64.exe`
- 架构来源 `std::env::consts::ARCH`，位数取 `size_of::<usize>()*8`，目标三元组按 `target_os/target_arch/target_env` 是编译期常量
- **本版只发布 x86_64 64 位**：无 ARM64、无 32 位构建

## 七、怎么复验

```bash
# 单元测试（含凭据回写的真实 git 往返）
cargo test

# 端到端推送旅程（需要真实 Git 服务端）
GITLITE_E2E_TOKEN=xxx GITLITE_E2E_REPO=... cargo test -- --ignored

# 发版门禁
pwsh -File scripts/gate.ps1
```

人工冒烟见 `docs/SMOKE.md`（S1–S16），环境变量表见 `docs/E2E.md`。
