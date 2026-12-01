//! 配置持久化、依赖路径、敏感字段加密。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const APP_NAME: &str = "CloudflareTunnelPanel";
pub const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiCfg {
    pub theme: String,        // system | dark | light
    pub language: String,     // auto | zh-CN | en-US
    pub close_action: String, // tray | exit
    pub start_minimized: bool,
    pub window: Option<[f32; 4]>, // x, y, w, h
    pub log_level: String,        // debug | info | warn | error
    pub mask_sensitive: bool,
}

impl Default for UiCfg {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            language: "auto".into(),
            close_action: "tray".into(),
            start_minimized: false,
            window: None,
            log_level: "info".into(),
            mask_sensitive: true,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickCfg {
    pub target: String,
    pub allowed_mail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IngressRow {
    pub hostname: String,
    pub path: String,
    pub service: String,
    pub no_tls_verify: bool,
    pub http_host_header: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalCfg {
    pub tunnel_name: String,
    pub tunnel_id: String,
    pub ingress: Vec<IngressRow>,
}

/// 返回被同域名前一条“空路径”规则遮蔽的规则序号（1 起）。
///
/// cloudflared 按顺序匹配；同域名下前一条未写路径时会匹配全部路径，
/// 后面同域名的路径规则不会再命中。
pub fn first_shadowed_ingress(rows: &[IngressRow]) -> Option<(usize, usize)> {
    let mut first: HashMap<String, usize> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let host = row.hostname.trim().to_lowercase();
        if host.is_empty() || row.service.trim().is_empty() {
            continue;
        }
        if let Some(&prev) = first.get(&host) {
            if rows[prev].path.trim().is_empty() {
                return Some((prev + 1, i + 1));
            }
        } else {
            first.insert(host, i);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advanced {
    pub protocol: String,        // auto | quic | http2 | h2mux
    pub edge_ip_version: String, // auto | 4 | 6
    pub us_region: bool,
    pub retries: u32,
    pub grace_period: u32,
    pub loglevel: String,
}

impl Default for Advanced {
    fn default() -> Self {
        Self {
            protocol: "auto".into(),
            edge_ip_version: "auto".into(),
            us_region: false,
            retries: 5,
            grace_period: 30,
            loglevel: "info".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub mode: String, // quick | token | local
    pub token_enc: String,
    pub quick: QuickCfg,
    pub local: LocalCfg,
    pub advanced: Advanced,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            mode: "quick".into(),
            token_enc: String::new(),
            quick: QuickCfg {
                target: "http://localhost:8000".into(),
                allowed_mail: String::new(),
            },
            local: LocalCfg::default(),
            advanced: Advanced::default(),
        }
    }
}

impl Profile {
    pub fn new_quick(id: &str, name: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            ..Default::default()
        }
    }

    pub fn mode_short_key(&self) -> &'static str {
        match self.mode.as_str() {
            "token" => "mode.short_token",
            "local" => "mode.short_local",
            _ => "mode.short_quick",
        }
    }

    pub fn mode_label_key(&self) -> &'static str {
        match self.mode.as_str() {
            "token" => "mode.token",
            "local" => "mode.local",
            _ => "mode.quick",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub ui: UiCfg,
    pub cloudflared_path: String,
    pub profiles: Vec<Profile>,
    pub last_profile: String,
    pub autostart_last_tunnel: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: VERSION,
            ui: UiCfg::default(),
            cloudflared_path: String::new(),
            profiles: vec![Profile::new_quick(
                "p1",
                &crate::i18n::t("default.profile_name"),
            )],
            last_profile: "p1".into(),
            autostart_last_tunnel: false,
        }
    }
}

impl Config {
    pub fn profile(&self, id: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.id == id)
    }
    pub fn profile_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.profiles.iter_mut().find(|p| p.id == id)
    }
    pub fn selected_mut(&mut self) -> Option<&mut Profile> {
        let id = self.last_profile.clone();
        let idx = self.profiles.iter().position(|p| p.id == id).or_else(|| {
            if self.profiles.is_empty() {
                None
            } else {
                Some(0)
            }
        });
        match idx {
            Some(i) => Some(&mut self.profiles[i]),
            None => None,
        }
    }
    pub fn selected(&self) -> Option<&Profile> {
        self.profile(&self.last_profile)
            .or_else(|| self.profiles.first())
    }
    pub fn selected_id(&self) -> String {
        self.selected().map(|p| p.id.clone()).unwrap_or_default()
    }
    pub fn new_id(&self) -> String {
        let n = self
            .profiles
            .iter()
            .filter_map(|p| p.id.strip_prefix('p'))
            .count()
            + 1;
        format!("p{n}")
    }
}

