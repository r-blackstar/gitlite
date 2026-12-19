//! 统一命令执行器：程序里所有 git 调用都必须经过这里，
//! 每次调用都记录「命令行 / 工作目录 / 退出码 / 原始输出 / 耗时」，可导出。

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const MAX_CAPTURE: usize = 100_000; // 单条输出上限，超出截断并注明

#[derive(Clone, Debug)]
pub struct RunEntry {
    pub id: u64,
    pub time: String,
    pub action: String,
    pub command: String,
    pub cwd: String,
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub ms: u128,
}

pub struct RunOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
    pub id: u64,
}

fn store() -> &'static Mutex<Vec<RunEntry>> {
    static S: OnceLock<Mutex<Vec<RunEntry>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(Vec::new()))
}

/// 落盘互斥锁：多个后台线程同时写同一天日志会交错出坏行
fn log_lock() -> &'static Mutex<()> {
    static L: OnceLock<Mutex<()>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(()))
}

/// 单日日志超过 10MB 就滚动成 .old，避免长期使用无限膨胀。
/// rename 失败（.old 被占用）时不能静默吞掉——10MB 上限会失效（审查 L-P7）。
fn rotate_if_huge(f: &Path) -> Result<(), String> {
    const LIMIT: u64 = 10_000_000;
    if let Ok(md) = std::fs::metadata(f) {
        if md.len() > LIMIT {
            let old = f.with_extension("jsonl.old");
            let _ = std::fs::remove_file(&old);
            std::fs::rename(f, old).map_err(|e| {
                format!("[GitLite] 当日日志超过 10MB 但滚动失败（{e}），文件将继续增长")
            })
        } else {
            Ok(())
        }
    } else {
        Ok(())
    }
}

/// 清理超过 30 天的历史日志（安全审查 G-P2：日志含仓库操作痕迹，不应永久保留）
fn prune_old_logs(dir: &Path) {
    const KEEP: std::time::Duration = std::time::Duration::from_secs(30 * 24 * 3600);
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let ok = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .map(|t| t.elapsed().map(|d| d > KEEP).unwrap_or(false));
            if ok == Some(true) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// UTC+8 的 (日期, 时:分:秒, 月)（目标用户在国内；不引第三方时间库）
fn now_parts() -> (String, String, String) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    parts_from_unix(secs)
}

