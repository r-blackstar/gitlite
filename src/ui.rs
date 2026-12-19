use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

use std::time::Instant;

use crate::app::{App, CloneDlg, ConfirmAction, Picker, RepoTab, Screen};
use crate::git;
use crate::model::Commit;
use crate::runlog;
use crate::theme as t;

// ------------------------------------------------------------------ 通用控件

/// 去掉地址里的 `user:token@`，避免令牌在界面上明文出现（含 token 的 URL 常见于复制来的地址）
fn safe_url(s: &str) -> String {
    if let Some((scheme, rest)) = s.split_once("://") {
        if let Some((auth, tail)) = rest.split_once('@') {
            if !auth.contains('/') {
                return format!("{scheme}://***@{tail}");
            }
        }
    }
    s.to_string()
}

fn elide(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// 按实际字体宽度把文本截到能放进 max_px（中英文混排都准）。
///
/// 复审 S-C/R-F4：上一版留了一条 6px/字符的"快速路径"，中文（约 11-13px/字）与长 ASCII URL
/// 都会被误判为放得下而整串返回——正是这个函数本来要修的缺陷。现在不再做字符宽度猜测，
/// 一律交给字体的实际测量（egui 的 galley 有缓存，成本可控），并把它拆成可由测试注入
/// 测量函数的纯函数，避免"没有 egui 上下文就无法验证"的测试空洞。
fn elide_by_measure(s: &str, max_px: f32, measure: &dyn Fn(&str) -> f32) -> String {
    if max_px <= 0.0 || s.is_empty() {
        return String::new();
    }
    if measure(s) <= max_px {
        return s.to_string();
    }
    // 连一个省略号都放不下：返回空串，绝不返回比容器更宽的内容
    if measure("…") > max_px {
        return String::new();
    }
    let total = s.chars().count();
    let (mut lo, mut hi) = (0usize, total);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let cand: String = s.chars().take(mid).collect::<String>() + "…";
        if measure(&cand) <= max_px {
            lo = mid;
        } else {
            hi = mid.saturating_sub(1);
        }
    }
    let mut out: String = s.chars().take(lo).collect();
    out.push('…');
    out
}

fn elide_to_width(ui: &Ui, s: &str, max_px: f32, size: f32) -> String {
    let font = FontId::proportional(size);
    let measure = |t: &str| {
        ui.painter()
            .layout_no_wrap(t.to_string(), font.clone(), t::TEXT)
            .size()
            .x
    };
    elide_by_measure(s, max_px, &measure)
}

fn tag(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin { left: 6, right: 6, top: 2, bottom: 2 })
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(fg));
        });
}

fn brand(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same((size * 0.26) as u8), t::PRIMARY);
    p.text(rect.center(), Align2::CENTER_CENTER, "G", FontId::proportional(size * 0.62), Color32::WHITE);
}

/// 导航标题下的一条细线：把「更改 / 历史」导航与下方列表分隔开
fn hairline(ui: &mut Ui) {
    let y = ui.cursor().top() + 3.0;
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, t::BORDER));
    ui.add_space(7.0);
}

// ------------------------------------------------------------------ 顶栏

pub fn topbar(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::top("topbar")
        .exact_size(56.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(t::SURFACE)
                .inner_margin(Margin { left: 16, right: 12, top: 0, bottom: 0 }),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                // ── 左：品牌 → 仓库切换 → 分支（与「当前在哪个仓库的哪条分支」强相关）
                brand(ui, 26.0);
                ui.add_space(2.0);
                ui.label(RichText::new("GitLite").size(16.0).strong().color(t::TEXT));
                ui.add_space(6.0);
                ui.label(RichText::new("/").size(13.0).color(t::FAINT));
                // 仓库名本身就是切换入口：比再放一个「仓库」按钮更省空间，也更符合直觉
                let (name, has_repo) = match (&app.repo, app.screen) {
                    (Some(r), Screen::Repo) => (elide_to_width(ui, &r.name, 150.0, 13.5), true),
                    _ => ("选择仓库".to_string(), false),
                };
                let color = if has_repo { t::TEXT } else { t::PRIMARY_DEEP };
                ui.menu_button(RichText::new(format!("{name} ▾")).size(13.5).color(color), |ui| {
                    repo_menu_body(app, ui);
                })
                .response
                .on_hover_text("点击切换仓库：最近的仓库、打开文件夹、克隆都在这里");

                if app.screen == Screen::Repo {
                    ui.add_space(10.0);
                    branch_menu(app, ui);
                }

                // ── 右：低频入口（纯文字）。主操作（提交/拉取/推送）已收到底部动作栏。
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(btn_faint("设置")).clicked() {
                        app.show_settings = true;
                    }
                    ui.add_space(8.0);
                    if ui.add(btn_faint("运行记录")).on_hover_text("每一次 git 操作和原始输出都在这里（Ctrl+L）").clicked() {
                        app.show_log = true;
                    }
                });
            });
        });
}

/// 设置页「复制给 agent」的指令块（与根 AGENTS.md / docs/AGENT-CLI.md 同源）。
const AGENT_PROMPT: &str = "请用 GitLite 的命令行接口帮我管理仓库，不要操作图形界面。\nGitLite 可执行文件在：<GitLite.exe 的完整路径>\n目标仓库在：<仓库文件夹的完整路径>\n\n规则：\n1. 每条命令都加 --repo \"<仓库文件夹的完整路径>\" 和 --json，便于你解析结果。\n2. 先跑 status 看清分支 / 远程 / 改动文件，再决定下一步。\n3. 提交用 commit -m \"一句中文说明\"；默认提交全部改动，如只提交部分用 --files a,b。\n4. 提交后跑 push 推送；如落后先跑 pull。\n5. 任何一步失败（退出码非 0 或 json.ok=false），把 error 原文告诉我，不要自行重试破坏性操作。\n6. 不要在任何输出 / 文件里写入令牌或密码。\n\n常用命令：\n  <exe> status --repo \"<仓库>\" --json\n  <exe> log -n 20 --repo \"<仓库>\" --json\n  <exe> diff --file <相对路径> --repo \"<仓库>\" --json\n  <exe> commit -m \"说明\" --repo \"<仓库>\" --json\n  <exe> push --repo \"<仓库>\" --json\n  <exe> pull --repo \"<仓库>\" --json\n";

/// 顶栏/访问条次要入口：中性描边小按钮（看得见、点得到，但不抢主操作重心）
fn btn_faint(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(12.0).color(t::TEXT))
        .fill(t::SURFACE)
        .stroke(Stroke::new(1.0, t::BORDER_STRONG))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(56.0, 26.0))
}

/// 强调型次按钮（修改/编辑类）：蓝底描边，比中性按钮更显眼
fn btn_outline(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(12.0).strong().color(t::PRIMARY_DEEP))
        .fill(t::PRIMARY_SOFT)
        .stroke(Stroke::new(1.0, Color32::from_rgb(0xC5, 0xD9, 0xFD)))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(56.0, 26.0))
}

/// 状态 chip：带底色的只读标签（凭据/远程状态一眼可辨）
fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> egui::Response {
    let label = egui::Label::new(RichText::new(text).size(12.0).strong().color(fg));
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 4))
        .show(ui, |ui| ui.add(label))
        .inner
}

/// 分支菜单：切换分支 / 新建并切换。紧跟仓库名，回答「我在哪条分支上」。
fn branch_menu(app: &mut App, ui: &mut Ui) {
    let (branch, detached) = match &app.repo {
        Some(r) => (r.snap.branch.clone(), r.snap.detached),
        None => (String::new(), false),
    };
    // 刚切仓库时分支还没读回来，别显示成空标签
    let branch_label = if detached {
        "(游离 HEAD)".to_string()
    } else if branch.is_empty() {
        "读取中…".to_string()
    } else {
        branch.clone()
    };
    let branches = app.branches.clone();
    let mut switch_to: Option<String> = None;
    let mut new_branch = std::mem::take(&mut app.new_branch);
    let mut create = false;
    let branch_text = elide_to_width(ui, &format!("分支  {branch_label} ▾"), 160.0, 12.5);
    ui.menu_button(RichText::new(branch_text).size(12.5).color(t::TEXT), |ui| {
        ui.set_min_width(220.0);
        for b in &branches {
            let label = if b.current { format!("● {}", b.name) } else { format!("   {}", b.name) };
            if ui.add(egui::Button::new(RichText::new(label).size(13.0)).frame(false)).clicked() {
                if !b.current {
                    switch_to = Some(b.name.clone());
                }
                ui.close();
            }
        }
        ui.separator();
        ui.label(RichText::new("新建分支").size(11.5).color(t::MUTED));
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut new_branch).hint_text("分支名").desired_width(130.0));
            if ui.button("创建").clicked() {
                create = true;
                ui.close();
            }
        });
    });
    app.new_branch = new_branch;
    if let Some(b) = switch_to {
        app.do_branch(b);
    }
    if create {
        app.do_new_branch();
    }
}

/// 拉取 / 推送：同步类主操作，底部动作栏内（左→右：拉取、推送），带领先/落后计数。
/// v2.3.1：与提交按钮同高（38pt）、够大够点；推送用蓝底强调（它是「把成果交出去」的关键一步）。
fn sync_actions(app: &mut App, ui: &mut Ui) {
    let (ahead, behind) = match &app.repo {
        Some(r) => (r.snap.ahead, r.snap.behind),
        None => (0, 0),
    };
    let pull_label = if behind > 0 { format!("拉取 {behind}") } else { "拉取".to_string() };
    let push_label = if ahead > 0 { format!("推送 {ahead}") } else { "推送".to_string() };
    let pull = egui::Button::new(RichText::new(pull_label).size(13.0).color(t::TEXT))
        .fill(t::SURFACE)
        .stroke(Stroke::new(1.0, t::BORDER))
        .corner_radius(CornerRadius::same(9))
        .min_size(Vec2::new(110.0, 38.0));
    if ui.add(pull).on_hover_text("把远程更新拿下来").clicked() {
        app.do_pull();
    }
    ui.add_space(10.0);
    let push = egui::Button::new(RichText::new(push_label).size(13.0).strong().color(t::PRIMARY_DEEP))
        .fill(t::PRIMARY_SOFT)
        .stroke(Stroke::new(1.0, Color32::from_rgb(0xC5, 0xD9, 0xFD)))
        .corner_radius(CornerRadius::same(9))
        .min_size(Vec2::new(120.0, 38.0));
    if ui.add(push).on_hover_text("把本地提交传到远程仓库").clicked() {
        app.do_push();
    }
}


// ------------------------------------------------------------------ 最近仓库

/// 一条最近仓库的展示摘要
struct RepoBrief {
    name: String,
    host: Option<String>,
    /// 远程是 SSH 形式：不需要账号+令牌，提示不能写「未保存密码」
    ssh: bool,
    /// 这条记录的远程主机上，是否已有可用的登录信息
    saved: bool,
    alive: bool,
    remote_known: bool,
}

fn brief(app: &App, r: &crate::recent::RecentRepo) -> RepoBrief {
    let remote_known = !r.remote.trim().is_empty();
    let host = git::remote_host(&r.remote);
    let ssh = {
        let low = r.remote.trim().to_ascii_lowercase();
        low.starts_with("git@") || low.starts_with("ssh://")
    };
    let saved = git::origin_key(&r.remote)
        .map(|k| app.cred_keys.iter().any(|x| x == &k))
        .unwrap_or(false);
    RepoBrief {
        name: crate::recent::display_name(&r.path),
        host,
        ssh,
        saved,
        alive: crate::recent::is_alive(&r.path),
        remote_known,
    }
}

