//! 命令行接口：让 agent / 脚本不靠图形识别就能操控 GitLite 的同一套 git 核心。
//! 用法见 docs/AGENT-CLI.md。所有子命令复用 src/git.rs（与界面同一条执行器、同一份运行记录），
//! 因此 CLI 做的每一步在 GUI「运行记录」里同样可见（无黑箱）。
//!
//! 输出默认人类可读；加 `--json` 输出结构化 JSON，便于 agent 解析。
//! 退出码：0 成功，1 失败，2 用法错误。

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{git, paths};

/// release 是 windows 子系统（无控制台）。CLI 模式下附着到父进程控制台，
/// 使 `gitlite.exe status` 在终端里能看到输出；被管道捕获时 std 句柄本就继承，同样可用。
#[cfg(windows)]
fn attach_console() {
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}
#[cfg(not(windows))]
fn attach_console() {}

pub fn is_cli(args: &[String]) -> bool {
    matches!(
        args.get(1).map(|s| s.as_str()),
        Some("status" | "log" | "diff" | "show" | "commit" | "push" | "pull" | "clone" | "branches" | "remote" | "identity" | "help" | "--help" | "--version")
    )
}

struct Opts {
    repo: Option<PathBuf>,
    json: bool,
    message: Option<String>,
    files: Option<Vec<String>>,
    all: bool,
    n: usize,
    file: Option<String>,
    commit: Option<String>,
    set: Option<String>,
    name: Option<String>,
    mail: Option<String>,
    positional: Vec<String>,
}

fn parse(args: &[String]) -> Opts {
    let mut o = Opts { repo: None, json: false, message: None, files: None, all: false, n: 50, file: None, commit: None, set: None, name: None, mail: None, positional: Vec::new() };
    let mut i = 2;
    while i < args.len() {
        let a = args[i].as_str();
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            args.get(*i).cloned()
        };
        match a {
            "--json" => o.json = true,
            "--all" => o.all = true,
            "--repo" => o.repo = next(&mut i).map(PathBuf::from),
            "-m" | "--message" => o.message = next(&mut i),
            "--files" => o.files = next(&mut i).map(|s| s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()),
            "-n" | "--limit" => o.n = next(&mut i).and_then(|s| s.parse().ok()).unwrap_or(50),
            "--file" => o.file = next(&mut i),
            "--commit" => o.commit = next(&mut i),
            "--set" => o.set = next(&mut i),
            "--name" => o.name = next(&mut i),
            "--mail" => o.mail = next(&mut i),
            _ => o.positional.push(a.to_string()),
        }
        i += 1;
    }
    o
}

/// CLI 面向自动化：优先系统 git（其凭据管理器可在无界面时静默取凭据），
/// 没有系统 git 再回退便携 git。与界面共用同一套 git.rs 执行器/运行记录。
fn git_bin() -> Option<String> {
    paths::find_system_git()
        .or_else(paths::find_bundled_git)
        .map(|p| p.to_string_lossy().into_owned())
}

fn resolve_root(o: &Opts) -> Option<PathBuf> {
    if let Some(r) = &o.repo {
        return git::find_repo(r).or_else(|| if r.is_dir() { Some(r.clone()) } else { None });
    }
    // 未指定 --repo：先当前目录，再配置里上次打开的仓库
    if let Ok(cwd) = std::env::current_dir() {
        if let Some(r) = git::find_repo(&cwd) {
            return Some(r);
        }
    }
    let cfg = crate::app::load_config();
    if !cfg.last_repo.trim().is_empty() {
        return git::find_repo(Path::new(&cfg.last_repo));
    }
    None
}

fn emit(o: &Opts, human: String, value: serde_json::Value) {
    if o.json {
        println!("{}", serde_json::to_string_pretty(&value).unwrap_or_default());
    } else {
        println!("{human}");
    }
}

fn fail(o: &Opts, msg: &str) -> i32 {
    if o.json {
        println!("{}", json!({ "ok": false, "error": msg }));
    } else {
        eprintln!("错误：{msg}");
    }
    1
}

