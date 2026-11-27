//! cloudflared 定位、命令构造、进程输出、下载、服务与本地托管操作。

use crate::config::{Advanced, Profile};
use crate::core::{self, Version};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

pub const DOWNLOAD_URL: &str =
    "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe";
const RELEASE_API: &str = "https://api.github.com/repos/cloudflare/cloudflared/releases/latest";

#[derive(Debug, Clone, Default)]
pub struct Cloudflared {
    pub path: String,
    pub raw_version: String,
    pub version: Option<Version>,
}

impl Cloudflared {
    pub fn detect() -> Self {
        Self::detect_with("")
    }

    /// 优先使用保存的路径；失效时回退自动探测。
    pub fn detect_with(saved: &str) -> Self {
        let mut cf = Self::default();
        if let Some(p) = crate::config::resolve_path(saved).or_else(detect_exe) {
            cf.path = p;
            cf.refresh_version();
        }
        cf
    }

    /// 保存路径失效时是否发生了回退（用于界面提示）。
    pub fn fell_back(saved: &str) -> bool {
        !saved.trim().is_empty() && crate::config::resolve_path(saved).is_none()
    }

    pub fn is_ready(&self) -> bool {
        !self.path.trim().is_empty() && Path::new(self.path.trim()).is_file()
    }

    pub fn refresh_version(&mut self) {
        self.raw_version.clear();
        self.version = None;
        if !self.is_ready() {
            return;
        }
        let mut cmd = Command::new(self.path.trim());
        cmd.arg("--version").stdin(Stdio::null()).stderr(Stdio::null());
        hide_window(&mut cmd);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(line) = text.lines().next() {
                self.raw_version = line.trim().to_string();
                self.version = core::parse_version(line);
            }
        }
    }

    pub fn version_text(&self) -> String {
        if self.raw_version.is_empty() {
            "未知版本".into()
        } else {
            self.raw_version
                .replace("cloudflared version", "")
                .trim()
                .to_string()
        }
    }
}

pub fn detect_exe() -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("cloudflared.exe"));
            candidates.push(dir.join("bin").join("cloudflared.exe"));
        }
    }
    candidates.push(crate::config::config_dir().join("bin").join("cloudflared.exe"));
    candidates.push(PathBuf::from("cloudflared.exe"));
    #[cfg(windows)]
    {
        if let Ok(v) = std::env::var("ProgramFiles(x86)") {
            candidates.push(PathBuf::from(v).join("cloudflared").join("cloudflared.exe"));
        }
        if let Ok(v) = std::env::var("ProgramFiles") {
            candidates.push(PathBuf::from(v).join("cloudflared").join("cloudflared.exe"));
        }
        if let Ok(v) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(v)
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links")
                    .join("cloudflared.exe"),
            );
        }
        if let Ok(v) = std::env::var("USERPROFILE") {
            let home = PathBuf::from(v);
            candidates.push(home.join("cloudflared.exe"));
            candidates.push(home.join("Downloads").join("cloudflared.exe"));
            candidates.push(home.join(".cloudflared").join("cloudflared.exe"));
        }
        candidates.push(PathBuf::from("C:\\tools\\cloudflared.exe"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

pub fn cert_path() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        PathBuf::from(profile).join(".cloudflared").join("cert.pem")
    } else {
        crate::config::config_dir().join("cert.pem")
    }
}

pub fn credentials_path(tunnel_id: &str) -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        PathBuf::from(profile)
            .join(".cloudflared")
            .join(format!("{tunnel_id}.json"))
    } else {
        crate::config::config_dir().join(format!("{tunnel_id}.json"))
    }
}

pub fn advanced_args(adv: &Advanced) -> Vec<String> {
    let mut args = Vec::new();
    if adv.protocol != "auto" && !adv.protocol.is_empty() {
        args.push("--protocol".into());
        args.push(adv.protocol.clone());
    }
    if adv.edge_ip_version != "auto" && !adv.edge_ip_version.is_empty() {
        args.push("--edge-ip-version".into());
        args.push(adv.edge_ip_version.clone());
    }
    if adv.us_region {
        args.push("--region".into());
        args.push("us".into());
    }
    if adv.retries != 5 {
        args.push("--retries".into());
        args.push(adv.retries.to_string());
    }
    if adv.grace_period != 30 {
        args.push("--grace-period".into());
        args.push(adv.grace_period.to_string());
    }
    if !adv.loglevel.is_empty() && adv.loglevel != "info" {
        args.push("--loglevel".into());
        args.push(adv.loglevel.clone());
    }
    args
}

