//! 编译期嵌入的多语言文案。
//!
//! 语言包使用扁平 key，运行时只解析一次。新增语言只需要增加 JSON、在 `LANGUAGES`
//! 注册一条元数据，并补字体候选；调用点不再变化。

use serde_json::Value;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

const ZH: &str = include_str!("../locales/zh-CN.json");
const EN: &str = include_str!("../locales/en-US.json");

#[derive(Debug, Clone, Copy)]
pub struct Language {
    pub code: &'static str,
    /// 语言自身的名称，用于菜单。
    pub native_name: &'static str,
    /// 英文名称，给不熟悉该语言的用户兜底。
    pub english_name: &'static str,
    pub direction: &'static str,
}

pub const LANGUAGES: &[Language] = &[
    Language {
        code: "zh-CN",
        native_name: "简体中文",
        english_name: "Simplified Chinese",
        direction: "ltr",
    },
    Language {
        code: "en-US",
        native_name: "English",
        english_name: "English",
        direction: "ltr",
    },
];

static CATALOGS: OnceLock<HashMap<&'static str, Value>> = OnceLock::new();
static CURRENT: OnceLock<RwLock<&'static str>> = OnceLock::new();

fn catalogs() -> &'static HashMap<&'static str, Value> {
    CATALOGS.get_or_init(|| {
        let mut map = HashMap::new();
        for (code, text) in [("zh-CN", ZH), ("en-US", EN)] {
            match serde_json::from_str::<Value>(text) {
                Ok(v) => {
                    map.insert(code, v);
                }
                Err(e) => {
                    eprintln!("i18n: failed to parse {code}: {e}");
                    map.insert(code, Value::Object(Default::default()));
                }
            }
        }
        map
    })
}

fn current_slot() -> &'static RwLock<&'static str> {
    CURRENT.get_or_init(|| RwLock::new("zh-CN"))
}

pub fn current() -> &'static str {
    *current_slot().read().unwrap()
}

/// 语言代码归一化。`None` 表示没有对应语言包。
pub fn normalize(code: &str) -> Option<&'static str> {
    let c = code.trim().to_ascii_lowercase().replace('_', "-");
    if c.starts_with("zh-hant")
        || c.starts_with("zh-tw")
        || c.starts_with("zh-hk")
        || c.starts_with("zh-mo")
    {
        return None;
    }
    if c == "zh" || c.starts_with("zh-hans") || c == "zh-cn" || c == "zh-sg" {
        return Some("zh-CN");
    }
    if c == "en" || c.starts_with("en-") {
        return Some("en-US");
    }
    LANGUAGES
        .iter()
        .find(|l| l.code.eq_ignore_ascii_case(&c))
        .map(|l| l.code)
}

/// 解析用户配置的 `auto | zh-CN | en-US`。
pub fn resolve(preference: &str) -> &'static str {
    let pref = preference.trim();
    if !pref.is_empty() && !pref.eq_ignore_ascii_case("auto") {
        if let Some(code) = normalize(pref) {
            return code;
        }
        // 繁体等尚未提供语言包的区域先回退英语，避免显示简体。
        return "en-US";
    }
    resolve_system()
}

fn resolve_system() -> &'static str {
    #[cfg(windows)]
    if let Some(code) = windows_locale() {
        if let Some(lang) = normalize(&code) {
            return lang;
        }
        return "en-US";
    }
    let raw = std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .or_else(|_| std::env::var("LC_MESSAGES"))
        .unwrap_or_default();
    normalize(raw.split('.').next().unwrap_or(&raw)).unwrap_or("en-US")
}

#[cfg(windows)]
fn windows_locale() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..(n as usize - 1)]))
}

pub fn set_language(code: &str) -> &'static str {
    let code = normalize(code).unwrap_or("en-US");
    *current_slot().write().unwrap() = code;
    code
}

pub fn init(preference: &str) -> &'static str {
    set_language(resolve(preference))
}

pub fn language_meta(code: &str) -> &'static Language {
    let code = normalize(code).unwrap_or("en-US");
    LANGUAGES
        .iter()
        .find(|l| l.code == code)
        .unwrap_or(&LANGUAGES[0])
}

pub fn window_title() -> String {
    t("window.title")
}

pub fn all_window_titles() -> Vec<String> {
    LANGUAGES
        .iter()
        .map(|l| t_for(l.code, "window.title"))
        .collect()
}

fn lookup(lang: &str, key: &str) -> Option<Value> {
    catalogs().get(lang).and_then(|v| v.get(key)).cloned()
}

