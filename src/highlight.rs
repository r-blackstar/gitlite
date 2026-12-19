//! 轻量语法高亮：把一行代码切成「文本 + 颜色」片段，供 diff 视图上色。
//! 不引第三方 highlight 库（保持纯 Rust、零新增依赖）：字符扫描识别
//! 注释 / 字符串 / 数字 / 关键字，覆盖常见语言即可——目标是「看得舒服」，不是完整 lexer。

use egui::Color32;

use crate::theme as t;

const KEYWORD: Color32 = Color32::from_rgb(0xA6, 0x26, 0xA4);
const STRING: Color32 = Color32::from_rgb(0x50, 0xA1, 0x4F);
const COMMENT: Color32 = Color32::from_rgb(0x9A, 0x9B, 0xA0);
const NUMBER: Color32 = Color32::from_rgb(0x98, 0x68, 0x01);

/// 按扩展名猜语言（决定关键字表与注释符）。
pub fn lang_of(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "js" | "jsx" | "mjs" | "cjs" => "js",
        "ts" | "tsx" => "ts",
        "py" => "py",
        "go" => "go",
        "java" | "kt" | "cs" | "c" | "h" | "cpp" | "hpp" | "cc" => "c",
        "json" | "toml" | "yaml" | "yml" | "md" | "txt" | "html" | "css" | "sh" | "ps1" | "sql" | "lua" | "rb" => ext_leak(ext),
        _ => "plain",
    }
}

fn ext_leak(ext: String) -> &'static str {
    match ext.as_str() {
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" => "sh",
        "ps1" => "ps1",
        "sql" => "sql",
        "lua" => "lua",
        "rb" => "rb",
        "html" | "css" => "web",
        _ => "plain",
    }
}

fn keywords(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" => &["fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "for", "while", "loop", "if", "else", "match", "return", "self", "Self", "const", "static", "ref", "move", "async", "await", "dyn", "where", "type", "as", "in", "crate", "super", "unsafe", "extern"],
        "js" | "ts" => &["function", "const", "let", "var", "return", "if", "else", "for", "while", "class", "new", "import", "export", "from", "default", "async", "await", "try", "catch", "throw", "typeof", "instanceof", "this", "null", "undefined", "true", "false", "interface", "type", "extends", "implements"],
        "py" => &["def", "class", "return", "if", "elif", "else", "for", "while", "import", "from", "as", "with", "try", "except", "finally", "raise", "lambda", "yield", "pass", "break", "continue", "and", "or", "not", "in", "is", "None", "True", "False", "self", "async", "await", "global"],
        "go" => &["func", "package", "import", "var", "const", "type", "struct", "interface", "map", "chan", "go", "defer", "return", "if", "else", "for", "range", "switch", "case", "default", "break", "continue", "select", "nil", "true", "false"],
        "c" => &["int", "char", "float", "double", "void", "long", "short", "unsigned", "signed", "struct", "enum", "union", "typedef", "static", "const", "return", "if", "else", "for", "while", "do", "switch", "case", "break", "continue", "class", "public", "private", "protected", "new", "delete", "template", "typename", "namespace", "using", "include", "define", "ifdef", "endif", "bool", "true", "false", "null", "nullptr"],
        "sh" | "ps1" => &["if", "then", "else", "fi", "for", "do", "done", "while", "case", "esac", "function", "return", "exit", "echo", "export", "local", "set", "param", "begin", "end", "foreach", "write-host"],
        "sql" => &["select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop", "alter", "join", "left", "right", "inner", "on", "group", "by", "order", "having", "limit", "and", "or", "not", "null", "primary", "key", "index"],
        _ => &[],
    }
}

fn line_comment(lang: &str) -> &'static [&'static str] {
    match lang {
        "py" | "sh" | "ps1" | "toml" | "yaml" | "rb" => &["#"],
        "sql" | "lua" => &["--"],
        "plain" | "json" | "web" => &[],
        _ => &["//", "#"],
    }
}

/// 把一行代码切成 (文本, 颜色) 片段；相邻同色已合并。
pub fn spans(lang: &str, code: &str) -> Vec<(String, Color32)> {
    let mut out: Vec<(String, Color32)> = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let n = chars.len();
    let mut i = 0;
    let mut buf = String::new();
    let mut cur = t::TEXT;

    fn flush(out: &mut Vec<(String, Color32)>, buf: &mut String, cur: Color32) {
        if !buf.is_empty() {
            if let Some(last) = out.last_mut() {
                if last.1 == cur {
                    last.0.push_str(buf);
                    buf.clear();
                    return;
                }
            }
            out.push((std::mem::take(buf), cur));
        }
    }

    while i < n {
        let rest: String = chars[i..].iter().collect();
        // 行注释 / 块注释起点：整段剩余按注释色
        let mut comment_at = None;
        for lc in line_comment(lang) {
            if rest.starts_with(lc) {
                comment_at = Some(i);
                break;
            }
        }
        if comment_at.is_none() && rest.starts_with("/*") {
            comment_at = Some(i);
        }
        if comment_at.is_some() {
            flush(&mut out, &mut buf, cur);
            let end = rest.find("*/").map(|p| i + p + 2).unwrap_or(n);
            let s: String = chars[i..end].iter().collect();
            out.push((s, COMMENT));
            i = end;
            cur = t::TEXT;
            continue;
        }
        let c = chars[i];
        // 字符串
        if c == '"' || c == '\'' || c == '`' {
            flush(&mut out, &mut buf, cur);
            let quote = c;
            let mut j = i + 1;
            while j < n {
                if chars[j] == '\\' {
                    j += 2;
                    continue;
                }
                if chars[j] == quote {
                    j += 1;
                    break;
                }
                j += 1;
            }
            let j = j.min(n);
            let s: String = chars[i..j].iter().collect();
            out.push((s, STRING));
            i = j;
            cur = t::TEXT;
            continue;
        }
        // 数字
        if c.is_ascii_digit() {
            flush(&mut out, &mut buf, cur);
            let mut j = i;
            while j < n && (chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_') {
                j += 1;
            }
            let s: String = chars[i..j].iter().collect();
            out.push((s, NUMBER));
            i = j;
            cur = t::TEXT;
            continue;
        }
        // 标识符 / 关键字
        if c.is_alphabetic() || c == '_' {
            let mut j = i;
            while j < n && (chars[j].is_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            let word: String = chars[i..j].iter().collect();
            let color = if keywords(lang).contains(&word.as_str()) { KEYWORD } else { t::TEXT };
            if color != cur {
                flush(&mut out, &mut buf, cur);
                cur = color;
            }
            buf.push_str(&word);
            i = j;
            continue;
        }
        // 其它字符
        if cur != t::TEXT {
            flush(&mut out, &mut buf, cur);
            cur = t::TEXT;
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut out, &mut buf, cur);
    out
}