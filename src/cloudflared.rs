//! cloudflared 定位、命令构造、进程输出、下载、服务与本地托管操作。

use crate::config::{Advanced, Profile};
use crate::core::{self, Version};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
        cmd.arg("--version")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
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
            crate::i18n::t("cloudflared.unknown_version")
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
    candidates.push(
        crate::config::config_dir()
            .join("bin")
            .join("cloudflared.exe"),
    );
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
        .map(|p| {
            if p.is_absolute() {
                return p.to_string_lossy().into_owned();
            }
            let abs = crate::config::absolute_candidates(&p)
                .into_iter()
                .find(|c| c.is_file());
            abs.unwrap_or(p).to_string_lossy().into_owned()
        })
}

pub fn cert_path() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        PathBuf::from(profile).join(".cloudflared").join("cert.pem")
    } else {
        crate::config::config_dir().join("cert.pem")
    }
}

/// 登录前把已有 `cert.pem` 移到同目录备份；无旧证书时返回 `None`。
pub fn backup_existing_cert() -> Result<Option<PathBuf>, String> {
    let cert = cert_path();
    if !cert.is_file() {
        return Ok(None);
    }
    let parent = cert
        .parent()
        .ok_or_else(|| crate::i18n::t("error.cert_backup_path"))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| crate::i18n::tf("error.cert_backup_dir", &[("error", &e.to_string())]))?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| crate::i18n::tf("error.cert_backup_time", &[("error", &e.to_string())]))?
        .as_secs();
    let mut backup = parent.join(format!("cert.pem.bak-{secs}.pem"));
    let mut seq = 1u32;
    while backup.exists() {
        backup = parent.join(format!("cert.pem.bak-{secs}-{seq}.pem"));
        seq += 1;
    }
    std::fs::rename(&cert, &backup)
        .map_err(|e| crate::i18n::tf("error.cert_backup_move", &[("error", &e.to_string())]))?;
    Ok(Some(backup))
}

/// 登录失败且未生成新证书时，把备份证书还原回原路径。
pub fn restore_cert(backup: &Path) -> Result<(), String> {
    if !backup.is_file() {
        return Ok(());
    }
    let cert = cert_path();
    if cert.is_file() {
        return Ok(());
    }
    std::fs::rename(backup, &cert)
        .map_err(|e| crate::i18n::tf("error.cert_restore", &[("error", &e.to_string())]))?;
    Ok(())
}

pub fn credentials_candidates(tunnel_id: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        out.push(
            PathBuf::from(profile)
                .join(".cloudflared")
                .join(format!("{tunnel_id}.json")),
        );
    }
    out.push(crate::config::config_dir().join(format!("{tunnel_id}.json")));
    out.push(
        crate::config::config_dir()
            .join(".cloudflared")
            .join(format!("{tunnel_id}.json")),
    );
    out
}

pub fn credentials_path(tunnel_id: &str) -> PathBuf {
    credentials_candidates(tunnel_id)
        .into_iter()
        .next()
        .unwrap_or_else(|| crate::config::config_dir().join(format!("{tunnel_id}.json")))
}

pub fn resolve_credentials_path(tunnel_id: &str) -> Option<PathBuf> {
    credentials_candidates(tunnel_id)
        .into_iter()
        .find(|p| p.is_file())
}