/// 列表里的一条：上行「名字 · 主机」，下行「路径 · 多久前」，右侧「移除」。
/// 返回 (是否点了打开, 是否点了移除)
fn recent_row(app: &App, ui: &mut Ui, r: &crate::recent::RecentRepo, now: u64, current: bool) -> (bool, bool) {
    let b = brief(app, r);
    let mut open = false;
    let mut forget = false;
    let full = ui.available_width();
    // 右侧要放「×」按钮（~20pt）+ 一个 item_spacing（~8pt），主内容必须让出这段宽度，
    // 否则 × 会被画到卡片边框外面（实测在欢迎页窄卡片里必现）
    let left_w = (full - 40.0).max(120.0);
    ui.horizontal(|ui| {
        // ── 左侧：名称 + 状态，副行：路径 + 时间
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.horizontal(|ui| {
                    let color = if !b.alive {
                        t::FAINT
                    } else if current {
                        t::PRIMARY_DEEP
                    } else {
                        t::TEXT
                    };
                    let name_text = elide_by_measure(&b.name, (left_w * 0.55).max(60.0), &|t| {
                        ui.painter().layout_no_wrap(t.to_string(), egui::FontId::proportional(13.0), color).size().x
                    });
                    let name = ui.add(
                        egui::Button::new(RichText::new(&name_text).size(13.0).strong().color(color)).frame(false),
                    );
                    if name.clicked() {
                        open = true;
                    }

                    // 主机：不同仓库各自对应自己的远程，这里直接标出来
                    let host_text = match (&b.host, b.remote_known) {
                        (Some(h), _) => h.clone(),
                        (None, true) => "本地路径".to_string(),
                        (None, false) => "远程未知".to_string(),
                    };
                    ui.label(RichText::new(elide_by_measure(&host_text, 150.0, &|s| {
                        ui.painter().layout_no_wrap(s.to_string(), egui::FontId::proportional(10.5), t::MUTED).size().x
                    }))
                    .size(10.5)
                    .color(t::MUTED));
                    if !b.alive {
                        ui.label(RichText::new("找不到").size(10.0).color(t::DANGER));
                    } else if b.ssh {
                        ui.label(RichText::new("SSH").size(10.0).color(t::FAINT));
                    } else if b.saved {
                        ui.label(RichText::new("● 已登录").size(10.0).color(t::SUCCESS));
                    }
                    if current {
                        ui.add_space(6.0);
                        ui.label(RichText::new("当前").size(9.5).color(t::PRIMARY_DEEP));
                    }
                });
                ui.horizontal(|ui| {
                    let sub = format!(
                        "{}   {}",
                        elide_by_measure(&r.path, (full - 110.0).max(80.0), &|s| {
                            ui.painter()
                                .layout_no_wrap(s.to_string(), egui::FontId::proportional(10.0), t::FAINT)
                                .size()
                                .x
                        }),
                        crate::recent::ago_text(r.at, now)
                    );
                    let lab = ui.add(egui::Label::new(RichText::new(sub).size(10.0).color(t::FAINT)).sense(Sense::click()));
                    if lab.clicked() {
                        open = true;
                    }
                });
            },
        );
        // ── 右侧：移除（只移出列表，不删文件）
        let rm = ui.add(
            egui::Button::new(RichText::new("×").size(13.0).color(t::FAINT))
                .frame(false)
                .min_size(Vec2::new(20.0, 20.0)),
        );
        if rm.on_hover_text("从列表里移除（不会删除磁盘上的任何文件）").clicked() {
            forget = true;
        }
    });
    (open, forget)
}

fn open_clone_dialog(app: &mut App) {
    app.clone = Some(CloneDlg {
        url: String::new(),
        parent: std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_else(|_| ".".into()),
        log: Vec::new(),
        running: false,
    });
}

/// 仓库切换菜单的内容：最近打开 + 打开/克隆入口（由顶栏的仓库名触发）
fn repo_menu_body(app: &mut App, ui: &mut Ui) {
    ui.set_min_width(360.0);
    ui.add_space(2.0);
    let now = crate::app::now_secs();
    let rows = app.cfg.recent.clone();
    if rows.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new("还没有打开过仓库").size(11.5).color(t::MUTED));
        ui.add_space(4.0);
    } else {
        ui.label(RichText::new("最近打开").size(10.5).color(t::MUTED));
        ui.add_space(2.0);
        let mut open: Option<String> = None;
        let mut forget: Option<String> = None;
        let cur = app.repo.as_ref().map(|x| crate::recent::norm(&x.root.to_string_lossy()));
        for r in &rows {
            let current = cur.as_deref() == Some(crate::recent::norm(&r.path).as_str());
            let (o, f) = recent_row(app, ui, r, now, current);
            if o {
                open = Some(r.path.clone());
            }
            if f {
                forget = Some(r.path.clone());
            }
        }
        ui.separator();
        if let Some(p) = forget {
            app.forget_recent(&p);
        }
        if let Some(p) = open {
            app.open_recent(&p);
            ui.close();
        }
    }
    if ui.button(RichText::new("打开其他文件夹…").size(12.0)).clicked() {
        open_picker(app);
        ui.close();
    }
    if ui.button(RichText::new("从网上克隆一个仓库…").size(12.0)).clicked() {
        open_clone_dialog(app);
        ui.close();
    }
}

// ------------------------------------------------------------------ 状态栏

pub fn statusbar(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("statusbar")
        .exact_size(26.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(t::SURFACE)
                .inner_margin(Margin { left: 18, right: 18, top: 0, bottom: 0 }),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let path = app
                    .repo
                    .as_ref()
                    .map(|r| r.root.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "还没有打开仓库".into());
                // 右侧固定要显示「git 版本 + 版本/架构」，先给它留出预算，
                // 否则窄窗口下左边的路径会和右边的文字叠在一起（实测 780 宽必现）
                let budget = (ui.available_width() - 330.0).max(120.0);
                ui.label(RichText::new(elide_to_width(ui, &path, budget, 10.5)).size(10.5).color(t::FAINT))
                    .on_hover_text(path.clone());
                if let Some(p) = &app.git_path {
                    // 完整路径放 hover：状态栏太窄，长路径会把右侧挤掉
                    ui.label(RichText::new("· 便携 git").size(10.5).color(t::FAINT))
                        .on_hover_text(p.to_string_lossy().into_owned());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if app.loading {
                        ui.add(egui::Spinner::new().size(11.0));
                        ui.label(RichText::new("处理中").size(10.5).color(t::FAINT));
                    } else if app.git_version.is_empty() {
                        ui.label(RichText::new("git 未就绪").size(10.5).color(t::DANGER));
                    } else {
                        ui.label(
                            RichText::new(app.git_version.replace("git version ", "git "))
                                .size(10.5)
                                .color(t::FAINT),
                        );
                    }
                    // 版本 + 架构常驻：报障时一眼看出是哪个包（x86_64/ARM、64/32 位）
                    ui.label(RichText::new("·").size(10.5).color(t::FAINT));
                    ui.label(RichText::new(crate::app::build_line()).size(10.5).color(t::MUTED))
                        .on_hover_text(format!(
                            "GitLite v{}\n目标平台：{}\n便携 git：{}",
                            crate::app::VERSION,
                            crate::app::target_triple(),
                            if app.git_path.is_some() { "已就绪" } else { "未就绪" }
                        ));
                });
            });
        });
}

// ------------------------------------------------------------------ 欢迎 / 自检

pub fn welcome(app: &mut App, ui: &mut egui::Ui) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(t::BG)).show(ui, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(36.0);
            let col_w = 640.0;
            let pad = ((ui.available_width() - col_w) * 0.5).max(0.0);
            ui.horizontal_top(|ui| {
                ui.add_space(pad);
                ui.allocate_ui_with_layout(Vec2::new(col_w, 0.0), Layout::top_down(Align::Center), |ui| {
                    brand(ui, 56.0);
                    ui.add_space(14.0);
                    ui.label(RichText::new("GitLite").size(28.0).strong().color(t::TEXT));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("给第一次用 Git 的人。选一个文件夹，写下你改了什么，就完成了。")
                            .size(13.0)
                            .color(t::MUTED),
                    );
                    ui.add_space(20.0);

                    // 功能入口永远可见；git 没准备好时点入口会指路到上面的准备卡片
                    let ready = app.git_ok();
                    if !ready {
                        setup_card(app, ui);
                        ui.add_space(12.0);
                    }

                    // 三个动作卡片横排：打开 / 克隆 / 新建，一眼看全「从哪开始」
                    let card_w = (col_w - 20.0) / 3.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if action_card(ui, "打开文件夹", "代码已经在电脑上？从这里开始", true, card_w) {
                            ready_action(app, open_picker);
                        }
                        if action_card(ui, "克隆仓库", "把 GitHub / Gitee 上的项目复制到这台电脑", false, card_w) {
                            ready_action(app, |app| {
                                app.clone = Some(CloneDlg {
                                    url: String::new(),
                                    parent: std::env::var("USERPROFILE")
                                        .or_else(|_| std::env::var("HOME"))
                                        .unwrap_or_else(|_| ".".into()),
                                    log: Vec::new(),
                                    running: false,
                                });
                            });
                        }
                        if action_card(ui, "新建仓库", "把一个普通文件夹变成可以记录历史的项目", false, card_w) {
                            ready_action(app, open_picker);
                        }
                    });

                    // 最近打开：换仓库不用再去文件夹里翻
                    if !app.cfg.recent.is_empty() {
                        ui.add_space(22.0);
                        let now = crate::app::now_secs();
                        let rows = app.cfg.recent.clone();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("最近打开").size(11.5).strong().color(t::MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(format!("{} 个", rows.len())).size(10.0).color(t::FAINT));
                            });
                        });
                        ui.add_space(4.0);
                        let mut open: Option<String> = None;
                        let mut forget: Option<String> = None;
                        egui::Frame::new()
                            .fill(t::SURFACE)
                            .corner_radius(CornerRadius::same(10))
                            .stroke(Stroke::new(1.0, t::BORDER))
                            .inner_margin(8)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                for r in &rows {
                                    let (o, f) = recent_row(app, ui, r, now, false);
                                    if o {
                                        open = Some(r.path.clone());
                                    }
                                    if f {
                                        forget = Some(r.path.clone());
                                    }
                                }
                            });
                        if let Some(p) = forget {
                            app.forget_recent(&p);
                        }
                        if let Some(p) = open {
                            app.open_recent(&p);
                        }
                    }

                    ui.add_space(24.0);
                    ui.separator();
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        step(ui, "1", "选文件夹");
                        step(ui, "2", "勾选改了什么");
                        step(ui, "3", "写一句话，点提交");
                    });
                    ui.add_space(12.0);
                });
            });
        });
    });
}

/// git 没准备好时点了功能入口：给出明确指路，而不是没有反应
fn ready_action(app: &mut App, f: impl FnOnce(&mut App)) -> bool {
    if app.git_ok() {
        f(app);
        true
    } else {
        app.setup_at = Some(Instant::now());
        app.toast = Some(crate::app::Toast {
            text: "先准备好 Git 再开始".into(),
            hint: "点上面那张蓝色卡片里的按钮，下载一次就好（约 60MB）".into(),
            ok: false, sticky: false,
            at: Instant::now(),
        });
        false
    }
}

