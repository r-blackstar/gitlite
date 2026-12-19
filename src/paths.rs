//! 便携路径解析：一切以可执行文件所在目录为根，不碰系统配置。

use std::path::PathBuf;

/// 程序所在目录（整个文件夹可拷贝、可放 U 盘）
pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// 便携数据目录：<exe目录>/data
/// 测试可用 GITLITE_DATA_DIR 重定向，避免把凭据/日志写进构建目录（安全审查 G-P1）
pub fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("GITLITE_DATA_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    exe_dir().join("data")
}

pub fn ensure_data_dir() -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::create_dir_all(logs_dir())?;
    // git_env() 是纯函数（每次 git 调用都会构造环境变量），
    // 「确保 gitconfig 存在」这种有副作用的初始化放在这里一次做完。
    let g = gitconfig_path();
    if !g.exists() {
        std::fs::write(&g, "")?;
    }
    Ok(())
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// 程序专用 git 全局配置（GIT_CONFIG_GLOBAL 指向它，绝不写用户 ~/.gitconfig）
pub fn gitconfig_path() -> PathBuf {
    data_dir().join("gitconfig")
}

/// 凭据文件（仅在使用「令牌登录」时写入）
pub fn credentials_path() -> PathBuf {
    data_dir().join("credentials")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// 便携 git 候选路径。只认程序自带，绝不静默回退系统 PATH。
pub fn bundled_git_candidates() -> Vec<PathBuf> {
    bundled_git_candidates_for(&exe_dir())
}

/// 基于给定目录的候选顺序（拆出来便于测试优先级语义）
pub fn bundled_git_candidates_for(d: &std::path::Path) -> Vec<PathBuf> {
    vec![
        d.join("git").join("cmd").join("git.exe"),
        d.join("git").join("bin").join("git.exe"),
        d.join("git").join("mingw64").join("bin").join("git.exe"),
        // Linux 打包形态（可选）
        d.join("git").join("bin").join("git"),
    ]
}

/// 找到的便携 git；支持环境变量 GITLITE_GIT 显式指定（开发调试用）
pub fn find_bundled_git() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("GITLITE_GIT") {
        let pb = PathBuf::from(&p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    bundled_git_candidates().into_iter().find(|p| p.is_file())
}

/// 电脑上已安装的 git（只在用户明确点过「用电脑上已装的 Git」后才会被采用）
///
/// 只做文件探测，不启动进程，避免在自检页反复刷新日志。
pub fn find_system_git() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("GITLITE_SYSTEM_GIT") {
        let pb = PathBuf::from(&p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    let exe = if cfg!(windows) { "git.exe" } else { "git" };
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let c = dir.join(exe);
            if c.is_file() {
                return Some(c);
            }
        }
    }
    // Windows 上 PATH 里没有也很常见：Git for Windows 默认装在这些位置
    #[cfg(windows)]
    {
        for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Ok(base) = std::env::var(var) {
                for sub in ["Git", "Programs\\Git"] {
                    let c = PathBuf::from(&base).join(sub).join("cmd").join("git.exe");
                    if c.is_file() {
                        return Some(c);
                    }
                }
            }
        }
    }
    None
}

/// 派生给 git 的环境变量：隔离系统配置，全部落在 data/ 下。
/// LC_ALL=C：git 输出文案锁定英文，translate() 的关键词契约不随用户 locale 漂移（审查 K-P1）。
pub fn git_env() -> Vec<(String, String)> {
    let global = gitconfig_path();
    vec![
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), global.to_string_lossy().into_owned()),
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GIT_PAGER".into(), "cat".into()),
        ("LC_ALL".into(), "C".into()),
        ("LANG".into(), "C".into()),
    ]
}

/// GITLITE_DATA_DIR 是进程级环境变量，相关测试必须串行，否则互相踩
#[cfg(test)]
pub(crate) fn test_env_lock() -> &'static std::sync::Mutex<()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    &L
}

/// 测试用：把数据目录重定向到临时目录的 RAII 守卫。
/// 取全局锁 + 记录旧值；Drop 时先删临时目录，再恢复环境变量并释放锁。
/// 这样即使断言 panic，环境变量也不会泄漏给后续用例（复审 S-G/K-P4/G-S4）。
#[cfg(test)]
pub(crate) struct DataDirGuard {
    dir: PathBuf,
    prev: Option<String>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl DataDirGuard {
    pub(crate) fn new(dir: &std::path::Path) -> Self {
        let lock = test_env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let prev = std::env::var("GITLITE_DATA_DIR").ok();
        std::env::set_var("GITLITE_DATA_DIR", dir);
        Self { dir: dir.to_path_buf(), prev, _lock: lock }
    }
}

#[cfg(test)]
impl Drop for DataDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        match self.prev.take() {
            Some(v) => std::env::set_var("GITLITE_DATA_DIR", v),
            None => std::env::remove_var("GITLITE_DATA_DIR"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// git 解析优先级顺序不能变：cmd 是 Git for Windows 的标准入口
    #[test]
    fn bundled_candidates_order() {
        let d = PathBuf::from("D:/whatever");
        let c = bundled_git_candidates_for(&d);
        assert_eq!(c[0], d.join("git").join("cmd").join("git.exe"));
        assert!(c.iter().all(|p| p.starts_with(&d)), "候选必须都基于给定目录");
    }

    /// GITLITE_DATA_DIR 重定向（安全审查 G-P1：测试不得把凭据写进构建目录）
    #[test]
    fn data_dir_env_override() {
        let d = std::env::temp_dir().join(format!("gitlite-datadir-{}", std::process::id()));
        let _g = DataDirGuard::new(&d);
        assert_eq!(data_dir(), d);
        assert_eq!(credentials_path(), d.join("credentials"));
        assert_eq!(logs_dir(), d.join("logs"));
    }
}
