#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cli;
mod clipboard;
mod git;
mod highlight;
mod model;
mod paths;
mod recent;
mod runlog;
mod theme;
mod ui;

fn make_icon() -> egui::IconData {
    let n = 256usize;
    let mut rgba = vec![0u8; n * n * 4];
    let r = 0.24 * n as f32;
    let c = (n as f32 - 1.0) / 2.0;
    let line_w = n as f32 * 0.030;
    let dot = n as f32 * 0.082;
    let stem_x = c - n as f32 * 0.045;
    let branch_x = c + n as f32 * 0.135;
    let segs = [
        ((stem_x, c - 0.30 * n as f32), (stem_x, c + 0.30 * n as f32)),
        ((stem_x, c), (branch_x, c)),
        ((branch_x, c), (branch_x, c - 0.30 * n as f32)),
    ];
    let dots = [
        (stem_x, c - 0.30 * n as f32),
        (stem_x, c),
        (stem_x, c + 0.30 * n as f32),
        (branch_x, c - 0.30 * n as f32),
    ];
    for y in 0..n {
        for x in 0..n {
            let fx = x as f32;
            let fy = y as f32;
            let dx = (fx - c).abs() - (c - r);
            let dy = (fy - c).abs() - (c - r);
            let inside = if dx > 0.0 && dy > 0.0 { (dx * dx + dy * dy).sqrt() <= r } else { true };
            if !inside {
                continue;
            }
            let mut col = [0x2F, 0x6F, 0xED, 255];
            for ((x1, y1), (x2, y2)) in segs {
                let (vx, vy) = (x2 - x1, y2 - y1);
                let (px, py) = (fx - x1, fy - y1);
                let len2 = vx * vx + vy * vy;
                let t = ((px * vx + py * vy) / len2).clamp(0.0, 1.0);
                let (ex, ey) = (px - t * vx, py - t * vy);
                if (ex * ex + ey * ey).sqrt() <= line_w * 0.5 {
                    col = [255, 255, 255, 255];
                }
            }
            for (dx2, dy2) in dots {
                if ((fx - dx2).powi(2) + (fy - dy2).powi(2)).sqrt() <= dot {
                    col = [255, 255, 255, 255];
                }
            }
            let i = (y * n + x) * 4;
            rgba[i..i + 4].copy_from_slice(&col);
        }
    }
    egui::IconData { rgba, width: n as u32, height: n as u32 }
}

/// 崩溃现场落盘：release 用 panic="abort"，进程会直接消失。
/// 装一个 hook 把 panic 信息写进 data/logs/crash-*.log，新手至少能把文件发出去求助
/// （可靠性审查 L-P2）。hook 里不能再 panic，所有写操作失败都静默。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "未知 panic".to_string()
        };
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_default();
        let bt = std::backtrace::Backtrace::force_capture();
        let text = format!(
            "GitLite 崩溃报告\n时间: {}\n位置: {}\n消息: {}\n\n调用栈:\n{}\n",
            runlog::today(),
            loc,
            msg,
            bt
        );
        let dir = paths::logs_dir();
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(format!("crash-{}.log", runlog::today()));
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(f, "{text}");
        }
    }));
}

fn main() -> eframe::Result<()> {
    // 命令行模式：agent / 脚本不靠图形识别即可操控同一套 git 核心（docs/AGENT-CLI.md）。
    // 放在最前：CLI 不创建窗口、不读窗口配置。
    let args: Vec<String> = std::env::args().collect();
    if cli::is_cli(&args) {
        std::process::exit(cli::run(&args));
    }
    install_panic_hook();
    let _ = paths::ensure_data_dir();
    let cfg = app::load_config();
    // 低于 780x520 的记录只可能是高 DPI 折半的脏数据，回退默认尺寸
    let (w, h) = if (780.0..=6000.0).contains(&cfg.win_w) && (520.0..=4000.0).contains(&cfg.win_h) {
        (cfg.win_w, cfg.win_h)
    } else {
        app::DEFAULT_WIN
    };
    let mut viewport = egui::ViewportBuilder::default()
        // 标题栏带版本号与架构：用户报障时截图即可看出跑的哪个包、64 位还是 32 位
        .with_title(format!("GitLite · 轻 Git {}", app::build_line()))
        .with_inner_size([w, h])
        // 让 winit 把窗口夹在显示器工作区内：否则 1366x768@150% 这类环境
        // 窗口会比工作区高，底部提交按钮被顶出屏幕且无法缩小（复审 R-F2）
        .with_min_inner_size([780.0, 520.0])
        .with_clamp_size_to_monitor_size(true)
        .with_icon(std::sync::Arc::new(make_icon()));
    if cfg.win_max {
        viewport = viewport.with_maximized(true);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };

    let result = eframe::run_native(
        "GitLite",
        options,
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    );
    if let Err(e) = &result {
        // release 是 windows 子系统，stderr 看不见；至少把原因写进日志（复审 R-F6）
        let dir = paths::logs_dir();
        let _ = std::fs::create_dir_all(&dir);
        let f = dir.join(format!("startup-{}.log", runlog::today()));
        use std::io::Write;
        if let Ok(mut fh) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(fh, "启动失败：{e}");
        }
        eprintln!("GitLite 启动失败：{e}");
    }
    result
}
