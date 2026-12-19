//! 最近打开的仓库列表。
//!
//! 设计要点：
//! - 只存「路径 + 上次打开时间 + 上次看到的远程地址」。远程地址是**缓存**，仅用于列表显示
//!   （打开仓库时会重新读取真实值），避免为了画一个列表去起 N 个 git 进程。
//! - 全部是纯函数，路径比较规则与平台一致：Windows 大小写不敏感、分隔符统一；
//!   Unix 保留大小写（`/a/B` 与 `/a/b` 是两个目录）、不把 `\` 当分隔符（它是合法文件名字符）。
//! - 关闭某个仓库只是移出列表，绝不动磁盘。

use std::path::Path;

/// 列表上限。超出后丢最久没打开的，避免配置文件无限增长。
pub const MAX_RECENT: usize = 12;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentRepo {
    pub path: String,
    /// 最近一次打开的时间（Unix 秒）；0 表示旧配置迁移来的、没有时间信息
    #[serde(default)]
    pub at: u64,
    /// 上次看到的远程地址（缓存；空字符串表示当时没有关联远程）
    #[serde(default)]
    pub remote: String,
}

/// 归一化：用于「这两个是不是同一个文件夹」的判断，不用于显示。
pub fn norm(p: &str) -> String {
    let mut s = p.trim().to_string();
    #[cfg(windows)]
    {
        s = s.replace('\\', "/");
        // 去掉盘符/路径末尾的分隔符：`D:\a\b\` 与 `D:\a\b` 是同一个仓库
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
        s = s.to_ascii_lowercase();
    }
    #[cfg(not(windows))]
    {
        while s.len() > 1 && s.ends_with('/') {
            s.pop();
        }
    }
    s
}

/// 打开一个仓库时更新列表：去重 → 置顶 → 写时间/远程 → 截断到上限。
pub fn touch(list: &mut Vec<RecentRepo>, path: &str, remote: &str, now: u64) {
    let p = path.trim();
    if p.is_empty() {
        return;
    }
    let key = norm(p);
    let old_at = list
        .iter()
        .find(|r| norm(&r.path) == key)
        .map(|r| r.at)
        .unwrap_or(0);
    list.retain(|r| norm(&r.path) != key);
    list.insert(
        0,
        RecentRepo {
            path: p.to_string(),
            // 时间不允许倒退：时钟被调回过去时仍保留较大的那个，排序才不会来回跳
            at: now.max(old_at),
            remote: remote.trim().to_string(),
        },
    );
    list.truncate(MAX_RECENT);
}

/// 从列表移除（只是不再显示，不动磁盘）。
pub fn remove(list: &mut Vec<RecentRepo>, path: &str) {
    let key = norm(path);
    list.retain(|r| norm(&r.path) != key);
}

/// 更新某个仓库缓存的远程地址（打开后读到真实值再回写，列表下次就能显示对的）。
pub fn set_remote(list: &mut [RecentRepo], path: &str, remote: &str) {
    let key = norm(path);
    if let Some(r) = list.iter_mut().find(|r| norm(&r.path) == key) {
        r.remote = remote.trim().to_string();
    }
}

/// 显示名：路径最后一段；取不到就退回整条路径（根目录 "/" 或 "D:\" 不能返回空串）。
pub fn display_name(path: &str) -> String {
    let raw = path.trim();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    let base = if trimmed.is_empty() { raw } else { trimmed };
    let name = base.rsplit(['/', '\\']).next().unwrap_or(base);
    if name.is_empty() {
        base.to_string()
    } else {
        name.to_string()
    }
}

/// 路径还在、且看起来是个仓库（`.git` 是目录或 worktree 的 `.git` 文件都算）。
/// 列表据此把失效项标灰，而不是静默从列表里消失——用户可能只是没插移动硬盘。
pub fn is_alive(path: &str) -> bool {
    let p = Path::new(path.trim());
    p.is_dir() && p.join(".git").exists()
}