pub fn run(args: &[String]) -> i32 {
    attach_console();
    let cmd = args[1].as_str();
    let o = parse(args);

    if cmd == "help" || cmd == "--help" {
        print!("{}", USAGE);
        return 0;
    }
    if cmd == "--version" {
        println!("GitLite {}", crate::app::build_line());
        return 0;
    }

    let Some(bin) = git_bin() else {
        return fail(&o, "找不到 git：请把便携 git 文件夹放在程序旁边，或安装系统 git");
    };

    // clone 不需要已有仓库
    if cmd == "clone" {
        let url = o.positional.first().cloned();
        let dest = o.positional.get(1).cloned();
        let (Some(url), Some(dest)) = (url, dest) else {
            return fail(&o, "用法：gitlite clone <仓库地址> <目标目录>");
        };
        let dest = PathBuf::from(dest);
        let mut lines: Vec<String> = Vec::new();
        match git::clone_repo(&bin, &url, &dest, &mut |l| lines.push(l)) {
            Ok(()) => {
                emit(&o, format!("已克隆到 {}", dest.display()), json!({ "ok": true, "dest": dest.to_string_lossy() }));
                0
            }
            Err(e) => fail(&o, &e.to_string()),
        }
    } else {
        let Some(root) = resolve_root(&o) else {
            return fail(&o, "找不到仓库：用 --repo <路径> 指定，或先 cd 到仓库目录");
        };
        dispatch(&o, cmd, &bin, &root)
    }
}

