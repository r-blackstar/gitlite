//! git 操作封装：全部经 runlog 执行器，每次调用都有记录可查。

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::{BranchInfo, Commit, FileChange, FileState, FileStat, Snapshot};
use crate::{paths, runlog};

#[derive(Debug, Clone)]
pub struct GitError {
    pub friendly: String,
    pub hint: String,
    /// git 原始输出（界面「查看原始输出」用）
    pub raw: String,
    /// 对应的运行记录 id（0 表示没有记录，如参数校验失败）
    pub log_id: u64,
}

impl GitError {
    fn new(friendly: impl Into<String>, hint: impl Into<String>) -> Self {
        Self { friendly: friendly.into(), hint: hint.into(), raw: String::new(), log_id: 0 }
    }
}

/// 让 CLI / 日志能直接 `e.to_string()`：友好文案 + 提示（不含原始输出，避免泄漏）。
impl std::fmt::Display for GitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.friendly)?;
        if !self.hint.is_empty() {
            write!(f, "（{}）", self.hint)?;
        }
        Ok(())
    }
}

/// 启动 git 失败时按真实原因给提示，别一律说「找不到便携版 git」
fn spawn_failed(e: std::io::Error) -> GitError {
    if e.kind() == std::io::ErrorKind::NotFound {
        GitError {
            friendly: "找不到 git 程序".into(),
            hint: "请把 git 文件夹放在 GitLite.exe 旁边，或在设置里改用电脑上已安装的 Git".into(),
            raw: e.to_string(),
            log_id: 0,
        }
    } else {
        GitError {
            friendly: "git 没能启动".into(),
            hint: format!("系统返回：{e}。可能是权限不足或被安全软件拦截，点「运行记录」可看细节"),
            raw: e.to_string(),
            log_id: 0,
        }
    }
}

/// 网络操作超时（推送/拉取/验证/克隆）：远端无响应时中止
const NET_TIMEOUT_SECS: u64 = 600;
/// 单文件 diff / 提交补丁在界面里的展示上限（防止一个超大文件卡住渲染）
const PREVIEW_LIMIT: usize = 100_000;
/// 提交补丁最多展示 200KB（一个提交可能改很多文件）
const COMMIT_PATCH_LIMIT: usize = 200_000;

fn run_git(action: &str, bin: &str, dir: Option<&Path>, args: &[&str]) -> Result<runlog::RunOutput, GitError> {
    run_git_mode(runlog::Mode::Always, action, bin, dir, args)
}

/// 网络操作（推送/拉取/ls-remote）：带 10 分钟超时保护，远端无响应时中止并给出人话
fn run_net(action: &str, bin: &str, dir: &Path, args: &[&str]) -> Result<runlog::RunOutput, GitError> {
    run_net_timeout(action, bin, dir, args)
}

fn run_net_timeout(action: &str, bin: &str, dir: &Path, args: &[&str]) -> Result<runlog::RunOutput, GitError> {
    let env = paths::git_env();
    match runlog::run_mode_timeout(runlog::Mode::Always, action, bin, Some(dir), args, &env, std::time::Duration::from_secs(NET_TIMEOUT_SECS)) {
        Ok(o) if o.ok => Ok(o),
        Ok(o) => {
            let raw = if !o.stderr.trim().is_empty() {
                o.stderr.trim().to_string()
            } else {
                o.stdout.trim().to_string()
            };
            let mut e = translate(&raw);
            e.log_id = o.id;
            Err(e)
        }
        Err(e) => Err(spawn_failed(e)),
    }
}

fn run_git_mode(
    mode: runlog::Mode,
    action: &str,
    bin: &str,
    dir: Option<&Path>,
    args: &[&str],
) -> Result<runlog::RunOutput, GitError> {
    let env = paths::git_env();
    // 所有本地 git 调用统一 60s 超时：仓库在网络盘上时 status/log 可能永久挂起，
    // 无超时会让界面状态机永远停在「加载中」（可靠性审查 L-P1）
    match runlog::run_mode_local(mode, action, bin, dir, args, &env) {
        Ok(o) if o.ok => Ok(o),
        Ok(o) => {
            let raw = if !o.stderr.trim().is_empty() {
                o.stderr.trim().to_string()
            } else {
                o.stdout.trim().to_string()
            };
            let mut e = translate(&raw);
            e.log_id = o.id;
            Err(e)
        }
        Err(e) => Err(spawn_failed(e)),
    }
}

/// 把 git 原文翻译成「人话 + 下一步」
pub fn translate(raw: &str) -> GitError {
    let low = raw.to_lowercase();
    let has = |s: &str| low.contains(s);
    // 判定顺序很关键（复审 K2-P1）：真实 push 的失败输出形如
    // `error: RPC failed; HTTP 403 curl 22 ... returned error: 403`，同时含传输层前缀与
    // HTTP 状态码。若网络分支在最前，403/401 会被整段吞成「连不上远程仓库」，
    // 上一轮为修「403 引导重登死循环」做的分流就失效了。
    // 固定顺序：认证(401) → 权限(403) → 代理拦截 → 连接类 → 其它业务错误。
    let (f, h) = if has("not a git repository") {
        ("这个文件夹还不是 Git 仓库", "选择包含 .git 的文件夹，或点「新建仓库」")
    } else if has("returned error: 401")
        || has("could not read username")
        || has("authentication failed")
        || has("invalid username or password")
        || has("terminal prompts disabled")
        || has("http basic: access denied")
    {
        (
            "远程仓库要登录才能推送",
            "点「仓库访问 → 登录」填账号和访问令牌。如果之前登录过还报这个，多半是保存的登录信息和这个地址对不上（协议/端口不一致）或令牌已过期，重新登录一次就好",
        )
    } else if has("returned error: 403")
        || has("403 forbidden")
        || has("forbidden")
        || has("remote rejected")
        || has("pre-receive hook")
    {
        // 403 不等于「要重新登录」：凭据有效但没有写权限时它也是 403，
        // 若引导用户重登，只读实测（ls-remote）会通过、推送仍 403，形成死循环（验收审查 B-P2）
        (
            "服务器拒绝了这次操作（权限不足）",
            "你的账号可能没有这个仓库的写权限：找仓库管理员开通，或确认令牌勾选了 repo 范围；只读镜像仓库无法推送。如果最近换过令牌，也可以点凭据旁的「清除」再「登录」重填一次",
        )
    } else if (has("http code 403") || has("http code 407")) && has("proxy") {
        (
            "代理或网关拦截了连接",
            "关闭代理/VPN 后重试，或用手机热点；公司网络可以找 IT 申请 git 白名单",
        )
    } else if has("could not resolve host")
        || has("failed to connect")
        || has("connection refused")
        || has("connection timed out")
        || has("operation timed out")
        || has("connection was reset")
        || has("connection reset by peer")
        || has("10054")
        || has("recv failure")
        || has("failed to receive handshake")
        || has("schannel")
        || has("gnutls_handshake")
        || has("network is unreachable")
        || has("ssl certificate problem")
        || has("remote end hung up")
        || has("rpc failed")
    {
        // 断网/公司网关拦截是新手最高频的失败，必须给出可执行下一步（B-P1/B-A）
        (
            "连不上远程仓库",
            "检查网络（或代理/VPN）后重试；公司/校园网可能拦截 git 连接，可以换手机热点试试",
        )
    } else if has("permission denied (publickey)") {
        ("SSH 公钥没有配置", "改用 HTTPS 地址，或把本机公钥添加到 GitHub/Gitee 账号")
    } else if has("would be overwritten by") || has("please commit your changes or stash") {
        ("本地有未提交的修改，会和远程冲突", "先点「提交」把当前改动存下来，再重新拉取")
    } else if has("conflict") || has("automatic merge failed") {
        ("有文件冲突，需要手动处理", "点「打开所在文件夹」用编辑器解决冲突，然后再次提交")
    } else if has("no configured push destination")
        || has("does not have any remote")
        || has("no remote repository specified")
    {
        ("这个仓库还没有关联远程地址", "点「填写远程地址」，粘贴仓库地址后即可推送")
    } else if has("there is no tracking information for the current branch") || has("no upstream branch") {
        ("当前分支还没关联远程分支", "点「推送」，程序会自动建立关联")
    } else if has("nothing to commit") {
        ("没有需要提交的更改", "改动文件后再试一次")
    } else if has("please tell me who you are")
        || has("author identity unknown")
        || has("unable to auto-detect email address")
    {
        ("还没设置提交者姓名和邮箱", "打开「设置」填一个名字和邮箱即可")
    } else if has("unrelated histories") {
        ("两个仓库的历史记录没有关联", "这是两个独立初始化的仓库，无法直接合并")
    } else if has("index.lock") || has("cannot lock ref") {
        ("另一个 Git 程序正在操作这个仓库", "关掉其它 Git 工具或终端，稍等几秒再试")
    } else if has("repository not found") || has("does not appear to be a git repository") {
        ("远程仓库不存在，或没有访问权限", "检查地址是否拼错；私有仓库需要先登录")
    } else if has("couldn't find remote ref") || has("remote branch not found") {
        ("远程分支不存在", "远程仓库可能还是空的，先推送一次")
    } else if has("already up to date") || has("everything up-to-date") {
        ("已经是最新的", "无需操作")
    } else {
        ("操作没有完成", "下面是 git 的原始提示，点「运行记录」可查看完整输出")
    };
    GitError { friendly: f.into(), hint: h.into(), raw: raw.to_string(), log_id: 0 }
}

pub fn version(bin: &str) -> Option<String> {
    run_git("检测 git 版本", bin, None, &["--version"])
        .ok()
        .map(|o| o.stdout.trim().to_string())
}

/// 从某个目录向上找 git 仓库根目录
pub fn find_repo(start: &Path) -> Option<PathBuf> {
    let mut cur = if start.is_dir() { start.to_path_buf() } else { start.parent()?.to_path_buf() };
    loop {
        if cur.join(".git").exists() {
            return Some(cur);
        }
        if !cur.pop() {
            return None;
        }
    }
}

pub fn init_repo(bin: &str, dir: &Path) -> Result<(), GitError> {
    run_git("新建仓库", bin, Some(dir), &["init"])?;
    Ok(())
}