/// 本地隧道启动前检查授权证书、凭据文件和入口规则。
pub fn validate_local_profile(p: &Profile) -> Result<(), String> {
    if p.local.tunnel_name.trim().is_empty() {
        return Err(crate::i18n::t("error.named_tunnel_missing"));
    }
    if p.local.tunnel_id.trim().is_empty() {
        return Err(crate::i18n::t("error.tunnel_id_missing"));
    }
    if !cert_path().is_file() {
        return Err(crate::i18n::t("error.cert_missing"));
    }
    let cred = resolve_credentials_path(&p.local.tunnel_id).ok_or_else(|| {
        crate::i18n::tf(
            "error.credentials_missing",
            &[("path", &credentials_path(&p.local.tunnel_id).display().to_string())],
        )
    })?;
    let text = std::fs::read_to_string(&cred)
        .map_err(|e| crate::i18n::tf("error.credentials_unreadable", &[("error", &e.to_string())]))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| crate::i18n::t("error.credentials_invalid"))?;
    if value.get("TunnelID").is_none() && value.get("AccountTag").is_none() {
        return Err(crate::i18n::t("error.credentials_invalid"));
    }
    let has_ingress = p
        .local
        .ingress
        .iter()
        .any(|r| !r.hostname.trim().is_empty() && !r.service.trim().is_empty());
    if !has_ingress {
        return Err(crate::i18n::t("error.ingress_empty"));
    }
    if let Some((prev, next)) = crate::config::first_shadowed_ingress(&p.local.ingress) {
        return Err(crate::i18n::tf(
            "error.ingress_shadow",
            &[
                ("first", &prev.to_string()),
                ("second", &next.to_string()),
            ],
        ));
    }
    Ok(())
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
///
/// 运行级 flag 统一放在 `run` 之前；本地模式 `run <tunnel-name>` 保持最后一个位置参数。
pub fn build_run_args(
    p: &Profile,
    metrics: &str,
    local_config: Option<&Path>,
) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = vec![
        "tunnel".into(),
        "--no-autoupdate".into(),
        "--output".into(),
        "json".into(),
    ];
    args.extend(advanced_args(&p.advanced));
    args.push("--metrics".into());
    args.push(metrics.to_string());

    match p.mode.as_str() {
        "token" => {
            let token = crate::config::open(&p.token_enc)
                .ok_or_else(|| crate::i18n::t("error.token_missing"))?;
            if !token.starts_with("eyJ") || token.len() < 20 {
                return Err(crate::i18n::t("error.token_invalid"));
            }
            args.push("run".into());
        }
        "local" => {
            if p.local.tunnel_name.trim().is_empty() {
                return Err(crate::i18n::t("error.named_tunnel_missing"));
            }
            let cfg = local_config.ok_or_else(|| crate::i18n::t("error.local_config_missing"))?;
            args.push("--config".into());
            args.push(cfg.to_string_lossy().into_owned());
            args.push("run".into());
            args.push(p.local.tunnel_name.trim().to_string());
        }
        _ => {
            let target = core::normalize_target(&p.quick.target)
                .ok_or_else(|| crate::i18n::t("error.target_invalid"))?;
            args.push("--url".into());
            args.push(target);
            let mails = p.quick.allowed_mail.trim();
            if !mails.is_empty() {
                for m in mails.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
                    args.push("--allowed-mail".into());
                    args.push(m.to_string());
                }
            }
        }
    }
    Ok(args)
}