// ---------- 路径 ----------

static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

pub fn forced_appdata() -> bool {
    exe_dir()
        .map(|d| d.join("use-appdata.txt").exists())
        .unwrap_or(false)
}

pub fn set_storage_portable(portable: bool) -> Result<(), String> {
    let dir = exe_dir().ok_or_else(|| crate::i18n::t("error.exe_dir"))?;
    let flag = dir.join("portable.txt");
    let user = dir.join("use-appdata.txt");
    if portable {
        std::fs::write(&flag, b"portable\n")
            .map_err(|e| crate::i18n::tf("error.write_portable", &[("error", &e.to_string())]))?;
        let _ = std::fs::remove_file(&user);
    } else {
        std::fs::write(&user, b"use-appdata\n").map_err(|e| {
            crate::i18n::tf("error.write_appdata_flag", &[("error", &e.to_string())])
        })?;
        let _ = std::fs::remove_file(&flag);
    }
    Ok(())
}

pub fn forced_portable() -> bool {
    exe_dir()
        .map(|d| d.join("portable.txt").exists())
        .unwrap_or(false)
}

pub fn appdata_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join(APP_NAME)
}

fn dir_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-test");
    match std::fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = std::fs::remove_file(probe);
            true
        }
        Err(_) => false,
    }
}

/// 默认优先 EXE 同目录（拷走即用）；不可写时退回 %APPDATA%。
pub fn config_dir() -> PathBuf {
    DIR.get_or_init(|| {
        if forced_appdata() {
            return appdata_dir();
        }
        if let Some(dir) = exe_dir() {
            if forced_portable() || dir_writable(&dir) {
                return dir;
            }
        }
        appdata_dir()
    })
    .clone()
}

/// 本次实际使用的存储位置：便携 / 用户目录。
pub fn storage_label_key() -> &'static str {
    if exe_dir().map(|d| d == config_dir()).unwrap_or(false) {
        "storage.portable"
    } else {
        "storage.appdata"
    }
}

pub fn portable_mode() -> bool {
    exe_dir().map(|d| d == config_dir()).unwrap_or(false)
}

/// 把绝对路径转成相对配置目录的路径，便于连同文件夹一起复制。
pub fn store_path(path: &str) -> String {
    let p = Path::new(path);
    match p.strip_prefix(config_dir()) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy().replace('\\', "/"),
        _ => path.to_string(),
    }
}

/// 解析保存的路径：绝对存在则用；否则按配置目录、当前目录还原成绝对路径。
///
/// 返回值一律是**绝对路径**：Windows 服务的 `ImagePath` 由 SCM 在 System32 下启动，
/// 相对路径会直接变成“系统找不到指定的文件”（错误 2）。
pub fn resolve_path(saved: &str) -> Option<String> {
    let saved = saved.trim();
    if saved.is_empty() {
        return None;
    }
    let p = Path::new(saved);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_string_lossy().into_owned());
    }
    absolute_candidates(p)
        .into_iter()
        .find(|c| c.is_file())
        .map(|c| c.to_string_lossy().into_owned())
}

/// 相对路径的候选绝对路径：先按配置目录（`store_path` 就是相对它存的），
/// 再按 EXE 同目录，最后按当前工作目录。
pub fn absolute_candidates(p: &Path) -> Vec<PathBuf> {
    let mut cands = vec![config_dir().join(p)];
    if let Some(dir) = exe_dir() {
        cands.push(dir.join(p));
    }
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join(p));
    }
    cands
}

/// EXE 同目录存在旧 %APPDATA% 配置时迁移过来（仅首次）。
fn migrate_from_appdata() {
    let dir = config_dir();
    let old = appdata_dir();
    if dir == old {
        return;
    }
    if dir.join("config.json").exists() || !old.join("config.json").exists() {
        return;
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::copy(old.join("config.json"), dir.join("config.json"));
    let src = old.join("profiles");
    if src.is_dir() {
        let dst = dir.join("profiles");
        let _ = std::fs::create_dir_all(&dst);
        if let Ok(entries) = std::fs::read_dir(&src) {
            for e in entries.flatten() {
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let _ = std::fs::create_dir_all(dst.join(e.file_name()));
                    if let Ok(files) = std::fs::read_dir(e.path()) {
                        for f in files.flatten() {
                            let _ = std::fs::copy(
                                f.path(),
                                dst.join(e.file_name()).join(f.file_name()),
                            );
                        }
                    }
                }
            }
        }
    }
}

