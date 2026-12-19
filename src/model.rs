use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileState {
    New,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

impl FileState {
    pub fn label(self) -> &'static str {
        match self {
            FileState::New => "新增",
            FileState::Modified => "修改",
            FileState::Deleted => "删除",
            FileState::Renamed => "重命名",
            FileState::Untracked => "未跟踪",
            FileState::Conflict => "冲突",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileChange {
    /// 相对仓库根目录的路径（git 原样输出）
    pub path: String,
    /// 文件名
    pub name: String,
    /// 所在目录（用于副标题）
    pub dir: String,
    pub state: FileState,
}

impl FileChange {
    pub fn new(path: String, state: FileState) -> Self {
        let p = Path::new(&path);
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        let dir = p
            .parent()
            .map(|d| d.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        Self { path, name, dir, state }
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct FileStat {
    /// 相对仓库根目录的路径
    pub path: String,
    /// 增加行数（二进制记 0）
    pub added: usize,
    /// 删除行数（二进制记 0）
    pub deleted: usize,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub subject: String,
    pub refs: String,
    /// 这条提交改动的文件与增减行数（--numstat），让历史一眼看出「变了什么」
    pub files: Vec<FileStat>,
}

#[derive(Clone, Debug, Default)]
pub struct BranchInfo {
    pub name: String,
    pub current: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub detached: bool,
    pub has_commits: bool,
    /// 远程地址（origin），None 表示未关联
    pub remote_url: Option<String>,
    /// 这个仓库配置了哪些远程（多个时界面提示「另有 N 个远程」）
    pub remotes: Vec<String>,
    pub files: Vec<FileChange>,
    pub commits: Vec<Commit>,
    pub branches: Vec<BranchInfo>,
}

impl Snapshot {
    pub fn conflicts(&self) -> usize {
        self.files.iter().filter(|f| f.state == FileState::Conflict).count()
    }
}

/// 一次仓库操作的上下文
#[derive(Clone, Debug)]
pub struct Repo {
    pub root: PathBuf,
    pub name: String,
    pub snap: Snapshot,
}