/// 首次运行的「准备 Git」卡片：状态、按钮、手动方案，全摆在明面上
fn setup_card(app: &mut App, ui: &mut Ui) {
    let fresh = app.setup_at.map(|t| t.elapsed().as_secs_f32() < 2.0).unwrap_or(false);
    egui::Frame::new()
        .fill(t::SURFACE)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(if fresh { 2.0 } else { 1.0 }, if fresh { t::PRIMARY } else { t::BORDER }))
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("先准备 Git 运行环境（只需一次）").size(14.5).strong().color(t::TEXT));
            ui.label(
                RichText::new("GitLite 用的 Git 就放在程序旁边，不装进系统、不改你电脑的任何配置。")
                    .size(11.5)
                    .color(t::MUTED),
            );
            ui.add_space(10.0);

            check_row(
                ui,
                false,
                "便携版 Git",
                "GitLite.exe 旁边还没有 git 文件夹".into(),
            );
            check_row(ui, app.data_ok, "数据目录", "data/ 可写（配置、凭据、运行记录都放这里）".into());
            ui.add_space(12.0);

            ui.horizontal_wrapped(|ui| {
                #[cfg(target_os = "windows")]
                {
                    if app.fetching_git {
                        ui.add(egui::Spinner::new().size(13.0));
                        ui.label(
                            RichText::new("正在下载便携 Git（约 60MB），进度和结果都记在「运行记录」里…")
                                .size(11.0)
                                .color(t::MUTED),
                        );
                    } else {
                        let btn = egui::Button::new(
                            RichText::new("⬇ 自动下载便携 Git（约 60MB）").size(13.0).color(Color32::WHITE).strong(),
                        )
                        .fill(t::PRIMARY_DEEP)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(9))
                        .min_size(Vec2::new(230.0, 34.0));
                        if ui.add(btn).clicked() {
                            app.fetch_git();
                        }
                    }
                }
                if ui.button("用电脑上已装的 Git").on_hover_text("如果你电脑里装过 Git for Windows，直接用它，不用再下载").clicked() {
                    app.use_installed_git();
                }
                if ui.button("下载页面").clicked() {
                    git::open_url("https://git-scm.com/download/win");
                }
                if ui.button("重新检测").clicked() {
                    app.recheck();
                }
                if ui.button("打开程序目录").clicked() {
                    let _ = crate::paths::ensure_data_dir();
                    git::open_folder(&crate::paths::exe_dir());
                }
            });

            ui.add_space(8.0);
            egui::Frame::new()
                .fill(t::WARN_SOFT)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "不想下载？手动放也行：下载 PortableGit 自解压包 → 解压 → 把得到的文件夹改名成 git，\n放在 GitLite.exe 旁边（能看到 git\\cmd\\git.exe 就对了），再点「重新检测」。",
                        )
                        .size(11.0)
                        .color(t::WARN),
                    );
                });

            if app.cfg.name.trim().is_empty() {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("顺带一提：提交要署名").size(11.0).color(t::MUTED));
                    if ui.button("填写名字和邮箱").clicked() {
                        app.show_settings = true;
                    }
                });
            }
        });
}

fn check_row(ui: &mut Ui, ok: bool, label: &str, detail: String) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        let p = ui.painter();
        if ok {
            p.circle_filled(rect.center(), 7.0, t::SUCCESS);
            p.text(rect.center(), Align2::CENTER_CENTER, "✓", FontId::proportional(9.0), Color32::WHITE);
        } else {
            p.circle_filled(rect.center(), 7.0, t::DANGER);
            p.text(rect.center(), Align2::CENTER_CENTER, "!", FontId::proportional(10.0), Color32::WHITE);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(label).size(12.5).color(t::TEXT));
            ui.label(RichText::new(elide(&detail, 76)).size(10.5).color(if ok { t::FAINT } else { t::DANGER }));
        });
    });
}

fn step(ui: &mut Ui, n: &str, text: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 10.0, t::PRIMARY_SOFT);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, n, FontId::proportional(11.0), t::PRIMARY_DEEP);
        ui.label(RichText::new(text).size(12.0).color(t::MUTED));
    });
}

/// 欢迎页动作卡片：固定宽度、标题 + 自动换行的说明，三张横排成一行。
fn action_card(ui: &mut Ui, title: &str, desc: &str, filled: bool, width: f32) -> bool {
    let fill = if filled { t::PRIMARY } else { t::SURFACE };
    let stroke = if filled { Stroke::NONE } else { Stroke::new(1.0, t::BORDER) };
    let resp = egui::Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(12))
        .stroke(stroke)
        .inner_margin(Margin { left: 16, right: 16, top: 14, bottom: 14 })
        .show(ui, |ui| {
            ui.set_width((width - 32.0).max(80.0));
            ui.set_min_height(76.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(title).size(14.0).strong().color(if filled { Color32::WHITE } else { t::TEXT }),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(desc)
                            .size(11.0)
                            .color(if filled { Color32::from_rgb(0xD6, 0xE4, 0xFF) } else { t::MUTED }),
                    )
                    .wrap(),
                );
            });
        })
        .response;
    if resp.hovered() && !filled {
        ui.painter().rect_stroke(
            resp.rect,
            CornerRadius::same(12),
            Stroke::new(1.0, t::PRIMARY),
            StrokeKind::Inside,
        );
    }
    let r = resp.interact(Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.clicked()
}

// ------------------------------------------------------------------ 仓库视图

pub fn repo(app: &mut App, ui: &mut egui::Ui) {
    // 访问条常驻顶部：远程 / 上游 / 凭据一行看全（「无黑箱」），不再吃掉一整栏宽度
    access_strip(app, ui);

    // v2.3：整条动作链（写说明→提交→拉取→推送）收进全宽底部动作栏，
    // 不再分散在顶栏与侧栏两处；侧栏只留列表，主区只留 diff。
    egui::Panel::bottom("actionbar")
        .exact_size(124.0)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(t::SURFACE).inner_margin(Margin { left: 16, right: 16, top: 10, bottom: 10 }))
        .show(ui, |ui| action_bar(app, ui));

    // v2.2：只有一栏侧栏 + 主工作区，彻底消除 v2.1 三栏互挤（DEFECTS R-P2）。
    let w = ui.available_width().max(320.0);
    let side_w = (w * 0.28).clamp(230.0, 320.0);
    egui::Panel::left("sidebar")
        .resizable(false)
        .exact_size(side_w)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(t::BG).inner_margin(Margin { left: 14, right: 10, top: 12, bottom: 10 }))
        .show(ui, |ui| sidebar(app, ui));

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(t::BG).inner_margin(Margin { left: 8, right: 16, top: 12, bottom: 10 }))
        .show(ui, |ui| workspace(app, ui));
}

/// 左侧栏：顶部「更改 / 历史」导航 + 对应列表；更改视图底部固定提交框。
fn sidebar(app: &mut App, ui: &mut Ui) {
    nav_tabs(app, ui);
    match app.tab {
        RepoTab::Changes => changes_view(app, ui),
        RepoTab::History => history_list(app, ui),
    }
}

/// 分段导航：[更改 N] [历史]。N 是待提交文件数 / 提交条数，一眼看到「有几件事要做」。
fn nav_tabs(app: &mut App, ui: &mut Ui) {
    let n_files = app.repo.as_ref().map(|r| r.snap.files.len()).unwrap_or(0);
    let n_commits = app.commits.len();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let w = (ui.available_width() - 6.0) / 2.0;
        if nav_tab(ui, app.tab == RepoTab::Changes, "更改", n_files, w) {
            app.tab = RepoTab::Changes;
        }
        if nav_tab(ui, app.tab == RepoTab::History, "历史", n_commits, w) {
            app.tab = RepoTab::History;
        }
    });
    hairline(ui);
}

fn nav_tab(ui: &mut Ui, active: bool, label: &str, count: usize, width: f32) -> bool {
    let fill = if active { t::PRIMARY_SOFT } else { Color32::TRANSPARENT };
    let fg = if active { t::PRIMARY_DEEP } else { t::MUTED };
    let stroke = if active { Stroke::new(1.0, Color32::from_rgb(0xC5, 0xD9, 0xFD)) } else { Stroke::NONE };
    let resp = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin { left: 10, right: 10, top: 7, bottom: 7 })
        .show(ui, |ui| {
            ui.set_width((width - 20.0).max(60.0));
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(13.0).strong().color(fg));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    egui::Frame::new()
                        .fill(if active { t::SURFACE } else { t::SUNKEN })
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin { left: 6, right: 6, top: 1, bottom: 1 })
                        .show(ui, |ui| {
                            ui.label(RichText::new(count.to_string()).size(10.5).color(fg));
                        });
                });
            });
        })
        .response;
    let r = resp.interact(Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.clicked()
}

/// 更改视图：文件列表（滚动）+ 固定底部的提交框。提交框先占底，列表填充剩余高度。
fn changes_view(app: &mut App, ui: &mut Ui) {
    let files = app.repo.as_ref().map(|r| r.snap.files.clone()).unwrap_or_default();
    let conflicts = app.repo.as_ref().map(|r| r.snap.conflicts()).unwrap_or(0);

    if conflicts > 0 {
        egui::Frame::new()
            .fill(t::WARN_SOFT)
            .corner_radius(CornerRadius::same(9))
            .inner_margin(Margin { left: 10, right: 10, top: 6, bottom: 6 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!("有 {} 个文件冲突：需要先解决冲突才能提交", conflicts))
                        .size(11.5)
                        .color(t::WARN),
                );
                ui.horizontal(|ui| {
                    if ui.add(egui::Button::new(RichText::new("打开所在文件夹").size(11.0)).frame(false)).clicked() {
                        if let Some(r) = &app.repo {
                            git::open_folder(&r.root);
                        }
                    }
                    ui.label(RichText::new("用编辑器改掉 <<<<<<< 标记后再提交").size(10.5).color(t::FAINT));
                });
            });
        ui.add_space(4.0);
    }

    // v2.3：提交框已移到底部全宽动作栏；侧栏列表占满剩余高度。
    let list_h = ui.available_height().max(60.0);
    egui::ScrollArea::vertical().max_height(list_h).auto_shrink([false, false]).show(ui, |ui| {
        if files.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("没有未提交的改动").size(13.0).color(t::MUTED));
                ui.label(RichText::new("改过的文件会自动出现在这里").size(11.0).color(t::FAINT));
            });
            return;
        }
        for f in &files {
            file_row(app, ui, f);
            ui.add_space(2.0);
        }
    });
}

/// 一个文件行：勾选 = 本次提交；点行 = 在工作区看它的 diff；右侧状态标签 + 放弃。
fn file_row(app: &mut App, ui: &mut Ui, f: &crate::model::FileChange) {
    let selected = app.selected.contains(&f.path);
    let (fg, bg) = match f.state {
        crate::model::FileState::Conflict => (t::DANGER, t::DANGER_SOFT),
        crate::model::FileState::New => (t::SUCCESS, t::SUCCESS_SOFT),
        crate::model::FileState::Deleted => (t::DANGER, t::DANGER_SOFT),
        crate::model::FileState::Untracked => (t::MUTED, t::SUNKEN),
        _ => (t::PRIMARY_DEEP, t::PRIMARY_SOFT),
    };
    let mut checked = selected;
    let fr = egui::Frame::new()
        .fill(if selected { t::PRIMARY_SOFT } else { t::SURFACE })
        .corner_radius(CornerRadius::same(9))
        .stroke(Stroke::new(
            1.0,
            if selected { Color32::from_rgb(0xC5, 0xD9, 0xFD) } else { t::BORDER },
        ))
        .inner_margin(Margin { left: 9, right: 9, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // 空 label 会让屏幕阅读器只念「复选框 已勾选」，不知道是哪个文件；
                // 视觉布局保持不变，用 widget_info 补上可读名称（复审 R-F5）
                let cb = ui.checkbox(&mut checked, "");
                cb.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::CheckBox,
                        true,
                        checked,
                        format!("{} {}", f.name, f.dir),
                    )
                });
                if cb.changed() {
                    if checked {
                        app.selected.insert(f.path.clone());
                    } else {
                        app.selected.remove(&f.path);
                    }
                }
                let avail = (ui.available_width() - 96.0).max(40.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new(elide_to_width(ui, &f.name, avail, 13.0)).size(13.0).color(t::TEXT));
                    if !f.dir.is_empty() {
                        ui.label(RichText::new(elide_to_width(ui, &f.dir, avail, 10.0)).size(10.0).color(t::FAINT));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("放弃").size(10.5).color(t::FAINT)).frame(false))
                        .on_hover_text("把这个文件恢复到上次提交的样子")
                        .clicked()
                    {
                        app.confirm = Some(crate::app::Confirm {
                            title: "放弃这个文件的改动？".into(),
                            body: format!("{}\n\n这些改动会永久丢失，无法找回。", f.path),
                            ok: "放弃改动".into(),
                            action: ConfirmAction::Discard(f.path.clone()),
                            from: app.origin(),
                        });
                    }
                    tag(ui, f.state.label(), fg, bg);
                });
            });
        });
    let row = fr.response.interact(Sense::click());
    if row.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if row.clicked() {
        app.select_file(f.path.clone(), f.state == crate::model::FileState::Untracked);
    }
}