pub fn log_dir() -> PathBuf {
    config_dir().join("logs")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn ensure_dirs() {
    let _ = std::fs::create_dir_all(config_dir());
    let _ = std::fs::create_dir_all(log_dir());
}

// ---------- 读写 ----------

pub fn load() -> Config {
    ensure_dirs();
    migrate_from_appdata();
    let path = config_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        match serde_json::from_str::<Config>(&text) {
            Ok(mut c) => {
                if c.profiles.is_empty() {
                    c = Config::default();
                }
                return c;
            }
            Err(e) => {
                eprintln!("config parse error: {e}");
                let bak = path.with_extension("json.bak");
                if let Ok(text) = std::fs::read_to_string(&bak) {
                    if let Ok(c) = serde_json::from_str::<Config>(&text) {
                        return c;
                    }
                }
            }
        }
    }
    Config::default()
}

pub fn save(cfg: &Config) -> Result<(), String> {
    ensure_dirs();
    let path = config_path();
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = std::fs::copy(&path, path.with_extension("json.bak"));
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)
        .map_err(|e| crate::i18n::tf("error.write_config", &[("error", &e.to_string())]))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| crate::i18n::tf("error.save_config", &[("error", &e.to_string())]))?;
    Ok(())
}

pub fn autosave(cfg: &Config) {
    let _ = save(cfg);
}

// ---------- 敏感字段 ----------

const CRYPT_PREFIX: &str = "dpapi:";
const PLAIN_PREFIX: &str = "plain:";

pub fn seal(plain: &str) -> String {
    if plain.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    if let Some(enc) = win_crypt::protect(plain.as_bytes()) {
        return format!("{CRYPT_PREFIX}{}", hex_encode(&enc));
    }
    format!("{PLAIN_PREFIX}{}", hex_encode(plain.as_bytes()))
}

pub fn open(sealed: &str) -> Option<String> {
    if sealed.is_empty() {
        return None;
    }
    if let Some(rest) = sealed.strip_prefix(CRYPT_PREFIX) {
        let bytes = hex_decode(rest)?;
        #[cfg(windows)]
        if let Some(plain) = win_crypt::unprotect(&bytes) {
            return String::from_utf8(plain).ok();
        }
        #[cfg(not(windows))]
        {
            let _ = bytes;
            return None;
        }
    }
    if let Some(rest) = sealed.strip_prefix(PLAIN_PREFIX) {
        return String::from_utf8(hex_decode(rest)?).ok();
    }
    None
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(s.len() / 2);
    for i in (0..bytes.len()).step_by(2) {
        let h = (bytes[i] as char).to_digit(16)?;
        let l = (bytes[i + 1] as char).to_digit(16)?;
        out.push((h * 16 + l) as u8);
    }
    Some(out)
}

#[cfg(windows)]
mod win_crypt {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        }
    }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let mut input = blob(data);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = CryptProtectData(
                &mut input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut out,
            );
            if ok == 0 || out.pbData.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as *mut _);
            Some(bytes)
        }
    }

    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let mut input = blob(data);
            let mut out = CRYPT_INTEGER_BLOB {
                cbData: 0,
                pbData: std::ptr::null_mut(),
            };
            let ok = CryptUnprotectData(
                &mut input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                &mut out,
            );
            if ok == 0 || out.pbData.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as *mut _);
            Some(bytes)
        }
    }
}

/// 日志脱敏：邮箱、令牌、长串十六进制。
pub fn redact(line: &str) -> String {
    static EMAIL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static TOKEN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let email = EMAIL.get_or_init(|| {
        regex::Regex::new(r"(?i)([a-z0-9._%+\-])[a-z0-9._%+\-]*@([a-z0-9.\-]+)").unwrap()
    });
    let token = TOKEN.get_or_init(|| {
        regex::Regex::new(r"eyJ[A-Za-z0-9_\-\.=]{20,}|[A-Za-z0-9+/]{40,}={0,2}").unwrap()
    });
    let step1 = email.replace_all(line, |c: &regex::Captures| {
        format!("{}***@{}", &c[1], &c[2])
    });
    token.replace_all(&step1, "***").into_owned()
}