/// 「3 分钟前 / 昨天 / 11月8日」这类相对时间；0 表示未知。
pub fn ago_text(at: u64, now: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let d = now.saturating_sub(at);
    if d < 60 {
        "刚刚".into()
    } else if d < 3600 {
        format!("{} 分钟前", d / 60)
    } else if d < 86_400 {
        format!("{} 小时前", d / 3600)
    } else if d < 86_400 * 30 {
        format!("{} 天前", d / 86_400)
    } else {
        format!("{} 个月前", d / (86_400 * 30))
    }
}

/// 清洗：去掉空路径与重复项（按 norm 归一比较并保留最先出现的），再截断到上限。
/// 配置可能被外部编辑、被旧版本写过、或从别的机器拷过来，进来先洗一遍最省事。
pub fn sanitize(list: &mut Vec<RecentRepo>) {
    // 先按时间倒序：这样去重时保留的是"最近那次"，而不是文件里排在前面的旧记录
    list.sort_by_key(|r| std::cmp::Reverse(r.at));
    let mut seen: Vec<String> = Vec::new();
    list.retain(|r| {
        let k = norm(&r.path);
        if k.is_empty() || seen.iter().any(|x| x == &k) {
            return false;
        }
        seen.push(k);
        true
    });
    list.truncate(MAX_RECENT);
}