/// 构造运行命令参数（不含 exe 路径）。
pub fn build_run_args(p: &Profile, metrics: &str, local_config: Option<&Path>) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = vec![
        "tunnel".into(),
        "--no-autoupdate".into(),
        "--output".into(),
        "json".into(),
    ];
    match p.mode.as_str() {
        "token" => {
            let token = crate::config::open(&p.token_enc)
                .ok_or("令牌未保存或无法解密，请重新粘贴隧道令牌")?;
            args.push("run".into());
            args.push("--token".into());
            args.push(token);
        }
        "local" => {
            if p.local.tunnel_name.trim().is_empty() {
                return Err("请先选择或创建一条命名隧道".into());
            }
            let cfg = local_config.ok_or("本地配置文件尚未生成")?;
            args.push("--config".into());
            args.push(cfg.to_string_lossy().into_owned());
            args.push("run".into());
            args.push(p.local.tunnel_name.trim().to_string());
        }
        _ => {
            let target = core::normalize_target(&p.quick.target)
                .ok_or("本地服务地址格式不对：可填端口号（如 8000）或完整地址")?;
            args.push("--url".into());
            args.push(target);
        }
    }
    args.extend(advanced_args(&p.advanced));
    args.push("--metrics".into());
    args.push(metrics.to_string());
    if p.mode == "quick" {
        let mails = p.quick.allowed_mail.trim();
        if !mails.is_empty() {
            for m in mails.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                args.push("--allowed-mail".into());
                args.push(m.to_string());
            }
        }
    }
    Ok(args)
}

pub fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// 同步执行并合并输出（stdout + stderr）。
pub fn run_capture(exe: &str, args: &[String], envs: &[(&str, String)]) -> Result<String, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| format!("启动 cloudflared 失败：{e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    if out.status.success() {
        Ok(text)
    } else {
        Err(nonempty(text).unwrap_or_else(|| format!("命令失败（退出码 {:?}）", out.status.code())))
    }
}

fn nonempty(text: String) -> Option<String> {
    let t = text.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// 逐行读取子进程输出（用于 login 这类需要实时展示 URL 的命令）。
pub fn spawn_streaming(
    exe: &str,
    args: &[String],
    tx: Sender<String>,
) -> Result<Child, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("启动 cloudflared 失败：{e}"))?;

    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    Ok(child)
}

pub fn wait_with_timeout(child: &mut Child, timeout: Duration) -> Result<std::process::ExitStatus, String> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    return Err("命令执行超时".into());
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

// ---------- 本地托管隧道 ----------

pub fn login_args() -> Vec<String> {
    vec!["tunnel".into(), "login".into()]
}

pub fn list_args() -> Vec<String> {
    vec!["tunnel".into(), "list".into()]
}

pub fn create_args(name: &str) -> Vec<String> {
    vec!["tunnel".into(), "create".into(), name.trim().into()]
}

pub fn route_args(name: &str, hostname: &str) -> Vec<String> {
    vec![
        "tunnel".into(),
        "route".into(),
        "dns".into(),
        name.trim().into(),
        hostname.trim().into(),
    ]
}

pub fn delete_args(name: &str) -> Vec<String> {
    vec!["tunnel".into(), "delete".into(), "-f".into(), name.trim().into()]
}

pub fn ingress_validate_args(path: &Path) -> Vec<String> {
    vec![
        "tunnel".into(),
        "ingress".into(),
        "validate".into(),
        "--config".into(),
        path.to_string_lossy().into_owned(),
    ]
}