// ---------------------------------------------------------------- 状态

pub fn snapshot(bin: &str, root: &Path, include_history: bool) -> Result<Snapshot, GitError> {
    let mut snap = Snapshot::default();

    let out = run_git_mode(runlog::Mode::OnFail,
        "读取仓库状态",
        bin,
        Some(root),
        &[
            "-c",
            "core.quotepath=false",
            "-c",
            "color.status=false",
            "status",
            "--porcelain=v1",
            "--branch",
            "--untracked-files=all",
            "-z",
        ],
    )?;

    let tokens: Vec<&[u8]> = out.stdout.as_bytes().split(|b| *b == 0).filter(|s| !s.is_empty()).collect();
    let mut i = 0usize;
    if let Some(first) = tokens.first() {
        if first.starts_with(b"## ") {
            parse_branch(&String::from_utf8_lossy(&first[3..]), &mut snap);
            i = 1;
        }
    }
    while i < tokens.len() {
        let t = tokens[i];
        i += 1;
        if t.len() < 4 {
            continue;
        }
        let x = t[0] as char;
        let y = t[1] as char;
        let path = String::from_utf8_lossy(&t[3..]).into_owned();
        if x == 'R' || x == 'C' {
            i += 1;
        }
        let conflict = matches!((x, y), ('U', _) | (_, 'U')) || (x == 'A' && y == 'A') || (x == 'D' && y == 'D');
        let state = if conflict {
            FileState::Conflict
        } else if x == '?' {
            FileState::Untracked
        } else if x == 'A' {
            FileState::New
        } else if x == 'D' || y == 'D' {
            FileState::Deleted
        } else if x == 'R' || y == 'R' {
            FileState::Renamed
        } else {
            FileState::Modified
        };
        snap.files.push(FileChange::new(path, state));
    }

    snap.has_commits = run_git_mode(runlog::Mode::Never, "检查提交历史", bin, Some(root), &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    // 一次 `git remote` 既用于回退查找远程地址，也让界面能提示「另有 N 个远程」
    let remotes = remote_names(bin, root);
    snap.remote_url = remote_get(bin, root, "origin")
        .or_else(|| remotes.first().and_then(|n| remote_get(bin, root, n)));
    snap.remotes = remotes;

    if snap.has_commits && include_history {
        snap.commits = log(bin, root, 100)?;
    }
    snap.branches = branches(bin, root)?;
    if snap.branch.is_empty() {
        if let Some(b) = snap.branches.iter().find(|b| b.current) {
            snap.branch = b.name.clone();
        }
    }
    Ok(snap)
}

fn parse_branch(header: &str, snap: &mut Snapshot) {
    let mut h = header.trim();
    if let Some(rest) = h.strip_prefix("No commits yet on ") {
        h = rest.trim();
    }
    if h.starts_with("HEAD (no branch)") || h.starts_with("HEAD detached") {
        snap.detached = true;
        snap.branch = "游离状态".into();
        return;
    }
    let (name_part, rest) = match h.split_once(" [") {
        Some((a, b)) => (a, Some(b)),
        None => (h, None),
    };
    if let Some((local, remote)) = name_part.split_once("...") {
        snap.branch = local.trim().to_string();
        let r = remote.trim();
        if !r.is_empty() {
            snap.upstream = Some(r.to_string());
        }
    } else {
        snap.branch = name_part.trim().to_string();
    }
    if let Some(mut r) = rest {
        r = r.trim_end_matches(']');
        for part in r.split(',') {
            let p = part.trim();
            if let Some(n) = p.strip_prefix("ahead ") {
                snap.ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = p.strip_prefix("behind ") {
                snap.behind = n.trim().parse().unwrap_or(0);
            } else if p == "gone" {
                snap.upstream = None;
            }
        }
    }
}

pub fn log(bin: &str, root: &Path, n: usize) -> Result<Vec<Commit>, GitError> {
    let n = n.to_string();
    let out = run_git_mode(runlog::Mode::OnFail,
        "读取历史记录",
        bin,
        Some(root),
        &[
            "-c",
            "core.quotepath=false",
            "log",
            "-n",
            &n,
            "--numstat",
            "--date=format:%Y-%m-%d %H:%M",
            "--pretty=format:%H%x1f%h%x1f%an%x1f%ad%x1f%s%x1f%D",
        ],
    )?;
    // 带 --numstat 时输出为：一条头行（含 \x1f 分隔）后跟若干「增\t删\t路径」行。
    // 逐行状态机解析：遇头行开新提交，遇 numstat 行累加到当前提交。
    let mut v: Vec<Commit> = Vec::new();
    for line in out.stdout.lines() {
        if line.contains('\u{1f}') {
            let f: Vec<&str> = line.split('\u{1f}').collect();
            if f.len() < 5 {
                continue;
            }
            v.push(Commit {
                hash: f[0].to_string(),
                short: f[1].to_string(),
                author: f[2].to_string(),
                date: f[3].to_string(),
                subject: f[4].to_string(),
                refs: f.get(5).unwrap_or(&"").to_string(),
                files: Vec::new(),
            });
        } else if let Some(st) = parse_numstat(line) {
            if let Some(c) = v.last_mut() {
                c.files.push(st);
            }
        }
    }
    Ok(v)
}

/// 解析一行 `--numstat`：`增\t删\t路径`；二进制为 `-\t-\t路径`，记 0。
fn parse_numstat(line: &str) -> Option<FileStat> {
    let mut it = line.splitn(3, '\t');
    let a = it.next()?;
    let d = it.next()?;
    let p = it.next()?;
    if p.is_empty() {
        return None;
    }
    Some(FileStat {
        path: p.to_string(),
        added: a.parse().unwrap_or(0),
        deleted: d.parse().unwrap_or(0),
    })
}

pub fn branches(bin: &str, root: &Path) -> Result<Vec<BranchInfo>, GitError> {
    let out = run_git_mode(runlog::Mode::OnFail,
        "读取分支列表",
        bin,
        Some(root),
        &["for-each-ref", "--sort=-committerdate", "--format=%(refname:short)\t%(HEAD)", "refs/heads"],
    )?;
    let mut v = Vec::new();
    for line in out.stdout.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.is_empty() || parts[0].is_empty() {
            continue;
        }
        v.push(BranchInfo { name: parts[0].to_string(), current: parts.get(1).map(|s| *s == "*").unwrap_or(false) });
    }
    Ok(v)
}

// ---------------------------------------------------------------- 远程

/// 当前 origin 地址（没有则为 None，界面据此显示「未关联远程仓库」）
///
/// 先读 origin；没有再退回「第一个远程」。从别人仓库 fork 出来、或者自己把远程
/// 改名成 upstream 的仓库很常见，以前只认 origin 时这类仓库会显示「未关联远程」，
/// 推送时又让用户重新填一遍地址。
/// 仅 e2e 用例直接使用（快照路径走 remote_get，省一次 `git remote`）
#[cfg_attr(not(test), allow(dead_code))]
pub fn remote_url(bin: &str, root: &Path) -> Option<String> {
    if let Some(u) = remote_get(bin, root, "origin") {
        return Some(u);
    }
    let first = remote_names(bin, root).into_iter().next()?;
    remote_get(bin, root, &first)
}

/// 读某个名字的远程地址（不存在返回 None，不当作错误）
pub fn remote_get(bin: &str, root: &Path, name: &str) -> Option<String> {
    run_git_mode(runlog::Mode::Never, "读取远程地址", bin, Some(root), &["remote", "get-url", name])
        .ok()
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 这个仓库配置了哪些远程（用于「另有 N 个远程」提示与回退查找）
pub fn remote_names(bin: &str, root: &Path) -> Vec<String> {
    run_git_mode(runlog::Mode::Never, "列出远程", bin, Some(root), &["remote"])
        .map(|o| o.stdout.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect())
        .unwrap_or_default()
}

fn valid_remote(url: &str) -> bool {
    let u = url.trim();
    if u.is_empty() || u.starts_with('-') || u.contains(['"', '\n', '\r']) {
        return false;
    }
    // 传输后端白名单：git 的 ext::/fd:: 等传输助手会在本地执行任意命令，
    // 新手被诱导粘贴一条「仓库地址」就是 paste-to-RCE（安全审查 G-P4）。
    let low = u.to_ascii_lowercase();
    if low.starts_with("ext:") || low.starts_with("fd:") {
        return false;
    }
    if let Some((scheme, _)) = low.split_once("://") {
        // 只放行常规托管协议；scheme 本身也要长得像协议，防止 "-x://" 之类绕过
        matches!(scheme, "https" | "http" | "ssh" | "git" | "file")
            && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    } else {
        // scp 语法（git@host:path）或本地路径（用于克隆本机仓库）
        low.starts_with("git@") || u.starts_with(['.', '/', '\\']) || {
            let p = Path::new(u);
            p.is_absolute() || p.is_dir()
        }
    }
}

/// 发起网络操作前校验仓库里配置的远程地址。
/// 只校验用户输入是不够的：`.git/config` 会随文件夹一起流动，
/// 打开别人给的仓库点推送时，git 会执行其中的 ext:: 传输助手（paste-to-RCE 旁路）。
pub fn ensure_remote_safe(bin: &str, root: &Path) -> Result<(), GitError> {
    // 校验**所有**远程：只看默认那个的话，多远程仓库里藏一个 ext:: 就能绕过
    let mut names = remote_names(bin, root);
    if names.is_empty() {
        return Ok(());
    }
    // origin 优先检查，报错信息更贴近用户实际在推的那个
    names.sort_by_key(|n| if n == "origin" { 0 } else { 1 });
    for name in names {
        if let Some(url) = remote_get(bin, root, &name) {
            if !valid_remote(&url) {
                return Err(GitError::new(
                    format!("远程 {name} 的地址不安全，已阻止执行"),
                    "它使用了本地命令调用（ext:: 等）或非法协议。请点「修改」换成一个正常的 https:// 或 git@ 地址",
                ));
            }
        }
    }
    Ok(())
}

/// 关联或修改远程地址（origin）
pub fn set_remote(bin: &str, root: &Path, url: &str) -> Result<(), GitError> {
    let u = url.trim();
    if !valid_remote(u) {
        return Err(GitError::new(
            "远程地址不合法",
            "请粘贴完整地址，例如 https://github.com/用户名/项目.git 或 git@github.com:用户名/项目.git",
        ));
    }
    // 已经有远程（可能叫 upstream）就改它，不要额外造一个 origin：
    // 否则一个仓库会同时挂 origin 与 upstream 两个地址，推送目标变得不可预测。
    if let Some(name) = default_remote(bin, root) {
        run_git("修改远程地址", bin, Some(root), &["remote", "set-url", &name, u])?;
        return Ok(());
    }
    run_git("关联远程仓库", bin, Some(root), &["remote", "add", "origin", u])?;
    Ok(())
}

/// 解除远程关联（按实际使用的远程名，不写死 origin）。
/// 返回 (被解除的远程名, 还剩几个远程)：多远程仓库要让用户知道"只是解除了这一个"。
pub fn remove_remote(bin: &str, root: &Path) -> Result<(String, usize), GitError> {
    let Some(name) = default_remote(bin, root) else {
        return Err(GitError::new("这个仓库本来就没有远程地址", "不用解除关联"));
    };
    run_git("解除远程关联", bin, Some(root), &["remote", "remove", &name])?;
    Ok((name, remote_names(bin, root).len()))
}

/// 用当前保存的凭据实测一次远程访问（只读，不改动任何东西）
pub fn verify_login(bin: &str, root: &Path, url: &str) -> Result<usize, GitError> {
    ensure_remote_safe(bin, root)?;
    if !valid_remote(url) {
        return Err(GitError::new(
            "这个远程地址不合法，没法测试",
            "请点右侧「修改」换成 https:// 或 git@ 开头的地址",
        ));
    }
    let o = run_net("验证登录", bin, root, &["ls-remote", "--heads", url])?;
    Ok(o.stdout.lines().filter(|l| !l.trim().is_empty()).count())
}

/// 远程地址里内嵌的用户名（`https://user@host/...`）。有则 git 优先用它认证，
/// 与凭据文件里存的账号不一致时，会出现"明明保存了登录信息却说没权限"。
pub fn remote_user(url: &str) -> Option<String> {
    let u = url.trim();
    let (_, rest) = u.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (userinfo, _) = authority.rsplit_once('@')?;
    let user = userinfo.split(':').next()?.trim();
    if user.is_empty() {
        None
    } else {
        Some(user.to_string())
    }
}

/// 从远程地址里解析主机（含端口，展示给用户，跟「协议/端口对不上」的提示呼应）。
/// http(s) 地址取 authority（去 user:pass@，保留 host:port，兼容 IPv6 括号写法）；
/// SSH 的 scp 语法 `git@github.com:me/proj.git` 里冒号是仓库分隔符，取冒号前。
pub fn remote_host(url: &str) -> Option<String> {
    let u = url.trim();
    if let Some((_, rest)) = u.split_once("://") {
        let mut host = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some(idx) = host.rfind('@') {
            host = &host[idx + 1..];
        }
        return Some(host.to_string()).filter(|s| !s.is_empty());
    }
    if let Some((_, rest)) = u.split_once('@') {
        return Some(rest.split([':', '/']).next().unwrap_or(rest).to_string());
    }
    None
}

/// 凭据匹配键：协议 + 主机（含端口），如 `http://git.example.com:3000`。
///
/// git 找凭据时按「协议 + 主机（含端口）」匹配。之前只按主机名存、还硬编码 https，
/// 自建 http://IP:3000 服务永远匹配不上，表现为每次推送都要重新登录。
/// 只认 http/https：SSH 地址没有"账号+令牌"这回事，凭据助手帮不上忙。
pub fn origin_key(url: &str) -> Option<String> {
    let u = url.trim();
    // git 的协议名大小写不敏感；统一小写，避免 HTTPS://… 存成一个匹配不上的 key
    let (raw_proto, rest) = u.split_once("://")?;
    let proto = if raw_proto.eq_ignore_ascii_case("https") {
        "https"
    } else if raw_proto.eq_ignore_ascii_case("http") {
        "http"
    } else {
        return None;
    };
    let mut hostport = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    // 剪贴板里带 user:pass@ 前缀的地址也照常解析
    if let Some(idx) = hostport.rfind('@') {
        hostport = hostport[idx + 1..].to_string();
    }
    if hostport.is_empty() {
        None
    } else {
        Some(format!("{proto}://{hostport}"))
    }
}

// ---------------------------------------------------------------- 凭据

/// 拆出凭据键的 协议 和 主机(含端口)
fn split_key(key: &str) -> Option<(&str, &str)> {
    key.split_once("://").filter(|(_, h)| !h.is_empty())
}

/// 读取当前生效的凭据助手（来自 data/gitconfig，不碰用户配置）
pub fn credential_helper(bin: &str) -> Option<String> {
    run_git_mode(runlog::Mode::Never, "读取凭据设置", bin, None, &["config", "--global", "--get", "credential.helper"])
        .ok()
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub fn set_credential_helper(bin: &str, value: &str) -> Result<(), GitError> {
    run_git("保存凭据设置", bin, None, &["config", "--global", "credential.helper", value])?;
    Ok(())
}

/// 百分号解码（git credential-store 会把 host 里的 `:` 写成 `%3a`）
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 凭据文件里的一行是否属于这个远程（协议 + 主机/端口）。
///
/// 坑：写完 `...@git.example.com:3000` 后，git 推送时会通过 credential helper
/// 做一次 approve，把冒号按 credential 协议编码回 `%3a`。若这里只做字符串包含
/// 比较，推送一次后就会误判「未保存」，用户被迫反复重新输入令牌。
/// 因此统一解码后再比，且保存/清除也用同一判断，避免新旧两行并存（旧令牌残留）。
fn line_matches_key(line: &str, proto: &str, hostport: &str) -> bool {
    let Some((p, h)) = parse_credential_line(line) else { return false };
    p.eq_ignore_ascii_case(proto) && (h.eq_ignore_ascii_case(hostport) || h.starts_with(&format!("{hostport}/")))
}

/// 解析一行凭据，返回 (协议, 解码后的 host:端口)。
/// `has_credential_for`（判定）与 `credential_keys`（列表展示）都走这里，
/// 避免两套实现各自演化后出现「列表说已登录、面板说未保存」的矛盾。
fn parse_credential_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (proto, rest) = line.split_once("://")?;
    let idx = rest.rfind('@')?;
    let hostport = percent_decode(&rest[idx + 1..]);
    if hostport.is_empty() {
        return None;
    }
    Some((proto.to_ascii_lowercase(), hostport))
}

/// 凭据文件里是否已保存该远程的登录信息（按 协议+主机+端口 匹配）
pub fn has_credential_for(key: &str) -> bool {
    let Some((proto, hostport)) = split_key(key) else { return false };
    std::fs::read_to_string(paths::credentials_path())
        .map(|s| s.lines().any(|l| line_matches_key(l, proto, hostport)))
        .unwrap_or(false)
}

/// 已保存凭据的全部键（`协议://主机:端口`），供仓库列表一次性读取。
///
/// 为什么不用 `has_credential_for` 逐个查：列表要一次画十几个仓库，逐个查会反复读
/// 同一个文件。这里读一次返回全集，界面只做内存包含判断。
/// 与 `has_credential_for` 的判定必须一致，有测试锁住（见 `cred_keys_agree_with_has`）。
pub fn credential_keys() -> Vec<String> {
    let Ok(s) = std::fs::read_to_string(paths::credentials_path()) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for line in s.lines() {
        let Some((proto, hostport)) = parse_credential_line(line) else { continue };
        // 带路径限定的行（`...@host/path`）按主机维度归并，与 line_matches_key 一致
        let hostport = hostport.split('/').next().unwrap_or("").to_ascii_lowercase();
        if hostport.is_empty() {
            continue;
        }
        let key = format!("{proto}://{hostport}");
        if !out.iter().any(|k| k == &key) {
            out.push(key);
        }
    }
    out
}

/// 这台主机上保存的用户名（仅用于提示「这份登录信息是几个仓库共用的」）。
/// token 是 base64/百分号编码后的，绝不能原样返回给界面。
pub fn credential_user_for(key: &str) -> Option<String> {
    let (proto, hostport) = split_key(key)?;
    let s = std::fs::read_to_string(paths::credentials_path()).ok()?;
    for line in s.lines() {
        if !line_matches_key(line, proto, hostport) {
            continue;
        }
        let rest = line.trim().split_once("://")?.1;
        let idx = rest.rfind('@')?;
        let userinfo = &rest[..idx];
        // 必须含冒号：整段编码过的令牌（不带用户名）不能被当成账号显示出来
        let (user, _) = userinfo.split_once(':')?;
        let user = percent_decode(user);
        if !user.is_empty() {
            return Some(user);
        }
    }
    None
}

/// 写入「用户名 + 令牌」凭据，并把助手切到 store --file（文件在 data/ 下）
///
/// key 必须是 `协议://主机:端口`（见 origin_key）；行格式与 git credential-store 一致，
/// 例如 `http://user:token@git.example.com:3000`，git 才能按远程地址精确匹配。
pub fn save_credential(bin: &str, key: &str, user: &str, token: &str) -> Result<(), GitError> {
    let (u, t) = (user.trim(), token.trim());
    if u.is_empty() || t.is_empty() {
        return Err(GitError::new(
            "用户名和令牌都要填",
            "令牌在 GitHub/Gitee 的「个人访问令牌」页面生成",
        ));
    }
    let Some((proto, hostport)) = split_key(key) else {
        return Err(GitError::new(
            "这个地址不支持账号+令牌登录",
            "SSH 地址（git@…）请给本机配置公钥，或把远程地址换成 https:// 开头",
        ));
    };
    let path = paths::credentials_path();
    let _ = std::fs::create_dir_all(paths::data_dir());
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !l.trim().is_empty() && !line_matches_key(l, proto, hostport))
        .map(|s| s.to_string())
        .collect();
    lines.push(format!("{proto}://{}:{}@{}", encode(u), encode(t), hostport));
    // 原子写（tmp+rename）：进程被强杀/断电不会留下半行令牌。
    // tmp 以 0600 创建，避免"先按 0644 写明文再 chmod"的可见窗口（复审 L-N4/G-S5）。
    let tmp = path.with_extension("credentials.tmp");
    write_private(&tmp, &(lines.join("\n") + "\n"))
        .and_then(|_| std::fs::rename(&tmp, &path))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            GitError::new("凭据写不进去", format!("检查 data 目录权限：{e}"))
        })?;
    #[cfg(unix)]
    {
        // data/credentials 里是明文令牌，Linux/macOS 上收紧到仅本人可读写
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    // Windows 侧不做 ACL 收敛：实测 icacls 的账户名解析在本机不可靠，
    // 且 /inheritance:r 在 grant 未生效时会把文件锁死（用户读不到自己的令牌，
    // 直接破坏推送）。宁可不做，也不要做出「文件在但读不了」的坏状态；
    // 缓解措施：凭据目录不要放在共享盘/U 盘，见 README 的安全说明。
    let helper = format!(
        "store --file=\"{}\"",
        path.to_string_lossy().replace('\\', "/")
    );
    // git 解析 credential.helper 时会按空格分词；路径含空格（如 D:\My Tools\）
    // 必须加引号，否则会变成 "store --file=D:/My" 而凭据永远读不到。
    set_credential_helper(bin, &helper)?;
    Ok(())
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 以"仅本人可读写"的权限创建文件（Unix 0600）。
/// 先创建再写入，避免明文在 0644 窗口期被同机其它用户读到（复审 G-S5）。
fn write_private(path: &Path, body: &str) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(body.as_bytes())
    }
    #[cfg(not(unix))]
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        f.write_all(body.as_bytes())
    }
}

