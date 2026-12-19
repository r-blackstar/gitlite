//! 应用状态：便携自检、仓库操作、远程与凭据、所有后台任务的调度。

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

use crate::git::{self, GitError};
use crate::model::{BranchInfo, Commit, Repo, Snapshot};
use crate::recent;
use crate::{paths, theme, ui};

/// 当前 Unix 秒（最近仓库排序、相对时间显示用；取不到就当 0，不影响功能）
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 版本号（来自 Cargo.toml，发布包与界面必须一致）
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 架构标签：x86_64 / aarch64 / x86 …（`std::env::consts::ARCH` 是编译目标架构）
pub fn arch_label() -> String {
    let arch = std::env::consts::ARCH;
    let bits = std::mem::size_of::<usize>() * 8;
    format!("{arch} · {bits} 位")
}

/// 一行完整标识，用在窗口标题与状态栏：`v2.0.4 · x86_64 · 64 位`
pub fn build_line() -> String {
    format!("v{VERSION} · {}", arch_label())
}

/// 目标三元组（`x86_64-pc-windows-msvc`），用于「关于/设置」里排查包是否拿错
pub fn target_triple() -> &'static str {
    // 编译期常量，不需要运行时探测
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "x86_64-pc-windows-msvc"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "aarch64-pc-windows-msvc"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86"))]
    {
        "i686-pc-windows-msvc"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "musl"))]
    {
        "x86_64-unknown-linux-musl"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64", target_env = "musl"))]
    {
        "aarch64-unknown-linux-musl"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64", not(target_env = "musl")))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86"),
        all(target_os = "linux", target_arch = "x86_64", target_env = "musl"),
        all(target_os = "linux", target_arch = "x86_64", not(target_env = "musl")),
        all(target_os = "linux", target_arch = "aarch64", target_env = "musl"),
        all(target_os = "linux", target_arch = "aarch64", not(target_env = "musl")),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
    )))]
    {
        "unknown-target"
    }
}

pub enum Msg {
    /// 轻量轮询结果（不含提交历史）
    DataLight(Box<Snapshot>, Job, Origin),
    /// 全量快照（含提交历史）
    Data(Box<Snapshot>, Job, Origin),
    Err(Box<ErrPack>),
    Committed(Origin),
    Done(String, Job, Origin),
    /// 提交 diff：携带请求时的 hash 与仓库归属，防止乱序/串仓覆盖错误内容
    Diff(String, String, Origin),
    /// 工作区文件 diff：同上防乱序
    FileDiff(String, String, Origin),
    CloneLog(String),
    CloneDone(Box<Result<PathBuf, GitError>>),
    /// 自动下载便携 git 的结果（仅 Windows 有下载入口）
    #[cfg(target_os = "windows")]
    GitFetched(Box<Result<PathBuf, GitError>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Welcome,
    Repo,
}

/// 仓库视图内的两个工作视图（v2.2 布局重设计）：
/// 更改 = 文件列表 + 提交；历史 = 提交列表 + 详情。
/// 借鉴 GitHub Desktop 的 Changes / History 双视图，左侧导航切换，右侧大工作区显示 diff。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RepoTab {
    Changes,
    History,
}

/// 消息来自哪类任务：只复位它自己占用的忙碌标志，
/// 免得慢后台轮询失败时把正在推送的按钮提前解锁（用户会重复点击）。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Poll,
    User,
    Verify,
}

/// 后台任务的归属：属于哪个仓库、哪一次加载。
///
/// 只比路径不够：A → B → A 切回同一个仓库时，第一次 A 的迟到结果仍会被当成"当前"。
/// 所以再带一个单调递增的代次，切仓库就 +1，旧代次的结果一律丢弃。
#[derive(Clone, Debug)]
pub struct Origin {
    pub root: PathBuf,
    pub epoch: u64,
}

/// 一次失败的封装：quiet=来自后台轮询（不该打扰用户、不该弹对话框）
pub struct ErrPack {
    pub e: GitError,
    pub quiet: bool,
    pub job: Job,
    /// 这条结果属于哪个仓库的哪一代：切仓库后旧仓库的慢请求回来必须丢弃，
    /// 否则会在新仓库上弹「推送失败」、或者把旧快照写进新仓库
    pub from: Origin,
}

pub struct Picker {
    pub cwd: PathBuf,
    pub input: String,
    pub entries: Vec<(String, PathBuf)>,
}

pub struct CloneDlg {
    pub url: String,
    pub parent: String,
    pub log: Vec<String>,
    pub running: bool,
}

pub struct Confirm {
    pub title: String,
    pub body: String,
    pub ok: String,
    pub action: ConfirmAction,
    /// 这个确认框是针对哪个仓库弹的。切仓库后必须作废，
    /// 否则点「放弃改动」会作用在新打开的仓库上（严重的跨仓误操作）。
    /// None = 与仓库无关（例如"把这个文件夹变成仓库"）。
    pub from: Option<Origin>,
}

pub enum ConfirmAction {
    Discard(String),
    InitRepo(PathBuf),
    RemoveRemote,
}

pub struct Toast {
    pub text: String,
    pub hint: String,
    pub ok: bool,
    /// 进行中的提示常驻，直到被结果覆盖（网络慢时不能先于结果消失）
    pub sticky: bool,
    pub at: Instant,
}

/// 便携配置：只存用户偏好，全部在 data/config.json
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct Config {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub last_repo: String,
    /// 最近打开的仓库列表（替代「只有上次那一个」）。旧配置只有 last_repo，
    /// 启动时自动迁移进列表，不需要用户重填。
    #[serde(default)]
    pub recent: Vec<crate::recent::RecentRepo>,
    /// 用户明确选择使用电脑上已安装的 git（不静默回退，必须点过按钮才生效）
    #[serde(default)]
    pub use_system_git: bool,
    /// 上次的窗口宽度（点，0 表示没记录过）
    #[serde(default)]
    pub win_w: f32,
    /// 上次的窗口高度（点）
    #[serde(default)]
    pub win_h: f32,
    /// 上次是否最大化
    #[serde(default)]
    pub win_max: bool,
}

/// 默认窗口尺寸（点）：新用户第一次打开就是能放下三栏的大小
pub const DEFAULT_WIN: (f32, f32) = (1180.0, 760.0);

pub fn load_config() -> Config {
    let Ok(s) = std::fs::read_to_string(paths::config_path()) else {
        return Config::default();
    };
    match serde_json::from_str(&s) {
        Ok(c) => c,
        Err(e) => {
            // 别静默丢配置：损坏时把原文件留一份，日志里说明（代码审查 H-C6）
            let bak = paths::config_path().with_extension("json.broken");
            let _ = std::fs::rename(paths::config_path(), &bak);
            eprintln!("[GitLite] 配置文件无法解析（{e}），已备份为 {} 并回到默认设置", bak.display());
            Config::default()
        }
    }
}

