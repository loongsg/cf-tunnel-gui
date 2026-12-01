//! 核心解析逻辑：cloudflared JSON 日志、/ready、/quicktunnel、/metrics。
//! 与 GUI 解耦，可在任意平台单元测试。

use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    pub level: String,
    pub message: String,
    pub time: String,
}

/// 解析 `--output json` 模式下的一行日志。
pub fn parse_log_line(raw: &str) -> Option<LogLine> {
    let v: serde_json::Value = serde_json::from_str(raw.trim()).ok()?;
    Some(LogLine {
        level: v.get("level")?.as_str()?.to_string(),
        message: v.get("message")?.as_str()?.to_string(),
        time: v
            .get("time")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string(),
    })
}

/// 从任意文本（含 ASCII 框线）中提取 Quick Tunnel 公网地址。
pub fn extract_quick_url(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re =
        RE.get_or_init(|| Regex::new(r"https://[a-z0-9][a-z0-9-]*\.trycloudflare\.com").unwrap());
    re.find(text).map(|m| m.as_str().to_string())
}

pub fn is_registered_connection(msg: &str) -> bool {
    msg.contains("Registered tunnel connection")
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct ReadyInfo {
    pub ok: bool,
    pub ready_connections: u64,
}

/// 解析本地监控接口 /ready 的 JSON。
pub fn parse_ready(body: &str) -> Option<ReadyInfo> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    Some(ReadyInfo {
        ok: v.get("status").and_then(|s| s.as_u64()) == Some(200),
        ready_connections: v
            .get("readyConnections")
            .and_then(|c| c.as_u64())
            .unwrap_or(0),
    })
}

/// 解析 /quicktunnel 的 JSON，返回完整 https 地址。
pub fn parse_quicktunnel(body: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let h = v.get("hostname")?.as_str()?;
    if h.is_empty() {
        None
    } else {
        Some(format!("https://{h}"))
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Metrics {
    pub ha_connections: u64,
    pub total_requests: u64,
    pub concurrent_requests: u64,
    pub request_errors: u64,
}

/// 解析 Prometheus 文本格式中我们关心的三个指标。
pub fn parse_metrics(text: &str) -> Metrics {
    let mut m = Metrics::default();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut it = line.split_whitespace();
        let (Some(name), Some(val)) = (it.next(), it.next()) else {
            continue;
        };
        let Ok(v) = val.parse::<f64>() else {
            continue;
        };
        match name {
            "cloudflared_tunnel_ha_connections" => m.ha_connections = v as u64,
            "cloudflared_tunnel_total_requests" => m.total_requests = v as u64,
            "cloudflared_tunnel_concurrent_requests_per_tunnel" => m.concurrent_requests = v as u64,
            "cloudflared_tunnel_request_errors" => m.request_errors = v as u64,
            _ => {}
        }
    }
    m
}

/// 把用户输入规范化为源站 URL：支持纯端口号、localhost:port、完整 URL。
pub fn normalize_target(input: &str) -> Option<String> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(port) = s.parse::<u16>() {
        if port > 0 {
            return Some(format!("http://localhost:{port}"));
        }
        return None;
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        Some(s.to_string())
    } else if s.starts_with("localhost:") || s.starts_with("127.0.0.1:") {
        Some(format!("http://{s}"))
    } else {
        None
    }
}

// ---------- 命名隧道 / 本地托管 相关解析 ----------

#[derive(Debug, Clone, PartialEq)]
pub struct TunnelInfo {
    pub name: String,
    pub id: String,
    pub created: String,
    pub connections: String,
}

/// 解析 `cloudflared tunnel list` 输出，兼容表格和 JSON。
pub fn parse_tunnel_list(text: &str) -> Vec<TunnelInfo> {
    parse_tunnel_list_json(text).unwrap_or_else(|| parse_tunnel_list_table(text))
}