/// 全宽底部动作栏（v2.3.1 加大留白与按钮）：写说明 → 提交 → 拉取 → 推送 一条链全在底部。
/// 第一行多行说明输入；第二行三个同高(38pt)大按钮 + 勾选计数提示，互不挤压。
fn action_bar(app: &mut App, ui: &mut Ui) {
    ui.set_width(ui.available_width());
    let w = ui.available_width();
    let te = egui::TextEdit::multiline(&mut app.msg)
        .hint_text("写一句这次改了什么，例如：修复登录按钮点了没反应")
        .desired_rows(2)
        .desired_width(w)
        .margin(Margin::symmetric(10, 8));
    ui.add(te);
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let n = app.selected.len();
        let label = if n == 0 { "提交".to_string() } else { format!("提交 {} 个文件", n) };
        let enabled = n > 0 && !app.msg.trim().is_empty();
        let btn = egui::Button::new(RichText::new(&label).size(13.5).color(Color32::WHITE).strong())
            .fill(if enabled { t::PRIMARY } else { t::BORDER_STRONG })
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(9))
            .min_size(Vec2::new(190.0, 38.0));
        if ui.add(btn).clicked() && enabled {
            app.do_commit();
        }
        sync_actions(app, ui);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(format!("已勾选 {} 个文件 · Ctrl+Enter 提交", n)).size(11.0).color(t::FAINT));
        });
    });
}

/// 历史视图（侧栏内）：提交列表，点一条在主工作区看详情 + diff。
fn history_list(app: &mut App, ui: &mut Ui) {
    let commits = app.commits.clone();
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} 条提交", commits.len())).size(11.0).color(t::FAINT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.add(egui::Button::new(RichText::new("刷新").size(11.0).color(t::MUTED)).frame(false)).clicked() {
                app.refresh();
            }
        });
    });
    ui.add_space(4.0);
    if commits.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("还没有任何提交").size(12.5).color(t::MUTED));
            ui.label(RichText::new("在「更改」里勾选文件、写一句话，就能创建第一条记录").size(11.0).color(t::FAINT));
        });
        return;
    }

    let h = ui.available_height();
    egui::ScrollArea::vertical().max_height(h).auto_shrink([false, false]).show(ui, |ui| {
        for c in &commits {
            commit_row(app, ui, c);
            ui.add_space(2.0);
        }
    });
}

/// 一条提交：标题 + 作者/时间/短哈希；选中高亮，点击看详情。
fn commit_row(app: &mut App, ui: &mut Ui, c: &Commit) {
    let selected = app.sel_commit.as_deref() == Some(c.hash.as_str());
    let resp = egui::Frame::new()
        .fill(if selected { t::PRIMARY_SOFT } else { Color32::TRANSPARENT })
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin { left: 8, right: 8, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(elide(&c.subject, 42)).size(12.8).color(t::TEXT));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} · {} · {}", elide(&c.author, 10), c.date, c.short))
                            .size(10.5)
                            .color(t::FAINT),
                    );
                });
                // v2.3：不点进去也能看出这条提交「改了哪些、改了多少」
                if !c.files.is_empty() {
                    let add: usize = c.files.iter().map(|f| f.added).sum();
                    let del: usize = c.files.iter().map(|f| f.deleted).sum();
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(format!("+{add}")).size(10.5).color(t::SUCCESS));
                        ui.label(RichText::new(format!("−{del}")).size(10.5).color(t::DANGER));
                        ui.label(RichText::new(format!("· {} 文件", c.files.len())).size(10.5).color(t::FAINT));
                    });
                }
            });
        })
        .response;
    let r = resp.interact(Sense::click());
    if r.hovered() && !selected {
        ui.painter().rect_filled(
            r.rect,
            CornerRadius::same(9),
            Color32::from_rgba_unmultiplied(0, 0, 0, 6),
        );
    }
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.clicked() {
        app.select_commit(c.hash.clone());
    }
}

// ------------------------------------------------------------------ 访问条 + 主工作区

/// 访问条：远程 / 上游 / 凭据常驻一行（「无黑箱」），次要信息进 hover。
/// 替代 v2.1 右栏顶部的「仓库访问」卡片——更改 / 历史两个视图下都可见，且不吃一整栏宽度。
fn access_strip(app: &mut App, ui: &mut egui::Ui) {
    let (remote, upstream, ahead, behind) = match &app.repo {
        Some(r) => (r.snap.remote_url.clone(), r.snap.upstream.clone(), r.snap.ahead, r.snap.behind),
        None => (None, None, 0, 0),
    };
    let saved = app.cred_saved;
    // 凭据 hover：把「哪台主机、哪个账号、还有几个仓库共用」讲清楚（3-17）
    let cred_hover = match app.cred_key_now.clone() {
        Some(k) => {
            let mut s = match (app.cred_user_now.clone(), saved) {
                (Some(u), true) => format!("{k} · 账号 {u}"),
                (_, true) => k.clone(),
                (_, false) => format!("{k}（登录一次后，同主机其他仓库也会用它）"),
            };
            if saved && app.cred_shared_with > 0 {
                s.push_str(&format!(" · 列表里另有 {} 个仓库共用", app.cred_shared_with));
            }
            s.push_str("\n登录信息按「协议 + 主机 + 端口」保存：换仓库不用重新登录，换服务器才需要。");
            s
        }
        None => "还没有远程地址；先点左侧「填写地址」关联远程仓库".to_string(),
    };
    egui::Panel::top("access_strip")
        .exact_size(46.0)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(t::SURFACE).inner_margin(Margin { left: 16, right: 16, top: 0, bottom: 0 }))
        .show(ui, |ui| {
            let bottom = ui.max_rect().bottom();
            ui.painter().hline(ui.max_rect().x_range(), bottom - 0.5, Stroke::new(1.0, t::BORDER));
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let total = ui.available_width();
                // ── 远程
                ui.label(RichText::new("远程").size(11.0).color(t::MUTED));
                match &remote {
                    Some(u) => {
                        let url_budget = (total * 0.34).max(120.0);
                        let lab = ui.label(
                            RichText::new(elide_to_width(ui, &safe_url(u), url_budget, 11.0))
                                .size(11.0)
                                .color(t::PRIMARY_DEEP),
                        );
                        let others = app.repo.as_ref().map(|r| r.snap.remotes.clone()).unwrap_or_default();
                        let mut hover = safe_url(u);
                        if others.len() > 1 {
                            hover.push_str(&format!("\n远程名：{}（这里显示 origin，没有 origin 时用第一个）", others.join(" / ")));
                        }
                        if let Some(h) = &app.cred_helper {
                            hover.push_str(&format!("\n凭据助手：{h}"));
                        }
                        lab.on_hover_text(hover);
                        if ui.add(btn_outline("修改")).clicked() {
                            app.open_remote_dialog();
                        }
                    }
                    None => {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("未关联远程仓库 — 点这里填写地址").size(12.0).strong().color(t::DANGER),
                                )
                                .fill(t::DANGER_SOFT)
                                .stroke(Stroke::new(1.0, Color32::from_rgb(0xF3, 0xC9, 0xC9)))
                                .corner_radius(CornerRadius::same(7))
                                .min_size(Vec2::new(0.0, 26.0)),
                            )
                            .clicked()
                        {
                            app.open_remote_dialog();
                        }
                    }
                }
                // ── 上游（有则显示）
                if let Some(up) = &upstream {
                    ui.label(RichText::new("·").size(11.0).color(t::FAINT));
                    let line = format!("{up}（领先 {ahead} · 落后 {behind}）");
                    ui.label(
                        RichText::new(elide_to_width(ui, &line, (total * 0.22).max(90.0), 11.0))
                            .size(11.0)
                            .color(t::FAINT),
                    );
                }
                // ── 凭据（靠右）
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if saved {
                        if ui.add(btn_faint("清除")).clicked() {
                            app.clear_cred();
                        }
                        ui.add_space(4.0);
                        if ui.add(btn_outline("修改")).on_hover_text("重新登录 / 换账号").clicked() {
                            app.open_cred_dialog();
                        }
                        ui.add_space(4.0);
                        chip(ui, "已保存登录信息", t::SUCCESS, t::SUCCESS_SOFT)
                            .on_hover_text(cred_hover.clone());
                    } else {
                        let login = egui::Button::new(RichText::new("登录").size(12.5).strong().color(Color32::WHITE))
                            .fill(t::PRIMARY)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(64.0, 28.0));
                        if ui.add(login).clicked() {
                            app.open_cred_dialog();
                        }
                        ui.add_space(4.0);
                        chip(ui, "凭据未保存", t::WARN, t::WARN_SOFT)
                            .on_hover_text(cred_hover.clone());
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("凭据").size(12.0).color(t::MUTED));
                    // 地址内嵌用户名与保存账号不一致 → 警示图标（3-9），详情进 hover
                    if let (Some(raw), Some(me)) = (remote.as_deref(), app.cred_user_now.clone()) {
                        if let Some(u) = git::remote_user(raw) {
                            if !me.is_empty() && !u.eq_ignore_ascii_case(&me) {
                                warn_badge(ui).on_hover_text(format!(
                                    "地址里的用户名是 {u}，保存的账号是 {me}。git 会优先用地址里的用户名认证；点「修改」去掉地址里的 user@，或重新登录成这个用户名"
                                ));
                            }
                        }
                    }
                });
            });
        });
}

///  amber 三角警示图标（自绘，避免依赖字体里的 emoji 字形出现方块）
fn warn_badge(ui: &mut Ui) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let tri = vec![
        egui::pos2(c.x, rect.top() + 1.0),
        egui::pos2(rect.right() - 1.0, rect.bottom() - 2.0),
        egui::pos2(rect.left() + 1.0, rect.bottom() - 2.0),
    ];
    p.add(egui::Shape::convex_polygon(tri, t::WARN, Stroke::NONE));
    p.text(c + Vec2::new(0.0, 2.0), Align2::CENTER_CENTER, "!", FontId::proportional(9.0), Color32::WHITE);
    resp
}

/// 主工作区：占满侧栏以外的全部宽度。更改视图看文件 diff，历史视图看提交详情 + diff。
fn workspace(app: &mut App, ui: &mut Ui) {
    match app.tab {
        RepoTab::Changes => file_view(app, ui),
        RepoTab::History => commit_view(app, ui),
    }
}