pub fn clear_credential(bin: &str, key: &str) -> Result<(), GitError> {
    let path = paths::credentials_path();
    if let Some((proto, hostport)) = split_key(key) {
        let mut empty = true;
        if let Ok(old) = std::fs::read_to_string(&path) {
            let kept: Vec<String> = old
                .lines()
                .filter(|l| !l.trim().is_empty() && !line_matches_key(l, proto, hostport))
                .map(|s| s.to_string())
                .collect();
            empty = kept.is_empty();
            // 原子写；失败必须让用户知道——否则会出现「提示已清除，但磁盘上令牌还在」（复审 L-N4）
            let tmp = path.with_extension("credentials.tmp");
            let body = if empty { String::new() } else { kept.join("\n") + "\n" };
            write_private(&tmp, &body)
                .and_then(|_| std::fs::rename(&tmp, &path))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    GitError::new(
                        "清除登录信息失败",
                        format!("凭据文件被占用或没有写权限（{e}）。关闭其它 Git 工具后重试"),
                    )
                })?;
        }
        // 只有文件里再没有任何远程的凭据时才卸掉 helper；
        // 否则「清除 A 的登录」会连带让 B 也读不到凭据（多远程场景）。
        if empty {
            let _ = run_git("清除凭据设置", bin, None, &["config", "--global", "--unset-all", "credential.helper"]);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 操作

pub fn stage_selected(bin: &str, root: &Path, paths_: &[String], has_commits: bool) -> Result<(), GitError> {
    if has_commits {
        let _ = run_git("重置暂存区", bin, Some(root), &["reset", "--quiet"]);
    } else {
        let _ = run_git("重置暂存区", bin, Some(root), &["rm", "--cached", "-r", "--quiet", "--ignore-unmatch", "."]);
    }
    if paths_.is_empty() {
        return Ok(());
    }
    let mut args: Vec<&str> = vec!["add", "--all", "--"];
    args.extend(paths_.iter().map(|s| s.as_str()));
    run_git(&format!("暂存 {} 个文件", paths_.len()), bin, Some(root), &args)?;
    Ok(())
}

pub fn commit(bin: &str, root: &Path, message: &str) -> Result<String, GitError> {
    let o = run_git("提交", bin, Some(root), &["commit", "-m", message])?;
    Ok(o.stdout)
}

pub fn discard(bin: &str, root: &Path, path: &str, untracked: bool) -> Result<(), GitError> {
    if untracked {
        run_git("删除未跟踪文件", bin, Some(root), &["clean", "-f", "-d", "--", path])?;
    } else if run_git("放弃改动", bin, Some(root), &["restore", "--staged", "--worktree", "--", path]).is_err() {
        run_git("放弃改动", bin, Some(root), &["checkout", "--", path])?;
    }
    Ok(())
}

fn valid_branch(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.starts_with('/')
        && !name.ends_with('/')
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains([' ', '~', '^', ':', '?', '*', '[', '\\'])
        && name != "@"
        && !name.contains("//")
        && !name.contains("@{")
}

pub fn checkout(bin: &str, root: &Path, branch: &str) -> Result<(), GitError> {
    if !valid_branch(branch) {
        return Err(GitError::new("分支名不合法", "分支名不能包含空格、~ ^ : ? * [ 等字符，也不能以 - 开头"));
    }
    if run_git(&format!("切换到 {branch}"), bin, Some(root), &["switch", "--", branch]).is_err() {
        run_git(&format!("切换到 {branch}"), bin, Some(root), &["checkout", "--", branch])?;
    }
    Ok(())
}

pub fn create_branch(bin: &str, root: &Path, name: &str) -> Result<(), GitError> {
    if !valid_branch(name) {
        return Err(GitError::new(
            "分支名不合法",
            "分支名不能为空、以 - 开头，也不能包含空格、~ ^ : ? * [ 等字符",
        ));
    }
    if run_git(&format!("新建分支 {name}"), bin, Some(root), &["switch", "-c", name]).is_err() {
        run_git(&format!("新建分支 {name}"), bin, Some(root), &["checkout", "-b", name])?;
    }
    Ok(())
}

pub fn pull(bin: &str, root: &Path) -> Result<String, GitError> {
    ensure_remote_safe(bin, root)?;
    let o = run_net("拉取", bin, root, &["pull", "--no-edit", "--no-rebase"])?;
    Ok(format!("{}\n{}", o.stdout, o.stderr))
}

/// 返回 stdout+stderr 合并文本：push 的进度与 "up-to-date" 判断都在这两股输出里
pub fn push(bin: &str, root: &Path, branch: &str, has_upstream: bool) -> Result<String, GitError> {
    ensure_remote_safe(bin, root)?;
    let o = if has_upstream {
        run_net("推送", bin, root, &["push"])?
    } else {
        // 远程名不能写死 origin：从别人仓库 fork 出来、或自己改过远程名的仓库只有 upstream，
        // 写死 origin 会报 "origin does not appear to be a git repository"，
        // 而这正是「不同仓库对应不同远程」要解决的情况。
        let Some(remote) = default_remote(bin, root) else {
            return Err(GitError::new(
                "这个仓库还没有关联远程地址",
                "点右侧「未关联远程仓库」填一下地址（https:// 或 git@ 开头），再点推送",
            ));
        };
        run_net("推送（建立关联）", bin, root, &["push", "-u", &remote, branch])?
    };
    Ok(format!("{}\n{}", o.stdout, o.stderr))
}

/// 默认远程名：origin 优先；没有 origin 用第一个（与 remote_url 的回退规则一致）；
/// 一个远程都没有则返回 None。
pub fn default_remote(bin: &str, root: &Path) -> Option<String> {
    let names = remote_names(bin, root);
    if names.iter().any(|n| n == "origin") {
        return Some("origin".to_string());
    }
    names.into_iter().next()
}

/// 把 HEAD / 分支名 / 短哈希等 rev 解析成完整哈希（CLI 用）；失败返回 None。
pub fn rev_parse(bin: &str, root: &Path, rev: &str) -> Option<String> {
    if rev.is_empty() || rev.starts_with('-') {
        return None;
    }
    run_git_mode(runlog::Mode::Never, "解析提交引用", bin, Some(root), &["rev-parse", "--verify", rev])
        .ok()
        .map(|o| o.stdout.trim().to_string())
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn show(bin: &str, root: &Path, hash: &str) -> String {
    if hash.is_empty() || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    // 提交内容/文件差异可能包含源码、密钥等敏感信息，只在界面里显示，不写运行记录
    run_git_mode(
        runlog::Mode::Never,
        "查看提交内容",
        bin,
        Some(root),
        &["-c", "core.quotepath=false", "show", "--format=", "--no-color", "--patch", hash],
    )
    .map(|o| truncate(o.stdout, COMMIT_PATCH_LIMIT))
    .unwrap_or_default()
}

pub fn diff_file(bin: &str, root: &Path, path: &str, untracked: bool) -> String {
    if untracked {
        let p = root.join(path);
        return match std::fs::read(&p) {
            Ok(bytes) => {
                if bytes.contains(&0) || bytes.len() > 2_000_000 {
                    "（新文件：二进制或内容过大，无法预览）".to_string()
                } else {
                    format!("新文件，内容如下：\n\n{}", truncate(String::from_utf8_lossy(&bytes).into_owned(), PREVIEW_LIMIT))
                }
            }
            Err(e) => format!("无法读取文件：{}", e),
        };
    }
    let out = run_git_mode(
        runlog::Mode::Never,
        "查看文件改动",
        bin,
        Some(root),
        &["-c", "core.quotepath=false", "diff", "--no-color", "--", path],
    )
    .map(|o| o.stdout)
    .unwrap_or_default();
    if out.trim().is_empty() {
        run_git_mode(
            runlog::Mode::Never,
            "查看文件改动（暂存区）",
            bin,
            Some(root),
            &["-c", "core.quotepath=false", "diff", "--cached", "--no-color", "--", path],
        )
        .map(|o| o.stdout)
        .unwrap_or_default()
    } else {
        truncate(out, PREVIEW_LIMIT)
    }
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut cut = max;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n\n…（内容太长，已省略）");
    }
    s
}

/// 克隆，逐行回调进度。结束后补一条运行记录。
pub fn clone_repo(bin: &str, url: &str, dest: &Path, on_line: &mut dyn FnMut(String)) -> Result<(), GitError> {
    // 与 set_remote 同一套传输后端白名单，拦截 ext::/fd:: 等 paste-to-RCE（G-P4）
    if !valid_remote(url) {
        return Err(GitError::new(
            "仓库地址不合法",
            "请粘贴完整的 https://、git@ 开头的地址，或本机文件夹路径",
        ));
    }
    // 走统一执行器：克隆同样要受 600s 超时 + 进程树清理保护，
    // 否则遇到「地址写错但不报错」的服务器会永远卡在读 stderr 上。
    // 代价是不再逐帧显示百分比，改为开始/结束时给状态文字（对话框本身有转圈）。
    on_line("正在克隆仓库，网络慢时可能要等一会儿…".into());
    let dest_s = dest.to_string_lossy().into_owned();
    let args = ["clone", "--progress", "--", url, dest_s.as_str()];
    let dir = dest.parent().unwrap_or_else(|| Path::new("."));
    let started = std::time::Instant::now();
    let out = runlog::run_mode_timeout(
        runlog::Mode::Always,
        "克隆",
        bin,
        Some(dir),
        &args,
        &paths::git_env(),
        std::time::Duration::from_secs(NET_TIMEOUT_SECS),
    )
    .map_err(spawn_failed)?;
    let raw = if out.stderr.trim().is_empty() { &out.stdout } else { &out.stderr };
    if !out.ok {
        let lines: Vec<&str> = raw.lines().collect();
        for l in lines.iter().rev().take(3).rev() {
            let s = l.trim();
            if !s.is_empty() {
                on_line(s.to_string());
            }
        }
        let mut e = GitError::new(
            "克隆没有成功",
            "点「运行记录」看 git 的完整输出：常见原因是地址不对、网络不通或需要登录",
        );
        e.raw = raw.clone();
        e.log_id = out.id;
        return Err(e);
    }
    on_line(format!("克隆完成（{} 秒）", started.elapsed().as_secs()));
    Ok(())
}

/// 用系统文件管理器打开目录
pub fn open_folder(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
}

/// 用默认浏览器打开网址
/// 用系统默认浏览器打开链接。
/// 只应传入常量 URL：走 explorer 而非 `cmd /c start`，避免 cmd 元字符注入面
/// （安全审查 G-P7；Rust 对 cmd.exe 的参数转义并不完备）。
pub fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("explorer").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
}