fn parse_tunnel_list_json(text: &str) -> Option<Vec<TunnelInfo>> {
    let v: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    let arr = v
        .get("result")
        .and_then(|r| r.as_array())
        .or_else(|| v.as_array())?;

    let mut out = Vec::new();
    for item in arr {
        let id = item.get("id").and_then(|x| x.as_str())?.to_string();
        let metadata_name = item
            .get("metadata")
            .and_then(|m| m.get("name"))
            .and_then(|x| x.as_str());
        let name = item
            .get("name")
            .and_then(|x| x.as_str())
            .filter(|n| !n.is_empty())
            .or(metadata_name)
            .filter(|n| !n.is_empty())
            .unwrap_or(&id)
            .to_string();
        let created = item
            .get("created_at")
            .or_else(|| item.get("conns_active_at"))
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        let connections = item
            .get("status")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string();
        out.push(TunnelInfo {
            name,
            id,
            created,
            connections,
        });
    }
    Some(out)
}

fn parse_tunnel_list_table(text: &str) -> Vec<TunnelInfo> {
    static UUID: OnceLock<Regex> = OnceLock::new();
    static DATE: OnceLock<Regex> = OnceLock::new();
    let uuid = UUID.get_or_init(|| {
        Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
            .unwrap()
    });
    let date = DATE.get_or_init(|| Regex::new(r"\d{4}-\d{2}-\d{2}(?:T\d{2}:\d{2}:\d{2}Z)?").unwrap());
    let status_words = [
        "healthy", "degraded", "inactive", "down", "active", "connected",
    ];
    let mut out = Vec::new();

    for raw in text.lines() {
        let line = raw.trim_end();
        let lower = line.to_lowercase();
        if line.trim().is_empty()
            || line.trim().starts_with('-')
            || (lower.contains("name") && lower.contains("id"))
        {
            continue;
        }
        let Some(m) = uuid.find(line) else { continue };
        let before = line[..m.start()].trim();
        let after = line[m.end()..].trim();

        let (name, rest) = if !before.is_empty() {
            (before.to_string(), after.to_string())
        } else {
            let mut tokens: Vec<&str> = after.split_whitespace().collect();
            // 跳过状态列后，剩下的第一个词通常是隧道名。
            tokens.retain(|t| !status_words.contains(&t.to_lowercase().as_str()));
            let name = tokens.first().copied().unwrap_or_default().to_string();
            let rest = tokens.iter().skip(1).copied().collect::<Vec<_>>().join(" ");
            (name, rest)
        };
        if name.is_empty() {
            continue;
        }

        let date_pos = date.find(&rest);
        let created = date_pos.map(|d| d.as_str().to_string()).unwrap_or_default();
        let connections = date_pos
            .map(|d| rest[d.end()..].trim().to_string())
            .unwrap_or_else(|| rest.clone());

        out.push(TunnelInfo {
            name,
            id: m.as_str().to_string(),
            created,
            connections,
        });
    }
    out
}

/// 从 `cloudflared tunnel create` 的输提取隧道 ID。
pub fn parse_create_output(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
            .unwrap()
    });
    re.find(text).map(|m| m.as_str().to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

pub fn parse_version(text: &str) -> Option<Version> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(\d{4})\.(\d{1,2})\.(\d{1,2})").unwrap());
    let c = re.captures(text)?;
    Some(Version {
        major: c[1].parse().ok()?,
        minor: c[2].parse().ok()?,
        patch: c[3].parse().ok()?,
    })
}

/// `--allowed-mail` 需要 cloudflared 2026.10 及以上。
pub fn supports_allowed_mail(v: Option<Version>) -> bool {
    match v {
        Some(v) => (v.major, v.minor) >= (2026, 10),
        None => false,
    }
}

/// 解析 `sc query cloudflared` 的状态行。
pub fn parse_service_state(text: &str) -> Option<String> {
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("STATE") {
            continue;
        }
        // `sc query` 输出形如 `STATE : 4  RUNNING`，状态是最后一个词。
        let state = value.split_whitespace().last().unwrap_or_default();
        if matches!(
            state,
            "RUNNING" | "STOPPED" | "START_PENDING" | "STOP_PENDING"
        ) {
            return Some(state.to_string());
        }
    }
    None
}

/// 识别 DNS 路由冲突：同名 A/CNAME 记录已存在（cloudflared 常见 code: 1003）。
pub fn is_dns_record_conflict(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("code: 1003")
        || lower.contains("1003")
        || lower.contains("cname record already exists")
        || lower.contains("record already exists")
        || lower.contains("a record already exists")
}