/// 更改视图的工作区：选中文件的头 + 逐行 diff；未选中给明确指引。
fn file_view(app: &mut App, ui: &mut Ui) {
    let Some(path) = app.sel_file.clone() else {
        let has_files = app.repo.as_ref().map(|r| !r.snap.files.is_empty()).unwrap_or(false);
        if has_files {
            empty_state(ui, "点左侧的文件名", "这里会显示它具体改了什么");
        } else {
            empty_state(ui, "工作区很干净", "没有待提交的改动；改过的文件会自动出现在左侧");
        }
        return;
    };
    let file = app.repo.as_ref().and_then(|r| r.snap.files.iter().find(|f| f.path == path).cloned());
    let Some(f) = file else {
        app.sel_file = None;
        return;
    };
    egui::Frame::new()
        .fill(t::SURFACE)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0, t::BORDER))
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&f.name).size(14.0).strong().color(t::TEXT));
                tag(ui, f.state.label(), t::PRIMARY_DEEP, t::PRIMARY_SOFT);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(egui::Button::new(RichText::new("× 关闭").size(11.0)).frame(false)).clicked() {
                        app.sel_file = None;
                        app.file_diff.clear();
                    }
                });
            });
            if !f.dir.is_empty() {
                ui.label(RichText::new(&f.dir).size(10.0).color(t::FAINT));
            }
        });
    ui.add_space(6.0);
    let diff = app.file_diff.clone();
    diff_body(ui, &diff, &f.path);
}

/// 历史视图的工作区：选中提交的头（refs/标题/作者/时间/哈希）+ diff。
fn commit_view(app: &mut App, ui: &mut Ui) {
    let commit: Option<Commit> =
        app.sel_commit.as_ref().and_then(|h| app.commits.iter().find(|c| &c.hash == h).cloned());
    let Some(c) = commit else {
        if app.commits.is_empty() {
            empty_state(ui, "还没有任何提交", "在「更改」里勾选文件、写一句话，就能创建第一条记录");
        } else {
            empty_state(ui, "点左侧的一条提交", "这里会显示它具体改了什么");
        }
        return;
    };
    egui::Frame::new()
        .fill(t::SURFACE)
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0, t::BORDER))
        .inner_margin(12)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let refs = c.refs.replace("HEAD -> ", "");
            if !refs.is_empty() {
                ui.horizontal(|ui| {
                    tag(ui, &refs, t::PRIMARY_DEEP, t::PRIMARY_SOFT);
                });
                ui.add_space(2.0);
            }
            ui.label(RichText::new(&c.subject).size(14.0).strong().color(t::TEXT));
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!("{} · {} · {}", c.author, c.date, c.short)).size(10.5).color(t::FAINT),
            );
        });
    ui.add_space(6.0);
    // v2.3：改动文件清单（路径 + 增减行数），先看清「动了哪些文件」再读 diff。
    if !c.files.is_empty() {
        egui::Frame::new()
            .fill(t::SURFACE)
            .corner_radius(CornerRadius::same(12))
            .stroke(Stroke::new(1.0, t::BORDER))
            .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("改动了 {} 个文件", c.files.len())).size(11.0).color(t::MUTED));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(120.0).auto_shrink([false, true]).show(ui, |ui| {
                    for f in &c.files {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(RichText::new(format!("+{}", f.added)).size(11.0).monospace().color(t::SUCCESS));
                            ui.label(RichText::new(format!("−{}", f.deleted)).size(11.0).monospace().color(t::DANGER));
                            ui.label(RichText::new(&f.path).size(11.5).monospace().color(t::TEXT));
                        });
                    }
                });
            });
        ui.add_space(6.0);
    }
    let diff = app.diff.clone();
    diff_body(ui, &diff, "");
}

/// 逐行彩色 diff（虚拟化滚动）。v2.3：加旧/新行号槽 + 轻量语法高亮 + 更清晰增删配色。
fn diff_body(ui: &mut Ui, diff: &str, lang_hint: &str) {
    let lines = parse_diff(diff, lang_hint);
    let inner_w = ui.available_width() - 12.0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 17.0, lines.len().max(1), |ui, range| {
        for i in range {
            diff_line(ui, &lines[i], inner_w);
        }
        if lines.is_empty() {
            ui.label(RichText::new("（没有可显示的差异）").size(12.0).color(t::MUTED));
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
enum DKind { Header, Hunk, Add, Del, Ctx }

struct DLine {
    old: Option<u32>,
    new: Option<u32>,
    kind: DKind,
    text: String,
    lang: &'static str,
}

/// 把 unified diff 解析成带行号/语言/类型的行序列。
fn parse_diff(diff: &str, lang_hint: &str) -> Vec<DLine> {
    let mut out = Vec::new();
    let mut old: u32 = 0;
    let mut new: u32 = 0;
    let mut lang = crate::highlight::lang_of(lang_hint);
    let hint = lang;
    for line in diff.lines() {
        if line.starts_with("diff --git") {
            // 从 b/ 路径认语言；多文件 diff 每段各自高亮
            if let Some(p) = line.split(" b/").nth(1) {
                lang = crate::highlight::lang_of(p);
            }
            out.push(DLine { old: None, new: None, kind: DKind::Header, text: line.to_string(), lang });
        } else if line.starts_with("+++") || line.starts_with("---") || line.starts_with("index ") || line.starts_with("new file") || line.starts_with("deleted file") || line.starts_with("similarity") || line.starts_with("rename") {
            out.push(DLine { old: None, new: None, kind: DKind::Header, text: line.to_string(), lang });
        } else if line.starts_with("@@") {
            // @@ -a,b +c,d @@
            let nums: Vec<u32> = line
                .split(['-', '+', ',', ' '])
                .filter_map(|s| s.parse().ok())
                .collect();
            old = nums.first().copied().unwrap_or(1);
            new = nums.get(1).copied().unwrap_or(1);
            out.push(DLine { old: None, new: None, kind: DKind::Hunk, text: line.to_string(), lang });
        } else if let Some(rest) = line.strip_prefix('+') {
            out.push(DLine { old: None, new: Some(new), kind: DKind::Add, text: rest.to_string(), lang });
            new += 1;
        } else if let Some(rest) = line.strip_prefix('-') {
            out.push(DLine { old: Some(old), new: None, kind: DKind::Del, text: rest.to_string(), lang });
            old += 1;
        } else {
            let rest = line.strip_prefix(' ').unwrap_or(line);
            out.push(DLine { old: Some(old), new: Some(new), kind: DKind::Ctx, text: rest.to_string(), lang: if lang == "plain" { hint } else { lang } });
            old += 1;
            new += 1;
        }
    }
    out
}

/// 工作区空状态：一句主指引 + 一句副说明，告诉新手下一步点哪里。
fn empty_state(ui: &mut Ui, title: &str, sub: &str) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(14.0).color(t::MUTED));
        ui.add_space(4.0);
        ui.label(RichText::new(sub).size(11.5).color(t::FAINT));
    });
}

/// 画一行 diff：左两列旧/新行号槽 + 语法高亮代码；增删行整行底色更清晰。
fn diff_line(ui: &mut Ui, dl: &DLine, width: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 17.0), Sense::hover());
    let bg = match dl.kind {
        DKind::Add => Some(t::DIFF_ADD_BG),
        DKind::Del => Some(t::DIFF_DEL_BG),
        DKind::Hunk => Some(t::PRIMARY_SOFT),
        DKind::Header => Some(t::SUNKEN),
        DKind::Ctx => None,
    };
    if let Some(bg) = bg {
        ui.painter().rect_filled(rect, CornerRadius::same(0), bg);
    }
    // 行号槽：旧行号右对齐到 x+30，新行号右对齐到 x+62；代码从 x+70 起
    let gutter = FontId::monospace(10.0);
    let gcol = t::FAINT;
    if let Some(o) = dl.old {
        ui.painter().text(rect.left_top() + Vec2::new(30.0, 2.0), egui::Align2::RIGHT_TOP, o.to_string(), gutter.clone(), gcol);
    }
    if let Some(n) = dl.new {
        ui.painter().text(rect.left_top() + Vec2::new(62.0, 2.0), egui::Align2::RIGHT_TOP, n.to_string(), gutter, gcol);
    }
    // 增删行在代码前补一个 +/- 记号，色盲也能区分
    let code_x = rect.left() + 70.0;
    let (mark, mark_col) = match dl.kind {
        DKind::Add => ("+", t::DIFF_ADD_FG),
        DKind::Del => ("-", t::DIFF_DEL_FG),
        _ => ("", t::TEXT),
    };
    if !mark.is_empty() {
        ui.painter().text(rect.left_top() + Vec2::new(66.0, 1.0), egui::Align2::LEFT_TOP, mark, FontId::monospace(11.0), mark_col);
    }
    if dl.text.is_empty() {
        return;
    }
    let base_fg = match dl.kind {
        DKind::Hunk => t::DIFF_HUNK,
        DKind::Header => t::FAINT,
        _ => t::TEXT,
    };
    if dl.kind == DKind::Hunk || dl.kind == DKind::Header {
        let g = ui.painter().layout_no_wrap(dl.text.clone(), FontId::monospace(11.0), base_fg);
        ui.painter().galley(egui::Pos2::new(code_x, rect.top() + 1.0), g, base_fg);
        return;
    }
    // 代码行：语法高亮（注释/字符串/数字/关键字），其余用基色
    let spans = crate::highlight::spans(dl.lang, &dl.text);
    let mut job = egui::text::LayoutJob::default();
    for (text, color) in spans {
        let fg = if color == t::TEXT { base_fg } else { color };
        job.append(&text, 0.0, egui::TextFormat { font_id: FontId::monospace(11.0), color: fg, ..Default::default() });
    }
    let g = ui.ctx().fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(egui::Pos2::new(code_x, rect.top() + 1.0), g, base_fg);
}

// ------------------------------------------------------------------ 弹层

pub fn open_picker(app: &mut App) {
    let cwd = app
        .repo
        .as_ref()
        .map(|r| r.root.clone())
        .unwrap_or_else(|| {
            std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).map(std::path::PathBuf::from).unwrap_or_default()
        });
    let mut p = Picker { cwd, input: String::new(), entries: Vec::new() };
    p.input = p.cwd.to_string_lossy().into_owned();
    load_entries(&mut p);
    app.picker = Some(p);
}

fn load_entries(p: &mut Picker) {
    let mut dirs: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&p.cwd) {
        for e in rd.flatten() {
            let path = e.path();
            // is_dir() 对失效符号链接返回 false，无需再单独判 is_symlink()（原条件为死代码）
            if !path.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            if name == "node_modules" || name == "target" || name == "__pycache__" {
                continue;
            }
            dirs.push((name, path));
        }
    }
    dirs.sort_by_key(|a| a.0.to_lowercase());
    p.entries = dirs;
}

fn go_dir(p: &mut Picker, dir: std::path::PathBuf) {
    p.cwd = dir;
    p.input = p.cwd.to_string_lossy().into_owned();
    load_entries(p);
}

pub fn overlays(app: &mut App, ctx: &egui::Context) {
    picker_window(app, ctx);
    clone_window(app, ctx);
    settings_window(app, ctx);
    remote_window(app, ctx);
    cred_window(app, ctx);
    confirm_window(app, ctx);
    log_window(app, ctx);
    toast_window(app, ctx);
}