pub fn logs_prune() {
    let dir = log_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("log") {
                return None;
            }
            let t = e.metadata().ok()?.modified().ok()?;
            Some((t, p))
        })
        .collect();
    files.sort_by_key(|(t, _)| *t);
    while files.len() > 10 {
        if let Some((_, p)) = files.first().cloned() {
            let _ = std::fs::remove_file(p);
            files.remove(0);
        }
    }
    let _ = Duration::from_secs(0);
}

pub fn open_folder(path: &Path) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op = to_wide("open");
        let file = to_wide(&path.to_string_lossy());
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
    }
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut v: Vec<u16> = std::ffi::OsStr::new(s).encode_wide().collect();
    v.push(0);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_roundtrip_plain() {
        let s = seal("hello-token");
        assert!(s.starts_with("plain:") || s.starts_with("dpapi:"));
        if s.starts_with("plain:") {
            assert_eq!(open(&s).unwrap(), "hello-token");
        }
    }

    #[test]
    fn redact_email_and_token() {
        let line = "user alice@example.com token eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9abc";
        let out = redact(line);
        assert!(!out.contains("alice@example.com"));
        assert!(!out.contains("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9abc"));
    }

    #[test]
    fn redact_token_in_command_line_and_env() {
        let token = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SignaturePart123";
        let line = format!("cloudflared run --token {token} TUNNEL_TOKEN={token}");
        let out = redact(&line);
        assert!(!out.contains(token));
        assert!(out.contains("***"));
    }

    #[test]
    fn old_config_without_language_defaults_to_auto() {
        let old: Config =
            serde_json::from_str(r#"{"version":2,"ui":{"theme":"light"},"profiles":[]}"#).unwrap();
        assert_eq!(old.ui.language, "auto");
        assert_eq!(old.ui.theme, "light");
    }

    #[test]
    fn fresh_config_defaults_to_light_theme() {
        assert_eq!(Config::default().ui.theme, "light");
    }

    #[test]
    fn saved_dark_theme_is_preserved() {
        let old: Config =
            serde_json::from_str(r#"{"version":2,"ui":{"theme":"dark"},"profiles":[]}"#).unwrap();
        assert_eq!(old.ui.theme, "dark");
    }

    #[test]
    fn relative_path_candidates_start_with_config_dir() {
        let c = absolute_candidates(std::path::Path::new("cloudflared.exe"));
        assert!(!c.is_empty());
        assert!(c[0].is_absolute());
        assert!(c[0].starts_with(config_dir()));
        assert!(c.iter().all(|p| p.is_absolute()));
    }

    #[test]
    fn resolve_path_never_returns_relative() {
        let dir = std::env::temp_dir();
        let abs = dir.join("cfp-resolve-test.bin");
        std::fs::write(&abs, b"x").unwrap();
        let resolved = resolve_path(&abs.to_string_lossy()).unwrap();
        assert!(std::path::Path::new(&resolved).is_absolute());
        assert_eq!(std::path::Path::new(&resolved), abs.as_path());
        let _ = std::fs::remove_file(&abs);
        assert!(resolve_path("").is_none());
        assert!(resolve_path("C:\\definitely-missing-cfp-test.exe").is_none());
    }

    #[test]
    fn config_roundtrip() {
        let cfg = Config::default();
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.profiles.len(), 1);
        assert_eq!(back.selected().unwrap().mode, "quick");
    }

    #[test]
    fn detects_shadowed_same_hostname_rule() {
        let rows = vec![
            IngressRow {
                hostname: "a.example.com".into(),
                path: String::new(),
                service: "http://localhost:8000".into(),
                no_tls_verify: false,
                http_host_header: String::new(),
            },
            IngressRow {
                hostname: "a.example.com".into(),
                path: "^/kf".into(),
                service: "http://localhost:8080".into(),
                no_tls_verify: false,
                http_host_header: String::new(),
            },
        ];
        assert_eq!(first_shadowed_ingress(&rows), Some((1, 2)));

        let mut rows = rows;
        rows[0].path = "^/admin$".into();
        assert_eq!(first_shadowed_ingress(&rows), None);
    }
}