// ---------------------------------------------------------------- 便携 git 自动获取

/// 资源名白名单：只接受官方形状，防止 API/镜像被控时把文件写到 data/ 之外
/// （安全审查 G-G2：name 会被 join 进路径并拼进下载 URL）
/// 用字符白名单实现：字母数字与 - . _ 之外一律拒绝，天然排除 / \ : 引号 换行
/// 仅 Windows 走 PortableGit 自动下载，其他平台只在单测里用到，避免 dead_code 噪声
#[cfg_attr(not(windows), allow(dead_code))]
fn valid_asset_name(name: &str) -> bool {
    name.starts_with("PortableGit-")
        && name.ends_with("64-bit.7z.exe")
        && name.len() <= 80
        && !name.contains("..")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

/// GitHub release 里的 PortableGit 资源：名字 + 可选 sha256（digest 字段）
#[cfg_attr(not(windows), allow(dead_code))]
struct PortableAsset {
    name: String,
    digest: Option<String>,
}

/// 解析 releases/latest 的 JSON（拆成纯函数便于单测，审查 K-P3）
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_release_body(body: &str) -> Option<PortableAsset> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(body) {
        if let Some(arr) = v.get("assets").and_then(|a| a.as_array()) {
            for a in arr {
                let Some(name) = a.get("name").and_then(|n| n.as_str()) else { continue };
                if valid_asset_name(name) {
                    let digest = a
                        .get("digest")
                        .and_then(|d| d.as_str())
                        .and_then(|d| d.strip_prefix("sha256:"))
                        .map(|d| d.to_ascii_lowercase());
                    return Some(PortableAsset { name: name.to_string(), digest });
                }
            }
        }
    }
    // 兜底：接口结构变化时退回字符串截取（无 digest，后续跳过校验）
    let i = body.find("PortableGit-")?;
    let tail = &body[i..];
    let end = tail.find("64-bit.7z.exe")?;
    let name = &tail[..end + "64-bit.7z.exe".len()];
    if !valid_asset_name(name) {
        return None;
    }
    Some(PortableAsset { name: name.to_string(), digest: None })
}