/// 启动子进程需要注入的环境变量；令牌走环境变量，避免出现在命令行进程列表中。
pub fn run_env_vars(p: &Profile) -> Result<Vec<(String, String)>, String> {
    let mut envs = Vec::new();
    if p.mode == "token" {
        let token = crate::config::open(&p.token_enc)
            .ok_or_else(|| crate::i18n::t("error.token_missing"))?;
        if !token.starts_with("eyJ") || token.len() < 20 {
            return Err(crate::i18n::t("error.token_invalid"));
        }
        envs.push(("TUNNEL_TOKEN".into(), token));
    }
    Ok(envs)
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
    let out = cmd
        .output()
        .map_err(|e| crate::i18n::tf("error.spawn_cloudflared", &[("error", &e.to_string())]))?;
    let mut text = core::decode_console(&out.stdout);
    text.push_str(&core::decode_console(&out.stderr));
    if out.status.success() {
        Ok(text)
    } else {
        Err(nonempty(text).unwrap_or_else(|| {
            crate::i18n::tf(
                "error.command_failed",
                &[("code", &format!("{:?}", out.status.code()))],
            )
        }))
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
pub fn spawn_streaming(exe: &str, args: &[String], tx: Sender<String>) -> Result<Child, String> {
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| crate::i18n::tf("error.spawn_cloudflared", &[("error", &e.to_string())]))?;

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

pub fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
) -> Result<std::process::ExitStatus, String> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    return Err(crate::i18n::t("error.command_timeout"));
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
    vec![
        "tunnel".into(),
        "delete".into(),
        "-f".into(),
        name.trim().into(),
    ]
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

/// 生成 config.yml 内容（含 catch-all 规则）。凭据路径与可选日志路径由调用方决定，
/// 系统服务安装时需要把 `credentials-file` 指向服务目录里的副本。
pub fn local_config_yaml(
    profile: &Profile,
    tunnel_id: &str,
    creds: &Path,
    logfile: Option<&Path>,
) -> String {
    let name = if tunnel_id.trim().is_empty() {
        profile.local.tunnel_name.trim().to_string()
    } else {
        tunnel_id.to_string()
    };
    let mut yaml = String::new();
    yaml.push_str(&format!("tunnel: {}\n", yaml_scalar(&name)));
    yaml.push_str(&format!(
        "credentials-file: {}\n",
        yaml_scalar(&creds.to_string_lossy())
    ));
    if let Some(log) = logfile {
        yaml.push_str(&format!("logfile: {}\n", yaml_scalar(&log.to_string_lossy())));
    }
    yaml.push_str("ingress:\n");
    for row in &profile.local.ingress {
        if row.hostname.trim().is_empty() || row.service.trim().is_empty() {
            continue;
        }
        yaml.push_str(&format!(
            "  - hostname: {}\n",
            yaml_scalar(row.hostname.trim())
        ));
        if !row.path.trim().is_empty() {
            let path = row.path.trim();
            // `^/admin$` 这类是正则，不能补前导斜杠，否则会变成 `/^/admin$` 永远匹配不上。
            let path = if path.starts_with('/') || path.starts_with('^') {
                path.to_string()
            } else {
                format!("/{path}")
            };
            yaml.push_str(&format!("    path: {}\n", yaml_scalar(&path)));
        }
        yaml.push_str(&format!(
            "    service: {}\n",
            yaml_scalar(row.service.trim())
        ));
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
    yaml
}

/// 生成 config.yml（含 catch-all 规则）。
pub fn write_local_config(profile: &Profile, tunnel_id: &str, path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let creds = resolve_credentials_path(tunnel_id).unwrap_or_else(|| credentials_path(tunnel_id));
    let yaml = local_config_yaml(profile, tunnel_id, &creds, None);
    let tmp = path.with_extension("yml.tmp");
    std::fs::write(&tmp, &yaml)
        .map_err(|e| crate::i18n::tf("error.write_config", &[("error", &e.to_string())]))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| crate::i18n::tf("error.save_config", &[("error", &e.to_string())]))?;
    Ok(())
}

fn yaml_scalar(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| format!("\"{}\"", s.replace('"', "")))
}

pub fn profile_dir(profile_id: &str) -> PathBuf {
    crate::config::config_dir()
        .join("profiles")
        .join(profile_id)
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
    let resp = agent
        .get(RELEASE_API)
        .call()
        .map_err(|e| crate::i18n::tf("error.release_query", &[("error", &e.to_string())]))?;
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
    let resp = agent
        .get(&info.url)
        .call()
        .map_err(|e| crate::i18n::tf("error.download", &[("error", &e.to_string())]))?;
    let total = resp
        .header("Content-Length")
        .and_then(|s| s.parse::<u64>().ok());
    let mut reader = resp.into_reader();
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp = dest.with_extension("exe.tmp");
    {
        let mut file = std::fs::File::create(&tmp)
            .map_err(|e| crate::i18n::tf("error.create_file", &[("error", &e.to_string())]))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut written = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| {
                crate::i18n::tf("error.read_download", &[("error", &e.to_string())])
            })?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| crate::i18n::tf("error.write_file", &[("error", &e.to_string())]))?;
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
            return Err(crate::i18n::tf(
                "error.checksum_mismatch",
                &[("expected", expected), ("actual", &actual)],
            ));
        }
    }
    std::fs::rename(&tmp, dest)
        .map_err(|e| crate::i18n::tf("error.replace_file", &[("error", &e.to_string())]))?;
    Ok(())
}