fn picker_window(app: &mut App, ctx: &egui::Context) {
    if app.picker.is_none() {
        return;
    }
    let mut p = app.picker.take().unwrap();
    let mut close = false;
    let mut picked: Option<std::path::PathBuf> = None;
    let mut browse: Option<std::path::PathBuf> = None;

    egui::Window::new("选择文件夹")
        .collapsible(false)
        .resizable(false)
        .default_width(640.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(620.0);
            ui.horizontal(|ui| {
                if ui.button("↑ 上一级").clicked() {
                    if let Some(parent) = p.cwd.parent() {
                        browse = Some(parent.to_path_buf());
                    }
                }
                let r = ui.add(
                    egui::TextEdit::singleline(&mut p.input)
                        .desired_width(ui.available_width() - 10.0)
                        .hint_text("也可以直接粘贴路径，回车跳转"),
                );
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    browse = Some(std::path::PathBuf::from(p.input.trim()));
                }
            });

            ui.horizontal_wrapped(|ui| {
                let home =
                    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
                #[allow(unused_mut)]
                let mut quick: Vec<(String, String)> = vec![
                    ("主目录".into(), home.clone()),
                    ("桌面".into(), format!("{}/Desktop", home)),
                    ("文档".into(), format!("{}/Documents", home)),
                    ("下载".into(), format!("{}/Downloads", home)),
                ];
                #[cfg(target_os = "windows")]
                for letter in b'A'..=b'Z' {
                    let drive = format!("{}:\\", letter as char);
                    if std::path::Path::new(&drive).is_dir() {
                        quick.push((format!("{} 盘", letter as char), drive));
                    }
                }
                for (label, path) in quick {
                    if std::path::Path::new(&path).is_dir() && ui.small_button(&label).clicked() {
                        browse = Some(std::path::PathBuf::from(path));
                    }
                }
            });

            egui::Frame::new()
                .fill(t::SUNKEN)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0, t::BORDER))
                .inner_margin(6)
                .show(ui, |ui| {
                    ui.set_min_width(600.0);
                    ui.set_min_height(300.0);
                    egui::ScrollArea::vertical().max_height(300.0).auto_shrink([false, false]).show(ui, |ui| {
                        if p.entries.is_empty() {
                            ui.label(RichText::new("（没有子文件夹）").size(11.5).color(t::FAINT));
                        }
                        let entries = p.entries.clone();
                        for (name, path) in entries {
                            let is_repo = path.join(".git").exists();
                            let label =
                                if is_repo { format!("{}/    （Git 仓库）", name) } else { format!("{}/", name) };
                            if ui.add(egui::Button::new(RichText::new(label).size(12.5)).frame(false)).clicked() {
                                browse = Some(path.clone());
                            }
                        }
                    });
                });

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("当前：{}", p.cwd.display())).size(10.5).color(t::FAINT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn =
                        egui::Button::new(RichText::new("就用这个文件夹").size(13.0).color(Color32::WHITE).strong())
                            .fill(t::PRIMARY)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(140.0, 34.0));
                    if ui.add(btn).clicked() {
                        picked = Some(p.cwd.clone());
                    }
                    if ui.button("取消").clicked() {
                        close = true;
                    }
                });
            });
        });

    if let Some(dir) = browse {
        if dir.is_dir() {
            go_dir(&mut p, dir);
        } else {
            p.input = p.cwd.to_string_lossy().into_owned();
        }
    }
    app.picker = Some(p);
    if let Some(dir) = picked {
        app.picker = None;
        app.open_path(dir);
    } else if close || (app.confirm.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
        app.picker = None;
    }
}

fn clone_window(app: &mut App, ctx: &egui::Context) {
    if app.clone.is_none() {
        return;
    }
    let mut dlg = app.clone.take().unwrap();
    let mut close = false;
    let mut start = false;
    let mut browse = false;
    let mut paste_failed = false;

    egui::Window::new("克隆远程仓库")
        .collapsible(false)
        .resizable(false)
        .default_width(620.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(RichText::new("仓库地址（在仓库页面点绿色 Code 按钮复制，回来点「粘贴」）").size(11.5).color(t::MUTED));
            paste_failed |= text_field_with_paste(ui, &mut dlg.url, "https://github.com/用户名/项目名.git");
            ui.add_space(4.0);
            ui.label(RichText::new("保存到").size(11.5).color(t::MUTED));
            ui.horizontal(|ui| {
                let w = ui.available_width();
                ui.add(egui::TextEdit::singleline(&mut dlg.parent).desired_width(w - 80.0));
                if ui.button("浏览…").clicked() {
                    browse = true;
                }
            });
            if !dlg.url.trim().is_empty() {
                let name = crate::app::derive_name(&dlg.url);
                ui.label(
                    RichText::new(format!("将创建文件夹：{}/{}", dlg.parent.trim_end_matches('/'), name))
                        .size(10.5)
                        .color(t::FAINT),
                );
            }
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(t::SUNKEN)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_min_height(120.0);
                    egui::ScrollArea::vertical().max_height(120.0).stick_to_bottom(true).show(ui, |ui| {
                        if dlg.log.is_empty() {
                            ui.label(
                                RichText::new("点「开始克隆」后，这里会显示下载进度").size(11.0).color(t::FAINT),
                            );
                        }
                        for l in &dlg.log {
                            ui.label(RichText::new(l).size(10.5).monospace().color(t::MUTED));
                        }
                    });
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if dlg.running {
                    ui.add(egui::Spinner::new().size(14.0));
                    ui.label(RichText::new("正在克隆，请稍候…").size(11.5).color(t::MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn = egui::Button::new(RichText::new("开始克隆").size(13.5).color(Color32::WHITE).strong())
                        .fill(if dlg.running { t::BORDER_STRONG } else { t::PRIMARY })
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(110.0, 34.0));
                    if ui.add(btn).clicked() && !dlg.running {
                        start = true;
                    }
                    if ui.button("取消").clicked() {
                        close = true;
                    }
                });
            });
        });

    if browse {
        let parent = std::path::PathBuf::from(&dlg.parent);
        let mut p = Picker {
            cwd: if parent.is_dir() { parent } else { std::path::PathBuf::from(".") },
            input: dlg.parent.clone(),
            entries: Vec::new(),
        };
        load_entries(&mut p);
        app.picker = Some(p);
        app.clone = Some(dlg);
        return;
    }
    app.clone = Some(dlg);
    if start {
        app.start_clone();
    } else if close {
        app.clone = None;
    }
    if paste_failed {
        app.toast = Some(crate::app::Toast {
            text: "剪贴板里没有文本".into(),
            hint: "先复制仓库地址，再回来点「粘贴」".into(),
            ok: false, sticky: false,
            at: Instant::now(),
        });
    }
}

fn settings_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_settings {
        return;
    }
    let mut open = true;
    let mut save = false;
    egui::Window::new("设置")
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .open(&mut open)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("提交时显示的名字（会写进每条记录）").size(11.5).color(t::MUTED));
            let w = ui.available_width();
            ui.add(egui::TextEdit::singleline(&mut app.cfg.name).desired_width(w));
            ui.add_space(4.0);
            ui.label(RichText::new("邮箱").size(11.5).color(t::MUTED));
            ui.add(egui::TextEdit::singleline(&mut app.cfg.email).desired_width(w));
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!(
                    "Git 来源：{}",
                    match &app.git_path {
                        Some(p) => {
                            let bundled = crate::paths::bundled_git_candidates()
                                .iter()
                                .any(|c| c == p);
                            let kind = if bundled { "程序自带（便携）" } else { "电脑上安装的" };
                            format!("{kind} · {}", p.to_string_lossy())
                        }
                        None => "未找到".into(),
                    }
                ))
                .size(10.5)
                .color(t::FAINT),
            );
            ui.label(
                RichText::new("快捷键：Ctrl+O 打开文件夹 · Ctrl+L 运行记录 · Ctrl+Enter 提交")
                    .size(10.5)
                    .color(t::FAINT),
            );
            ui.add_space(6.0);
            // 版本与架构写在这里：用户反馈问题时照着念就能确认包对不对
            ui.label(
                RichText::new(format!("GitLite {} （{}）", crate::app::build_line(), crate::app::target_triple()))
                    .size(10.0)
                    .color(t::MUTED),
            );
            ui.label(
                RichText::new(format!(
                    "数据目录：{}",
                    elide_to_width(ui, &crate::paths::data_dir().to_string_lossy(), ui.available_width(), 10.0)
                ))
                .size(10.0)
                .color(t::FAINT),
            );
            ui.add_space(6.0);
            // Agent 操作提示：打开设置即可看到并一键复制给 agent（新人不用翻文档）
            egui::CollapsingHeader::new(
                RichText::new("Agent 操作提示（复制给 agent）").size(12.5).strong().color(t::TEXT),
            )
            .default_open(true)
            .show(ui, |ui| {
                let mut prompt = AGENT_PROMPT.to_string();
                egui::ScrollArea::vertical()
                    .max_height(130.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut prompt)
                                .interactive(false)
                                .desired_rows(6)
                                .desired_width(ui.available_width())
                                .margin(Margin::symmetric(8, 6)),
                        );
                    });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let copy = egui::Button::new(RichText::new("复制指令").size(12.5).strong().color(Color32::WHITE))
                        .fill(t::PRIMARY)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(110.0, 30.0));
                    if ui.add(copy).clicked() {
                        ctx.copy_text(prompt.clone());
                        app.toast_ok("已复制 agent 指令");
                    }
                    ui.label(
                        RichText::new("补上 exe 与仓库路径后整段发给 agent；详见 docs/AGENT-CLI.md")
                            .size(10.5)
                            .color(t::FAINT),
                    );
                });
            });
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn = egui::Button::new(RichText::new("保存").size(13.5).color(Color32::WHITE).strong())
                    .fill(t::PRIMARY)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(120.0, 34.0));
                if ui.add(btn).clicked() {
                    save = true;
                }
            });
        });
    if save {
        crate::app::save_config(&app.cfg);
        if !app.git_bin().is_empty() && (!app.cfg.name.is_empty() || !app.cfg.email.is_empty()) {
            let _ = git::set_identity(&app.git_bin(), &app.cfg.name, &app.cfg.email);
        }
        app.toast_ok("设置已保存");
        app.show_settings = false;
    } else if !open {
        app.show_settings = false;
    }
}

fn remote_window(app: &mut App, ctx: &egui::Context) {
    if !app.remote_dlg {
        return;
    }
    let mut open = true;
    let mut apply = false;
    let mut apply_push = false;
    let mut remove = false;
    let mut paste_failed = false;
    let cur = app.repo.as_ref().and_then(|r| r.snap.remote_url.clone());
    egui::Window::new("关联远程仓库")
        .collapsible(false)
        .resizable(false)
        .default_width(600.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(560.0);
            ui.label(
                RichText::new("粘贴仓库地址。没有仓库？先在 GitHub / Gitee 上建一个空的（不要勾选初始化 README）。")
                    .size(11.5)
                    .color(t::MUTED),
            );
            ui.add_space(4.0);
            paste_failed |=
                text_field_with_paste(ui, &mut app.remote_input, "https://github.com/用户名/项目.git");
            if let Some(c) = &cur {
                ui.label(RichText::new(format!("当前：{}", safe_url(c))).size(10.5).color(t::FAINT));
            }
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(t::SUNKEN)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("保存后可以点「保存并推送」。第一次推送需要登录：在仓库右侧「仓库访问 → 登录」里填账号和访问令牌。")
                            .size(10.5)
                            .color(t::MUTED),
                    );
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if cur.is_some()
                    && ui.add(egui::Button::new(RichText::new("解除关联").size(11.5)).frame(false)).clicked()
                {
                    remove = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let primary =
                        egui::Button::new(RichText::new("保存并推送").size(13.0).color(Color32::WHITE).strong())
                            .fill(t::PRIMARY)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(130.0, 34.0));
                    if ui.add(primary).clicked() {
                        apply_push = true;
                    }
                    if ui.button("只保存").clicked() {
                        apply = true;
                    }
                    if ui.button("取消").clicked() {
                        open = false;
                    }
                });
            });
        });
    if paste_failed {
        app.toast = Some(crate::app::Toast {
            text: "剪贴板里没有文本".into(),
            hint: "先复制仓库地址，再回来点「粘贴」".into(),
            ok: false, sticky: false,
            at: Instant::now(),
        });
    }
    if apply || apply_push {
        app.remote_dlg = false;
        app.apply_remote(apply_push);
    } else if remove {
        app.remote_dlg = false;
        app.confirm = Some(crate::app::Confirm {
            title: "解除远程关联？".into(),
            body: "只是不再和远程仓库关联，本地代码和提交记录不会丢。".into(),
            ok: "解除".into(),
            action: ConfirmAction::RemoveRemote,
            from: app.origin(),
        });
    } else if !open {
        app.remote_dlg = false;
    }
}