/// 把旧配置里的 `last_repo` 迁进列表（只在列表为空时做，避免每次启动重复迁）。
pub fn migrate_from_last_repo(list: &mut Vec<RecentRepo>, last_repo: &str) {
    if list.is_empty() && !last_repo.trim().is_empty() {
        touch(list, last_repo, "", 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(l: &[RecentRepo]) -> Vec<&str> {
        l.iter().map(|r| r.path.as_str()).collect()
    }

    #[test]
    fn touch_dedups_and_moves_to_front() {
        let mut l = Vec::new();
        touch(&mut l, "/w/a", "http://h1/a.git", 10);
        touch(&mut l, "/w/b", "http://h2/b.git", 20);
        touch(&mut l, "/w/a", "http://h1/a2.git", 30);
        assert_eq!(paths(&l), vec!["/w/a", "/w/b"]);
        assert_eq!(l[0].remote, "http://h1/a2.git", "远程地址要跟着更新");
        assert_eq!(l[0].at, 30);
    }

    /// 同一路径的不同写法不能被当成两个仓库 —— 否则列表会越用越长、点到重复项
    #[test]
    fn same_folder_written_differently_is_one_entry() {
        let mut l = Vec::new();
        #[cfg(windows)]
        {
            touch(&mut l, r"D:\projects\repo", "", 1);
            touch(&mut l, r"d:/projects/repo/", "", 2);
        }
        #[cfg(not(windows))]
        {
            touch(&mut l, "/home/u/repo", "", 1);
            touch(&mut l, "/home/u/repo/", "", 2);
        }
        assert_eq!(l.len(), 1, "应合并为一条，实际：{:?}", paths(&l));
    }

    /// Unix 上大小写是不同目录，不能合并（Windows 上则必须合并）
    #[test]
    fn case_sensitivity_follows_platform() {
        let mut l = Vec::new();
        touch(&mut l, "/w/Repo", "", 1);
        touch(&mut l, "/w/repo", "", 2);
        #[cfg(windows)]
        assert_eq!(l.len(), 1);
        #[cfg(not(windows))]
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn oldest_dropped_beyond_limit() {
        let mut l = Vec::new();
        for i in 0..(MAX_RECENT + 5) {
            touch(&mut l, &format!("/w/r{i}"), "", i as u64);
        }
        assert_eq!(l.len(), MAX_RECENT);
        assert_eq!(l[0].path, format!("/w/r{}", MAX_RECENT + 4), "最新的在最前");
        // 最旧的已经被挤出去
        assert!(!l.iter().any(|r| r.path == "/w/r0"));
    }

    /// 时钟回拨时不能让顺序跳变：保留较大的时间戳
    #[test]
    fn clock_going_backwards_keeps_order() {
        let mut l = Vec::new();
        touch(&mut l, "/w/a", "", 1000);
        touch(&mut l, "/w/a", "", 500);
        assert_eq!(l[0].at, 1000);
    }

    #[test]
    fn empty_path_ignored() {
        let mut l = Vec::new();
        touch(&mut l, "   ", "http://h/a.git", 5);
        assert!(l.is_empty());
    }

    #[test]
    fn remove_only_affects_target() {
        let mut l = Vec::new();
        touch(&mut l, "/w/a", "", 1);
        touch(&mut l, "/w/b", "", 2);
        remove(&mut l, "/w/a/");
        assert_eq!(paths(&l), vec!["/w/b"]);
    }

    #[test]
    fn set_remote_updates_cache() {
        let mut l = Vec::new();
        touch(&mut l, "/w/a", "", 1);
        set_remote(&mut l, "/w/a", "git@github.com:me/a.git");
        assert_eq!(l[0].remote, "git@github.com:me/a.git");
        // 不存在的路径不能凭空插入
        set_remote(&mut l, "/w/zzz", "x");
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn display_name_from_full_path() {
        assert_eq!(display_name("/w/gitlite"), "gitlite");
        assert_eq!(display_name("/w/gitlite/"), "gitlite");
        assert_eq!(display_name(r"D:\projects\GitLite"), "GitLite");
        assert_eq!(display_name("/"), "/");
    }

    #[test]
    fn age_text_buckets() {
        let now = 1_000_000_000u64;
        assert_eq!(ago_text(0, now), "");
        assert_eq!(ago_text(now - 5, now), "刚刚");
        assert_eq!(ago_text(now - 90, now), "1 分钟前");
        assert_eq!(ago_text(now - 7200, now), "2 小时前");
        assert_eq!(ago_text(now - 86_400 * 3, now), "3 天前");
        assert_eq!(ago_text(now - 86_400 * 70, now), "2 个月前");
        // 未来时间（时钟不同步）不能让下溢 panic
        assert_eq!(ago_text(now + 500, now), "刚刚");
    }

    #[test]
    fn sanitize_drops_empty_and_duplicates() {
        let mut l = vec![
            RecentRepo { path: "  ".into(), at: 9, remote: String::new() },
            RecentRepo { path: "/w/a".into(), at: 1, remote: String::new() },
            RecentRepo { path: "/w/a/".into(), at: 5, remote: String::new() },
            RecentRepo { path: "/w/b".into(), at: 3, remote: String::new() },
        ];
        sanitize(&mut l);
        // 去重后保留的是"最近那次"（/w/a/ 与 /w/a 归一后同一个），所以按 norm 比较
        let keys: Vec<String> = l.iter().map(|r| norm(&r.path)).collect();
        assert_eq!(keys.len(), 2, "空路径与重复项都要去掉：{keys:?}");
        assert!(keys.contains(&norm("/w/a")) && keys.contains(&norm("/w/b")));
        // 按时间倒序，且保留的是时间更新的那条
        assert_eq!(l[0].at, 5);
    }

    #[test]
    fn migrate_only_when_empty() {
        let mut l = Vec::new();
        migrate_from_last_repo(&mut l, "/w/old");
        assert_eq!(paths(&l), vec!["/w/old"]);
        // 已经有内容就不再迁移
        let mut l2 = vec![RecentRepo { path: "/w/new".into(), at: 5, remote: String::new() }];
        migrate_from_last_repo(&mut l2, "/w/old");
        assert_eq!(paths(&l2), vec!["/w/new"]);
    }

    #[test]
    fn is_alive_detects_missing() {
        assert!(!is_alive("/definitely/not/here-9f3a"));
        // 存在但不是仓库
        assert!(!is_alive("/tmp"));
    }
}