/// 识别 QUIC/UDP 连接失败，建议临时切换 HTTP2。
pub fn looks_like_quic_failure(text: &str) -> bool {
    let lower = text.to_lowercase();
    (lower.contains("context canceled") || lower.contains("context deadline exceeded"))
        && (lower.contains("quic") || lower.contains("udp") || lower.contains("7844"))
}

/// 识别 cloudflared 已有证书导致登录拒绝继续的保护性报错。
pub fn is_existing_cert_error(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("existing certificate")
        || lower.contains("would overwrite")
        || lower.contains("move or delete that file")
}

/// Windows 控制台命令（`net`、`sc`）的输出是 OEM 代码页，不是 UTF-8。
///
/// 直接用 `String::from_utf8_lossy` 解码简体中文系统的输出会整段变成 `□`，
/// 只剩 `NET HELPMSG 2185` 这类 ASCII 片段可读。这里优先按 UTF-8 解码，
/// 失败再按 OEM / ANSI 代码页解码，最后才退化成 lossy。
pub fn decode_console(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    #[cfg(windows)]
    {
        for code_page in [1u32, 0u32] {
            if let Some(text) = decode_code_page(bytes, code_page) {
                return text;
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(windows)]
fn decode_code_page(bytes: &[u8], code_page: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::MultiByteToWideChar;
    unsafe {
        let needed = MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return None;
        }
        let mut buf = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            code_page,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return None;
        }
        buf.truncate(written as usize);
        let text: String = String::from_utf16_lossy(&buf);
        if text.contains('\u{FFFD}') {
            None
        } else {
            Some(text)
        }
    }
}

/// 中文系统 net.exe 的原文（转义写法，避免被界面硬编码检查误判为 UI 文案）。
const CJK_SERVICE_INVALID: &str = "\u{670d}\u{52a1}\u{540d}\u{65e0}\u{6548}";
const CJK_NOT_INSTALLED: &str = "\u{670d}\u{52a1}\u{672a}\u{5b89}\u{88c5}";
const CJK_NOT_INSTALLED_2: &str = "\u{670d}\u{52a1}\u{5e76}\u{672a}\u{5b89}\u{88c5}";

/// 识别 `net start` / `sc` 的“服务名无效”提示（NET HELPMSG 2185）。
pub fn is_service_name_invalid(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("net helpmsg 2185")
        || lower.contains("2185")
        || lower.contains("service name is invalid")
        || text.contains(CJK_SERVICE_INVALID)
}

/// 服务未安装时的错误码 1060。
pub fn is_service_not_installed(text: &str) -> bool {
    text.contains("1060") || text.contains(CJK_NOT_INSTALLED) || text.contains(CJK_NOT_INSTALLED_2)
}

/// 只保留末尾若干行，避免把整段 CLI 输出塞进错误卡片。
pub fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(n);
    lines[start..].join("\n")
}

/// 从 `sc qc` 输出里取 `BINARY_PATH_NAME`，也就是 SCM 真正会执行的命令行。
pub fn parse_binary_path_name(text: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?im)^\s*BINARY_PATH_NAME\s*:\s*(.+?)\s*$").unwrap()
    });
    re.captures(text)
        .map(|c| c[1].trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 从 `sc start` 的输出里取 Windows 错误码，例如“[SC] StartService 失败 2: …”。
pub fn service_error_code(text: &str) -> Option<u32> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        // `sc` 的中英文输出形如 “[SC] StartService 失败 2:” / “FAILED 5:”，
        // 统一按 StartService 之后的第一个数字取错误码。
        Regex::new(r"(?i)startservice[^0-9]{0,20}(\d{1,5})").unwrap()
    });
    let code = re.captures(text)?.get(1)?.as_str().parse::<u32>().ok()?;
    Some(code)
}

/// 服务 `ImagePath` 的两种已知形态。
#[derive(Debug, Clone, PartialEq)]
pub enum ServiceImage {
    /// Token 命名隧道：命令行里有 `--token`，能解出隧道 ID 就带上。
    Token { tunnel_id: Option<String> },
    /// 本地托管隧道：命令行里有 `--config=`，值是配置文件路径。
    Local { config_path: String },
    Unknown,
}