fn cred_window(app: &mut App, ctx: &egui::Context) {
    if !app.cred_dlg {
        return;
    }
    let mut open = true;
    let mut save = false;
    let mut verify = false;
    let mut paste_failed = false;
    let mut show_token = app.cred_show;
    let host = app
        .repo
        .as_ref()
        .and_then(|r| r.snap.remote_url.clone())
        .and_then(|u| git::remote_host(&u))
        .unwrap_or_default();
    egui::Window::new("登录远程仓库")
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(
                RichText::new(format!("要登录的主机：{}", if host.is_empty() { "（先填写远程地址）" } else { &host }))
                    .size(11.5)
                    .color(t::MUTED),
            );
            ui.add_space(6.0);
            ui.label(RichText::new("用户名").size(11.0).color(t::MUTED));
            paste_failed |= text_field_with_paste(ui, &mut app.cred_user, "例如 your-name 或邮箱");
            ui.add_space(4.0);
            ui.label(RichText::new("密码 / 访问令牌（Ctrl+V 或点「粘贴」）").size(11.0).color(t::MUTED));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 190.0).max(160.0);
                ui.add_sized(
                    [w, 26.0],
                    egui::TextEdit::singleline(&mut app.cred_token).password(!show_token),
                );
                if ui.small_button(if show_token { "隐藏" } else { "显示" }).clicked() {
                    show_token = !show_token;
                }
                if ui.small_button("粘贴").on_hover_text("从剪贴板粘贴令牌").clicked() {
                    paste_failed |= !crate::clipboard::paste_into(&mut app.cred_token);
                }
                if ui.small_button("清空").clicked() {
                    app.cred_token.clear();
                }
            });
            ui.add_space(6.0);
            egui::Frame::new()
                .fill(t::SUNKEN)
                .corner_radius(CornerRadius::same(8))
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("GitHub / Gitee 不接受登录密码，要用「个人访问令牌」：\nGitHub → Settings → Developer settings → Personal access tokens → 生成（勾选 repo）。\n保存后写在程序目录 data/credentials，不会上传。")
                            .size(10.5)
                            .color(t::MUTED),
                    );
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("打开 GitHub 令牌页面").size(10.5)).frame(false)).clicked()
                        {
                            git::open_url("https://github.com/settings/tokens");
                        }
                        if ui.add(egui::Button::new(RichText::new("打开 Gitee 令牌页面").size(10.5)).frame(false)).clicked()
                        {
                            git::open_url("https://gitee.com/profile/personal_access_tokens");
                        }
                    });
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("先测一下能不能连上").on_hover_text("拿当前填的信息实测一次远程访问，不用等推送报错").clicked() {
                    verify = true;
                }
                if app.verifying {
                    ui.add(egui::Spinner::new().size(12.0));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn = egui::Button::new(RichText::new("保存").size(13.0).color(Color32::WHITE).strong())
                        .fill(t::PRIMARY_DEEP)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(100.0, 34.0));
                    if ui.add(btn).clicked() {
                        save = true;
                    }
                    if ui.button("取消").clicked() {
                        open = false;
                    }
                });
            });
        });
    app.cred_show = show_token;
    if verify {
        app.save_and_verify();
    }
    if paste_failed {
        app.toast = Some(crate::app::Toast {
            text: "剪贴板里没有文本".into(),
            hint: "先复制令牌（网页上点复制），再回来点「粘贴」".into(),
            ok: false, sticky: false,
            at: Instant::now(),
        });
    }
    if save {
        app.save_cred();
    } else if !open {
        app.cred_dlg = false;
    }
}

/// 单行输入框 + 右侧「粘贴」按钮；返回是否粘贴失败（剪贴板没文本）
fn text_field_with_paste(ui: &mut Ui, value: &mut String, hint: &str) -> bool {
    let mut failed = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 52.0).max(160.0);
        ui.add_sized([w, 26.0], egui::TextEdit::singleline(value).hint_text(hint));
        if ui.small_button("粘贴").on_hover_text("从剪贴板粘贴").clicked() {
            failed = !crate::clipboard::paste_into(value);
        }
    });
    failed
}

fn confirm_window(app: &mut App, ctx: &egui::Context) {
    if app.confirm.is_none() {
        return;
    }
    let c = app.confirm.take().unwrap();
    // 这个确认框是针对另一个仓库弹的（中途换了仓库）→ 直接作废，
    // 否则"放弃改动/解除关联"会落到现在这个仓库上
    if let Some(from) = &c.from {
        if !app.is_origin(from) {
            app.toast_ok("已切换到别的仓库，上一个确认操作已取消");
            return;
        }
    }
    let mut ok = false;
    let mut cancel = false;
    egui::Window::new(c.title.as_str())
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(&c.body).size(12.5).color(t::TEXT));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new(&c.ok).size(13.0).color(Color32::WHITE))
                                .fill(t::DANGER)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(8))
                                .min_size(Vec2::new(96.0, 32.0)),
                        )
                        .clicked()
                    {
                        ok = true;
                    }
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                });
            });
        });
    if ok {
        match c.action {
            ConfirmAction::Discard(path) => app.do_discard(path),
            ConfirmAction::InitRepo(path) => {
                let bin = app.git_bin();
                match git::init_repo(&bin, &path) {
                    Ok(_) => {
                        app.toast_ok("已创建仓库");
                        app.load_repo(path);
                    }
                    Err(e) => app.toast_err(e),
                }
            }
            ConfirmAction::RemoveRemote => app.do_remove_remote(),
        }
    } else if cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        // 关闭
    } else {
        app.confirm = Some(c);
    }
}

/// 运行记录：每一次 git 操作的原貌，含完整命令行与原始输出
fn log_window(app: &mut App, ctx: &egui::Context) {
    if !app.show_log {
        return;
    }
    let mut open = true;
    egui::Window::new("运行记录")
        .open(&mut open)
        .default_width(680.0)
        .default_height(520.0)
        .resizable(true)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("每一次 git 操作都会记在这里，并保存到 data/logs/")
                        .size(10.5)
                        .color(t::MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("清空本窗口").clicked() {
                        runlog::clear_session();
                    }
                    if ui.button("打开日志目录").clicked() {
                        let _ = crate::paths::ensure_data_dir();
                        git::open_folder(&crate::paths::logs_dir());
                    }
                    if ui.button("复制全部").on_hover_text("把当前所有记录复制成文本，方便发给别人帮忙看").clicked() {
                        let all: String = runlog::entries()
                            .iter()
                            .map(|e| {
                                format!(
                                    "[{}] {}（{}，退出码 {}，{} ms）\n  {}\n",
                                    e.time,
                                    e.action,
                                    if e.ok { "成功" } else { "失败" },
                                    e.code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                                    e.ms,
                                    e.command
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(all);
                    }
                });
            });
            ui.separator();
            let entries = runlog::entries();
            if entries.is_empty() {
                ui.label(RichText::new("还没有操作记录").size(12.0).color(t::FAINT));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for e in &entries {
                    let (fg, bg) = if e.ok { (t::SUCCESS, t::SUCCESS_SOFT) } else { (t::DANGER, t::DANGER_SOFT) };
                    egui::Frame::new()
                        .fill(t::SURFACE)
                        .corner_radius(CornerRadius::same(8))
                        .stroke(Stroke::new(1.0, t::BORDER))
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&e.time).size(10.5).monospace().color(t::FAINT));
                                ui.label(RichText::new(&e.action).size(12.0).strong().color(t::TEXT));
                                tag(
                                    ui,
                                    if e.ok { "成功" } else { "失败" },
                                    fg,
                                    bg,
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "退出码 {} · {} ms",
                                        e.code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
                                        e.ms
                                    ))
                                    .size(10.0)
                                    .color(t::FAINT),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&e.command).size(10.5).monospace().color(t::MUTED));
                                if ui
                                    .add(egui::Button::new(RichText::new("复制").size(10.0)).frame(false))
                                    .on_hover_text("复制这条命令")
                                    .clicked()
                                {
                                    ui.ctx().copy_text(e.command.clone());
                                }
                            });
                            let has_out = !e.stdout.trim().is_empty() || !e.stderr.trim().is_empty();
                            if has_out {
                                egui::CollapsingHeader::new(RichText::new("原始输出").size(10.5).color(t::PRIMARY_DEEP))
                                    .id_salt(format!("out-{}", e.id))
                                    .show(ui, |ui| {
                                        if !e.stdout.trim().is_empty() {
                                            ui.label(RichText::new(&e.stdout).size(10.0).monospace().color(t::TEXT));
                                        }
                                        if !e.stderr.trim().is_empty() {
                                            ui.label(
                                                RichText::new(&e.stderr).size(10.0).monospace().color(t::DANGER),
                                            );
                                        }
                                    });
                            }
                        });
                    ui.add_space(4.0);
                }
            });
        });
    if !open {
        app.show_log = false;
    }
}

fn toast_window(app: &mut App, ctx: &egui::Context) {
    let Some(toast) = &app.toast else { return };
    let (text, hint, ok) = (toast.text.clone(), toast.hint.clone(), toast.ok);
    let mut close = false;
    let mut open_log = false;
    // 固定 Id：Id::unique 每帧都是新 Id，toast 会被当成新窗口重新定位/重放动画
    #[allow(deprecated)]
    let id = egui::Id::new("gitlite_toast");
    egui::Area::new(id)
        .anchor(Align2::CENTER_BOTTOM, [0.0, -44.0])
        .interactable(!ok)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(if ok { Color32::from_rgb(0x1B, 0x25, 0x33) } else { Color32::from_rgb(0x8A, 0x1F, 0x1F) })
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin { left: 14, right: 14, top: 9, bottom: 9 })
                .show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.add(
                                egui::Label::new(RichText::new(text).size(12.5).color(Color32::WHITE))
                                    .wrap_mode(egui::TextWrapMode::Extend),
                            );
                            if !hint.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(hint)
                                            .size(11.0)
                                            .color(Color32::from_rgb(0xC8, 0xD0, 0xDA)),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                        if !ok {
                            // 失败提示不自动消失：给用户 buttons，看完自己关
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                if ui
                                    .add(egui::Button::new(RichText::new("运行记录").size(11.0)).frame(false))
                                    .on_hover_text("看这一步 git 的完整命令与输出")
                                    .clicked()
                                {
                                    open_log = true;
                                }
                                if ui.add(egui::Button::new(RichText::new("知道了").size(11.0)).frame(false)).clicked() {
                                    close = true;
                                }
                            });
                        }
                    });
                });
        });
    if open_log {
        app.show_log = true;
    }
    if close {
        app.toast = None;
    }
}

#[cfg(test)]
mod tests {
    use super::{elide, elide_by_measure, safe_url};

    /// 令牌绝不能出现在界面上（安全约定）：一旦改坏就是凭据泄漏
    #[test]
    fn safe_url_hides_credentials() {
        assert_eq!(safe_url("https://user:tok@github.com/a/b.git"), "https://***@github.com/a/b.git");
        assert_eq!(safe_url("http://git.example.com:3000/git/x"), "http://git.example.com:3000/git/x");
        // auth 段里带 / 的畸形串不能被误剥
        assert_eq!(safe_url("https://a/b@c"), "https://a/b@c");
        assert_eq!(safe_url(""), "");
    }