/// 生成 config.yml（含 catch-all 规则）。
pub fn write_local_config(profile: &Profile, tunnel_id: &str, path: &Path) -> Result<(), String> {
    let name = if tunnel_id.trim().is_empty() {
        profile.local.tunnel_name.trim().to_string()
    } else {
        tunnel_id.to_string()
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let creds = credentials_path(tunnel_id);
    let mut yaml = String::new();
    yaml.push_str(&format!("tunnel: {}\n", yaml_scalar(&name)));
    yaml.push_str(&format!("credentials-file: {}\n", yaml_scalar(&creds.to_string_lossy())));
    yaml.push_str("ingress:\n");
    for row in &profile.local.ingress {
        if row.hostname.trim().is_empty() || row.service.trim().is_empty() {
            continue;
        }
        yaml.push_str(&format!("  - hostname: {}\n", yaml_scalar(row.hostname.trim())));
        yaml.push_str(&format!("    service: {}\n", yaml_scalar(row.service.trim())));
        if row.no_tls_verify || !row.http_host_header.trim().is_empty() {
            yaml.push_str("    originRequest:\n");
            if row.no_tls_verify {
                yaml.push_str("      noTLSVerify: true\n");
            }
            if !row.http_host_header.trim().is_empty() {
                yaml.push_str(&format!(
                    "      httpHostHeader: {}\n",
                    yaml_scalar(row.http_host_header.trim())
                ));
            }
        }
    }
    yaml.push_str("  - service: http_status:404\n");
    let tmp = path.with_extension("yml.tmp");
    std::fs::write(&tmp, &yaml).map_err(|e| format!("写入配置失败：{e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("保存配置失败：{e}"))?;
    Ok(())
}

fn yaml_scalar(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "")))
}

pub fn profile_dir(profile_id: &str) -> PathBuf {
    crate::config::config_dir().join("profiles").join(profile_id)
}

// ---------- 下载与版本 ----------

pub struct DownloadInfo {
    pub version: String,
    pub digest: Option<String>,
    pub url: String,
}

pub fn latest_release() -> Result<DownloadInfo, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .user_agent("tunnel-panel/2.0")
        .build();
    let resp = agent.get(RELEASE_API).call().map_err(|e| format!("查询最新版本失败：{e}"))?;
    let v: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    let mut digest = None;
    let mut url = DOWNLOAD_URL.to_string();
    if let Some(assets) = v.get("assets").and_then(|a| a.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if name.contains("windows-amd64") && name.ends_with(".exe") {
                if let Some(u) = a.get("browser_download_url").and_then(|u| u.as_str()) {
                    url = u.to_string();
                }
                digest = a
                    .get("digest")
                    .and_then(|d| d.as_str())
                    .map(|d| d.trim_start_matches("sha256:").to_string());
                break;
            }
        }
    }
    Ok(DownloadInfo {
        version: tag,
        digest,
        url,
    })
}

pub fn download(
    info: &DownloadInfo,
    dest: &Path,
    progress: impl Fn(u64, Option<u64>),
) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .user_agent("tunnel-panel/2.0")
        .build();
    let resp = agent.get(&info.url).call().map_err(|e| format!("下载失败：{e}"))?;
    let total = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok());
    let mut reader = resp.into_reader();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp = dest.with_extension("exe.tmp");
    {
        let mut file = std::fs::File::create(&tmp).map_err(|e| format!("创建文件失败：{e}"))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("读取下载流失败：{e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| format!("写入失败：{e}"))?;
            written += n as u64;
            progress(written, total);
        }
    }
    if let Some(expected) = &info.digest {
        use sha2::{Digest, Sha256};
        let bytes = std::fs::read(&tmp).map_err(|e| e.to_string())?;
        let actual = format!("{:x}", Sha256::digest(&bytes));
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!(
                "校验失败：官方摘要 {expected}，下载结果 {actual}"
            ));
        }
    }
    std::fs::rename(&tmp, dest).map_err(|e| format!("替换文件失败：{e}"))?;
    Ok(())
}

// ---------- Windows 服务 ----------

pub fn service_status() -> String {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("sc");
        cmd.args(["query", "cloudflared"]);
        hide_window(&mut cmd);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(state) = core::parse_service_state(&text) {
                return match state.as_str() {
                    "RUNNING" => "已安装 · 运行中".into(),
                    "STOPPED" => "已安装 · 已停止".into(),
                    _ => format!("已安装 · {state}"),
                };
            }
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("1060") {
                return "未安装".into();
            }
        }
        "未知".into()
    }
    #[cfg(not(windows))]
    {
        "仅 Windows 支持".into()
    }
}