// ---------- Windows 服务 ----------

#[derive(Debug, Clone, PartialEq)]
pub enum ServiceStatus {
    NotInstalled,
    Running,
    Stopped,
    Other(String),
    Unknown,
    Unsupported,
}

impl ServiceStatus {
    pub fn is_running(&self) -> bool {
        matches!(self, ServiceStatus::Running)
    }
    pub fn is_not_installed(&self) -> bool {
        matches!(self, ServiceStatus::NotInstalled)
    }
    /// 只有明确读到 RUNNING/STOPPED/其他状态才算已安装；Unknown 不算。
    pub fn is_installed(&self) -> bool {
        matches!(
            self,
            ServiceStatus::Running | ServiceStatus::Stopped | ServiceStatus::Other(_)
        )
    }
    pub fn label(&self) -> String {
        match self {
            ServiceStatus::NotInstalled => crate::i18n::t("service.not_installed"),
            ServiceStatus::Running => crate::i18n::t("service.running"),
            ServiceStatus::Stopped => crate::i18n::t("service.stopped"),
            ServiceStatus::Other(state) => crate::i18n::tf("service.other", &[("state", state)]),
            ServiceStatus::Unknown => crate::i18n::t("service.unknown"),
            ServiceStatus::Unsupported => crate::i18n::t("service.unsupported"),
        }
    }
}

/// 重启已有 Windows 服务以重载本地配置；不会新建服务。
pub fn service_restart() -> Result<(), String> {
    #[cfg(windows)]
    {
        if service_status().is_not_installed() {
            return Err(crate::i18n::t("error.service_not_installed_restart"));
        }

        let mut stop = Command::new("sc");
        stop.args(["stop", "cloudflared"]);
        hide_window(&mut stop);
        let _ = stop.output();

        std::thread::sleep(std::time::Duration::from_millis(800));

        let mut last = String::new();
        // 刚创建或刚改过 ImagePath 时 SCM 可能还没读到位，失败后退避 600ms 重试一次。
        for attempt in 0..2 {
            let mut start = Command::new("sc");
            start.args(["start", "cloudflared"]);
            hide_window(&mut start);
            let out = start.output().map_err(|e| e.to_string())?;
            let mut text = core::decode_console(&out.stdout);
            text.push_str(&core::decode_console(&out.stderr));
            last = text;
            if out.status.success() {
                return Ok(());
            }
            // 1056 = 服务实例已在运行，按成功处理。
            if core::service_error_code(&last) == Some(1056) {
                return Ok(());
            }
            if core::is_service_name_invalid(&last) {
                return Err(crate::i18n::t("error.service_not_installed_restart"));
            }
            if attempt == 0 {
                std::thread::sleep(std::time::Duration::from_millis(600));
            }
        }
        Err(start_error_message(&last))
    }
    #[cfg(not(windows))]
    {
        Err(crate::i18n::t("error.windows_only"))
    }
}

/// 启动已安装的 Windows 服务（不重建服务）。
pub fn service_start() -> Result<(), String> {
    #[cfg(windows)]
    {
        if service_status().is_not_installed() {
            return Err(crate::i18n::t("error.service_not_installed_restart"));
        }
        let mut start = Command::new("sc");
        start.args(["start", "cloudflared"]);
        hide_window(&mut start);
        let out = start.output().map_err(|e| e.to_string())?;
        let mut text = core::decode_console(&out.stdout);
        text.push_str(&core::decode_console(&out.stderr));
        if out.status.success() || core::service_error_code(&text) == Some(1056) {
            return Ok(());
        }
        Err(start_error_message(&text))
    }
    #[cfg(not(windows))]
    {
        Err(crate::i18n::t("error.windows_only"))
    }
}