pub fn save_config(c: &Config) {
    let p = paths::config_path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = serde_json::to_string_pretty(c) {
        // 带进程号：两个 GitLite 同时写配置时不会抢同一个临时文件，
        // 也就不会出现"一个进程 rename 走了另一个进程刚写的文件"
        let tmp = p.with_extension(format!("json.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, &s).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}

pub struct App {
    pub ctx: egui::Context,
    pub cfg: Config,
    pub git_path: Option<PathBuf>,
    pub git_version: String,
    pub data_ok: bool,
    pub screen: Screen,
    /// 当前工作视图（更改 / 历史），切仓库时重置为更改
    pub tab: RepoTab,
    pub repo: Option<Repo>,
    pub commits: Vec<Commit>,
    pub branches: Vec<BranchInfo>,
    pub selected: std::collections::HashSet<String>,
    pub msg: String,
    pub sel_commit: Option<String>,
    pub diff: String,
    pub sel_file: Option<String>,
    pub file_diff: String,
    pub pending_full: bool,
    pub loading: bool,
    pub show_settings: bool,
    pub show_log: bool,
    pub new_branch: String,
    pub pick_newest: bool,
    pub keep_sel: bool,
    pub known: std::collections::HashSet<String>,
    pub inflight: bool,
    pub last_poll: Instant,
    pub picker: Option<Picker>,
    pub clone: Option<CloneDlg>,
    pub confirm: Option<Confirm>,
    pub toast: Option<Toast>,
    pub remote_dlg: bool,
    pub remote_input: String,
    pub cred_dlg: bool,
    pub cred_user: String,
    pub cred_token: String,
    /// 凭据状态缓存（避免界面每帧读文件/起进程）
    pub cred_saved: bool,
    /// 已保存凭据的全部键（协议://主机:端口）。仓库列表一次读全，避免逐项读文件。
    /// 同一主机的所有仓库天然共用同一份凭据——这也是 git credential 的语义。
    pub cred_keys: Vec<String>,
    /// 当前远程对应的凭据键（供界面说明「用的是谁的登录信息」）
    pub cred_key_now: Option<String>,
    /// 该键上保存的用户名（缓存：界面每帧都要画，不能每帧读凭据文件）
    pub cred_user_now: Option<String>,
    /// 当前主机下还有几个已记录的仓库（提示「这份登录信息是共用的」）
    pub cred_shared_with: usize,
    pub cred_helper: Option<String>,
    /// 登录对话框里令牌是否明文显示
    pub cred_show: bool,
    /// 上次后台轮询失败的指纹（同一原因不反复打扰）
    pub last_quiet_err: Option<String>,
    /// 正在实测登录（ls-remote）
    pub verifying: bool,
    /// 上次保存窗口尺寸的时间（拖动窗口时不要每帧写盘）
    pub last_win_save: Instant,
    /// 是否已做过高 DPI 首帧尺寸校正（兼容审查 R-P1）
    pub win_fixed: bool,
    /// 加载代次：每次 load_repo +1，用来丢弃"切走再切回同一个仓库"时的旧结果
    pub load_epoch: u64,
    /// 用户在缺 git 的界面上点了功能入口的时间（用来高亮「准备 Git」卡片）
    pub setup_at: Option<Instant>,
    /// 正在自动下载便携 git（仅 Windows）
    #[cfg(target_os = "windows")]
    pub fetching_git: bool,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        Self::init(cc.egui_ctx.clone())
    }

    /// 不依赖 eframe 的构造入口：真实启动与无头 UI 测试共用同一套初始化，
    /// 保证「测试里画的」和「用户看到的」是同一套逻辑（补 DEFECTS B-P3/W-P3）。
    pub fn init(ctx: egui::Context) -> Self {
        theme::setup_fonts(&ctx);
        theme::setup_style(&ctx);
        let _ = paths::ensure_data_dir();
        let mut cfg = load_config();

        let data_ok = paths::ensure_data_dir().is_ok();
        let mut git_path = paths::find_bundled_git();
        // 便携 git 不在时，只有用户自己点过「用电脑上已装的 Git」才允许回退
        if git_path.is_none() && cfg.use_system_git {
            git_path = paths::find_system_git();
        }
        let git_version = git_path
            .as_ref()
            .and_then(|p| git::version(&p.to_string_lossy()))
            .unwrap_or_default();

        // 身份优先取程序自己的 data/gitconfig
        if let Some(p) = &git_path {
            let (n, m) = git::identity(&p.to_string_lossy());
            if cfg.name.is_empty() {
                cfg.name = n;
            }
            if cfg.email.is_empty() {
                cfg.email = m;
            }
        }

        let (tx, rx) = channel();
        let mut app = Self {
            ctx,
            cfg,
            git_path,
            git_version,
            data_ok,
            screen: Screen::Welcome,
            tab: RepoTab::Changes,
            repo: None,
            commits: Vec::new(),
            branches: Vec::new(),
            selected: Default::default(),
            msg: String::new(),
            sel_commit: None,
            diff: String::new(),
            sel_file: None,
            file_diff: String::new(),
            pending_full: false,
            loading: false,
            show_settings: false,
            show_log: false,
            new_branch: String::new(),
            pick_newest: false,
            keep_sel: false,
            known: Default::default(),
            inflight: false,
            last_poll: Instant::now(),
            picker: None,
            clone: None,
            confirm: None,
            toast: None,
            remote_dlg: false,
            remote_input: String::new(),
            cred_dlg: false,
            cred_user: String::new(),
            cred_token: String::new(),
            cred_saved: false,
            cred_keys: Vec::new(),
            cred_key_now: None,
            cred_user_now: None,
            cred_shared_with: 0,
            cred_helper: None,
            cred_show: false,
            verifying: false,
            last_quiet_err: None,
            last_win_save: Instant::now(),
            win_fixed: false,
            load_epoch: 0,
            setup_at: None,
            #[cfg(target_os = "windows")]
            fetching_git: false,
            tx,
            rx,
        };
        // 旧配置只有 last_repo：迁进最近仓库列表（只在列表为空时做一次）
        recent::migrate_from_last_repo(&mut app.cfg.recent, &app.cfg.last_repo);
        // 外部编辑过 config.json 可能留下空路径/重复项/超长列表，先清洗
        recent::sanitize(&mut app.cfg.recent);
        // 优先恢复上次打开的仓库；它没了就退到列表里第一个还活着的，不直接掉回欢迎页。
        // 过滤空串很关键：`PathBuf::from("")` 的 join(".git") 会变成相对路径 ".git"，
        // 于是"打开"了进程当前目录（可能是 GitLite 自己的源码仓库），
        // 并且把空路径传给 git 当工作目录 → os error 123（文件名语法不正确）。
        let boot = app
            .cfg
            .recent
            .iter()
            .map(|r| r.path.clone())
            .chain(std::iter::once(app.cfg.last_repo.clone()))
            .filter(|p| !p.trim().is_empty())
            .map(PathBuf::from)
            .find(|p| p.is_dir() && p.join(".git").exists());
        if let Some(p) = boot {
            app.load_repo(p);
        }
        app.refresh_cred_state();
        app
    }

    /// 只认程序自带的便携 git；没有就返回空，界面进入自检页
    pub fn git_bin(&self) -> String {
        self.git_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn git_ok(&self) -> bool {
        !self.git_version.is_empty()
    }

    /// 重新检测便携 git（用户放好 git 文件夹后点「重新检测」）
    pub fn recheck(&mut self) {
        self.git_path = paths::find_bundled_git();
        if self.git_path.is_none() && self.cfg.use_system_git {
            self.git_path = paths::find_system_git();
        }
        self.git_version = self
            .git_path
            .as_ref()
            .and_then(|p| git::version(&p.to_string_lossy()))
            .unwrap_or_default();
        self.data_ok = paths::ensure_data_dir().is_ok();
        if let Some(p) = &self.git_path {
            let (n, m) = git::identity(&p.to_string_lossy());
            if self.cfg.name.is_empty() {
                self.cfg.name = n;
            }
            if self.cfg.email.is_empty() {
                self.cfg.email = m;
            }
        }
        if self.git_ok() {
            self.toast_ok("已找到便携版 git");
        } else {
            self.toast = Some(Toast {
                text: "仍然没有找到便携版 git".into(),
                hint: "把解压出来的 git 文件夹放到 GitLite.exe 旁边，再点一次「重新检测」".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
        }
    }

    pub fn toast_ok(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), hint: String::new(), ok: true, sticky: false, at: Instant::now() });
    }

    /// 进行中提示：常驻到结果回来，避免网络慢时「正在推送」先消失、看起来像没反应
    pub fn toast_busy(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast { text: text.into(), hint: String::new(), ok: true, sticky: true, at: Instant::now() });
    }

    pub fn toast_err(&mut self, e: GitError) {
        self.toast = Some(Toast { text: e.friendly, hint: e.hint, ok: false, sticky: false, at: Instant::now() });
    }

    pub fn load_repo(&mut self, root: PathBuf) {
        // 空路径/相对空路径会让 git 的 current_dir 变成非法值（Windows 报 os error 123），
        // 也会把"当前目录"当成仓库。宁可不打开，也不打开错的东西。
        if root.as_os_str().is_empty() || !root.is_dir() {
            self.toast = Some(Toast {
                text: "这个文件夹打不开".into(),
                hint: format!("{} 不是有效的文件夹", root.display()),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        self.load_epoch = self.load_epoch.wrapping_add(1);
        let name = root
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string());
        // 切仓库 = 换一整套上下文：上一个仓库的勾选、diff、错误指纹、登录实测状态
        // 全都不能带过来，否则新仓库上会显示旧仓库的文件/远程/凭据（复审「串仓」）
        self.selected.clear();
        self.known.clear();
        self.last_quiet_err = None;
        self.verifying = false;
        self.inflight = false;
        self.loading = false;
        self.pending_full = false;
        self.remote_dlg = false;
        self.cred_dlg = false;
        self.cred_token.clear();
        self.cred_user.clear();
        self.new_branch.clear();
        // 上一个仓库的确认框（"放弃改动""解除关联"）绝不能在新仓库上被点下去
        self.confirm = None;
        // 上一个仓库的提示（尤其 sticky 的「正在推送」）不能留在新仓库上
        self.toast = None;
        self.repo = Some(Repo { root: root.clone(), name, snap: Snapshot::default() });
        self.screen = Screen::Repo;
        // 换仓库回到「更改」视图：新手打开仓库第一眼看到的是「要提交什么」，而不是历史
        self.tab = RepoTab::Changes;
        self.sel_commit = None;
        self.sel_file = None;
        self.diff.clear();
        self.file_diff.clear();
        self.msg.clear();
        // 提交列表与分支也是独立字段：不清的话切仓后会短暂显示上一个仓库的历史（串仓）
        self.commits.clear();
        self.branches.clear();
        self.pick_newest = true;
        let path = root.to_string_lossy().into_owned();
        self.cfg.last_repo = path.clone();
        // 远程地址先按缓存占位：异步刷新回来之前，右侧面板与凭据状态就已经是对的，
        // 不会闪一下「未关联远程仓库 / 未保存」（列表也据此显示主机）
        let cached = self
            .cfg
            .recent
            .iter()
            .find(|r| recent::norm(&r.path) == recent::norm(&path))
            .map(|r| r.remote.clone())
            .unwrap_or_default();
        if !cached.trim().is_empty() {
            if let Some(r) = &mut self.repo {
                r.snap.remote_url = Some(cached.clone());
            }
        }
        recent::touch(&mut self.cfg.recent, &path, &cached, now_secs());
        save_config(&self.cfg);
        // 凭据按「协议+主机+端口」存，不同仓库各自命中自己的主机；
        // 同一主机的仓库共用同一份（用户期望的行为，也是 git credential 的语义）
        self.refresh_cred_state();
        self.refresh();
    }

    /// 全量刷新（含提交历史，勾选重置为全选）
    pub fn refresh(&mut self) {
        self.refresh_inner(false, true);
    }

    /// 轻量轮询：只跑 status + branches + remote，不动提交历史，保留勾选
    fn poll(&mut self) {
        self.refresh_inner(true, false);
    }

    fn refresh_followup(&mut self) {
        self.refresh_inner(true, true);
    }

    fn refresh_inner(&mut self, keep: bool, history: bool) {
        let Some(repo) = &self.repo else { return };
        if self.git_bin().is_empty() {
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.keep_sel = keep;
        self.inflight = true;
        if !keep {
            self.loading = true;
        }
        std::thread::spawn(move || match git::snapshot(&bin, &root, history) {
            Ok(s) => {
                let job = if keep { Job::Poll } else { Job::User };
                let msg = if history {
                    Msg::Data(Box::new(s), job, from.clone())
                } else {
                    Msg::DataLight(Box::new(s), job, from.clone())
                };
                let _ = tx.send(msg);
            }
            Err(e) => {
                // 后台轮询的失败不该打扰用户，标记 quiet；用户动作的失败必须可见
                let _ = tx.send(Msg::Err(Box::new(ErrPack {
                    e,
                    quiet: keep,
                    job: if keep { Job::Poll } else { Job::User },
                    from,
                })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn open_path(&mut self, path: PathBuf) {
        match git::find_repo(&path) {
            Some(root) => self.load_repo(root),
            None => {
                self.confirm = Some(Confirm {
                    title: "这里还不是 Git 仓库".into(),
                    body: format!(
                        "{}\n\n要把它变成一个 Git 仓库吗？这只会在这个文件夹里创建一个隐藏的 .git 目录，不会改动你原有的文件。",
                        path.display()
                    ),
                    ok: "创建仓库".into(),
                    action: ConfirmAction::InitRepo(path),
                    from: None,
                });
            }
        }
    }

    /// 当前仓库的归属标识（确认框等用来记录"这是针对哪个仓库的"）
    pub fn origin(&self) -> Option<Origin> {
        self.repo
            .as_ref()
            .map(|r| Origin { root: r.root.clone(), epoch: self.load_epoch })
    }

    /// 从「最近打开」列表里去掉一项（只移出列表，绝不动磁盘上的文件）
    pub fn forget_recent(&mut self, path: &str) {
        recent::remove(&mut self.cfg.recent, path);
        // last_repo 指向被移除的条目时要一起清掉，否则下次启动它又"复活"了
        if recent::norm(&self.cfg.last_repo) == recent::norm(path) {
            self.cfg.last_repo.clear();
        }
        save_config(&self.cfg);
        self.refresh_cred_state();
    }

    /// 打开最近仓库：路径已经不在了就提示并保留那一项（可能只是移动硬盘没插），
    /// 由用户自己决定是否「移除」。
    pub fn open_recent(&mut self, path: &str) {
        // 已经在这个仓库里：只刷新一下，不重新加载 —— 重新加载会清掉正在写的提交说明
        if let Some(r) = &self.repo {
            if recent::norm(&r.root.to_string_lossy()) == recent::norm(path) && self.screen == Screen::Repo {
                self.refresh();
                return;
            }
        }
        if !recent::is_alive(path) {
            self.toast = Some(Toast {
                text: "这个文件夹打不开了".into(),
                hint: format!(
                    "{} 现在找不到（或已经不是 Git 仓库）。可能被移动、重命名，或所在磁盘没插好；确认不要了可以点列表右侧的「移除」。",
                    elide_path(path, 56)
                ),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        self.open_path(PathBuf::from(path));
    }

    pub fn select_commit(&mut self, hash: String) {
        let Some(repo) = &self.repo else { return };
        if self.git_bin().is_empty() {
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.sel_commit = Some(hash.clone());
        self.sel_file = None;
        self.file_diff.clear();
        self.diff = "正在读取…".into();
        std::thread::spawn(move || {
            let d = git::show(&bin, &root, &hash);
            let _ = tx.send(Msg::Diff(hash, d, from.clone()));
        });
        self.ctx.request_repaint();
    }

    pub fn select_file(&mut self, path: String, untracked: bool) {
        let Some(repo) = &self.repo else { return };
        if self.git_bin().is_empty() {
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.sel_file = Some(path.clone());
        self.sel_commit = None;
        self.diff.clear();
        self.file_diff = "正在读取…".into();
        std::thread::spawn(move || {
            let d = git::diff_file(&bin, &root, &path, untracked);
            let _ = tx.send(Msg::FileDiff(path, d, from.clone()));
        });
        self.ctx.request_repaint();
    }

    fn need_identity(&self) -> bool {
        self.cfg.name.trim().is_empty() || self.cfg.email.trim().is_empty()
    }

    pub fn do_commit(&mut self) {
        if self.loading {
            return;
        }
        let Some(repo) = &self.repo else { return };
        let msg = self.msg.trim().to_string();
        if msg.is_empty() {
            self.toast = Some(Toast {
                text: "先写一句这次改了什么".into(),
                hint: "例如：修复登录按钮点了没反应".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        if self.need_identity() {
            self.show_settings = true;
            self.toast = Some(Toast {
                text: "先填一下提交者名字和邮箱".into(),
                hint: "每条记录都会写上是谁提交的；填一次以后就不用再填".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        let paths_: Vec<String> = repo
            .snap
            .files
            .iter()
            .filter(|f| self.selected.contains(&f.path))
            .map(|f| f.path.clone())
            .collect();
        if paths_.is_empty() {
            self.toast = Some(Toast {
                text: "没有勾选任何文件".into(),
                hint: "勾选左侧要保存的文件再提交".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        if repo.snap.conflicts() > 0 {
            self.toast = Some(Toast {
                text: "还有文件冲突没解决".into(),
                hint: "先解决冲突文件，再提交".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let has = repo.snap.has_commits;
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        std::thread::spawn(move || {
            let r = git::stage_selected(&bin, &root, &paths_, has).and_then(|_| git::commit(&bin, &root, &msg));
            match r {
                Ok(_) => {
                    let _ = tx.send(Msg::Committed(from.clone()));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
                }
            }
        });
        self.ctx.request_repaint();
    }

    pub fn do_discard(&mut self, path: String) {
        if self.loading {
            return;
        }
        let Some(repo) = &self.repo else { return };
        let untracked = repo
            .snap
            .files
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.state == crate::model::FileState::Untracked)
            .unwrap_or(false);
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        std::thread::spawn(move || match git::discard(&bin, &root, &path, untracked) {
            Ok(_) => {
                let _ = tx.send(Msg::Done("已放弃这个文件的改动".into(), Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn do_branch(&mut self, name: String) {
        if self.loading {
            return;
        }
        let Some(repo) = &self.repo else { return };
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        std::thread::spawn(move || match git::checkout(&bin, &root, &name) {
            Ok(_) => {
                let _ = tx.send(Msg::Done(format!("已切换到 {}", name), Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn do_new_branch(&mut self) {
        if self.loading {
            return;
        }
        let name = self.new_branch.trim().to_string();
        if name.is_empty() {
            return;
        }
        let Some(repo) = &self.repo else { return };
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.new_branch.clear();
        self.loading = true;
        std::thread::spawn(move || match git::create_branch(&bin, &root, &name) {
            Ok(_) => {
                let _ = tx.send(Msg::Done(format!("已新建并切换到 {}", name), Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn do_pull(&mut self) {
        if self.loading {
            return;
        }
        let Some(repo) = &self.repo else { return };
        if repo.snap.remote_url.is_none() {
            self.open_remote_dialog();
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        self.toast_busy("正在拉取，请稍候…");
        std::thread::spawn(move || match git::pull(&bin, &root) {
            Ok(out) => {
                let low = out.to_lowercase();
                let msg = if low.contains("up to date") || low.contains("up-to-date") {
                    "拉取完成：远端没有新内容，本地已是最新".to_string()
                } else {
                    "拉取完成，已合并远程更新".to_string()
                };
                let _ = tx.send(Msg::Done(msg, Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    /// 推送前预检：远程 → 身份 → 执行；缺什么就引导补什么
    pub fn do_push(&mut self) {
        if self.loading {
            return;
        }
        let Some(repo) = &self.repo else { return };
        if repo.snap.remote_url.is_none() {
            self.open_remote_dialog();
            return;
        }
        if self.need_identity() {
            self.show_settings = true;
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let branch = repo.snap.branch.clone();
        let has_up = repo.snap.upstream.is_some();
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        // 立即给可见反馈，避免"点了没反应"的感觉
        self.toast_busy("正在推送，请稍候…");
        std::thread::spawn(move || match git::push(&bin, &root, &branch, has_up) {
            Ok(out) => {
                let low = out.to_lowercase();
                let msg = if low.contains("up-to-date") || low.contains("up to date") {
                    "推送完成：远端已经是最新的，没有需要上传的新提交".to_string()
                } else {
                    "推送完成，远端已更新".to_string()
                };
                let _ = tx.send(Msg::Done(msg, Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn open_remote_dialog(&mut self) {
        self.remote_input = self
            .repo
            .as_ref()
            .and_then(|r| r.snap.remote_url.clone())
            .unwrap_or_default();
        self.remote_dlg = true;
    }

    /// 保存远程地址；push_after 为真时保存后直接推送
    pub fn apply_remote(&mut self, push_after: bool) {
        let url = self.remote_input.trim().to_string();
        if url.is_empty() {
            self.toast = Some(Toast {
                text: "先粘贴仓库地址".into(),
                hint: "例如 https://github.com/用户名/项目.git".into(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        }
        let Some(repo) = &self.repo else { return };
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let branch = repo.snap.branch.clone();
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        self.remote_dlg = false;
        std::thread::spawn(move || {
            let r = git::set_remote(&bin, &root, &url).and_then(|_| {
                if push_after {
                    git::push(&bin, &root, &branch, false)
                } else {
                    Ok(String::new())
                }
            });
            match r {
                Ok(_) => {
                    let t = if push_after { "已关联远程地址并推送".to_string() } else { "已保存远程地址".to_string() };
                    let _ = tx.send(Msg::Done(t, Job::User, from.clone()));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
                }
            }
        });
        self.ctx.request_repaint();
    }

    pub fn do_remove_remote(&mut self) {
        let Some(repo) = &self.repo else { return };
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.loading = true;
        std::thread::spawn(move || match git::remove_remote(&bin, &root) {
            Ok((name, left)) => {
                let msg = if left == 0 {
                    "已解除远程关联".to_string()
                } else {
                    format!("已解除远程 {name}（还剩 {left} 个远程）")
                };
                let _ = tx.send(Msg::Done(msg, Job::User, from.clone()));
            }
            Err(e) => {
                let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::User, from })));
            }
        });
        self.ctx.request_repaint();
    }

    pub fn open_cred_dialog(&mut self) {
        // 同一台服务器通常是同一个账号，保留用户名；令牌每次清空，避免明文留在内存/界面
        self.cred_token.clear();
        self.cred_dlg = true;
    }

    /// 保存用户名 + 令牌（写入 data/credentials，并把凭据助手指向它）
    /// 当前远程对应的凭据键（协议://主机:端口）；SSH 地址返回 None 并给出解释
    fn cred_key(&self) -> Option<String> {
        self.repo
            .as_ref()
            .and_then(|r| r.snap.remote_url.clone())
            .and_then(|u| git::origin_key(&u))
    }

    pub fn save_cred(&mut self) {
        let Some(key) = self.cred_key() else {
            self.toast = Some(Toast {
                text: "这个远程地址没法保存账号+令牌".into(),
                hint: "SSH 地址（git@…）请配置公钥，或把远程地址换成 http(s):// 开头的地址".to_string(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        };
        let bin = self.git_bin();
        match git::save_credential(&bin, &key, &self.cred_user, &self.cred_token) {
            Ok(_) => {
                self.cred_dlg = false;
                self.cred_token.clear();
                let others = self
                    .cfg
                    .recent
                    .iter()
                    .filter(|r| git::origin_key(&r.remote).as_deref() == Some(key.as_str()))
                    .count()
                    .saturating_sub(1);
                let msg = if others > 0 {
                    format!("已保存 {} 的登录信息（同主机的其他 {others} 个仓库会一起使用）", elide_path(&key, 40))
                } else {
                    format!("已保存 {} 的登录信息", elide_path(&key, 48))
                };
                self.toast_ok(msg);
                self.refresh_cred_state();
                self.refresh();
            }
            Err(e) => self.toast_err(e),
        }
    }

    pub fn clear_cred(&mut self) {
        let Some(key) = self.cred_key() else { return };
        let bin = self.git_bin();
        match git::clear_credential(&bin, &key) {
            Ok(_) => {
                self.toast_ok("已清除保存的登录信息");
                self.refresh_cred_state();
                self.refresh();
            }
            Err(e) => self.toast_err(e),
        }
    }

    /// 刷新「凭据状态」缓存（界面只读缓存，不每帧读文件/起进程）
    pub fn refresh_cred_state(&mut self) {
        self.cred_keys = git::credential_keys();
        self.cred_key_now = self.cred_key();
        // 判定仍走 has_credential_for（它的百分号解码/路径限定语义有专门测试），
        // cred_keys 只用于给仓库列表画状态点，两者一致性有测试锁住
        self.cred_saved = match &self.cred_key_now {
            Some(k) => git::has_credential_for(k),
            None => false,
        };
        // 同一主机共用一份凭据：数一下列表里还有几个仓库落在同一个键上，界面直接说明
        self.cred_shared_with = match &self.cred_key_now {
            Some(k) => self
                .cfg
                .recent
                .iter()
                .filter(|r| git::origin_key(&r.remote).as_deref() == Some(k.as_str()))
                .count()
                .saturating_sub(1),
            None => 0,
        };
        self.cred_user_now = match (&self.cred_key_now, self.cred_saved) {
            (Some(k), true) => git::credential_user_for(k),
            _ => None,
        };
        self.cred_helper = if self.git_bin().is_empty() { None } else { git::credential_helper(&self.git_bin()) };
    }

    /// 切换到「用电脑上已安装的 Git」（只在用户主动点击后生效，绝不静默回退）
    pub fn use_installed_git(&mut self) {
        self.cfg.use_system_git = true;
        crate::app::save_config(&self.cfg);
        self.recheck();
        if self.git_ok() {
            let p = self.git_path.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            self.toast_ok(format!("已改用电脑上安装的 Git：{}", elide_path(&p, 60)));
        }
    }

    /// 实测一次登录：拿当前保存的凭据对远程做只读探测，立刻告诉你能不能推
    pub fn do_verify_login(&mut self) {
        if self.verifying {
            return;
        }
        let Some(repo) = &self.repo else { return };
        if repo.snap.remote_url.is_none() {
            self.open_remote_dialog();
            return;
        }
        let root = repo.root.clone();
        let from = Origin { root: root.clone(), epoch: self.load_epoch };
        // 用真实远程地址探测，不能传 "origin"：没有 origin（只有 upstream 等）的仓库会直接失败
        let url = repo.snap.remote_url.clone().unwrap_or_default();
        let bin = self.git_bin();
        let tx = self.tx.clone();
        self.verifying = true;
        std::thread::spawn(move || {
            let r = git::verify_login(&bin, &root, &url).map(|n| {
                if n == 0 {
                    "登录没问题。远程仓库还是空的，直接推送就能建立第一个分支".to_string()
                } else {
                    format!("登录没问题，远程仓库可以访问（{n} 个分支）")
                }
            });
            match r {
                Ok(t) => {
                    let _ = tx.send(Msg::Done(t, Job::Verify, from.clone()));
                }
                Err(e) => {
                    let _ = tx.send(Msg::Err(Box::new(ErrPack { e, quiet: false, job: Job::Verify, from })));
                }
            }
        });
        self.ctx.request_repaint();
    }

    /// 「先测一下能不能连上」：把当前填的账号/令牌保存好，再做一次只读实测
    pub fn save_and_verify(&mut self) {
        if self.verifying {
            return;
        }
        // 已经保存过登录信息时，「先测一下」直接用现有凭据实测，
        // 不该强迫用户再粘贴一次令牌（令牌本来就不会回显在输入框里）。
        if self.cred_token.trim().is_empty() && self.cred_saved {
            self.cred_dlg = false;
            self.do_verify_login();
            return;
        }
        let Some(key) = self.cred_key() else {
            self.toast = Some(Toast {
                text: "这个远程地址没法保存账号+令牌".into(),
                hint: "SSH 地址（git@…）请配置公钥，或把远程地址换成 http(s):// 开头的地址".to_string(),
                ok: false, sticky: false,
                at: Instant::now(),
            });
            return;
        };
        match git::save_credential(&self.git_bin(), &key, &self.cred_user, &self.cred_token) {
            Ok(_) => {
                self.cred_dlg = false;
                self.cred_token.clear();
                self.refresh_cred_state();
                self.do_verify_login();
            }
            Err(e) => self.toast_err(e),
        }
    }

    /// 记住窗口大小/是否最大化，写进 data/config.json（保持全便携，不写注册表和 AppData）
    pub fn remember_window(&mut self, ctx: &egui::Context) {
        let (inner, max) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized.unwrap_or(false)));
        if max {
            if !self.cfg.win_max {
                self.cfg.win_max = true;
                save_config(&self.cfg);
            }
            return;
        }
        let Some(r) = inner else { return };
        let (w, h) = (r.width().round(), r.height().round());
        // 窗口真正的最小值是 780x520（main.rs with_min_inner_size）；
        // 低于它的记录只可能是高 DPI 折半产生的脏数据，存了会让下次启动更小
        if w < 780.0 || h < 520.0 || w > 6000.0 || h > 4000.0 {
            return;
        }
        let changed = (w - self.cfg.win_w).abs() > 8.0 || (h - self.cfg.win_h).abs() > 8.0;
        if changed && self.last_win_save.elapsed().as_secs_f32() > 1.0 {
            self.cfg.win_w = w;
            self.cfg.win_h = h;
            if self.cfg.win_max {
                self.cfg.win_max = false;
            }
            self.last_win_save = Instant::now();
            save_config(&self.cfg);
        }
    }

    /// 把文件夹拖进窗口 = 打开这个仓库（对新手最自然的动作）
    pub fn handle_dropped(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx
            .input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let Some(p) = dropped.into_iter().next() else { return };
        if p.is_dir() {
            self.open_path(p);
        } else if let Some(dir) = p.parent().map(|d| d.to_path_buf()) {
            // 拖进来的是文件：父目录恰好是仓库就打开它；否则不要主动弹
            // 「要不要建仓库」确认——否则拖个桌面文件就可能误在桌面/根目录建 .git
            if let Some(root) = git::find_repo(&dir) {
                self.load_repo(root);
            } else {
                self.toast_ok("请拖入整个项目文件夹（GitLite 会自动认出里面的仓库）");
            }
        }
    }

    /// 自动下载便携 git 到程序目录（下载与解压都会出现在运行记录里）
    #[cfg(target_os = "windows")]
    pub fn fetch_git(&mut self) {
        if self.fetching_git {
            return;
        }
        self.fetching_git = true;
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let r = git::fetch_portable_git();
            let _ = tx.send(Msg::GitFetched(Box::new(r)));
            ctx.request_repaint();
        });
        self.ctx.request_repaint();
    }

    pub fn start_clone(&mut self) {
        let Some(dlg) = &mut self.clone else { return };
        let url = dlg.url.trim().to_string();
        if url.is_empty() {
            dlg.log.push("请先填写仓库地址".into());
            return;
        }
        if url.starts_with('-') {
            dlg.log.push("仓库地址不能以 - 开头".into());
            return;
        }
        if dlg.running {
            return;
        }
        let name = derive_name(&url);
        let parent = PathBuf::from(dlg.parent.trim());
        if parent.as_os_str().is_empty() {
            dlg.log.push("请填写保存到的文件夹".into());
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&parent) {
            dlg.log.push(format!("无法创建目录 {}：{}", parent.display(), e));
            return;
        }
        let dest = parent.join(&name);
        if dest.exists() {
            dlg.log.push(format!("目标文件夹已存在：{}", dest.display()));
            return;
        }
        dlg.running = true;
        dlg.log.clear();
        let bin = self.git_bin();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let ctx2 = ctx.clone();
            let mut cb = move |line: String| {
                let _ = tx2.send(Msg::CloneLog(line));
                ctx2.request_repaint();
            };
            let r = git::clone_repo(&bin, &url, &dest, &mut cb).map(|_| dest);
            let _ = tx.send(Msg::CloneDone(Box::new(r)));
            ctx.request_repaint();
        });
    }

    /// 这条消息是否属于「当前仓库的当前这一代」。
    /// 路径相同但代次不同（A → B → A 后，第一次 A 的结果迟到）也要丢弃。
    pub fn is_origin(&self, from: &Origin) -> bool {
        if from.epoch != self.load_epoch {
            return false;
        }
        match &self.repo {
            Some(r) => recent::norm(&r.root.to_string_lossy()) == recent::norm(&from.root.to_string_lossy()),
            None => false,
        }
    }

    fn pump(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::DataLight(s, job, from) => {
                    if !self.is_origin(&from) {
                        continue;
                    }
                    match job {
                        Job::Poll => self.inflight = false,
                        Job::User => {
                            self.loading = false;
                            self.inflight = false;
                        }
                        Job::Verify => {}
                    }
                    self.handle_light(*s);
                }
                Msg::Data(s, job, from) => {
                    if !self.is_origin(&from) {
                        continue;
                    }
                    // 同一个 raw 快照可能由轮询或用户动作触发；只复位触发者的忙碌标志，
                    // 否则轮询回来会把用户正在推送的按钮解锁（复审 L-N3）
                    match job {
                        Job::Poll => self.inflight = false,
                        Job::User => {
                            self.loading = false;
                            self.inflight = false;
                        }
                        Job::Verify => {}
                    }
                    if self.pending_full {
                        self.pending_full = false;
                    }
                    let files = s.files.clone();
                    self.commits = s.commits.clone();
                    self.branches = s.branches.clone();
                    let first = s.commits.first().map(|c| c.hash.clone());
                    if let Some(repo) = &mut self.repo {
                        repo.snap = *s;
                    }
                    self.refresh_cred_state();
                    self.sync_recent_remote();
                    let all: std::collections::HashSet<String> = files.iter().map(|f| f.path.clone()).collect();
                    if self.keep_sel {
                        self.selected.retain(|p| all.contains(p));
                        for f in &files {
                            if !self.known.contains(&f.path) {
                                self.selected.insert(f.path.clone());
                            }
                        }
                        self.keep_sel = false;
                    } else {
                        self.selected = all.clone();
                    }
                    self.known = all;
                    if self.sel_commit.is_none() || self.pick_newest {
                        self.pick_newest = false;
                        if let Some(h) = first {
                            self.select_commit(h);
                        }
                    }
                }
                Msg::Err(p) => {
                    let ErrPack { e, quiet, job, from } = *p;
                    // 上一个仓库/上一代的失败不能弹到当前仓库上（切仓库时已复位过忙碌标志）
                    if !self.is_origin(&from) {
                        continue;
                    }
                    // 只清自己占用的标志：后台轮询失败不能解锁正在推送的按钮
                    match job {
                        Job::Poll => self.inflight = false,
                        Job::User => self.loading = false,
                        Job::Verify => self.verifying = false,
                    }
                    let low = e.raw.to_lowercase();
                    let no_remote = low.contains("no configured push destination") || low.contains("does not have any remote");
                    // 与 translate() 的认证分支保持同一集合：403 是「权限不足」而不是
                    // 「要重新登录」，弹登录框会让用户反复重登、推送依旧失败（验收审查 B-P2）
                    let need_login = low.contains("could not read username")
                        || low.contains("authentication failed")
                        || low.contains("invalid username or password")
                        || low.contains("returned error: 401")
                        || low.contains("terminal prompts disabled")
                        || e.friendly.contains("要登录");
                    let sig = format!("{}\x1f{}", e.friendly, e.raw);
                    if quiet {
                        // 后台轮询失败：只记指纹，不弹红色持久提示，更不能覆盖
                        // 「正在推送」这类进行中提示。详情可在「运行记录」里查。
                        if self.last_quiet_err.as_deref() != Some(sig.as_str()) {
                            self.last_quiet_err = Some(sig);
                            if !self.loading && !self.verifying {
                                self.toast_ok("后台刷新暂时没成功，点「运行记录」可查看原因");
                            }
                        }
                    } else {
                        self.last_quiet_err = None;
                        // 保存过登录还报要登录 → 明确告诉用户是凭据没对上
                        if need_login && self.cred_saved {
                            let mut e2 = e;
                            e2.hint =
                                "你保存过这台服务器的登录信息，但这次没被接受：多半是协议/端口对不上或令牌过期，重新登录一次就好"
                                    .into();
                            self.toast_err(e2);
                        } else {
                            self.toast_err(e);
                        }
                        if no_remote {
                            self.open_remote_dialog();
                        } else if need_login {
                            self.open_cred_dialog();
                        }
                    }
                }
                Msg::Committed(from) => {
                    if !self.is_origin(&from) {
                        continue;
                    }
                    self.loading = false;
                    self.msg.clear();
                    self.toast_ok("已提交");
                    self.pick_newest = true;
                    self.refresh();
                }
                Msg::Done(t, job, from) => {
                    // 其他仓库的操作结果只丢弃、不刷新当前仓库（否则会把当前视图刷成别人的状态）
                    if !self.is_origin(&from) {
                        continue;
                    }
                    match job {
                        Job::User => self.loading = false,
                        Job::Verify => self.verifying = false,
                        Job::Poll => {}
                    }
                    self.toast_ok(t);
                    self.refresh();
                    self.refresh_cred_state();
                }
                Msg::CloneLog(l) => {
                    if let Some(dlg) = &mut self.clone {
                        dlg.log.push(l);
                        if dlg.log.len() > 200 {
                            dlg.log.remove(0);
                        }
                    }
                }
                Msg::CloneDone(r) => {                    if let Some(dlg) = &mut self.clone {
                        dlg.running = false;
                    }
                    match *r {
                        Ok(path) => {
                            self.clone = None;
                            self.toast_ok("克隆完成");
                            if let Some(root) = git::find_repo(&path) {
                                self.load_repo(root);
                            }
                        }
                        Err(e) => {
                            if let Some(dlg) = &mut self.clone {
                                dlg.log.push(format!("✗ {}", e.friendly));
                            }
                            self.toast_err(e);
                        }
                    }
                }
                #[cfg(target_os = "windows")]
                Msg::GitFetched(r) => {
                    self.fetching_git = false;
                    match *r {
                        Ok(_) => {
                            self.recheck();
                            self.toast_ok("便携 Git 已就绪");
                        }
                        Err(e) => self.toast_err(e),
                    }
                }
                Msg::Diff(hash, d, from) => {
                    // 切仓库后旧仓库的 diff 不能贴到新仓库的文件上
                    if self.is_origin(&from) && self.sel_commit.as_deref() == Some(hash.as_str()) {
                        self.diff = d;
                    }
                }
                Msg::FileDiff(path, d, from) => {
                    if self.is_origin(&from) && self.sel_file.as_deref() == Some(path.as_str()) {
                        self.file_diff = d;
                    }
                }
            }
        }
    }

    fn handle_light(&mut self, s: Snapshot) {
        let Some(repo) = &mut self.repo else { return };
        let sig = |snap: &Snapshot| -> String {
            let mut parts: Vec<String> =
                snap.files.iter().map(|f| format!("{}:{:?}", f.path, f.state)).collect();
            parts.sort();
            format!(
                "{}|{}|{}|{}|{}|{}|{}",
                snap.branch,
                snap.ahead,
                snap.behind,
                snap.detached,
                snap.has_commits,
                snap.remote_url.clone().unwrap_or_default(),
                parts.join(",")
            )
        };
        let changed = sig(&repo.snap) != sig(&s);
        repo.snap.branch = s.branch.clone();
        repo.snap.upstream = s.upstream.clone();
        repo.snap.ahead = s.ahead;
        repo.snap.behind = s.behind;
        repo.snap.detached = s.detached;
        repo.snap.has_commits = s.has_commits;
        repo.snap.remote_url = s.remote_url.clone();
        repo.snap.remotes = s.remotes.clone();
        repo.snap.branches = s.branches.clone();
        if changed {
            self.pending_full = true;
            self.refresh_followup();
        }
        self.sync_recent_remote();
    }

    /// 把仓库的**真实**远程地址回写进最近仓库缓存（列表据此显示主机与凭据归属）。
    /// 只在真的变化时写盘——轮询每几秒一次，不能每次都写 config.json。
    pub fn sync_recent_remote(&mut self) {
        let (path, remote) = match &self.repo {
            Some(r) => (r.root.to_string_lossy().into_owned(), r.snap.remote_url.clone().unwrap_or_default()),
            None => return,
        };
        let before = self
            .cfg
            .recent
            .iter()
            .find(|x| recent::norm(&x.path) == recent::norm(&path))
            .map(|x| x.remote.clone());
        if before.as_deref() == Some(remote.as_str()) {
            return;
        }
        recent::set_remote(&mut self.cfg.recent, &path, &remote);
        save_config(&self.cfg);
        // 远程变了 → 「这份凭据还被哪几个仓库共用」的统计要跟着变
        self.refresh_cred_state();
    }
}

/// 按字符数截断（用于把长路径塞进提示里）
pub fn elide_path(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1);
    let mut out: String = s.chars().skip(n.saturating_sub(keep)).collect();
    out.insert(0, '…');
    out
}

pub fn derive_name(url: &str) -> String {
    let s = url.trim().trim_end_matches('/');
    let s = s.rsplit(['/', ':']).next().unwrap_or("repo");
    let s = s.strip_suffix(".git").unwrap_or(s);
    let cleaned: String =
        s.chars().filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')).collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "repo".to_string()
    } else {
        cleaned
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // 高 DPI 首帧校正：winit 创建窗口时 scale factor 尚未确定，窗口尺寸按 1.0 落地、
        // 随后整体缩放，逻辑尺寸被折半，with_min_inner_size 也随之失效（兼容审查 R-P1）。
        // 拿到真实 inner_rect 后按最小可用尺寸抬回来。
        if !self.win_fixed {
            let info = ctx.input(|i| (i.viewport().inner_rect, i.viewport().maximized));
            if let Some(r) = info.0 {
                self.win_fixed = true;
                if info.1 != Some(true) && (r.width() < 780.0 || r.height() < 520.0) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        r.width().max(780.0),
                        r.height().max(520.0),
                    )));
                }
            }
        }
        self.pump();

        // 成功提示几秒后自己消失；失败的提示会一直留着，等用户看完点掉
        if self.toast.as_ref().map(|t| t.ok && !t.sticky && t.at.elapsed().as_secs_f32() > 3.5).unwrap_or(false) {
            self.toast = None;
        }
        self.remember_window(&ctx);
        self.handle_dropped(&ctx);
        if self.loading || self.toast.is_some() || self.verifying {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if self.screen == Screen::Repo
            && self.tab == RepoTab::Changes
            && ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter))
        {
            self.do_commit();
        }
        // 快捷键：Ctrl+O 打开文件夹，Ctrl+L 运行记录（和菜单习惯一致）
        let (open_key, log_key) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::O),
                i.modifiers.command && i.key_pressed(egui::Key::L),
            )
        });
        if open_key && self.picker.is_none() && self.clone.is_none() {
            ui::open_picker(self);
        }
        if log_key {
            self.show_log = !self.show_log;
        }

        if self.screen == Screen::Repo && self.git_ok() {
            if !self.inflight && !self.loading && !self.verifying && self.last_poll.elapsed().as_secs_f32() > 2.0 {
                self.last_poll = Instant::now();
                self.poll();
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(900));
        }

        ui::topbar(self, ui);
        ui::statusbar(self, ui);
        match self.screen {
            Screen::Welcome => ui::welcome(self, ui),
            Screen::Repo => ui::repo(self, ui),
        }
        ui::overlays(self, &ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::{derive_name, elide_path};

    #[test]
    fn clone_folder_names() {
        assert_eq!(derive_name("https://github.com/me/proj.git"), "proj");
        assert_eq!(derive_name("git@github.com:me/proj.git"), "proj");
        assert_eq!(derive_name("https://host/a/b/"), "b");
        assert_eq!(derive_name("https://host/a/"), "a");
    }

    #[test]
    fn elide_path_edges() {
        // max=0 曾因 max-1 在 usize 上下溢 panic
        assert_eq!(elide_path("abcdef", 0), "");
        assert_eq!(elide_path("", 0), "");
        // 不超长时原样返回
        assert_eq!(elide_path("abc", 3), "abc");
        assert_eq!(elide_path("abc", 9), "abc");
        // 超长时保留尾部 max-1 个字符 + 省略号，总长恰为 max
        let got = elide_path("C:\\Users\\demo\\Documents\\proj", 10);
        assert_eq!(got.chars().count(), 10);
        assert!(got.starts_with('…'));
        assert!(got.ends_with("Documents\\proj".chars().last().unwrap()));
        // 多字节字符不能按字节截断
        let cn = elide_path("这是一个很长很长的仓库路径", 6);
        assert_eq!(cn.chars().count(), 6);
        assert!(cn.is_char_boundary(cn.len()));
    }
}