    /// 宽度截断的边界（复审 S-C/R-F4）：必须"测出来的宽度"而不是"猜出来的字数"
    #[test]
    fn elide_by_measure_boundaries() {
        let m = |t: &str| t.chars().count() as f32 * 13.0;
        assert_eq!(elide_by_measure("中文中文中文", 40.0, &m), "中文…");
        assert_eq!(elide_by_measure("中文中文中文", 13.0, &m), "…");
        assert_eq!(elide_by_measure("中文中文中文", 4.0, &m), "", "连省略号都放不下时返回空");
        assert_eq!(elide_by_measure("中文", 26.0, &m), "中文", "恰好放得下不截断");
        assert_eq!(elide_by_measure("", 100.0, &m), "");
        // 长 ASCII：旧版 6px 快速路径会整串放行导致溢出，这里必须截断且不超宽
        let a = |t: &str| t.chars().count() as f32 * 8.0;
        let long = "a".repeat(80);
        let got = elide_by_measure(&long, 620.0, &a);
        assert!(got.ends_with('…'), "超宽必须加省略号：{got}");
        assert!(a(&got) <= 620.0, "截断后宽度必须不超过预算");
    }

    #[test]
    fn elide_counts_chars_not_bytes() {
        assert_eq!(elide("中文提交信息", 4), "中文提…");
        assert_eq!(elide("abc", 10), "abc");
        assert_eq!(elide("abcdef", 1), "…");
        assert_eq!(elide("中文", 0), "…");
    }
}

// ------------------------------------------------------------------ 无头 UI 布局测试
//
// 补 DEFECTS B-P3/W-P3：UI 层此前零自动化，窄窗遮挡这类缺陷全靠一次性截图。
// 这里用 egui 无头渲染（不起窗口、不调 git、不碰真实仓库），直接断言「画出来的东西」：
// 关键控件在不在、导航切换对不对、窄窗下有没有画出界。与真实启动共用 App::init。
#[cfg(test)]
mod layout_tests {
    use crate::app::{App, RepoTab, Screen};
    use crate::model::{BranchInfo, Commit, FileChange, FileState, FileStat, Repo, Snapshot};
    use crate::paths;
    use egui::{Pos2, Rect, Vec2};

    /// 造一个带 2 个改动文件 + 2 条提交的仓库状态（纯内存，不触碰真实 git / 磁盘仓库）
    fn setup_repo(app: &mut App, tab: RepoTab) {
        let files = vec![
            FileChange::new("src/main.rs".into(), FileState::Modified),
            FileChange::new("README.md".into(), FileState::New),
        ];
        let commits = vec![
            Commit {
                hash: "a1".into(),
                short: "a1".into(),
                author: "destiny".into(),
                date: "2026-12-19".into(),
                subject: "第一次提交".into(),
                refs: "HEAD -> main".into(),
                files: vec![FileStat { path: "x".into(), added: 1, deleted: 1 }],
            },
            Commit {
                hash: "b2".into(),
                short: "b2".into(),
                author: "destiny".into(),
                date: "2026-12-18".into(),
                subject: "初始化".into(),
                refs: String::new(),
                files: vec![FileStat { path: "y".into(), added: 2, deleted: 0 }],
            },
        ];
        let snap = Snapshot {
            branch: "main".into(),
            upstream: Some("origin/main".into()),
            ahead: 2,
            behind: 0,
            detached: false,
            has_commits: true,
            remote_url: Some("http://git.example.com:3000/git/demo.git".into()),
            remotes: vec!["origin".into()],
            files,
            commits: commits.clone(),
            branches: vec![BranchInfo { name: "main".into(), current: true }],
        };
        app.repo = Some(Repo { root: "D:/demo".into(), name: "demo".into(), snap });
        app.screen = Screen::Repo;
        app.tab = tab;
        app.commits = commits;
        app.branches = vec![BranchInfo { name: "main".into(), current: true }];
        app.selected = app.repo.as_ref().unwrap().snap.files.iter().map(|f| f.path.clone()).collect();
        app.cred_saved = true;
        app.cred_key_now = Some("http://git.example.com:3000".into());
        app.cred_user_now = Some("git".into());
        match tab {
            RepoTab::Changes => {
                app.sel_file = Some("src/main.rs".into());
                app.file_diff = "diff --git a/src/main.rs b/src/main.rs\n@@ -1 +1 @@\n-old\n+new\n".into();
            }
            RepoTab::History => {
                app.sel_commit = Some("a1".into());
                app.diff = "diff --git a/x b/x\n@@ -1 +1 @@\n-old\n+new\n".into();
            }
        }
    }

    /// 无头渲染一帧：与 eframe::App::ui 相同的调用顺序（顶栏→状态栏→欢迎/仓库）
    fn render(app: &mut App, size: Vec2) -> egui::FullOutput {
        let ctx = app.ctx.clone();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        ctx.begin_pass(raw);
        // eframe 给 app.ui 的就是一个覆盖整屏的根 Ui；这里照造一个
        let rect = Rect::from_min_size(Pos2::ZERO, size);
        let mut ui = egui::Ui::new(ctx.clone(), egui::Id::unique("gitlite_ui_test_root"), egui::UiBuilder::new().max_rect(rect));
        super::topbar(app, &mut ui);
        super::statusbar(app, &mut ui);
        match app.screen {
            Screen::Welcome => super::welcome(app, &mut ui),
            Screen::Repo => super::repo(app, &mut ui),
        }
        let mut out = ctx.end_pass();
        // 无头测试没有 GPU 去应用纹理增量；不清掉会在 FullOutput 析构时触发
        // egui 的 debug_assert（"Dropped TexturesDelta with unapplied deltas"）而 abort。
        out.textures_delta.clear();
        out
    }

    /// 把这一帧画出的所有文本连同其包围盒取出来（shapes 是 ClippedShape，文本是 Shape::Text）
    fn painted(out: &egui::FullOutput) -> Vec<(String, Rect)> {
        let mut v = Vec::new();
        for cs in &out.shapes {
            let rect = cs.shape.visual_bounding_rect();
            if let egui::Shape::Text(t) = &cs.shape {
                v.push((t.galley.text().to_string(), rect));
            }
        }
        v
    }

    fn has(texts: &[(String, Rect)], needle: &str) -> bool {
        texts.iter().any(|(t, _)| t.contains(needle))
    }

    fn fresh_app(name: &str) -> (App, paths::DataDirGuard) {
        let dir = std::env::temp_dir().join(format!("gitlite-ui-{}-{}", std::process::id(), name));
        let g = paths::DataDirGuard::new(&dir);
        let app = App::init(egui::Context::default());
        (app, g)
    }

    /// 更改视图：文件、导航、固定底部的提交按钮都要画出来
    #[test]
    fn changes_tab_shows_files_and_commit_button() {
        let (mut app, _g) = fresh_app("changes");
        setup_repo(&mut app, RepoTab::Changes);
        let out = render(&mut app, Vec2::new(1180.0, 760.0));
        let t = painted(&out);
        assert!(has(&t, "更改"), "导航要有「更改」");
        assert!(has(&t, "历史"), "导航要有「历史」");
        assert!(has(&t, "main.rs"), "文件列表要列出改动文件");
        assert!(has(&t, "提交 2 个文件"), "底部要有「提交 N 个文件」大按钮");
        assert!(has(&t, "远程"), "访问条要常驻显示远程");
    }

    /// 历史视图：显示提交列表与详情 + 改动文件清单（v2.3 一眼看出变了什么）。
    /// 提交按钮在全宽底部动作栏常驻（不再属于侧栏），故这里只断言历史内容。
    #[test]
    fn history_tab_shows_commits_and_changed_files() {
        let (mut app, _g) = fresh_app("history");
        setup_repo(&mut app, RepoTab::History);
        let out = render(&mut app, Vec2::new(1180.0, 760.0));
        let t = painted(&out);
        assert!(has(&t, "第一次提交"), "历史要列出提交标题");
        assert!(has(&t, "destiny"), "提交详情要有作者");
        assert!(has(&t, "改动了 1 个文件"), "详情要有改动文件清单");
        assert!(has(&t, "+1"), "清单/列表要显示增加行数");
    }

    /// v2.3 核心诉求：写说明→提交→拉取→推送 整条链都在底部动作栏（靠近窗口底边）。
    #[test]
    fn bottom_bar_groups_commit_pull_push() {
        let (mut app, _g) = fresh_app("bottombar");
        setup_repo(&mut app, RepoTab::Changes);
        let size = Vec2::new(1180.0, 760.0);
        let out = render(&mut app, size);
        let t = painted(&out);
        for needle in ["提交 2 个文件", "拉取", "推送"] {
            let r = t.iter().find(|(s, _)| s.contains(needle)).unwrap_or_else(|| panic!("底部动作栏要有 {needle}"));
            assert!(r.1.bottom() >= size.y - 110.0, "{needle} 应位于底部动作栏内，rect={:?}", r.1);
        }
        // 顶栏不再放拉取/推送：底部之外不应再出现第二个「推送」按钮文本
        let push_count = t.iter().filter(|(s, _)| s.contains("推送")).count();
        assert_eq!(push_count, 1, "推送只应出现在底部动作栏一处");
    }

    /// 窄窗（780x520 最小窗口）：任何文本都不能画出窗口外（防三栏互挤/遮挡回归）
    #[test]
    fn narrow_window_no_overflow() {
        let (mut app, _g) = fresh_app("narrow");
        setup_repo(&mut app, RepoTab::Changes);
        let size = Vec2::new(780.0, 520.0);
        let out = render(&mut app, size);
        for (text, rect) in painted(&out) {
            // 空文本（如复选框的空标签）包围盒是 NaN，不是可见内容，跳过
            if text.is_empty() || !rect.is_finite() {
                continue;
            }
            assert!(
                rect.left() >= -1.5 && rect.top() >= -1.5 && rect.right() <= size.x + 1.5 && rect.bottom() <= size.y + 1.5,
                "窄窗下文本画出界：{text:?} rect={rect:?}"
            );
        }
    }

    /// 宽窗（1180x760 默认）：同样不越界，且提交按钮在窗内可见
    #[test]
    fn wide_window_no_overflow() {
        let (mut app, _g) = fresh_app("wide");
        setup_repo(&mut app, RepoTab::Changes);
        let size = Vec2::new(1180.0, 760.0);
        let out = render(&mut app, size);
        let t = painted(&out);
        for (text, rect) in &t {
            if text.is_empty() || !rect.is_finite() {
                continue;
            }
            assert!(
                rect.right() <= size.x + 1.5 && rect.bottom() <= size.y + 1.5,
                "宽窗下文本画出界：{text:?} rect={rect:?}"
            );
        }
        let commit = t.iter().find(|(s, _)| s.contains("提交 2 个文件")).expect("要有提交按钮");
        assert!(commit.1.bottom() <= size.y, "提交按钮必须在窗口内可见");
    }

    /// 欢迎页：三个动作入口 + 三步引导都要在（欢迎页可滚动，用足够高的画布让底部引导也画出）
    #[test]
    fn welcome_shows_three_actions() {
        let (mut app, _g) = fresh_app("welcome");
        app.screen = Screen::Welcome;
        let out = render(&mut app, Vec2::new(1180.0, 950.0));
        let t = painted(&out);
        assert!(has(&t, "打开文件夹"), "欢迎页要有打开文件夹入口");
        assert!(has(&t, "克隆仓库"), "欢迎页要有克隆入口");
        assert!(has(&t, "新建仓库"), "欢迎页要有新建入口");
        assert!(has(&t, "写一句话，点提交"), "三步引导要在");
    }

    /// 访问条：远程地址与凭据状态常驻可见（「无黑箱」）
    #[test]
    fn access_strip_shows_remote_and_cred() {
        let (mut app, _g) = fresh_app("access");
        setup_repo(&mut app, RepoTab::Changes);
        let out = render(&mut app, Vec2::new(1180.0, 760.0));
        let t = painted(&out);
        assert!(has(&t, "git.example.com"), "访问条要显示远程主机");
        assert!(has(&t, "已保存登录信息"), "访问条要显示凭据状态");
        assert!(has(&t, "origin/main"), "访问条要显示上游分支");
    }
}