#[cfg(target_os = "windows")]
fn latest_portable_name() -> Result<PortableAsset, GitError> {
    let tmp = paths::data_dir().join("portable-latest.json");
    let _ = std::fs::create_dir_all(paths::data_dir());
    let url = "https://api.github.com/repos/git-for-windows/git/releases/latest";
    let env = paths::git_env();
    let out = runlog::run_mode(
        runlog::Mode::Always,
        "查询便携 Git 版本",
        "curl.exe",
        None,
        // -f：HTTP 4xx/5xx 直接失败（GitHub 未认证限流 60 次/小时会返回 403 JSON，
        //    以前会被当成正常响应，用户只看到「没找到下载地址」而不知是限流）
        &["-fsSL", "--max-time", "30", "-o", &tmp.to_string_lossy(), url],
        &env,
    )
    .map_err(|e| GitError::new("无法联网查询便携 Git", format!("系统没有可用的 curl.exe：{e}")))?;
    if !out.ok {
        return Err(GitError {
            friendly: "查询便携 Git 版本失败".into(),
            hint: "可能是网络不通或被 GitHub 限流（未登录每小时 60 次），稍后重试；也可手动下载 PortableGit 解压到程序目录的 git 文件夹".into(),
            raw: out.stderr.clone(),
            log_id: out.id,
        });
    }
    let body = std::fs::read_to_string(&tmp).unwrap_or_default();
    let _ = std::fs::remove_file(&tmp);
    parse_release_body(&body)
        .ok_or_else(|| GitError::new("没有找到 PortableGit 下载地址", "可以手动下载 PortableGit 自解压包"))
}

/// 哈希计算的三态结果：区分「算不出」与「不一致」，避免把工具缺失误报成遭到篡改
#[cfg(windows)]
enum HashOutcome {
    Ok(String),
    ToolMissing,
    Failed(String),
}

/// 计算文件 SHA256（Windows 自带 certutil，零新依赖）
#[cfg(windows)]
fn file_sha256(path: &Path) -> HashOutcome {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let out = match Command::new("certutil")
        .arg("-hashfile")
        .arg(path)
        .arg("SHA256")
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        Ok(o) => o,
        Err(_) => return HashOutcome::ToolMissing,
    };
    if !out.status.success() {
        return HashOutcome::Failed(format!("certutil 退出码 {:?}", out.status.code()));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    match text
        .lines()
        .map(|l| l.trim().replace(' ', ""))
        .find(|l| l.len() == 64 && l.chars().all(|c| c.is_ascii_hexdigit()))
    {
        Some(h) => HashOutcome::Ok(h.to_ascii_lowercase()),
        None => HashOutcome::Failed("certutil 输出里没有 SHA256".into()),
    }
}

/// 下载官方 PortableGit 并解压到 <exe目录>/git，全程记录到运行日志。
#[cfg(target_os = "windows")]
pub fn fetch_portable_git() -> Result<PathBuf, GitError> {
    let git_dir = paths::exe_dir().join("git");
    if git_dir.join("cmd").join("git.exe").is_file() {
        return Ok(git_dir);
    }
    let asset = latest_portable_name()?;
    let name = asset.name;
    let url = format!("https://mirror.nju.edu.cn/github-release/git-for-windows/git/LatestRelease/{name}");
    let dest = paths::data_dir().join(&name);
    let _ = std::fs::create_dir_all(paths::data_dir());
    let env = paths::git_env();

    let out = runlog::run_mode(
        runlog::Mode::Always,
        "下载便携 Git（约 60MB）",
        "curl.exe",
        None,
        &["-fL", "--max-time", "900", "-o", &dest.to_string_lossy(), &url],
        &env,
    )
    .map_err(|e| GitError::new("无法启动下载", format!("系统没有可用的 curl.exe：{e}")))?;
    if !out.ok {
        return Err(GitError {
            friendly: "下载便携 Git 失败".into(),
            hint: "检查网络后重试；也可以手动下载 PortableGit 解压到程序目录的 git 文件夹".into(),
            raw: out.stderr.clone(),
            log_id: out.id,
        });
    }

    // 完整性校验（安全审查 G-B1）：必须校验通过才允许执行下载物。
    // 没有 digest 就 fail-closed —— 镜像被投毒时，直接运行下载的 exe 等于任意代码执行。
    let Some(expected) = asset.digest.clone() else {
        let _ = std::fs::remove_file(&dest);
        return Err(GitError {
            friendly: "无法校验下载文件，已停止自动安装".into(),
            hint: "官方接口这次没有提供文件哈希。请到 https://git-scm.com/download/win 手动下载 PortableGit，解压后把 git 文件夹放到 GitLite.exe 旁边".into(),
            raw: String::new(),
            log_id: 0,
        });
    };
    #[cfg(windows)]
    {
        match file_sha256(&dest) {
            HashOutcome::Ok(actual) if actual == expected => {}
            HashOutcome::Ok(actual) => {
                let _ = std::fs::remove_file(&dest);
                return Err(GitError {
                    friendly: "下载文件校验失败，已删除".into(),
                    hint: format!(
                        "镜像站文件与官方 SHA256 不一致（期望 {expected}，实际 {actual}）。可能是镜像同步中或遭到篡改，请稍后重试或手动从官网下载"
                    ),
                    raw: String::new(),
                    log_id: 0,
                });
            }
            HashOutcome::ToolMissing => {
                let _ = std::fs::remove_file(&dest);
                return Err(GitError {
                    friendly: "系统缺少 certutil，无法校验下载文件".into(),
                    hint: "为安全起见已停止自动安装。请手动从 https://git-scm.com/download/win 下载 PortableGit 并解压到 git 文件夹".into(),
                    raw: String::new(),
                    log_id: 0,
                });
            }
            HashOutcome::Failed(why) => {
                let _ = std::fs::remove_file(&dest);
                return Err(GitError {
                    friendly: "校验下载文件时出错".into(),
                    hint: format!("{why}。请手动从官网下载 PortableGit 解压到 git 文件夹"),
                    raw: String::new(),
                    log_id: 0,
                });
            }
        }
    }

    let _ = std::fs::create_dir_all(&git_dir);
    let out = runlog::run_mode(
        runlog::Mode::Always,
        "解压便携 Git",
        &dest.to_string_lossy(),
        None,
        &[&format!("-o{}", git_dir.to_string_lossy()), "-y"],
        &env,
    )
    .map_err(|e| GitError::new("无法解压便携 Git", format!("{e}")))?;
    let _ = std::fs::remove_file(&dest);
    if !out.ok || !git_dir.join("cmd").join("git.exe").is_file() {
        return Err(GitError {
            friendly: "解压便携 Git 失败".into(),
            hint: "可手动运行下载的 PortableGit 自解压包，把内容解压到程序目录的 git 文件夹".into(),
            raw: out.stderr.clone(),
            log_id: out.id,
        });
    }
    Ok(git_dir)
}