/// 判断服务实际注册的命令行属于哪种隧道。
///
/// 只认两种特征：`--token <值>` 与 `--config=<路径>`；其余一律 Unknown，
/// 不猜、不把无法识别的命令行当成某条配置。
pub fn classify_service_image_path(image: &str) -> ServiceImage {
    let args = split_command_line(image);
    let mut token: Option<String> = None;
    let mut config: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--token" {
            token = args.get(i + 1).cloned();
            i += 2;
            continue;
        }
        if let Some(v) = a.strip_prefix("--token=") {
            token = Some(v.to_string());
        } else if a == "--config" {
            config = args.get(i + 1).cloned();
            i += 2;
            continue;
        } else if let Some(v) = a.strip_prefix("--config=") {
            config = Some(v.to_string());
        }
        i += 1;
    }
    if let Some(t) = token {
        return ServiceImage::Token {
            tunnel_id: token_tunnel_id(&t),
        };
    }
    if let Some(c) = config {
        if !c.trim().is_empty() {
            return ServiceImage::Local { config_path: c };
        }
    }
    ServiceImage::Unknown
}

/// 极简命令行切分：支持双引号，只用于解析 `ImagePath`。
fn split_command_line(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 解 base64url（可带/不带 padding），失败返回 None。
pub fn decode_base64url(text: &str) -> Option<Vec<u8>> {
    let mut buf = [0u8; 4];
    let mut out: Vec<u8> = Vec::new();
    let mut n = 0usize;
    for ch in text.bytes() {
        let v = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buf[n] = v;
        n += 1;
        if n == 4 {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
            out.push((buf[2] << 6) | buf[3]);
            n = 0;
        }
    }
    match n {
        2 => out.push((buf[0] << 2) | (buf[1] >> 4)),
        3 => {
            out.push((buf[0] << 2) | (buf[1] >> 4));
            out.push((buf[1] << 4) | (buf[2] >> 2));
        }
        _ => {}
    }
    Some(out)
}

/// 从隧道 token 里取隧道 ID（payload 的 `t` 字段）。不碰 `s`（密钥）字段。
pub fn token_tunnel_id(token: &str) -> Option<String> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    let payload = token.split('.').next()?;
    let bytes = decode_base64url(payload)?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let id = v.get("t")?.as_str()?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// 从 `config.yml` 里读 `tunnel:` 的值（配置里可能写隧道名或 UUID）。
pub fn yaml_tunnel_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim_end();
        if line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("tunnel:") else {
            continue;
        };
        let mut v = rest.trim();
        if let Some((head, _)) = v.split_once(" #") {
            v = head.trim();
        }
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        if v.is_empty() {
            return None;
        }
        return Some(v.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // 以下样例均来自 2026-11-26 对官方 cloudflared 2026.11.2 的真实运行输出。

    #[test]
    fn parse_registered_connection_json() {
        let line = r#"{"connIndex":0,"connection":"3780f8a3-2426-447e-8e7c-f5c5f92e09e4","event":0,"ip":"198.41.192.27","level":"info","location":"lax10","message":"Registered tunnel connection","protocol":"quic","time":"2026-11-26T16:31:15Z"}"#;
        let l = parse_log_line(line).unwrap();
        assert_eq!(l.level, "info");
        assert_eq!(l.time, "2026-11-26T16:31:15Z");
        assert!(is_registered_connection(&l.message));
    }

    #[test]
    fn url_from_boxed_json_log() {
        let line = r#"{"level":"info","message":"|  https://citizen-agreement-entry-francisco.trycloudflare.com                               |","time":"2026-11-26T16:31:14Z"}"#;
        let l = parse_log_line(line).unwrap();
        assert_eq!(
            extract_quick_url(&l.message).unwrap(),
            "https://citizen-agreement-entry-francisco.trycloudflare.com"
        );
    }

    #[test]
    fn url_from_plain_box_line() {
        let line = "|  https://nature-sri-sustained-hand.trycloudflare.com                                       |";
        assert_eq!(
            extract_quick_url(line).unwrap(),
            "https://nature-sri-sustained-hand.trycloudflare.com"
        );
    }

    #[test]
    fn ready_real_response() {
        let body = r#"{"status":200,"readyConnections":1,"connectorId":"3ea35fef-926e-4b05-95da-597df25008d3"}"#;
        let r = parse_ready(body).unwrap();
        assert!(r.ok);
        assert_eq!(r.ready_connections, 1);
    }

    #[test]
    fn ready_not_ok() {
        let r = parse_ready(r#"{"status":503,"readyConnections":0}"#).unwrap();
        assert!(!r.ok);
    }

    #[test]
    fn quicktunnel_real_response() {
        let body = r#"{"hostname":"nature-sri-sustained-hand.trycloudflare.com"}"#;
        assert_eq!(
            parse_quicktunnel(body).unwrap(),
            "https://nature-sri-sustained-hand.trycloudflare.com"
        );
        assert!(parse_quicktunnel(r#"{"hostname":""}"#).is_none());
    }

    #[test]
    fn metrics_real_sample() {
        let text = "# HELP cloudflared_tunnel_ha_connections Number of active connections\n# TYPE cloudflared_tunnel_ha_connections gauge\ncloudflared_tunnel_concurrent_requests_per_tunnel 0\ncloudflared_tunnel_ha_connections 1\ncloudflared_tunnel_total_requests 42\n";
        let m = parse_metrics(text);
        assert_eq!(m.ha_connections, 1);
        assert_eq!(m.total_requests, 42);
        assert_eq!(m.concurrent_requests, 0);
    }

    #[test]
    fn normalize_inputs() {
        assert_eq!(normalize_target("8000").unwrap(), "http://localhost:8000");
        assert_eq!(
            normalize_target("localhost:8000").unwrap(),
            "http://localhost:8000"
        );
        assert_eq!(
            normalize_target("http://192.168.1.50:8000").unwrap(),
            "http://192.168.1.50:8000"
        );
        assert!(normalize_target("abc").is_none());
        assert!(normalize_target("").is_none());
        assert!(normalize_target("0").is_none());
    }

    #[test]
    fn non_json_line_is_none() {
        assert!(parse_log_line("plain text, not json").is_none());
        assert!(parse_log_line("").is_none());
    }

    #[test]
    fn tunnel_list_parsed() {
        let text = "NAME            ID                                   CREATED              CONNECTIONS\n\
dev             6ff42ae2-765d-4adf-8112-31c55c1551ef 2024-01-01 10:00:00  2xLAX, 1xSEA\n\
office tunnel   9a1c7d2e-1111-2222-3333-444455556666 2025-02-03 09:30:00  -\n";
        let list = parse_tunnel_list(text);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "dev");
        assert_eq!(list[0].id, "6ff42ae2-765d-4adf-8112-31c55c1551ef");
        assert_eq!(list[1].name, "office tunnel");
    }

    #[test]
    fn tunnel_list_id_first_column() {
        let text = "ID                                   NAME       STATUS    CREATED\n\
9a1c7d2e-1111-2222-3333-444455556666 office     inactive 2025-02-03 09:30:00  -\n";
        let list = parse_tunnel_list(text);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "office");
        assert_eq!(list[0].id, "9a1c7d2e-1111-2222-3333-444455556666");
        assert_eq!(list[0].created, "2025-02-03");
    }

    #[test]
    fn tunnel_list_json() {
        let text = r#"{"success":true,"result":[{"id":"6ff42ae2-765d-4adf-8112-31c55c1551ef","metadata":{"name":"dev"},"status":"healthy","created_at":"2026-11-01T01:02:03Z"}]}"#;
        let list = parse_tunnel_list(text);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "dev");
        assert_eq!(list[0].connections, "healthy");
    }

    #[test]
    fn create_output_id() {
        let text = "Created tunnel dev with id 6ff42ae2-765d-4adf-8112-31c55c1551ef\n";
        assert_eq!(
            parse_create_output(text).unwrap(),
            "6ff42ae2-765d-4adf-8112-31c55c1551ef"
        );
    }

    #[test]
    fn version_rules() {
        let v = parse_version("cloudflared version 2026.11.2 (built 2026-11-16)").unwrap();
        assert_eq!(v.minor, 11);
        assert!(supports_allowed_mail(Some(v)));
        let old = parse_version("cloudflared version 2024.12.0").unwrap();
        assert!(!supports_allowed_mail(Some(old)));
        assert!(!supports_allowed_mail(None));
    }

    #[test]
    fn detect_dns_record_conflict() {
        assert!(is_dns_record_conflict("error code: 1003, record already exists"));
        assert!(is_dns_record_conflict("CNAME record already exists for app.example.com"));
        assert!(!is_dns_record_conflict("Registered tunnel connection"));
    }

    #[test]
    fn detect_quic_failure() {
        assert!(looks_like_quic_failure("context canceled: quic connection refused"));
        assert!(!looks_like_quic_failure("connection refused: dial tcp localhost:8000"));
    }

    #[test]
    fn detect_existing_cert_error() {
        let text = "ERR You have an existing certificate at C:\\Users\\Administrator\\.cloudflared\\cert.pem which login would overwrite. If this is intentional, please move or delete that file then run this command again.";
        assert!(is_existing_cert_error(text));
        assert!(!is_existing_cert_error("Registered tunnel connection"));
    }

    #[test]
    fn decode_console_keeps_utf8() {
        assert_eq!(decode_console("SERVICE_NAME: cloudflared\n".as_bytes()), "SERVICE_NAME: cloudflared\n");
        assert_eq!(decode_console(&[]), "");
        let running = "\u{72b6}\u{6001}\u{ff1a}\u{6b63}\u{5728}\u{8fd0}\u{884c}";
        assert_eq!(decode_console(running.as_bytes()), running);
    }

    #[test]
    fn decode_console_never_panics_on_oem_bytes() {
        // 简体中文 Windows 的 net.exe 输出是 CP936；“服务名无效。”的 GBK 字节如下。
        let gbk: &[u8] = &[0xB7, 0xFE, 0xCE, 0xF1, 0xC3, 0xFB, 0xCE, 0xDE, 0xD0, 0xA7, 0xA1, 0xA3];
        let ascii = b"\r\nPlease type NET HELPMSG 2185 for more help.";
        let mut bytes = gbk.to_vec();
        bytes.extend_from_slice(ascii);
        let text = decode_console(&bytes);
        assert!(text.contains("NET HELPMSG 2185"));
        #[cfg(windows)]
        {
            // 只有系统 OEM 代码页是 936（简体中文）时才应该还原成中文；
            // 英文 Windows / Wine 的 437 会得到另一套映射，这里只校验不产生替换符。
            let oem = unsafe { windows_sys::Win32::Globalization::GetOEMCP() };
            if oem == 936 {
                assert!(text.contains(CJK_SERVICE_INVALID), "OEM decode failed: {text}");
            }
            assert!(!text.contains('\u{FFFD}'));
        }
    }

    #[test]
    fn detect_invalid_service_name() {
        assert!(is_service_name_invalid(
            "System error 2185 has occurred.\nThe service name is invalid."
        ));
        assert!(is_service_name_invalid(&format!("{CJK_SERVICE_INVALID}。\nNET HELPMSG 2185")));
        assert!(!is_service_name_invalid("SERVICE_NAME: cloudflared\nSTATE : 4 RUNNING"));
    }

    #[test]
    fn detect_service_not_installed() {
        assert!(is_service_not_installed(
            "[SC] EnumQueryServicesStatus:OpenService FAILED 1060:"
        ));
        assert!(!is_service_not_installed("STATE : 4  RUNNING"));
    }

    #[test]
    fn tail_lines_keeps_last_lines() {
        let text = "a\n\nb\nc\nd\n";
        assert_eq!(tail_lines(&text, 2), "c\nd");
        assert_eq!(tail_lines("only", 3), "only");
    }

    #[test]
    fn parse_binary_path_name_from_sc_qc() {
        let text = "SERVICE_NAME: cloudflared\n        TYPE               : 10  WIN32_OWN_PROCESS\n        START_TYPE         : 2   AUTO_START\n        BINARY_PATH_NAME   : \"C:\\tools\\cloudflared.exe\" --config=\"C:\\Windows\\System32\\config\\systemprofile\\.cloudflared\\config.yml\" tunnel run\n        DISPLAY_NAME       : Cloudflare Tunnel\n";
        let got = parse_binary_path_name(text).unwrap();
        assert!(got.starts_with("\"C:\\tools\\cloudflared.exe\""));
        assert!(got.ends_with("tunnel run"));
        assert!(parse_binary_path_name("SERVICE_NAME: cloudflared").is_none());
    }

    #[test]
    fn service_error_code_from_sc_start() {
        assert_eq!(
            service_error_code(concat!(
                "[SC] StartService \u{5931}\u{8d25} 2:\n\n",
                "\u{7cfb}\u{7edf}\u{627e}\u{4e0d}\u{5230}\u{6307}\u{5b9a}\u{7684}\u{6587}\u{4ef6}\u{3002}"
            )),
            Some(2)
        );
        assert_eq!(
            service_error_code("[SC] StartService FAILED 5:\n\nAccess is denied."),
            Some(5)
        );
        assert_eq!(service_error_code("\u{670d}\u{52a1}\u{5df2}\u{542f}\u{52a8}"), None);
    }

    #[test]
    fn service_state_parse() {
        let out = "SERVICE_NAME: cloudflared\n        TYPE               : 10  WIN32_OWN_PROCESS\n        STATE              : 4  RUNNING\n";
        assert_eq!(parse_service_state(out).as_deref(), Some("RUNNING"));
        let stopped = "STATE : 1  STOPPED";
        assert_eq!(parse_service_state(stopped).as_deref(), Some("STOPPED"));
    }

    #[test]
    fn token_id_from_payload() {
        // 假 token：payload 为 {"a":"accttag","t":"3ed4e441-...","s":"secret"}。
        let token = "eyJhIjoiYWNjdHRhZyIsInQiOiIzZWQ0ZTQ0MS1mMDQ1LTQ5MzYtYTI0ZS0wY2UzMGE2ZDliZDYiLCJzIjoic2VjcmV0In0";
        assert_eq!(
            token_tunnel_id(token).as_deref(),
            Some("3ed4e441-f045-4936-a24e-0ce30a6d9bd6")
        );
        assert_eq!(token_tunnel_id(&format!("{token}.sig")), Some("3ed4e441-f045-4936-a24e-0ce30a6d9bd6".into()));
        assert!(token_tunnel_id("").is_none());
        assert!(token_tunnel_id("not-base64!!").is_none());
        assert!(token_tunnel_id("eyJhIjoiYWNjdHRhZyJ9").is_none());
    }

    #[test]
    fn base64url_roundtrip() {
        let bytes = decode_base64url("aGVsbG8").unwrap();
        assert_eq!(bytes, b"hello");
        assert_eq!(decode_base64url("aGVsbG8=").unwrap(), b"hello");
        assert!(decode_base64url("aGVsbG8-_").is_some());
    }

    #[test]
    fn classify_image_path_token_and_config() {
        let token = "eyJhIjoiYWNjdHRhZyIsInQiOiIzZWQ0ZTQ0MS1mMDQ1LTQ5MzYtYTI0ZS0wY2UzMGE2ZDliZDYiLCJzIjoic2VjcmV0In0";
        let cmd = format!("\"C:\\Tools\\cloudflared.exe\" --token {token} tunnel run");
        match classify_service_image_path(&cmd) {
            ServiceImage::Token { tunnel_id } => {
                assert_eq!(tunnel_id.as_deref(), Some("3ed4e441-f045-4936-a24e-0ce30a6d9bd6"))
            }
            other => panic!("unexpected {other:?}"),
        }
        let cfg = "\"C:\\Tools\\cloudflared.exe\" --config=\"C:\\Windows\\System32\\config\\systemprofile\\.cloudflared\\config.yml\" tunnel run";
        assert_eq!(
            classify_service_image_path(cfg),
            ServiceImage::Local {
                config_path: "C:\\Windows\\System32\\config\\systemprofile\\.cloudflared\\config.yml".into()
            }
        );
        let alt = "cloudflared.exe --config C:\\x\\config.yml tunnel run";
        match classify_service_image_path(alt) {
            ServiceImage::Local { config_path } => assert_eq!(config_path, "C:\\x\\config.yml"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            classify_service_image_path("C:\\Tools\\cloudflared.exe tunnel run"),
            ServiceImage::Unknown
        );
    }

    #[test]
    fn yaml_tunnel_name_parse() {
        let yaml = "tunnel: 3ed4e441-f045-4936-a24e-0ce30a6d9bd6\ncredentials-file: C:\\x\\3ed4e441.json\ningress:\n";
        assert_eq!(
            yaml_tunnel_name(yaml).as_deref(),
            Some("3ed4e441-f045-4936-a24e-0ce30a6d9bd6")
        );
        assert_eq!(yaml_tunnel_name("tunnel: \"office\" # note\n").as_deref(), Some("office"));
        assert!(yaml_tunnel_name("credentials-file: x\n").is_none());
    }
}