fn dispatch(o: &Opts, cmd: &str, bin: &str, root: &Path) -> i32 {
    match cmd {
        "status" => match git::snapshot(bin, root, true) {
            Ok(s) => {
                let files: Vec<_> = s.files.iter().map(|f| json!({ "path": f.path, "state": f.state.label() })).collect();
                let mut human = format!("分支 {} · 远程 {}", s.branch, s.remote_url.clone().unwrap_or_else(|| "未关联".into()));
                human.push_str(&format!("\n领先 {} / 落后 {}", s.ahead, s.behind));
                for f in &s.files {
                    human.push_str(&format!("\n  [{}] {}", f.state.label(), f.path));
                }
                if s.files.is_empty() {
                    human.push_str("\n  （工作区干净）");
                }
                emit(o, human, json!({ "ok": true, "branch": s.branch, "upstream": s.upstream, "ahead": s.ahead, "behind": s.behind, "remote_url": s.remote_url, "has_commits": s.has_commits, "files": files }));
                0
            }
            Err(e) => fail(o, &e.to_string()),
        },
        "log" => match git::log(bin, root, o.n) {
            Ok(cs) => {
                let mut human = String::new();
                for c in &cs {
                    let add: usize = c.files.iter().map(|f| f.added).sum();
                    let del: usize = c.files.iter().map(|f| f.deleted).sum();
                    human.push_str(&format!("{} {}  +{} -{} · {} 文件\n", c.short, c.subject, add, del, c.files.len()));
                }
                emit(o, human, json!({ "ok": true, "commits": cs }));
                0
            }
            Err(e) => fail(o, &e.to_string()),
        },
        "diff" | "show" => {
            let text = if let Some(h) = &o.commit {
                let hash = git::rev_parse(bin, root, h).unwrap_or_else(|| h.clone());
                git::show(bin, root, &hash)
            } else if let Some(f) = &o.file {
                let untracked = git::snapshot(bin, root, false).map(|s| s.files.iter().any(|x| &x.path == f && x.state == crate::model::FileState::Untracked)).unwrap_or(false);
                git::diff_file(bin, root, f, untracked)
            } else {
                return fail(o, "用法：gitlite diff --file <路径> 或 gitlite diff --commit <哈希>");
            };
            emit(o, text.clone(), json!({ "ok": true, "diff": text }));
            0
        }
        "commit" => {
            let Some(msg) = o.message.clone() else {
                return fail(o, "用法：gitlite commit -m \"说明\" [--all | --files a,b]");
            };
            let snap = match git::snapshot(bin, root, false) {
                Ok(s) => s,
                Err(e) => return fail(o, &e.to_string()),
            };
            let paths_: Vec<String> = if let Some(f) = &o.files {
                f.clone()
            } else {
                snap.files.iter().map(|f| f.path.clone()).collect()
            };
            if paths_.is_empty() {
                return fail(o, "没有可提交的改动");
            }
            if let Err(e) = git::stage_selected(bin, root, &paths_, snap.has_commits) {
                return fail(o, &e.to_string());
            }
            match git::commit(bin, root, &msg) {
                Ok(out) => {
                    emit(o, out.clone(), json!({ "ok": true, "output": out }));
                    0
                }
                Err(e) => fail(o, &e.to_string()),
            }
        }
        "push" => {
            let snap = match git::snapshot(bin, root, false) {
                Ok(s) => s,
                Err(e) => return fail(o, &e.to_string()),
            };
            match git::push(bin, root, &snap.branch, snap.upstream.is_some()) {
                Ok(out) => {
                    emit(o, out.clone(), json!({ "ok": true, "output": out }));
                    0
                }
                Err(e) => fail(o, &e.to_string()),
            }
        }
        "pull" => match git::pull(bin, root) {
            Ok(out) => {
                emit(o, out.clone(), json!({ "ok": true, "output": out }));
                0
            }
            Err(e) => fail(o, &e.to_string()),
        },
        "branches" => match git::branches(bin, root) {
            Ok(bs) => {
                let human = bs.iter().map(|b| format!("{} {}", if b.current { "*" } else { " " }, b.name)).collect::<Vec<_>>().join("\n");
                emit(o, human, json!({ "ok": true, "branches": bs.iter().map(|b| json!({ "name": b.name, "current": b.current })).collect::<Vec<_>>() }));
                0
            }
            Err(e) => fail(o, &e.to_string()),
        },
        "remote" => {
            if let Some(url) = &o.set {
                return match git::set_remote(bin, root, url) {
                    Ok(()) => {
                        emit(o, format!("已关联远程 {url}"), json!({ "ok": true, "remote": url }));
                        0
                    }
                    Err(e) => fail(o, &e.to_string()),
                };
            }
            let url = git::remote_url(bin, root);
            let names = git::remote_names(bin, root);
            emit(o, url.clone().unwrap_or_else(|| "未关联远程".into()), json!({ "ok": true, "remote_url": url, "remotes": names }));
            0
        }
        "identity" => {
            if let (Some(n), Some(m)) = (&o.name, &o.mail) {
                return match git::set_identity(bin, n, m) {
                    Ok(()) => {
                        emit(o, format!("已设置提交者 {n} <{m}>"), json!({ "ok": true, "name": n, "mail": m }));
                        0
                    }
                    Err(e) => fail(o, &e.to_string()),
                };
            }
            let (n, m) = git::identity(bin);
            emit(o, format!("{n} <{m}>"), json!({ "ok": true, "name": n, "mail": m }));
            0
        }
        _ => fail(o, &format!("未知子命令 {cmd}；用 gitlite help 查看用法")),
    }
}

const USAGE: &str = r#"GitLite 命令行（与图形界面共用同一套 git 核心）

用法：gitlite <子命令> [--repo 路径] [--json] [其它参数]

子命令：
  status                 工作区状态：分支 / 远程 / 领先落后 / 改动文件
  log [-n N]             提交历史（含每条改动文件与增减行数）
  diff --file <路径>      某个未提交文件的差异
  diff --commit <哈希>    某条提交的差异（等同 show）
  commit -m "说明" [--all | --files a,b]   勾选并提交（默认全部改动）
  push                   推送当前分支
  pull                   拉取更新
  clone <地址> <目录>     克隆仓库
  branches               列出分支
  remote [--set <地址>]   查看 / 关联远程
  identity [--name N --mail M]  查看 / 设置提交者
  help / --version       帮助 / 版本

通用：--repo <路径> 指定仓库（默认当前目录或上次打开的仓库）；--json 输出 JSON。
凭据：与界面共用同一份登录信息；首次推送前可在界面「登录」或用 git 凭据管理器配置，CLI 不接收明文令牌参数。
"#;