/// 停止已安装的 Windows 服务。1062（服务未启动）按成功处理。
pub fn service_stop() -> Result<(), String> {
    #[cfg(windows)]
    {
        if service_status().is_not_installed() {
            return Err(crate::i18n::t("error.service_not_installed_restart"));
        }
        let mut stop = Command::new("sc");
        stop.args(["stop", "cloudflared"]);
        hide_window(&mut stop);
        let out = stop.output().map_err(|e| e.to_string())?;
        let mut text = core::decode_console(&out.stdout);
        text.push_str(&core::decode_console(&out.stderr));
        if out.status.success() || core::service_error_code(&text) == Some(1062) {
            return Ok(());
        }
        match core::service_error_code(&text) {
            Some(5) => Err(crate::i18n::t("error.service_start_denied")),
            Some(1060) => Err(crate::i18n::t("error.service_not_installed_restart")),
            other => {
                let detail = crate::config::redact(&core::tail_lines(&text, 8));
                match (other, detail.is_empty()) {
                    (_, true) => Err(crate::i18n::t("error.service_stop_generic_no_output")),
                    (Some(c), false) => Err(crate::i18n::tf(
                        "error.service_stop_generic",
                        &[("code", &c.to_string()), ("output", &detail)],
                    )),
                    (None, false) => Err(crate::i18n::tf(
                        "error.service_stop_generic_plain",
                        &[("output", &detail)],
                    )),
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        Err(crate::i18n::t("error.windows_only"))
    }
}

/// 读取事件查看器 Application 日志里来源为 cloudflared 的最近 `limit` 条。
pub fn query_service_events(limit: u32) -> Result<String, String> {
    #[cfg(windows)]
    {
        let count = format!("/c:{}", limit.max(1));
        let mut cmd = Command::new("wevtutil");
        cmd.args([
            count.as_str(),
            "qe",
            "Application",
            "/q:*[System[Provider[@Name='cloudflared']]]",
            "/rd:true",
            "/f:text",
        ]);
        hide_window(&mut cmd);
        let out = cmd.output().map_err(|e| {
            crate::i18n::tf("error.service_events", &[("error", &e.to_string())])
        })?;
        if !out.status.success() {
            let err = core::decode_console(&out.stderr);
            return Err(crate::i18n::tf(
                "error.service_events",
                &[("error", &crate::config::redact(err.trim()))],
            ));
        }
        let text = core::decode_console(&out.stdout);
        Ok(crate::config::redact(text.trim()))
    }
    #[cfg(not(windows))]
    {
        let _ = limit;
        Err(crate::i18n::t("error.windows_only"))
    }
}

/// `cloudflared tunnel info <名字/UUID>`：看当前活跃连接。
pub fn tunnel_info(exe: &str, name: &str) -> Result<String, String> {
    let weight = name.trim();
    if weight.is_empty() {
        return Err(crate::i18n::t("local.pick_tunnel_first"));
    }
    run_capture(exe, &["tunnel".into(), "info".into(), weight.into()], &[])
}

/// `cloudflared tunnel ingress rule <URL>`：看这个 URL 命中第几条规则。
pub fn ingress_rule_test(exe: &str, config: &Path, url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err(crate::i18n::t("local.rule_test_empty"));
    }
    run_capture(
        exe,
        &[
            "tunnel".into(),
            "ingress".into(),
            "rule".into(),
            url.into(),
            "--config".into(),
            config.to_string_lossy().into_owned(),
        ],
        &[],
    )
}

/// `cloudflared tunnel cleanup <名字/UUID>`：断开该隧道现有的连接器。
pub fn tunnel_cleanup(exe: &str, name: &str) -> Result<String, String> {
    let weight = name.trim();
    if weight.is_empty() {
        return Err(crate::i18n::t("local.pick_tunnel_first"));
    }
    run_capture(
        exe,
        &["tunnel".into(), "cleanup".into(), weight.into()],
        &[],
    )
}

/// 按 Windows 错误码把 `sc start` 的失败翻译成可操作的中文提示。
pub fn start_error_message(text: &str) -> String {
    let code = core::service_error_code(text);
    match code {
        Some(2) => {
            let image = service_image_path().unwrap_or_default();
            crate::i18n::tf("error.service_start_missing_exe", &[("path", &image)])
        }
        Some(5) => crate::i18n::t("error.service_start_denied"),
        Some(1053) => crate::i18n::t("error.service_start_timeout"),
        other => {
            let detail = crate::config::redact(&core::tail_lines(text, 8));
            match (other, detail.is_empty()) {
                (_, true) => crate::i18n::t("error.service_start_generic_no_output"),
                (Some(c), false) => crate::i18n::tf(
                    "error.service_start_generic",
                    &[("code", &c.to_string()), ("output", &detail)],
                ),
                (None, false) => crate::i18n::tf("error.service_restart", &[("output", &detail)]),
            }
        }
    }
}

/// 读取服务注册的 ImagePath（`sc qc cloudflared` 里的 `BINARY_PATH_NAME`）。
pub fn service_image_path() -> Option<String> {
    #[cfg(windows)]
    {
        let text = service_query_config()?;
        core::parse_binary_path_name(&text)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `sc qc cloudflared` 的原文，用于面板里的「服务诊断」。
pub fn service_config_text() -> String {
    #[cfg(windows)]
    {
        match service_query_config() {
            Some(text) => crate::config::redact(&text),
            None => crate::i18n::t("error.service_query_failed"),
        }
    }
    #[cfg(not(windows))]
    {
        crate::i18n::t("error.windows_only")
    }
}

#[cfg(windows)]
fn service_query_config() -> Option<String> {
    let mut cmd = Command::new("sc");
    cmd.args(["qc", "cloudflared"]);
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    let mut text = core::decode_console(&out.stdout);
    let err = core::decode_console(&out.stderr);
    if !err.trim().is_empty() {
        text.push('\n');
        text.push_str(err.trim());
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

pub fn service_status() -> ServiceStatus {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("sc");
        cmd.args(["query", "cloudflared"]);
        hide_window(&mut cmd);
        if let Ok(out) = cmd.output() {
            let text = core::decode_console(&out.stdout);
            if let Some(state) = core::parse_service_state(&text) {
                return match state.as_str() {
                    "RUNNING" => ServiceStatus::Running,
                    "STOPPED" => ServiceStatus::Stopped,
                    other => ServiceStatus::Other(other.to_string()),
                };
            }
            let err = core::decode_console(&out.stderr);
            let mut all = text.clone();
            all.push_str(&err);
            if core::is_service_not_installed(&all) {
                return ServiceStatus::NotInstalled;
            }
        }
        ServiceStatus::Unknown
    }
    #[cfg(not(windows))]
    {
        ServiceStatus::Unsupported
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IngressRow, Profile};

    fn row(host: &str, path: &str, service: &str) -> IngressRow {
        IngressRow {
            hostname: host.into(),
            path: path.into(),
            service: service.into(),
            no_tls_verify: true,
            http_host_header: String::new(),
        }
    }

    #[test]
    fn writes_multiple_ingress_rules_and_catch_all() {
        let mut profile = Profile::default();
        profile.local.tunnel_name = "test".into();
        profile.local.tunnel_id = "12345678-1234-1234-1234-1234567890ab".into();
        profile.local.ingress = vec![
            row("a.example.com", "^/admin$", "http://localhost:8000"),
            row("a.example.com", "^/kf(/.*)?$", "http://localhost:8080"),
            row("b.example.com", "^/admin$", "http://localhost:8080"),
        ];

        let dir = std::env::temp_dir().join(format!(
            "cf-panel-config-{:?}",
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        let path = dir.join("config.yml");
        write_local_config(&profile, &profile.local.tunnel_id, &path).unwrap();
        let yaml = std::fs::read_to_string(&path).unwrap();

        assert_eq!(
            yaml.matches("hostname: \"a.example.com\"").count(),
            2
        );
        assert!(yaml.contains("hostname: \"b.example.com\""));
        assert!(yaml.contains("path: \"^/admin$\""));
        assert!(yaml.contains("path: \"^/kf(/.*)?$\""));
        assert!(yaml.contains("service: \"http://localhost:8000\""));
        assert!(yaml.contains("service: \"http://localhost:8080\""));
        assert!(yaml.trim_end().ends_with("- service: http_status:404"));
    }
}
