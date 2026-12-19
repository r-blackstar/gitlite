//! 剪贴板：读（给「粘贴」按钮）；写入统一走 `egui::Context::copy_text`。
//!
//! 这里单独依赖 arboard，是因为 egui 只提供「写」的公开接口，
//! 而输入令牌/仓库地址时用户更需要一个看得见、点得到的「粘贴」。

use std::sync::Mutex;

/// Windows 的剪贴板 API 不允许并发打开；多个线程同时建 Clipboard 实例
/// 会直接 STATUS_HEAP_CORRUPTION，所以全局串行化（应用内与测试都受益）。
static CLIP_LOCK: Mutex<()> = Mutex::new(());

/// 读系统剪贴板里的纯文本
#[cfg(any(windows, target_os = "linux"))]
pub fn get_text() -> Option<String> {
    // 上一个持锁线程若 panic，锁会被毒化；这里取回内部值继续用，
    // 否则「粘贴」会在一次异常后永久没反应且无任何提示（复审 H-M10）
    let _g = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn get_text() -> Option<String> {
    None
}

/// 粘贴前清理：去首尾空白/换行（令牌从网页复制常带换行），空文本视为失败
fn cleaned(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// 粘贴到单行输入框：整段替换
pub fn paste_into(target: &mut String) -> bool {
    match get_text().as_deref().and_then(cleaned) {
        Some(t) => {
            target.clear();
            target.push_str(&t);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 剪贴板里是 clip.exe 预先写入的文本时必须能读到（Ctrl+V / 粘贴按钮的根基）。
    ///
    /// 之前这里在没有 GITLITE_CLIP_EXPECT 时"只调用不断言"，等于永不失败（复审 S-B）。
    /// 现在改为显式 ignore：没预写剪贴板时进 ignored 计数，而不是计为 passed。
    #[test]
    #[ignore = "需要预写剪贴板：clip.exe 写入文本并设置 GITLITE_CLIP_EXPECT 后单独触发"]
    fn reads_system_clipboard() {
        let expect = std::env::var("GITLITE_CLIP_EXPECT")
            .expect("本用例需要 GITLITE_CLIP_EXPECT（不接受静默跳过）");
        let got = get_text().expect("读不到系统剪贴板");
        assert_eq!(got.trim(), expect, "剪贴板内容不一致");
    }

    #[test]
    fn cleaned_trims_and_rejects_blank() {
        assert_eq!(
            cleaned("  https://github.com/demo/demo.git  \n").as_deref(),
            Some("https://github.com/demo/demo.git")
        );
        assert_eq!(cleaned("   \n \t "), None);
        assert_eq!(cleaned(""), None);
    }

    /// 并发调用不能崩，且各线程结果必须一致（对应 Windows 剪贴板堆损坏的保护）。
    /// 原实现 `let _ = h.join()` 会把子线程 panic 吞掉，使这条用例永不失败（复审 S-B）。
    #[test]
    fn concurrent_reads_are_serialized() {
        let hs: Vec<_> = (0..4).map(|_| std::thread::spawn(get_text)).collect();
        let mut seen: Vec<Option<String>> = Vec::new();
        for h in hs {
            seen.push(h.join().expect("剪贴板并发读线程 panic：串行化保护失效"));
        }
        let first = seen.first().cloned().flatten();
        for got in &seen {
            assert_eq!(
                got.clone(),
                first,
                "并发读同一时刻应看到同一内容（串行化失效会读到错乱数据）"
            );
        }
    }
}