fn raw_for(lang: &str, key: &str) -> Value {
    lookup(lang, key)
        .or_else(|| lookup("en-US", key))
        .or_else(|| lookup("zh-CN", key))
        .unwrap_or_else(|| Value::String(key.to_string()))
}

fn pick_plural(value: &Value, n: i64) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Object(map) => {
            let key = if n == 1 { "one" } else { "other" };
            map.get(key)
                .or_else(|| map.get("other"))
                .or_else(|| map.get("one"))
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        }
        _ => String::new(),
    }
}

fn interpolate(mut text: String, args: &[(&str, &str)]) -> String {
    for (k, v) in args {
        text = text.replace(&format!("{{{k}}}"), v);
    }
    text
}

fn interpolate_owned(mut text: String, args: &[(String, String)]) -> String {
    for (k, v) in args {
        text = text.replace(&format!("{{{k}}}"), v);
    }
    text
}

/// 当前语言的普通文案。
pub fn t(key: &str) -> String {
    t_for(current(), key)
}

pub fn t_for(lang: &str, key: &str) -> String {
    match raw_for(lang, key) {
        Value::String(s) => s,
        Value::Object(_) => pick_plural(&raw_for(lang, key), 1),
        _ => key.to_string(),
    }
}

/// 当前语言 + 命名占位符。
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    interpolate(t(key), args)
}

/// 当前语言 + 已拥有的字符串参数，供确认弹窗在语言切换后重新渲染。
pub fn tfv(key: &str, args: &[(String, String)]) -> String {
    interpolate_owned(t(key), args)
}

/// 当前语言 + 单复数。英文语言包用 `{"one": "...", "other": "..."}`。
pub fn tn(key: &str, n: i64) -> String {
    pick_plural(&raw_for(current(), key), n).replace("{n}", &n.to_string())
}

/// 测试和多语言预览用：指定语言的单复数。
pub fn tn_for(lang: &str, key: &str, n: i64) -> String {
    pick_plural(&raw_for(lang, key), n).replace("{n}", &n.to_string())
}

/// 扫描占位符，供测试检查中英文是否一致。
pub fn placeholders(text: &str) -> Vec<String> {
    let bytes: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == '{' {
            if let Some(end) = bytes[i + 1..].iter().position(|c| *c == '}') {
                let name: String = bytes[i + 1..i + 1 + end].iter().collect();
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push(name);
                }
                i += end + 2;
                continue;
            }
        }
        i += 1;
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(lang: &str) -> Vec<String> {
        catalogs()
            .get(lang)
            .and_then(|v| v.as_object())
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    #[test]
    fn language_key_parity() {
        let mut zh = keys("zh-CN");
        let mut en = keys("en-US");
        zh.sort();
        en.sort();
        assert_eq!(zh, en);
    }

    #[test]
    fn placeholders_match() {
        for key in keys("zh-CN") {
            let zh = raw_for("zh-CN", &key);
            let en = raw_for("en-US", &key);
            let zh_text = match &zh {
                Value::String(s) => s.clone(),
                Value::Object(m) => m
                    .values()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => String::new(),
            };
            let en_text = match &en {
                Value::String(s) => s.clone(),
                Value::Object(m) => m
                    .values()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => String::new(),
            };
            let zh_ph: std::collections::BTreeSet<_> = placeholders(&zh_text).into_iter().collect();
            let en_ph: std::collections::BTreeSet<_> = placeholders(&en_text).into_iter().collect();
            assert_eq!(zh_ph, en_ph, "key={key}");
        }
    }

    #[test]
    fn fallback_and_normalization() {
        assert_eq!(normalize("zh-Hans-CN"), Some("zh-CN"));
        assert_eq!(normalize("en-GB"), Some("en-US"));
        assert_eq!(normalize("zh-Hant-TW"), None);
        assert_eq!(resolve("zh-TW"), "en-US");
        assert_eq!(t_for("en-US", "window.title"), "Cloudflare Tunnel Panel");
    }

    #[test]
    fn plural_forms() {
        assert_eq!(
            tn_for("en-US", "sidebar.running_count", 1),
            "1 tunnel running"
        );
        assert_eq!(
            tn_for("en-US", "sidebar.running_count", 3),
            "3 tunnels running"
        );
        assert_eq!(
            tn_for("zh-CN", "sidebar.running_count", 3),
            "3 条隧道运行中"
        );
    }
}