/// 是否已设置 user.name / user.email（读的是程序自己的 data/gitconfig）
pub fn identity(bin: &str) -> (String, String) {
    let name = run_git_mode(runlog::Mode::Never, "读取提交身份", bin, None, &["config", "--global", "user.name"])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    let mail = run_git_mode(runlog::Mode::Never, "读取提交身份", bin, None, &["config", "--global", "user.email"])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    (name, mail)
}

pub fn set_identity(bin: &str, name: &str, mail: &str) -> Result<(), GitError> {
    if !name.is_empty() {
        run_git("保存提交身份", bin, None, &["config", "--global", "user.name", name])?;
    }
    if !mail.is_empty() {
        run_git("保存提交身份", bin, None, &["config", "--global", "user.email", mail])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_from_https() {
        assert_eq!(remote_host("https://github.com/me/proj.git").as_deref(), Some("github.com"));
        // 端口要保留：登录框里告诉用户「要登录的主机」得和凭据匹配的粒度一致
        assert_eq!(remote_host("http://git.example.com:3000/git/proj.git").as_deref(), Some("git.example.com:3000"));
        assert_eq!(remote_host("https://user:tok@example.com/a/b.git").as_deref(), Some("example.com"));
    }

    /// 凭据键必须带协议和端口——这是 v2.0.1「每次推送都要重新登录」的根因
    #[test]
    fn origin_key_keeps_protocol_and_port() {
        assert_eq!(origin_key("http://git.example.com:3000/git/proj.git").as_deref(), Some("http://git.example.com:3000"));
        assert_eq!(origin_key("https://github.com/me/proj.git").as_deref(), Some("https://github.com"));
        assert_eq!(origin_key("https://github.com/me/proj.git/").as_deref(), Some("https://github.com"));
        // 剪贴板里带账号前缀的地址
        assert_eq!(origin_key("http://user:pass@git.example.com:3000/git/x.git").as_deref(), Some("http://git.example.com:3000"));
        // SSH 地址没有账号+令牌这回事
        assert_eq!(origin_key("git@github.com:me/proj.git"), None);
        assert_eq!(origin_key("ssh://git@host/x"), None);
        assert_eq!(origin_key(""), None);
        assert_eq!(origin_key("http://"), None);
    }

    /// 协议大小写、主机大小写、IPv6、端口都不能生成两个不同的 key
    #[test]
    fn origin_key_normalizes_case_and_keeps_ipv6() {
        assert_eq!(origin_key("HTTPS://GitHub.com/x"), Some("https://github.com".into()));
        assert_eq!(origin_key("Http://User@git.example.com:3000/x"), Some("http://git.example.com:3000".into()));
        assert_eq!(origin_key("http://[2001:DB8::1]:3000/x"), Some("http://[2001:db8::1]:3000".into()));
        assert_eq!(
            origin_key("https://GitHub.com/a"),
            origin_key("https://github.com/b"),
            "同主机不同写法必须同 key，否则凭据永远匹配不上"
        );
        assert_eq!(origin_key("ftp://host/x"), None);
        assert_eq!(origin_key("file:///tmp"), None);
    }

    /// 界面展示用：保留端口（和「协议/端口对不上」的提示呼应），SSH 的冒号是仓库分隔符
    #[test]
    fn remote_host_keeps_port() {
        assert_eq!(remote_host("http://git.example.com:3000/x").as_deref(), Some("git.example.com:3000"));
        assert_eq!(remote_host("https://user:tok@GitHub.com/a").as_deref(), Some("GitHub.com"));
        assert_eq!(remote_host("http://[2001:db8::1]:3000/r").as_deref(), Some("[2001:db8::1]:3000"));
        assert_eq!(remote_host("git@github.com:me/proj.git").as_deref(), Some("github.com"));
        assert_eq!(remote_host("not a url"), None);
    }

    /// 仓库列表用 credential_keys() 一次性读全部键，而「已保存？」判定用 has_credential_for()。
    /// 两个实现如果对不上，就会出现「列表说已登录、右侧面板说未保存」的自相矛盾。
    #[test]
    fn cred_keys_agree_with_has_credential_for() {
        let data = std::env::temp_dir().join("gitlite-test-credkeys");
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let _dg = crate::paths::DataDirGuard::new(&data);
        let body = [
            "http://git:tok@git.example.com:3000",
            // git 推送后会回写成百分号编码的形式
            "https://me:ghp_x@github%2ecom",
            // 带路径限定的行也要按主机归并（与 line_matches_key 一致）
            "https://me:y@gitlab.com/group/repo.git",
        ]
        .join("\n");
        std::fs::write(crate::paths::credentials_path(), body).unwrap();

        let keys = credential_keys();
        for url in [
            "http://git.example.com:3000/git/flclash",
            "https://github.com/me/proj.git",
            "https://gitlab.com/group/repo.git",
        ] {
            let k = origin_key(url).expect("http(s) 地址应有 key");
            assert!(has_credential_for(&k), "{k} 应判为已保存");
            assert!(keys.iter().any(|x| x == &k), "{k} 应出现在 credential_keys 里");
        }
        // 没保存过的主机两边都要说没有
        let other = origin_key("https://gitee.com/a/b.git").unwrap();
        assert!(!has_credential_for(&other));
        assert!(!keys.iter().any(|x| x == &other));

        // 用户名要能取到（界面用来显示「账号 xxx」），且不能把令牌带出来
        assert_eq!(credential_user_for("http://git.example.com:3000").as_deref(), Some("git"));
        assert_eq!(credential_user_for(&other), None);
    }

    /// 存进去的凭据行必须按 协议://用户:令牌@主机:端口 组织，git 才能精确匹配
    #[test]
    fn credential_line_format_matches_key() {        let key = origin_key("http://git.example.com:3000/git/flclash").unwrap();
        let (proto, hostport) = split_key(&key).unwrap();
        let line = format!("{proto}://{}:{}@{}", encode("git"), encode("testtoken0"), hostport);
        assert_eq!(line, "http://git:testtoken0@git.example.com:3000");
        // git 按这个 hostport 找凭据；旧实现丢端口导致永远匹配不上
        assert!(line.contains(&format!("@{hostport}")));
        assert!(line.starts_with(proto));
        // has_credential_for 的匹配逻辑与行格式一致
        assert!(has_credential_for_checked_by(&line, &key));
    }

    /// has_credential_for 的匹配核心，直接复用生产实现，避免测试与线上逻辑分叉
    fn has_credential_for_checked_by(line: &str, key: &str) -> bool {
        match split_key(key) {
            Some((proto, hostport)) => line_matches_key(line, proto, hostport),
            None => false,
        }
    }

    /// git 推送时会把写好的 `...@host:3000` 回写成 `...@host%3a3000`，
    /// 不能因为这一下就认为用户没保存过令牌（用户报障的根因之一）
    #[test]
    fn credential_matches_git_rewritten_encoded_line() {
        let key = origin_key("http://git.example.com:3000/git/flclash").unwrap();
        let (proto, hostport) = split_key(&key).unwrap();
        let plain = format!("{proto}://{}:{}@{}", encode("git"), encode("tok:en@42"), hostport);
        let encoded = format!("{proto}://{}:{}@git.example.com%3a3000", encode("git"), encode("tok:en@42"));
        assert!(has_credential_for_checked_by(&plain, &key));
        assert!(has_credential_for_checked_by(&encoded, &key), "百分号编码的端口也要认");
        // 别的主机/端口不能被误判成已保存
        assert!(!has_credential_for_checked_by("https://git:tok@github.com", &key));
        assert!(!has_credential_for_checked_by("http://git:tok@git.example.com:3001", &key));
        // 带路径限定的行也认
        assert!(has_credential_for_checked_by(
            "http://git:tok@git.example.com%3a3000/git/flclash",
            &key
        ));
        // 解码工具本身
        assert_eq!(percent_decode("git.example.com%3A3000"), "git.example.com:3000");
        assert_eq!(percent_decode("%5b%3a%3a1%5d%3a3000"), "[::1]:3000");
    }

    #[test]
    fn host_from_ssh() {
        assert_eq!(remote_host("git@github.com:me/proj.git").as_deref(), Some("github.com"));
        assert_eq!(remote_host("ssh://git@example.com:222/me/proj.git").as_deref(), Some("example.com:222"));
        assert_eq!(remote_host("not a url"), None);
    }

    #[test]
    fn branch_names() {
        assert!(valid_branch("main"));
        assert!(valid_branch("feature/login"));
        assert!(!valid_branch("-x"));
        assert!(!valid_branch("a b"));
        assert!(!valid_branch("a..b"));
        assert!(!valid_branch("a~b"));
        assert!(!valid_branch("a:b"));
        assert!(!valid_branch("a?b"));
        assert!(!valid_branch("a[b"));
        assert!(!valid_branch("@"));
        assert!(!valid_branch("a//b"));
        assert!(!valid_branch("a@{b"));
    }

    #[test]
    fn remote_url_validation() {
        assert!(valid_remote("https://github.com/me/p.git"));
        assert!(valid_remote("git@github.com:me/p.git"));
        assert!(valid_remote("ssh://git@host:222/me/p.git"));
        assert!(valid_remote("D:/repos/p"));
        assert!(!valid_remote(""));
        assert!(!valid_remote("--upload-pack=evil"));
        // ext::/fd:: 传输助手会在本地执行任意命令，必须拒绝（G-P4）
        assert!(!valid_remote("ext::sh -c calc"));
        assert!(!valid_remote("EXT::sh -c calc"), "协议大小写变体也要拦");
        assert!(!valid_remote("fd::/dev/stdin"));
        assert!(!valid_remote("-x://evil"));
    }

    /// 资源名形态白名单：恶意 name 必须被拒（安全审查 G-G2）
    #[test]
    fn asset_name_shape() {
        assert!(valid_asset_name("PortableGit-2.56.1-64-bit.7z.exe"));
        // 路径穿越形态（含分隔符/上跳）一律拒绝
        assert!(!valid_asset_name("PortableGit-../../x-64-bit.7z.exe"));
        assert!(!valid_asset_name(r"PortableGit-..\..\x-64-bit.7z.exe"));
        assert!(!valid_asset_name("PortableGit-2.0/x-64-bit.7z.exe"));
        assert!(!valid_asset_name("PortableGit-2.0-64-bit.7z.exe\""));
        assert!(!valid_asset_name("PortableGit-2.0-64-bit.7z.exe\n"));
        assert!(!valid_asset_name("MinGit-2.0-64-bit.7z.exe"));
        assert!(!valid_asset_name(&format!("PortableGit-{}-64-bit.7z.exe", "9".repeat(80))));
    }

    /// 便携 Git 下载地址解析：锁死 GitHub API 契约与限流场景（K-P3）
    #[test]
    fn parse_release_assets() {
        // 正常响应：带 digest，必须取到 sha256
        let ok_body = r#"{"tag_name":"v2.56.1","assets":[
            {"name":"PortableGit-2.56.1-64-bit.7z.exe","digest":"sha256:ABC123"},
            {"name":"MinGit-2.56.1-64-bit.zip","digest":"sha256:def"}
        ]}"#;
        let a = parse_release_body(ok_body).expect("应解析出 PortableGit");
        assert_eq!(a.name, "PortableGit-2.56.1-64-bit.7z.exe");
        assert_eq!(a.digest.as_deref(), Some("abc123"), "digest 必须小写归一");

        // 结构变化：assets 缺失 → 退回字符串截取兜底（无 digest）
        let fallback = r#"{"tag_name":"x","body":"see PortableGit-9.9.9-64-bit.7z.exe in notes"}"#;
        let b = parse_release_body(fallback).expect("兜底应仍能取到地址");
        assert_eq!(b.name, "PortableGit-9.9.9-64-bit.7z.exe");
        assert!(b.digest.is_none());

        // 限流响应（403 JSON）：没有 PortableGit 资源 → None，由调用方报「查询失败」
        let rate_limited = r#"{"message":"API rate limit exceeded","documentation_url":"https://docs.github.com"}"#;
        assert!(parse_release_body(rate_limited).is_none());
        assert!(parse_release_body("").is_none());
    }

    /// translate() 的文案契约快照：git 输出文案一旦改动，这里必须同步更新，
    /// 而不是静默落进兜底「操作没有完成」（集成审查 K-P1 / 保障审查 W-P6）
    #[test]
    fn translate_snapshot() {
        let cases = [
            ("fatal: not a git repository (or any of the parent directories): .git", "这个文件夹还不是 Git 仓库"),
            ("fatal: could not read Username for 'http://h': terminal prompts disabled", "远程仓库要登录才能推送"),
            ("fatal: Authentication failed for 'https://h/x.git/'", "远程仓库要登录才能推送"),
            ("The requested URL returned error: 401", "远程仓库要登录才能推送"),
            ("fatal: unable to access 'http://h/': The requested URL returned error: 403", "服务器拒绝了这次操作（权限不足）"),
            ("! [remote rejected] main -> main (pre-receive hook declined)", "服务器拒绝了这次操作（权限不足）"),
            ("git@github.com: Permission denied (publickey).", "SSH 公钥没有配置"),
            ("error: Your local changes to the following files would be overwritten by merge:", "本地有未提交的修改，会和远程冲突"),
            ("CONFLICT (content): Merge conflict in a.txt", "有文件冲突，需要手动处理"),
            ("fatal: The current branch main has no upstream branch.", "当前分支还没关联远程分支"),
            ("nothing to commit, working tree clean", "没有需要提交的更改"),
            ("fatal: unable to auto-detect email address (got 'x')", "还没设置提交者姓名和邮箱"),
            ("fatal: refusing to merge unrelated histories", "两个仓库的历史记录没有关联"),
            ("fatal: Unable to create '.../.git/index.lock': File exists", "另一个 Git 程序正在操作这个仓库"),
            ("remote: Repository not found.", "远程仓库不存在，或没有访问权限"),
            ("Already up to date.", "已经是最新的"),
        ];
        for (raw, want) in cases {
            assert_eq!(translate(raw).friendly, want, "原文：{raw}");
        }
        // 断网类错误必须给出「检查网络」的可执行提示，而不是兜底文案（验收审查 B-P1）
        for raw in [
            "fatal: unable to access 'http://h/': Could not resolve host: h",
            "fatal: unable to access 'http://h/': Failed to connect to h port 3000: Connection refused",
            "error: RPC failed; curl 56 GnuTLS recv error",
            "fatal: the remote end hung up unexpectedly",
            "ssh: connect to host h port 22: Network is unreachable",
        ] {
            let e = translate(raw);
            assert_eq!(e.friendly, "连不上远程仓库", "原文：{raw}");
            assert!(e.hint.contains("检查网络"), "断网提示要含「检查网络」：{}", e.hint);
        }
        // 混合形态：传输层前缀 + HTTP 状态码（真实 push 输出的常见形状，复审 K2-P1）
        let mixed_403 = "error: RPC failed; HTTP 403 curl 22 The requested URL returned error: 403";
        assert_eq!(translate(mixed_403).friendly, "服务器拒绝了这次操作（权限不足）");
        let mixed_401 = "error: RPC failed; HTTP 401 curl 22 The requested URL returned error: 401";
        assert_eq!(translate(mixed_401).friendly, "远程仓库要登录才能推送");
        // 代理拦截（复审 K2-P2）
        assert_eq!(
            translate("Received HTTP code 403 from proxy after CONNECT").friendly,
            "代理或网关拦截了连接"
        );
        // Windows 最常见的重置类（复审 B-A）
        for raw in [
            "fatal: unable to access 'http://h/': OpenSSL SSL_read: Connection was reset, errno 10054",
            "fatal: The remote end hung up unexpectedly",
            "fatal: unable to access 'https://h/': schannel: failed to receive handshake",
            "error: RPC failed; curl 56 Recv failure: Connection was reset",
        ] {
            assert_eq!(translate(raw).friendly, "连不上远程仓库", "原文：{raw}");
        }
        // 未知错误落兜底，不 panic
        assert_eq!(translate("something totally unknown").friendly, "操作没有完成");
    }

    /// 分支/领先落后解析：四态 + 游离态 + 中文截断边界
    #[test]
    fn branch_status_parsing() {
        let mut s = Snapshot::default();
        parse_branch("main...origin/main [ahead 1, behind 2]", &mut s);
        assert_eq!(s.branch, "main");
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!((s.ahead, s.behind), (1, 2));

        let mut s = Snapshot::default();
        parse_branch("No commits yet on main", &mut s);
        assert_eq!(s.branch, "main");
        assert!(!s.detached);

        let mut s = Snapshot::default();
        parse_branch("HEAD (no branch)", &mut s);
        assert!(s.detached);
        assert_eq!(s.branch, "游离状态");

        let mut s = Snapshot::default();
        parse_branch("main...origin/main [gone]", &mut s);
        assert_eq!(s.branch, "main");
        assert_eq!(s.upstream, None, "gone 表示上游被删，不能再显示 origin/main");

        let mut s = Snapshot::default();
        parse_branch("feature/x", &mut s);
        assert_eq!(s.branch, "feature/x");
        assert_eq!(s.upstream, None);
    }

    /// 截断不能切在多字节字符中间（中文 diff 常见）
    #[test]
    fn truncate_respects_char_boundary() {
        let long = format!("{}尾", "中".repeat(40));
        let out = truncate(long.clone(), 21); // 21 不是 '中' 的字符边界
        assert!(out.starts_with('中'));
        assert!(out.contains("已省略"));
        assert!(out.len() < long.len());
        // 未超限时原样返回
        assert_eq!(truncate("短".to_string(), 100), "短");
    }

    /// 「GitLite 写的凭据文件 ↔ git credential 协议」显式契约（集成审查 K-P2）。
    /// 不联网：只验证真实 git 能按协议读回我们写的行。
    ///
    /// 为什么必须显式 ignore 而不是"找不到 git 就 return"：后者会让这条测试在默认套件里
    /// 一行断言都不执行却计为 passed（复审 S-A 实证：target/debug/deps 下找不到 git → 空跑绿）。
    /// 数据目录**故意带空格**：helper 的 `store --file="..."` 引号只有空格路径才真正被考验。
    #[test]
    #[ignore = "需要真实 git：设置 GITLITE_GIT（或把便携 git 放在 exe 旁），用 cargo test -- --ignored 单独触发"]
    fn credential_roundtrip_via_real_git() {
        let git = crate::paths::find_bundled_git()
            .or_else(crate::paths::find_system_git)
            .expect("需要真实 git：设置 GITLITE_GIT 后重试（本测试不接受静默跳过）");
        let bin = git.to_string_lossy().into_owned();
        let data = std::env::temp_dir().join(format!("gitlite cred test {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        // RAII：取全局锁 + Drop 时恢复环境变量并删目录，panic 也不会泄漏
        let _dg = crate::paths::DataDirGuard::new(&data);
        crate::paths::ensure_data_dir().expect("建测试数据目录");

        // 令牌里带 @ : 空格：验证编码 → git 解码 的往返完整性
        let key = "http://git.example.com:3000";
        save_credential(&bin, key, "u", "p@ss:w ord").expect("保存凭据");

        let spawn = std::process::Command::new(&bin)
            .args(["-c", "credential.interactive=never", "credential", "fill"])
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", data.join("gitconfig"))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let text = match spawn {
            Ok(mut ch) => {
                {
                    use std::io::Write;
                    if let Some(si) = ch.stdin.as_mut() {
                        let _ = si.write_all(b"protocol=http\nhost=git.example.com:3000\n\n");
                    }
                }
                drop(ch.stdin.take());
                ch.wait_with_output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default()
            }
            Err(e) => panic!("git credential fill 无法启动：{e}"),
        };

        // helper 值必须带双引号，否则含空格的数据目录会被 git 按空格分词
        let helper = credential_helper(&bin).unwrap_or_default();
        assert!(
            helper.contains("--file=\"") && helper.trim_end().ends_with('"'),
            "helper 必须用引号包住路径（含空格目录才能工作），实际：{helper}"
        );
        assert!(text.contains("username=u"), "git 应读回用户名，实际：{text}");
        assert!(
            text.contains("password=p@ss:w ord"),
            "git 应读回原样令牌（编码往返不能有损），实际：{text}"
        );
    }

    #[test]
    fn encode_credential() {
        assert_eq!(encode("user@example.com"), "user%40example.com");
        assert_eq!(encode("abc-123_X"), "abc-123_X");
    }

    // ------------------------------------------------------------------
    // 端到端用户旅程：建仓库 → 关联远程 → 保存凭据 → 验证登录 → 提交 → 推送
    // 用真实 Gitea（http + 端口，正是 v2.0.1 翻车的场景）。
    // 设置 GITLITE_E2E_TOKEN 后才运行；默认跳过。
    // ------------------------------------------------------------------

    /// 不 panic 的版本：Drop 守卫里也能安全调用（复审 S-F/G-S3）
    fn try_e2e_curl(method: &str, path: &str, token: &str, body: Option<&str>) -> Option<String> {
        let api = std::env::var("GITLITE_E2E_API").unwrap_or_else(|_| "http://git.example.com:3000/api/v1".into());
        let mut c = std::process::Command::new("curl");
        c.args([
            "-s", "-m", "30", "-X", method, &format!("{api}{path}"),
            "-H", &format!("Authorization: token {token}"),
        ]);
        if let Some(b) = body {
            c.args(["-H", "Content-Type: application/json", "-d", b]);
        }
        let out = c.output().ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn e2e_curl(method: &str, path: &str, token: &str, body: Option<&str>) -> String {
        try_e2e_curl(method, path, token, body).unwrap_or_default()
    }

    /// e2e 的清理守卫：无论断言在哪一步 panic，都删远程仓库、临时仓库目录与测试数据目录。
    /// （审查 S-P2/G-P1：原先只在最后一行 DELETE，断言失败就永久泄漏远程仓库与令牌）
    struct E2eCleanup {
        dir: PathBuf,
        data: PathBuf,
        owner: String,
        repo: String,
        token: String,
    }

    impl Drop for E2eCleanup {
        /// Drop 里绝不能 panic：断言失败时若这里再 panic 就是 double panic → abort，
        /// 远程仓库、临时目录、含令牌的数据目录全都不会被清理（复审 S-F/G-S3）。
        /// 因此只用不 panic 的 try_e2e_curl，并避免任何 expect/unwrap。
        fn drop(&mut self) {
            let path = format!("/repos/{}/{}", self.owner, self.repo);
            if try_e2e_curl("DELETE", &path, &self.token, None).is_none() {
                eprintln!(
                    "[e2e] 删除远程仓库失败（curl 不可用或网络异常），请手动清理 {}/{}",
                    self.owner, self.repo
                );
            } else if let Some(left) = try_e2e_curl("GET", &path, &self.token, None) {
                if left.contains("\"name\"") {
                    eprintln!("[e2e] 远程测试仓库仍在，请手动清理 {}/{}", self.owner, self.repo);
                }
            }
            // Windows 上刚退出的 git 句柄可能短暂占用目录，重试一次
            if std::fs::remove_dir_all(&self.dir).is_err() {
                std::thread::sleep(std::time::Duration::from_millis(150));
                let _ = std::fs::remove_dir_all(&self.dir);
            }
            // 数据目录（含测试凭据）由 DataDirGuard 负责清理，这里再兜一次底
            let _ = std::fs::remove_dir_all(&self.data);
        }
    }

    #[test]
    #[ignore = "真实网络端到端：需 GITLITE_E2E_TOKEN（可选 GITLITE_E2E_BASE/GITLITE_GIT），用 cargo test -- --ignored 单独触发"]
    fn e2e_user_push_journey() {
        let Ok(token) = std::env::var("GITLITE_E2E_TOKEN") else {
            eprintln!("跳过 e2e：未设置 GITLITE_E2E_TOKEN");
            return;
        };
        let owner = std::env::var("GITLITE_E2E_OWNER").unwrap_or_else(|_| "git".into());
        let user = std::env::var("GITLITE_E2E_USER").unwrap_or_else(|_| "git".into());
        let base = std::env::var("GITLITE_E2E_BASE").unwrap_or_else(|_| "http://git.example.com:3000".into());
        let Some(git) = crate::paths::find_bundled_git() else {
            eprintln!("跳过 e2e：找不到 git（设置 GITLITE_GIT，或把便携 git 放在 exe 旁边）");
            return;
        };
        let bin = git.to_string_lossy().into_owned();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let repo_name = format!("push-e2e-{stamp}");
        let dir = std::env::temp_dir().join(format!("gitlite-e2e-{stamp}"));
        // 数据目录重定向到临时目录：凭据/日志不再落进构建目录（G-P1）
        let data = std::env::temp_dir().join(format!("gitlite-e2e-data-{stamp}"));
        // 与凭据测试共用同一把锁 + RAII 恢复（复审 S-G/K-P4/G-S4）
        let _dg = crate::paths::DataDirGuard::new(&data);
        let _guard = E2eCleanup {
            dir: dir.clone(),
            data: data.clone(),
            owner: owner.clone(),
            repo: repo_name.clone(),
            token: token.clone(),
        };
        let _ = std::fs::create_dir_all(&data);
        crate::paths::ensure_data_dir().expect("建测试数据目录");

        // ① 用户在网页上「新建仓库」（空仓库，不初始化 README）。Gitea 的建仓库路由是 /user/repos
        e2e_curl(
            "POST",
            "/user/repos",
            &token,
            Some(&format!(r#"{{"name":"{repo_name}","private":false,"auto_init":false}}"#)),
        );
        // 若建仓库失败（如重复），此处会查到已有仓库，不阻塞
        let probe = e2e_curl("GET", &format!("/repos/{owner}/{repo_name}"), &token, None);
        assert!(
            probe.contains(&format!("\"name\":\"{repo_name}\"")),
            "远程仓库应已创建：{}",
            probe.chars().take(200).collect::<String>()
        );

        // ② 本地「新建一个仓库」
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        init_repo(&bin, &dir).expect("git init");

        // ③ 设置身份（对应「设置」窗口）
        set_identity(&bin, "e2e测试", "e2e@example.com").expect("set identity");

        // ④ 关联远程（对应「关联远程仓库」对话框，注意 http + 端口）
        let url = format!("{base}/{owner}/{repo_name}.git");
        set_remote(&bin, &dir, &url).expect("set remote");
        let saved_url = remote_url(&bin, &dir).expect("remote url");
        let key = origin_key(&saved_url).expect("凭据键");

        // ⑤ 保存凭据（对应「登录」对话框）——修复点：协议+端口必须保留
        save_credential(&bin, &key, &user, &token).expect("save credential");
        assert!(has_credential_for(&key), "凭据应已保存并能按 协议://主机:端口 匹配");

        // ⑥ 「先测一下能不能连上」：空仓库应验证通过且分支数为 0
        let branches = verify_login(&bin, &dir, "origin").expect("验证登录应成功");
        assert_eq!(branches, 0, "新建远程仓库应为空");

        // ⑦ 改文件 → 勾选 → 提交
        std::fs::write(dir.join("README.md"), "# 推送端到端测试\n第一次提交。\n").unwrap();
        let snap = snapshot(&bin, &dir, false).expect("snapshot");
        let files: Vec<String> = snap.files.iter().map(|f| f.path.clone()).collect();
        assert!(!files.is_empty());
        stage_selected(&bin, &dir, &files, snap.has_commits).expect("stage");
        commit(&bin, &dir, "端到端：第一条提交").expect("commit");

        // ⑧ 第一次推送（建立关联）
        let branch = snapshot(&bin, &dir, false).expect("snapshot").branch;
        let out = push(&bin, &dir, &branch, false).expect("首次推送应成功");
        assert!(
            !out.to_lowercase().contains("up-to-date") && !out.to_lowercase().contains("up to date"),
            "首次推送不可能是 up-to-date：{out}"
        );

        // ⑨ 远端确认提交到达（部分 Gitea 分支接口刚推完会有短暂时延，重试几次）
        let mut br = String::new();
        for _ in 0..6 {
            br = e2e_curl("GET", &format!("/repos/{owner}/{repo_name}/branches"), &token, None);
            if br.contains(&branch) && br.contains("\"commit\"") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        assert!(br.contains(&branch) && br.contains("\"commit\""), "远端应出现分支 {branch}：{br}");
        // git 推送会把凭据行回写成百分号编码形式，状态不能被误判成「未保存」
        assert!(has_credential_for(&key), "推送后仍应识别为已保存登录信息");

        // ⑩ 第二次推送（无新提交）→ 应用文案「远端已是最新的」
        let out2 = push(&bin, &dir, &branch, true).expect("二次推送应成功");
        let low = out2.to_lowercase();
        assert!(low.contains("up-to-date") || low.contains("up to date"), "应提示远端已最新：{out2}");

        // 清理由 E2eCleanup 守卫负责（断言失败也会执行）
        println!("e2e 全程通过：{url}");
    }
}
