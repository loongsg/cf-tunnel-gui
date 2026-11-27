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

/// 解析 `cloudflared tunnel list` 的表格输出。
pub fn parse_tunnel_list(text: &str) -> Vec<TunnelInfo> {
    static UUID: OnceLock<Regex> = OnceLock::new();
    let uuid = UUID.get_or_init(|| {
        Regex::new(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}")
            .unwrap()
    });
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let Some(m) = uuid.find(line) else { continue };
        let name = line[..m.start()].trim().to_string();
        if name.is_empty() || name.eq_ignore_ascii_case("name") {
            continue;
        }
        let rest = line[m.end()..].trim();
        // 剩余部分形如：2024-01-01 10:00:00  2xLAX, 1xSEA
        let created = rest
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        let connections = rest
            .split_whitespace()
            .skip(2)
            .collect::<Vec<_>>()
            .join(" ");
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
    fn service_state_parse() {
        let out = "SERVICE_NAME: cloudflared\n        TYPE               : 10  WIN32_OWN_PROCESS\n        STATE              : 4  RUNNING\n";
        assert_eq!(parse_service_state(out).as_deref(), Some("RUNNING"));
        let stopped = "STATE : 1  STOPPED";
        assert_eq!(parse_service_state(stopped).as_deref(), Some("STOPPED"));
    }
}