/// 纯函数版：便于对闰年/月末边界做单测（now_parts 只负责取系统时间）。
fn parts_from_unix(unix_secs: u64) -> (String, String, String) {
    let secs = unix_secs + 8 * 3600;
    let hms = format!("{:02}:{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60, secs % 60);
    let days = secs / 86_400;
    // 由 Unix 天数换算 Y-M-D（1970-01-01 起）
    let (mut y, mut d) = (1970i64, days as i64);
    loop {
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let dy = if leap { 366 } else { 365 };
        if d >= dy {
            d -= dy;
            y += 1;
        } else {
            break;
        }
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut m = 0usize;
    while m < 12 && d >= mdays[m] {
        d -= mdays[m];
        m += 1;
    }
    let date = format!("{:04}-{:02}-{:02}", y, m + 1, d + 1);
    (date, hms, format!("{:02}", m + 1))
}

pub fn today() -> String {
    now_parts().0
}

fn quote(s: &str) -> String {
    if s.is_empty() || s.contains(' ') || s.contains('\t') || s.contains('"') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

/// 把 URL 里的 user:token@ 脱敏，避免令牌写进运行记录。
/// 还会掩码 query 参数里的敏感键（token=xxx / access_token=xxx 等）——
/// 有些托管服务支持 ?access_token= 形式的地址，粘贴进远程地址后原样落日志会泄露（审查 G-P5）。
fn redact(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("://") {
        let (head, tail) = rest.split_at(pos + 3);
        out.push_str(head);
        // 在 URL 的 authority 段里找 @（遇到 / 或空白就停止）
        match tail.find(['@', '/', ' ', '\n', '\t']) {
            Some(i) if tail.as_bytes()[i] == b'@' => {
                out.push_str("***@");
                rest = &tail[i + 1..];
            }
            _ => {
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    redact_query_secrets(&out)
}

/// 命中即掩码的键名。要求"词边界"语义，同时覆盖真实服务的命名习惯：
/// refresh_token / private_token / oauth2_token / X-Auth-Token / accessToken 命中；
/// notoken（无分隔符的前缀）不命中（复审 S-E 与 notoken 反例都要成立）。
fn is_secret_key(k: &str) -> bool {
    const SUFFIX: [&str; 6] = ["token", "secret", "password", "passwd", "apikey", "signature"];
    const PREFIX: [&str; 9] = [
        "access", "refresh", "private", "public", "auth", "oauth", "oauth2", "id", "session",
    ];
    let raw = k.trim();
    let compact: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if matches!(
        compact.as_str(),
        "token" | "password" | "passwd" | "secret" | "apikey" | "signature" | "auth"
    ) {
        return true;
    }
    // camelCase / 复合词：accessToken、refreshToken、oauth2Token
    for suf in SUFFIX {
        if let Some(pre) = compact.strip_suffix(suf) {
            if PREFIX.contains(&pre) {
                return true;
            }
        }
    }
    // 连字符/下划线形式：x-auth-token、refresh_token、api-key（最后一段是敏感词即可）
    if raw.contains(['-', '_']) {
        let last = raw.rsplit(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        if SUFFIX.contains(&last.as_str()) || last == "key" {
            return true;
        }
    }
    false
}

fn redact_query_secrets(s: &str) -> String {
    // 必须用 to_ascii_lowercase：to_lowercase 会改变部分字符的字节长度（ẞ U+1E9E → ß），
    // 用 low 的下标去切原串会落到字符中间 → panic；release 是 panic=abort，进程直接退出。
    // 敏感键名本身全是 ASCII，ASCII 折叠语义足够（复审 S-D/G-S1）。
    let low = s.to_ascii_lowercase();
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    // 逐个 '=' 往回读参数名：既能避免 notoken= 误判，也不会漏掉 *_token 系列
    let bytes = low.as_bytes();
    for (eq, _) in low.match_indices('=') {
        let mut start = eq;
        while start > 0 {
            let c = bytes[start - 1];
            if matches!(c, b'?' | b'&' | b';' | b' ' | b'\t' | b'\n' | b'"' | b'\'') {
                break;
            }
            start -= 1;
        }
        if start == eq {
            continue;
        }
        if !is_secret_key(&s[start..eq]) {
            continue;
        }
        let vstart = eq + 1;
        let vend = s[vstart..]
            .find(['&', ';', ' ', '\n', '\t', '"', '\''])
            .map(|j| vstart + j)
            .unwrap_or(s.len());
        if vend > vstart {
            cuts.push((vstart, vend));
        }
    }
    if cuts.is_empty() {
        return s.to_string();
    }
    cuts.sort();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (a, b) in cuts {
        if a < last {
            continue;
        }
        out.push_str(&s[last..a]);
        out.push_str("***");
        last = b;
    }
    out.push_str(&s[last..]);
    out
}

fn truncate(mut s: String) -> String {
    if s.len() > MAX_CAPTURE {
        let mut cut = MAX_CAPTURE;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("\n…（输出过长，已截断）");
    }
    s
}

/// 记录策略：用户操作 Always；后台轮询读 OnFail；必然可能失败的探测 Never
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Always,
    OnFail,
    Never,
}

/// 带捕获与网络超时的执行入口。目前只有 Windows 的便携 git 下载使用
/// （其他平台不下载 PortableGit），因此非 Windows 下会报 dead_code。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn run_mode(
    mode: Mode,
    action: &str,
    program: &str,
    dir: Option<&Path>,
    args: &[&str],
    envs: &[(String, String)],
) -> std::io::Result<RunOutput> {
    run_mode_inner(mode, action, program, dir, args, envs, None)
}

/// 本地 git 操作（status/log/commit/diff…）的统一超时（秒）：
/// 120s 既能兜住网络盘挂死，又不至于把「大仓库 add/commit 真的慢」误杀（复审 L-N1）。
const LOCAL_TIMEOUT_SECS: u64 = 120;

/// 本地 git 操作（status/log/commit/diff…）：统一超时。
/// 仓库若在网络盘/SMB 上且盘符已失效，git status 会永久挂起；没有超时的话
/// 后台线程永不返回 → 界面永久停在「加载中」，除重启无恢复路径（可靠性审查 L-P1）。
pub fn run_mode_local(
    mode: Mode,
    action: &str,
    program: &str,
    dir: Option<&Path>,
    args: &[&str],
    envs: &[(String, String)],
) -> std::io::Result<RunOutput> {
    run_mode_inner(
        mode,
        action,
        program,
        dir,
        args,
        envs,
        Some(std::time::Duration::from_secs(LOCAL_TIMEOUT_SECS)),
    )
}

/// 网络操作专用（推送/拉取/ls-remote）：带超时保护。
/// 远端长时间无响应时杀掉进程并记一条失败，避免界面永远转圈。
pub fn run_mode_timeout(
    mode: Mode,
    action: &str,
    program: &str,
    dir: Option<&Path>,
    args: &[&str],
    envs: &[(String, String)],
    timeout: std::time::Duration,
) -> std::io::Result<RunOutput> {
    run_mode_inner(mode, action, program, dir, args, envs, Some(timeout))
}

/// 超时后杀掉整棵进程树：git 常派生 ssh / 凭据助手等孙进程，
/// 只 kill 主进程的话孙进程仍持有 stdout/stderr 管道写端，读线程永远等不到 EOF。
#[cfg(windows)]
fn kill_tree(pid: u32) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    match Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
    {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("taskkill 退出码 {:?}", s.code())),
        Err(e) => Err(format!("taskkill 无法启动：{e}")),
    }
}

#[cfg(not(windows))]
fn kill_tree(pid: u32) -> Result<(), String> {
    // 先按进程组 TERM（子进程通常同组），再补杀直接子进程
    let group = Command::new("kill")
        .args(["-TERM", &format!("-{pid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = Command::new("pkill")
        .args(["-TERM", "-P", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match group {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("进程组 kill 未命中（孙进程可能残留）".to_string()),
        Err(e) => Err(format!("kill 命令不可用：{e}")),
    }
}

fn run_mode_inner(
    mode: Mode,
    action: &str,
    program: &str,
    dir: Option<&Path>,
    args: &[&str],
    envs: &[(String, String)],
    timeout: Option<std::time::Duration>,
) -> std::io::Result<RunOutput> {
    use std::io::Read;
    let started = Instant::now();
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    if let Some(d) = dir {
        c.current_dir(d);
    }
    c.stdin(Stdio::null());
    for (k, v) in envs {
        c.env(k, v);
    }
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    // Unix：让 git 自成进程组，超时后才能用 `kill -TERM -pgid` 真正杀到它的孙进程
    // （默认与父进程同组，组 kill 会静默落空 → 孙进程占着管道，读线程永久泄漏）
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }

    // output() 的等价实现（spawn + 读到 EOF + 等退出），以便必要时能掐掉进程
    let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let mut cmdline = String::new();
    cmdline.push_str(&quote(program));
    for a in args {
        cmdline.push(' ');
        cmdline.push_str(&quote(a));
    }
    let cmdline = redact(&cmdline);

    let (ok, code, stdout, stderr, ms, spawn_err) = match &mut child {
        Err(e) => (
            false,
            None,
            String::new(),
            format!("无法启动程序：{e}"),
            started.elapsed().as_millis(),
            Some(e.to_string()),
        ),
        Ok(ch) => {
            // 读线程把输出直接写进共享缓冲；主线程随时可以取快照，
            // 不必等 read_to_end 返回（超时时它可能永远不返回）。
            let so_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
            let se_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
            let spawn_reader = |mut s: Box<dyn std::io::Read + Send>, b: Arc<Mutex<Vec<u8>>>| {
                std::thread::spawn(move || {
                    let mut tmp = [0u8; 8192];
                    loop {
                        match s.read(&mut tmp) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => b.lock().unwrap().extend_from_slice(&tmp[..n]),
                        }
                    }
                })
            };
            let so_t = spawn_reader(Box::new(ch.stdout.take().expect("stdout piped")), so_buf.clone());
            let se_t = spawn_reader(Box::new(ch.stderr.take().expect("stderr piped")), se_buf.clone());
            let mut timed_out = false;
            let mut timed_out_notes: Vec<String> = Vec::new();
            let status = loop {
                match ch.try_wait() {
                    Ok(Some(st)) => break Some(st),
                    Ok(None) => {
                        if let Some(t) = timeout {
                            if started.elapsed() >= t {
                                timed_out = true;
                                let pid = ch.id();
                                // 先杀整棵进程树（父进程还活着时 Windows taskkill /T
                                // 枚举子树最可靠），再收掉主进程
                                if let Err(why) = kill_tree(pid) {
                                    timed_out_notes.push(why);
                                }
                                let _ = ch.kill();
                                // 绝不用 wait()：进程若卡在 SMB 的不可中断 IO 上，wait 会永久阻塞，
                                // 正是不变式"超时必返回"要保证的场景（复审 L-N2）
                                let grace = std::time::Instant::now();
                                let mut reaped = false;
                                while grace.elapsed() < std::time::Duration::from_secs(3) {
                                    match ch.try_wait() {
                                        Ok(Some(_)) => {
                                            reaped = true;
                                            break;
                                        }
                                        Ok(None) => {
                                            std::thread::sleep(std::time::Duration::from_millis(50))
                                        }
                                        Err(_) => {
                                            reaped = true;
                                            break;
                                        }
                                    }
                                }
                                if !reaped {
                                    timed_out_notes.push(format!(
                                        "进程 {pid} 在 3 秒内未退出，已放弃回收（不影响继续操作）"
                                    ));
                                }
                                // 强杀会让 git 来不及清 index.lock，此后所有写操作都会报
                                // 「另一个 Git 程序在操作这个仓库」。锁是我们刚杀的进程留下的，直接清掉。
                                if let Some(d) = dir {
                                    let lock = d.join(".git").join("index.lock");
                                    let fresh = std::fs::metadata(&lock)
                                        .ok()
                                        .and_then(|m| m.modified().ok())
                                        .and_then(|t| t.elapsed().ok())
                                        .map(|e| e.as_secs() < 15)
                                        .unwrap_or(false);
                                    if fresh && std::fs::remove_file(&lock).is_ok() {
                                        timed_out_notes
                                            .push("已清理中止留下的 .git/index.lock".into());
                                    }
                                }
                                break None;
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                    Err(e) => return Err(e),
                }
            };
            if timed_out {
                // 关键：绝不能 join 读线程。孙进程若还占着管道写端，join 会把
                // 工作线程（进而整个 UI）永久卡死。detach 后由进程树清理收尾。
                drop(so_t);
                drop(se_t);
            } else {
                let _ = so_t.join();
                let _ = se_t.join();
            }
            let so = so_buf.lock().unwrap().clone();
            let se = se_buf.lock().unwrap().clone();
            let mut err_s = String::from_utf8_lossy(&se).into_owned();
            if timed_out {
                let secs = timeout.map(|t| t.as_secs()).unwrap_or(0);
                if dir.is_some() {
                    err_s.push_str(&format!(
                        "\n[GitLite] 这个操作等 {secs} 秒仍没有结果，已中止。可能是仓库文件特别多、磁盘或网络盘响应慢，或仓库所在的网络盘已断开。"
                    ));
                } else {
                    err_s.push_str(&format!(
                        "\n[GitLite] 等待 {secs} 秒仍没有结果，已中止。可能是远程地址不通或网络太慢。"
                    ));
                }
                for n in &timed_out_notes {
                    err_s.push_str(&format!("\n[GitLite] 善后：{n}"));
                }
            }
            (
                status.as_ref().map(|s| s.success()).unwrap_or(false),
                status.and_then(|s| s.code()),
                String::from_utf8_lossy(&so).into_owned(),
                err_s,
                started.elapsed().as_millis(),
                None,
            )
        }
    };

    let entry = RunEntry {
        id,
        time: now_parts().1,
        action: action.to_string(),
        command: cmdline,
        cwd: redact(&dir.map(|d| d.to_string_lossy().into_owned()).unwrap_or_default()),
        ok,
        code,
        stdout: truncate(redact(&stdout)),
        stderr: truncate(redact(&stderr)),
        ms,
    };

    let keep = match mode {
        Mode::Always => true,
        Mode::OnFail => !entry.ok,
        Mode::Never => false,
    };
    // 落盘：data/logs/YYYY-MM-DD.jsonl（只追加；加锁防多线程交错，超 10MB 滚动）
    if keep {
        if let Ok(v) = serde_json::to_string(&serde_json::json!({
            "time": entry.time,
            "action": entry.action,
            "command": entry.command,
            "cwd": entry.cwd,
            "ok": entry.ok,
            "code": entry.code,
            "ms": entry.ms,
            "stdout": entry.stdout,
            "stderr": entry.stderr,
        })) {
            let _ = std::fs::create_dir_all(crate::paths::logs_dir());
            let logs = crate::paths::logs_dir();
            prune_old_logs(&logs);
            let f = logs.join(format!("{}.jsonl", today()));
            use std::io::Write;
            let _g = log_lock().lock().unwrap();
            if let Err(why) = rotate_if_huge(&f) {
                // 滚动失败要可见：写一条告警行进日志，用户在运行记录里能查到
                if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
                    let _ = writeln!(fh, "{}", serde_json::json!({
                        "time": now_parts().1, "action": "日志滚动", "command": "", "cwd": "",
                        "ok": false, "code": null, "ms": 0,
                        "stdout": "", "stderr": why,
                    }));
                }
            }
            if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                let _ = writeln!(fh, "{v}");
            }
        }

        let mut s = store().lock().unwrap();
        s.push(entry);
        if s.len() > 500 {
            s.remove(0);
        }
    }

    if let Some(why) = spawn_err {
        // 保留底层错误（磁盘满、权限、路径不存在等），别一律报「找不到便携版 git」
        return Err(std::io::Error::other(format!("无法启动 {program}：{why}")));
    }
    Ok(RunOutput {
        ok,
        stdout: truncate(redact(&stdout)),
        stderr: truncate(redact(&stderr)),
        id,
    })
}

/// 界面读取：最新在前
pub fn entries() -> Vec<RunEntry> {
    let mut v = store().lock().unwrap().clone();
    v.reverse();
    v
}

pub fn clear_session() {
    store().lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::{parts_from_unix, redact, truncate, MAX_CAPTURE};

    /// 时间换算过去只能靠"看日志像不像"验证，抽出纯函数后可断言闰年与月末边界
    #[test]
    fn parts_from_unix_handles_leap_years() {
        // 1970-01-01 00:00:00 UTC = 1970-01-01 08:00:00 UTC+8
        assert_eq!(parts_from_unix(0), ("1970-01-01".to_string(), "08:00:00".to_string(), "01".to_string()));
        // 2024-02-28 15:59:59 UTC → 2024-02-28 23:59:59 UTC+8
        assert_eq!(parts_from_unix(1_709_135_999).0, "2024-02-28");
        // 加 1 秒跨入闰日 2024-02-29
        assert_eq!(parts_from_unix(1_709_136_000).0, "2024-02-29");
        // 加 1 天跨入 2024-03-01（若把 2 月当 28 天，这里会错成 02-29）
        assert_eq!(parts_from_unix(1_709_136_000 + 86_400).0, "2024-03-01");
        // 非闰年 2023-02-28 加 1 天 → 03-01
        assert_eq!(parts_from_unix(1_677_542_400).0, "2023-02-28");
        assert_eq!(parts_from_unix(1_677_542_400 + 86_400).0, "2023-03-01");
    }

    /// 日志文件名只用到日期，必须是纯日期（无冒号等 Windows 非法字符）
    #[test]
    fn date_part_is_filesystem_safe() {
        let (date, _, _) = parts_from_unix(1_709_136_000);
        assert!(date.is_ascii());
        assert!(!date.contains(':') && !date.contains('/') && !date.contains('\\'));
        assert_eq!(date.len(), 10);
    }

    #[test]
    fn redacts_credentials_in_urls() {
        assert_eq!(redact("https://user:tok@github.com/a/b.git"), "https://***@github.com/a/b.git");
        assert_eq!(redact("https://github.com/a/b.git"), "https://github.com/a/b.git");
        assert_eq!(redact("fatal: https://u:p@host/x failed"), "fatal: https://***@host/x failed");
        assert_eq!(redact("no url here"), "no url here");
    }

    /// query 参数里的令牌也要掩码（G-P5 场景A）
    #[test]
    fn redacts_query_secrets() {
        assert_eq!(
            redact("https://host/repo.git?access_token=abc123&x=1"),
            "https://host/repo.git?access_token=***&x=1"
        );
        assert_eq!(redact("url https://h/p?token=T-42 tail"), "url https://h/p?token=*** tail");
        assert_eq!(
            redact("https://h/p?Password=hunter2&next=/x"),
            "https://h/p?Password=***&next=/x",
            "键名大小写不敏感"
        );
        assert_eq!(redact("notoken=here but normal text"), "notoken=here but normal text",
            "非敏感键不掩码");
        assert_eq!(redact("https://h/p?token="), "https://h/p?token=", "空值原样");
    }

    /// 变长小写字符不能让偏移错位（复审 S-D/G-S1）：ẞ(3B→2B) / İ(2B→3B) 都是真实触发点
    #[test]
    fn redact_survives_non_ascii_offset_shift() {
        assert_eq!(redact("ẞ?token=abc"), "ẞ?token=***");
        assert_eq!(redact("İ?token=abc"), "İ?token=***");
        assert_eq!(redact("中文?token=abc"), "中文?token=***");
        // K (U+212A, 开尔文符号) 也会小写成单字节 k
        assert_eq!(redact("K?token=abc"), "K?token=***");
    }

    /// 敏感键名要覆盖真实服务的命名习惯（复审 S-E/G-S2），同时不误杀 notoken
    #[test]
    fn redact_covers_real_world_token_keys() {
        assert_eq!(redact("https://h/p?private_token=abc&x=1"), "https://h/p?private_token=***&x=1");
        assert_eq!(redact("https://h/p?refresh_token=abc"), "https://h/p?refresh_token=***");
        assert_eq!(redact("https://h/p?X-Auth-Token=abc"), "https://h/p?X-Auth-Token=***");
        assert_eq!(redact("https://h/p?accessToken=abc"), "https://h/p?accessToken=***");
        assert_eq!(redact("token=abc"), "token=***");
        assert_eq!(redact("https://h/p?token=a&password=b"), "https://h/p?token=***&password=***");
        // 反例：无分隔符的前缀不应被当成 token
        assert_eq!(redact("notoken=here"), "notoken=here");
        assert_eq!(redact("tokenizer=x"), "tokenizer=x");
    }

    /// 截断边界安全：先 redact 后 truncate，半截凭据不会落日志（G-P5 场景B）
    #[test]
    fn redact_runs_before_truncate() {
        let long = format!("https://user:tok@host/{}", "x".repeat(150_000));
        let s = truncate(redact(&long));
        assert!(!s.contains(":tok@"), "截断后不得残留 user:tok@ 片段");
        assert!(s.contains("***@"));
        assert!(s.len() <= MAX_CAPTURE + 40, "超长输出必须被截断");
    }

    /// 超时后即使子进程还占着管道，也必须在几秒内返回，不能把 UI 卡死
    #[test]
    fn timeout_never_blocks_the_caller() {
        #[cfg(windows)]
        let (program, args): (&str, &[&str]) = ("cmd", &["/C", "ping -n 20 127.0.0.1 >nul"]);
        #[cfg(not(windows))]
        let (program, args): (&str, &[&str]) = ("sh", &["-c", "sleep 20"]);

        let started = std::time::Instant::now();
        let r = super::run_mode_timeout(
            super::Mode::Never,
            "超时自测",
            program,
            None,
            args,
            &[],
            std::time::Duration::from_millis(300),
        )
        .expect("超时也应返回结构体");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "超时不能卡在 join 上"
        );
        assert!(!r.ok);
        assert!(r.stderr.contains("已中止"), "应给出超时说明：{}", r.stderr);
    }
}
