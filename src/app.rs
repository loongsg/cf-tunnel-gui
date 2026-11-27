//! egui 界面 + cloudflared 多实例管理。

use crate::cloudflared::{self, Cloudflared};
use crate::config::{self, Config, IngressRow, Profile};
use crate::core::{self, LogLine, Metrics, ReadyInfo, TunnelInfo};
use crate::theme;
use eframe::egui;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const APP_TITLE: &str = "Cloudflare 隧道控制面板";
const SIDEBAR_W: f32 = 248.0;

/// 解析配置主题：system 跟随操作系统，其余显式覆盖。
fn resolve_dark(theme: &str, ctx: &egui::Context) -> bool {
    match theme {
        "light" => false,
        "dark" => true,
        _ => matches!(ctx.system_theme(), Some(egui::Theme::Dark)),
    }
}

#[derive(PartialEq, Eq, Clone, Copy, Default)]
enum RunState {
    #[default]
    Idle,
    Starting,
    Running,
    Stopping,
}

impl RunState {
    fn label(self) -> &'static str {
        match self {
            RunState::Idle => "未运行",
            RunState::Starting => "启动中",
            RunState::Running => "运行中",
            RunState::Stopping => "停止中",
        }
    }
    fn color(self, dark: bool) -> egui::Color32 {
        match self {
            RunState::Idle => {
                if dark {
                    egui::Color32::from_rgb(0x8A, 0x91, 0x99)
                } else {
                    egui::Color32::from_rgb(0x6B, 0x74, 0x80)
                }
            }
            RunState::Starting | RunState::Stopping => theme::warn(dark),
            RunState::Running => theme::success(dark),
        }
    }
    fn running(self) -> bool {
        !matches!(self, RunState::Idle)
    }
}

enum Event {
    Log(LogLine),
    Url(String),
    Connected,
    Ready(ReadyInfo),
    Metrics(Metrics),
}

enum OpEvent {
    LoginUrl(String),
    LoginDone(Result<String, String>),
    Tunnels(Result<Vec<TunnelInfo>, String>),
    Created(Result<(String, String), String>),
    Msg(Result<String, String>),
    Download(u64, Option<u64>),
    DownloadDone(Result<String, String>),
    Service(Result<String, String>),
}

enum Act {
    Start(String),
    Stop(String),
    StopAll,
    NewProfile,
    DeleteProfile(String),
    DeleteIngress(String, usize),
    Login,
    ListTunnels,
    CreateTunnel(String),
    Route(String, String),
    DeleteTunnel(String),
    SaveLocal,
    Download,
    ServiceInstall,
    ServiceUninstall,
    RefreshService,
    BrowseExe,
    DetectExe,
    Copy(String),
    OpenUrl(String),
    ExportLogs,
    ClearLogs,
    OpenConfigDir,
    OpenCertDir,
    ToggleStorage,
    ExportPortable,
    SaveToken,
    SaveConfig,
    Quit,
}

struct LogEntry {
    pid: String,
    source: String,
    log: LogLine,
}

#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    fn new_kill_on_close() -> Option<Job> {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(h);
                return None;
            }
            Some(Job(h))
        }
    }

    fn assign(&self, child: &Child) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        unsafe {
            AssignProcessToJobObject(self.0, child.as_raw_handle() as _);
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

struct Instance {
    state: RunState,
    public_url: Option<String>,
    ready: ReadyInfo,
    metrics: Metrics,
    history: VecDeque<u64>,
    child: Option<Child>,
    stop_flag: Option<Arc<AtomicBool>>,
    stop_deadline: Option<Instant>,
    user_stopped: bool,
    metrics_port: u16,
    #[cfg(windows)]
    job: Option<Job>,
}

impl Default for Instance {
    fn default() -> Self {
        Self {
            state: RunState::Idle,
            public_url: None,
            ready: ReadyInfo::default(),
            metrics: Metrics::default(),
            history: VecDeque::new(),
            child: None,
            stop_flag: None,
            stop_deadline: None,
            user_stopped: false,
            metrics_port: 0,
            #[cfg(windows)]
            job: None,
        }
    }
}

#[derive(Clone)]
enum ConfirmAction {
    DeleteProfile(String),
    DeleteIngress(String, usize),
    DeleteTunnel(String),
    ClearLogs,
    UninstallService,
    Exit,
}

#[derive(Clone)]
struct ConfirmDialog {
    title: String,
    message: String,
    confirm_label: String,
    action: ConfirmAction,
}

pub struct PanelApp {
    cfg: Config,
    cf: Cloudflared,
    cf_notice: Option<String>,

    instances: HashMap<String, Instance>,
    rxs: HashMap<String, Receiver<Event>>,

    log_entries: VecDeque<LogEntry>,
    log_file: Option<std::fs::File>,
    log_filter: String,
    log_profile: String,
    log_search: String,
    log_paused: bool,
    logs_open: bool,

    error_msg: Option<String>,
    toast: Option<(String, Instant)>,

    op_tx: Sender<OpEvent>,
    op_rx: Receiver<OpEvent>,
    op_busy: u32,

    qr: Option<egui::TextureHandle>,
    qr_for: Option<String>,

    dark: bool,
    tray_rx: Receiver<crate::tray::TrayAction>,
    dirty: Option<Instant>,
    exit_requested: bool,
    start_hidden: bool,
    first_frame: bool,
    settings_view: bool,
    renaming: Option<(String, String)>,

    service_state: String,
    login_url: Option<String>,
    tunnels: Vec<TunnelInfo>,
    new_tunnel_name: String,
    download: Option<(u64, Option<u64>)>,
    autostart: bool,
    token_input: String,
    token_loaded_for: String,
    confirm: Option<ConfirmDialog>,
    window_dirty: Option<Instant>,
}

impl PanelApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        cfg: Config,
        cf: Cloudflared,
        cf_notice: Option<String>,
        tray_rx: Receiver<crate::tray::TrayAction>,
        start_hidden: bool,
    ) -> Self {
        let dark = resolve_dark(&cfg.ui.theme, &cc.egui_ctx);
        theme::apply(&cc.egui_ctx, dark);
        config::ensure_dirs();
        let log_file = open_log_file();
        let autostart = crate::winutil::autostart_enabled();
        let token_input = cfg
            .selected()
            .and_then(|p| config::open(&p.token_enc))
            .unwrap_or_default();
        let token_loaded_for = cfg.selected_id();
        let service_state = cloudflared::service_status();
        let (op_tx, op_rx) = channel();

        Self {
            cfg,
            cf,
            cf_notice,
            instances: HashMap::new(),
            rxs: HashMap::new(),
            log_entries: VecDeque::new(),
            log_file,
            log_filter: "全部".into(),
            log_profile: "全部".into(),
            log_search: String::new(),
            log_paused: false,
            logs_open: false,
            error_msg: None,
            toast: None,
            op_tx,
            op_rx,
            op_busy: 0,
            qr: None,
            qr_for: None,
            dark,
            tray_rx,
            dirty: None,
            exit_requested: false,
            start_hidden,
            first_frame: true,
            settings_view: false,
            renaming: None,
            service_state,
            login_url: None,
            tunnels: Vec::new(),
            new_tunnel_name: String::new(),
            download: None,
            autostart,
            token_input,
            token_loaded_for,
            confirm: None,
            window_dirty: None,
        }
    }

    fn inst(&self, id: &str) -> Option<&Instance> {
        self.instances.get(id)
    }

    fn running(&self, id: &str) -> bool {
        self.instances
            .get(id)
            .map(|i| i.state.running())
            .unwrap_or(false)
    }

    fn any_running(&self) -> bool {
        self.instances.values().any(|i| i.state.running())
    }

    fn running_count(&self) -> usize {
        self.instances
            .values()
            .filter(|i| i.state.running())
            .count()
    }

    /// 某配置当前可用于展示的公网地址：实例记录优先，其次回落到日志里的 trycloudflare 地址，
    /// 命名/本地托管隧道则用 ingress 的第一条域名。
    fn url_for(&self, id: &str) -> Option<String> {
        if let Some(u) = self.instances.get(id).and_then(|i| i.public_url.clone()) {
            return Some(u);
        }
        if self
            .instances
            .get(id)
            .map(|i| i.state.running())
            .unwrap_or(false)
        {
            for e in self.log_entries.iter().rev() {
                if e.pid == id {
                    if let Some(u) = core::extract_quick_url(&e.log.message) {
                        return Some(u);
                    }
                }
            }
        }
        self.cfg.profile(id).and_then(|p| {
            if p.mode == "quick" {
                return None;
            }
            p.local
                .ingress
                .iter()
                .find(|r| !r.hostname.trim().is_empty())
                .map(|r| format!("https://{}", r.hostname.trim()))
        })
    }

    fn touch(&mut self) {
        self.dirty = Some(Instant::now());
    }

    fn notify(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        self.error_msg = Some(msg.into());
    }

    fn save_now(&mut self) {
        if let Err(e) = config::save(&self.cfg) {
            self.set_error(e);
        }
        self.dirty = None;
    }

    fn cf_path(&mut self) -> Option<String> {
        if self.cf.is_ready() {
            Some(self.cf.path.trim().to_string())
        } else {
            self.set_error("找不到 cloudflared.exe，请先在设置中下载或选择路径");
            None
        }
    }

    fn alloc_metrics_port(&self) -> u16 {
        for port in 20241..20400u16 {
            if self.instances.values().any(|i| i.metrics_port == port) {
                continue;
            }
            if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
                return port;
            }
        }
        20241
    }

    // ---------- 进程 ----------

    fn start(&mut self, id: &str) {
        if self.running(id) {
            return;
        }
        self.error_msg = None;
        let Some(p) = self.cfg.profile(id).cloned() else {
            self.set_error("找不到隧道配置");
            return;
        };
        if !self.cf.is_ready() {
            self.set_error("找不到 cloudflared.exe，请先下载或选择路径");
            return;
        }
        if p.mode == "quick"
            && !p.quick.allowed_mail.trim().is_empty()
            && !core::supports_allowed_mail(self.cf.version)
        {
            self.set_error("邮箱白名单需要 cloudflared 2026.10 或更高版本，请更新后重试");
            return;
        }
        if p.mode == "quick" && quick_config_conflict() {
            self.set_error(
                "检测到 ~/.cloudflared/config.yaml 存在，Quick Tunnel 会因此不可用；请临时改名或改用命名隧道",
            );
            return;
        }

        // 同一条命名隧道不能同时起两份。
        if p.mode != "quick" {
            let key = if p.local.tunnel_id.is_empty() {
                config::open(&p.token_enc).unwrap_or_default()
            } else {
                p.local.tunnel_id.clone()
            };
            if !key.is_empty() {
                for (other_id, inst) in &self.instances {
                    if other_id == id || !inst.state.running() {
                        continue;
                    }
                    if let Some(q) = self.cfg.profile(other_id) {
                        let other_key = if q.local.tunnel_id.is_empty() {
                            config::open(&q.token_enc).unwrap_or_default()
                        } else {
                            q.local.tunnel_id.clone()
                        };
                        if other_key == key {
                            self.set_error(format!(
                                "该命名隧道已在配置「{}」中运行，同一令牌不能同时启动两份",
                                q.name
                            ));
                            return;
                        }
                    }
                }
            }
        }

        let local_cfg_path = if p.mode == "local" {
            if p.local.tunnel_name.trim().is_empty() || p.local.tunnel_id.trim().is_empty() {
                self.set_error("请先在「命名隧道」列表中选择一条隧道（需要隧道 ID）");
                return;
            }
            let path = cloudflared::profile_dir(id).join("config.yml");
            if let Err(e) = cloudflared::write_local_config(&p, &p.local.tunnel_id, &path) {
                self.set_error(e);
                return;
            }
            Some(path)
        } else {
            None
        };

        let port = self.alloc_metrics_port();
        let metrics_addr = format!("127.0.0.1:{port}");
        let args = match cloudflared::build_run_args(&p, &metrics_addr, local_cfg_path.as_deref()) {
            Ok(a) => a,
            Err(e) => {
                self.set_error(e);
                return;
            }
        };

        let mut cmd = Command::new(self.cf.path.trim());
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        cloudflared::hide_window(&mut cmd);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.set_error(format!("启动 cloudflared 失败：{e}"));
                return;
            }
        };
        let stderr = match child.stderr.take() {
            Some(s) => s,
            None => {
                let _ = child.kill();
                self.set_error("无法读取 cloudflared 输出");
                return;
            }
        };
        let (tx, rx) = channel();
        self.rxs.insert(id.to_string(), rx);

        let flag = Arc::new(AtomicBool::new(true));
        let job = {
            #[cfg(windows)]
            {
                let j = Job::new_kill_on_close();
                if let Some(j) = &j {
                    j.assign(&child);
                }
                j
            }
            #[cfg(not(windows))]
            {
                None
            }
        };

        let tx_log = tx.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            let reader = std::io::BufReader::new(stderr);
            for line in reader.lines() {
                let Ok(line) = line else { break };
                if let Some(log) = core::parse_log_line(&line) {
                    if let Some(url) = core::extract_quick_url(&log.message) {
                        let _ = tx_log.send(Event::Url(url));
                    }
                    if core::is_registered_connection(&log.message) {
                        let _ = tx_log.send(Event::Connected);
                    }
                    let _ = tx_log.send(Event::Log(log));
                }
            }
        });

        let tx_poll = tx.clone();
        let flag_poll = flag.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(2))
                .build();
            let base = format!("http://127.0.0.1:{port}");
            while flag_poll.load(Ordering::Relaxed) {
                if let Ok(r) = agent.get(&format!("{base}/ready")).call() {
                    if let Ok(body) = r.into_string() {
                        if let Some(ri) = core::parse_ready(&body) {
                            let _ = tx_poll.send(Event::Ready(ri));
                        }
                    }
                }
                if let Ok(r) = agent.get(&format!("{base}/quicktunnel")).call() {
                    if let Ok(body) = r.into_string() {
                        if let Some(u) = core::parse_quicktunnel(&body) {
                            let _ = tx_poll.send(Event::Url(u));
                        }
                    }
                }
                if let Ok(r) = agent.get(&format!("{base}/metrics")).call() {
                    if let Ok(body) = r.into_string() {
                        let _ = tx_poll.send(Event::Metrics(core::parse_metrics(&body)));
                    }
                }
                for _ in 0..20 {
                    if !flag_poll.load(Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });

        self.instances.insert(
            id.to_string(),
            Instance {
                state: RunState::Starting,
                child: Some(child),
                stop_flag: Some(flag),
                metrics_port: port,
                #[cfg(windows)]
                job,
                ..Default::default()
            },
        );
        self.qr = None;
        self.qr_for = None;
    }

    fn stop(&mut self, id: &str) {
        let Some(inst) = self.instances.get_mut(id) else {
            return;
        };
        if inst.state == RunState::Idle || inst.state == RunState::Stopping {
            return;
        }
        if let Some(f) = &inst.stop_flag {
            f.store(false, Ordering::Relaxed);
        }
        inst.user_stopped = true;
        inst.state = RunState::Stopping;
        inst.stop_deadline = Some(Instant::now() + Duration::from_secs(4));
        #[cfg(windows)]
        if let Some(c) = &inst.child {
            send_ctrl_break(c.id());
        }
        #[cfg(not(windows))]
        if let Some(c) = &mut inst.child {
            let _ = c.kill();
        }
    }

    fn stop_all(&mut self) {
        let ids: Vec<String> = self
            .instances
            .iter()
            .filter(|(_, i)| i.state.running())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.stop(&id);
        }
    }

    fn on_child_exit(&mut self, id: &str, code: Option<i32>) {
        let Some(inst) = self.instances.remove(id) else {
            return;
        };
        self.rxs.remove(id);
        let was_user_stop = inst.user_stopped || inst.state == RunState::Stopping;
        if !was_user_stop {
            let detail = self
                .log_entries
                .iter()
                .rev()
                .filter(|e| e.pid == id)
                .find(|e| {
                    matches!(e.log.level.as_str(), "error" | "fatal")
                        && !e.log.message.contains("Initiating shutdown")
                })
                .or_else(|| {
                    self.log_entries
                        .iter()
                        .rev()
                        .filter(|e| e.pid == id)
                        .find(|e| e.log.level == "warn")
                })
                .map(|e| e.log.message.clone())
                .unwrap_or_else(|| "详见运行日志".into());
            let name = self
                .cfg
                .profile(id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| id.into());
            self.set_error(format!(
                "「{name}」的 cloudflared 异常退出（代码 {}）：{detail}",
                code.map(|c| c.to_string())
                    .unwrap_or_else(|| "未知".into())
            ));
        }
        self.qr = None;
        self.qr_for = None;
    }

    fn shutdown_all(&mut self) {
        for inst in self.instances.values_mut() {
            if let Some(f) = &inst.stop_flag {
                f.store(false, Ordering::Relaxed);
            }
            if let Some(mut c) = inst.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        self.instances.clear();
        self.rxs.clear();
    }

    fn push_log(&mut self, pid: &str, log: LogLine) {
        let line = if self.cfg.ui.mask_sensitive {
            config::redact(&log.message)
        } else {
            log.message.clone()
        };
        let source = self
            .cfg
            .profile(pid)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| pid.to_string());
        if let Some(file) = &mut self.log_file {
            let _ = writeln!(file, "[{}] [{}] {} {}", log.time, source, log.level, line);
            let _ = file.flush();
        }
        if self.log_entries.len() >= 3000 {
            self.log_entries.pop_front();
        }
        self.log_entries.push_back(LogEntry {
            pid: pid.to_string(),
            source,
            log: LogLine {
                message: line,
                ..log
            },
        });
    }

    fn handle_event(&mut self, pid: &str, ev: Event) {
        match ev {
            Event::Log(log) => self.push_log(pid, log),
            Event::Url(url) => {
                if let Some(inst) = self.instances.get_mut(pid) {
                    if inst.public_url.as_deref() != Some(url.as_str()) {
                        inst.public_url = Some(url);
                    }
                }
            }
            Event::Connected => {
                if let Some(inst) = self.instances.get_mut(pid) {
                    if inst.state == RunState::Starting {
                        inst.state = RunState::Running;
                    }
                }
            }
            Event::Ready(ri) => {
                if let Some(inst) = self.instances.get_mut(pid) {
                    if ri.ok && inst.state == RunState::Starting {
                        inst.state = RunState::Running;
                    }
                    inst.ready = ri;
                }
            }
            Event::Metrics(m) => {
                if let Some(inst) = self.instances.get_mut(pid) {
                    if inst.history.len() >= 60 {
                        inst.history.pop_front();
                    }
                    inst.history.push_back(m.total_requests);
                    inst.metrics = m;
                }
            }
        }
    }

    fn drain_op_events(&mut self) {
        let events: Vec<OpEvent> = std::iter::from_fn(|| self.op_rx.try_recv().ok()).collect();
        for ev in events {
            match ev {
                OpEvent::Download(w, total) => {
                    self.download = Some((w, total));
                    continue;
                }
                OpEvent::LoginUrl(u) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.login_url = Some(u);
                    self.notify("已生成授权链接，请在浏览器完成登录");
                }
                OpEvent::LoginDone(Ok(msg)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.login_url = None;
                    self.notify(msg);
                }
                OpEvent::LoginDone(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.login_url = None;
                    self.set_error(e);
                }
                OpEvent::Tunnels(Ok(list)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    let n = list.len();
                    self.tunnels = list;
                    self.notify(format!("已获取 {n} 条命名隧道"));
                }
                OpEvent::Tunnels(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.set_error(e);
                }
                OpEvent::Created(Ok((name, id))) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    if let Some(p) = self.cfg.selected_mut() {
                        p.local.tunnel_name = name.clone();
                        p.local.tunnel_id = id.clone();
                    }
                    self.new_tunnel_name.clear();
                    self.notify(format!("已创建隧道 {name}（{id}）"));
                    self.touch();
                }
                OpEvent::Created(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.set_error(e);
                }
                OpEvent::Msg(Ok(m)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.notify(m);
                }
                OpEvent::Msg(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.set_error(e);
                }
                OpEvent::DownloadDone(Ok(msg)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.download = None;
                    self.cf.refresh_version();
                    self.cfg.cloudflared_path = config::store_path(&self.cf.path);
                    self.notify(msg);
                    self.touch();
                }
                OpEvent::DownloadDone(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.download = None;
                    self.set_error(e);
                }
                OpEvent::Service(Ok(msg)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.notify(msg);
                    self.service_state = cloudflared::service_status();
                }
                OpEvent::Service(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.set_error(e);
                }
            }
        }
    }

    fn spawn_op<F>(&mut self, f: F)
    where
        F: FnOnce() + Send + 'static,
    {
        self.op_busy += 1;
        std::thread::spawn(f);
    }

    // ---------- 本地托管操作 ----------

    fn op_login(&mut self) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        let tx_lines = tx.clone();
        self.spawn_op(move || {
            let (ltx, lrx) = channel::<String>();
            let child = cloudflared::spawn_streaming(&exe, &cloudflared::login_args(), ltx);
            let mut child = match child {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(OpEvent::LoginDone(Err(e)));
                    return;
                }
            };
            let cert = cloudflared::cert_path();
            let deadline = Instant::now() + Duration::from_secs(300);
            loop {
                match lrx.recv_timeout(Duration::from_millis(400)) {
                    Ok(line) => {
                        if line.contains("https://") {
                            if let Some(url) = extract_url(&line) {
                                let _ = tx_lines.send(OpEvent::LoginUrl(url));
                            }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if let Ok(Some(status)) = child.try_wait() {
                            if cert.is_file() {
                                let _ = tx.send(OpEvent::LoginDone(Ok(
                                    "浏览器授权完成，已保存 cert.pem".into(),
                                )));
                            } else {
                                let _ = tx.send(OpEvent::LoginDone(Err(format!(
                                    "登录未完成（退出码 {:?}），请重试",
                                    status.code()
                                ))));
                            }
                            return;
                        }
                        if Instant::now() > deadline {
                            let _ = child.kill();
                            let _ = tx.send(OpEvent::LoginDone(Err("登录等待超时".into())));
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(OpEvent::LoginDone(Err("登录进程已退出".into())));
                        return;
                    }
                }
            }
        });
    }

    fn op_list(&mut self) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::list_args(), &[])
                .map(|t| core::parse_tunnel_list(&t));
            let _ = tx.send(OpEvent::Tunnels(r));
        });
    }

    fn op_create(&mut self, name: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::create_args(&name), &[])
                .and_then(|t| {
                    core::parse_create_output(&t)
                        .map(|id| (name.clone(), id))
                        .ok_or_else(|| "未能从输出中解析隧道 ID".to_string())
                });
            let _ = tx.send(OpEvent::Created(r));
        });
    }

    fn op_route(&mut self, name: String, host: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::route_args(&name, &host), &[])
                .map(|_| format!("已添加 DNS 路由：{host} -> {name}"));
            let _ = tx.send(OpEvent::Msg(r));
        });
    }

    fn op_delete(&mut self, name: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::delete_args(&name), &[])
                .map(|_| format!("已删除隧道 {name}"));
            let _ = tx.send(OpEvent::Msg(r));
        });
    }

    fn op_save_local(&mut self, p: &Profile) {
        let Some(exe) = self.cf_path() else { return };
        if p.local.tunnel_id.trim().is_empty() {
            self.set_error("缺少隧道 ID，请先在列表中刷新并选择隧道");
            return;
        }
        let path = cloudflared::profile_dir(&p.id).join("config.yml");
        if let Err(e) = cloudflared::write_local_config(p, &p.local.tunnel_id, &path) {
            self.set_error(e);
            return;
        }
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::ingress_validate_args(&path), &[])
                .map(|_| format!("配置已保存并通过校验：{}", path.display()));
            let _ = tx.send(OpEvent::Msg(r));
        });
    }

    fn op_download(&mut self) {
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let info = match cloudflared::latest_release() {
                Ok(i) => i,
                Err(e) => {
                    let _ = tx.send(OpEvent::DownloadDone(Err(e)));
                    return;
                }
            };
            let dest = config::config_dir().join("bin").join("cloudflared.exe");
            let tx2 = tx.clone();
            match cloudflared::download(&info, &dest, move |w, total| {
                let _ = tx2.send(OpEvent::Download(w, total));
            }) {
                Ok(()) => {
                    let _ = tx.send(OpEvent::DownloadDone(Ok(format!(
                        "已下载 cloudflared {} 到 {}",
                        info.version,
                        dest.display()
                    ))));
                }
                Err(e) => {
                    let _ = tx.send(OpEvent::DownloadDone(Err(e)));
                }
            }
        });
    }

    fn op_service(&mut self, install: bool) {
        let Some(exe) = self.cf_path() else { return };
        let pname = self
            .cfg
            .selected()
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let token = self
            .cfg
            .selected()
            .and_then(|p| config::open(&p.token_enc))
            .unwrap_or_default();
        if install && token.is_empty() {
            self.set_error(format!(
                "配置「{pname}」还没有保存令牌，无法安装服务；官方服务只支持一条隧道"
            ));
            return;
        }
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = crate::winutil::elevate_service(install, &exe, &token);
            let _ = tx.send(OpEvent::Service(r));
        });
    }

    // ---------- 动作 ----------

    fn handle(&mut self, act: Act, ctx: &egui::Context) {
        match act {
            Act::Start(id) => self.start(&id),
            Act::Stop(id) => self.stop(&id),
            Act::StopAll => self.stop_all(),
            Act::NewProfile => {
                let id = self.cfg.new_id();
                let n = self.cfg.profiles.len() + 1;
                let name = format!("隧道 {n}");
                let p = Profile::new_quick(&id, &name);
                self.cfg.profiles.push(p);
                self.cfg.last_profile = id.clone();
                self.token_input.clear();
                self.token_loaded_for = id.clone();
                self.renaming = Some((id, name));
                self.touch();
            }
            Act::DeleteProfile(id) => {
                if self.cfg.profiles.len() <= 1 {
                    self.notify("至少保留一个隧道配置");
                } else if let Some(idx) = self.cfg.profiles.iter().position(|p| p.id == id) {
                    self.stop(&id);
                    self.instances.remove(&id);
                    self.rxs.remove(&id);
                    self.cfg.profiles.remove(idx);
                    let _ = std::fs::remove_dir_all(cloudflared::profile_dir(&id));
                    if self.cfg.last_profile == id {
                        self.cfg.last_profile = self
                            .cfg
                            .profiles
                            .get(idx.min(self.cfg.profiles.len().saturating_sub(1)))
                            .map(|p| p.id.clone())
                            .unwrap_or_default();
                    }
                    self.touch();
                    self.save_now();
                }
            }
            Act::DeleteIngress(id, index) => {
                if let Some(p) = self.cfg.profile_mut(&id) {
                    if index < p.local.ingress.len() {
                        p.local.ingress.remove(index);
                        self.touch();
                    }
                }
            }
            Act::Login => self.op_login(),
            Act::ListTunnels => self.op_list(),
            Act::CreateTunnel(name) => self.op_create(name),
            Act::Route(n, h) => self.op_route(n, h),
            Act::DeleteTunnel(n) => self.op_delete(n),
            Act::SaveLocal => {
                if let Some(p) = self.cfg.selected().cloned() {
                    self.op_save_local(&p);
                }
            }
            Act::Download => self.op_download(),
            Act::ServiceInstall => self.op_service(true),
            Act::ServiceUninstall => self.op_service(false),
            Act::RefreshService => {
                self.service_state = cloudflared::service_status();
                self.notify("已刷新服务状态");
            }
            Act::BrowseExe => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("可执行文件", &["exe"])
                    .pick_file()
                {
                    self.cf.path = p.to_string_lossy().into_owned();
                    self.cf.refresh_version();
                    self.cfg.cloudflared_path = config::store_path(&self.cf.path);
                    self.cf_notice = None;
                    self.touch();
                    self.save_now();
                }
            }
            Act::DetectExe => {
                self.cf = Cloudflared::detect();
                self.cfg.cloudflared_path = config::store_path(&self.cf.path);
                self.cf_notice = None;
                self.notify(if self.cf.is_ready() {
                    format!("已检测到 cloudflared {}", self.cf.version_text())
                } else {
                    "仍未找到 cloudflared.exe".into()
                });
                self.touch();
            }
            Act::Copy(s) => {
                ctx.copy_text(s);
                self.notify("已复制到剪贴板");
            }
            Act::OpenUrl(u) => crate::winutil::open_url(&u),
            Act::ExportLogs => {
                let path = config::log_dir().join(format!("export-{}.log", now_tag()));
                let mut text = String::new();
                for e in &self.log_entries {
                    text.push_str(&format!(
                        "[{}] [{}] {} {}\n",
                        e.log.time, e.source, e.log.level, e.log.message
                    ));
                }
                match std::fs::write(&path, text) {
                    Ok(_) => self.notify(format!("日志已导出：{}", path.display())),
                    Err(e) => self.set_error(format!("导出失败：{e}")),
                }
            }
            Act::ClearLogs => {
                self.log_entries.clear();
                self.notify("已清空日志");
            }
            Act::OpenConfigDir => config::open_folder(&config::config_dir()),
            Act::ToggleStorage => {
                if self.running_count() > 0 {
                    self.set_error("请先停止所有隧道，再切换配置存储位置");
                    return;
                }
                let to_portable = !config::portable_mode();
                match config::set_storage_portable(to_portable) {
                    Ok(_) => self.notify(if to_portable {
                        "已切换为便携存储，重启程序后生效"
                    } else {
                        "已切换为用户目录存储，重启程序后生效"
                    }),
                    Err(e) => self.set_error(e),
                }
            }
            Act::ExportPortable => {
                let mut copy = self.cfg.clone();
                for p in &mut copy.profiles {
                    p.token_enc.clear();
                }
                let path = config::config_dir().join("config.portable.json");
                match serde_json::to_string_pretty(&copy)
                    .map_err(|e| e.to_string())
                    .and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string()))
                {
                    Ok(_) => self.notify(format!("已导出不含令牌的配置：{}", path.display())),
                    Err(e) => self.set_error(format!("导出失败：{e}")),
                }
            }
            Act::OpenCertDir => {
                config::open_folder(cloudflared::cert_path().parent().unwrap_or(Path::new(".")))
            }
            Act::SaveToken => {
                if let Some(p) = self.cfg.selected_mut() {
                    p.token_enc = config::seal(self.token_input.trim());
                }
                self.touch();
                self.save_now();
                self.notify("令牌已加密保存（DPAPI）");
            }
            Act::SaveConfig => self.save_now(),
            Act::Quit => self.quit(ctx),
        }
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.exit_requested = true;
        self.shutdown_all();
        self.save_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn ask_delete_profile(&mut self, id: &str) {
        if self.cfg.profiles.len() <= 1 {
            self.notify("至少保留一个隧道配置");
            return;
        }
        let Some(p) = self.cfg.profile(id) else { return };
        let name = p.name.clone();
        let running = self.running(id);
        self.confirm = Some(ConfirmDialog {
            title: format!("删除配置「{name}」？"),
            message: format!(
                "{}

会删除本地的配置、日志目录和加密令牌；不会删除 Cloudflare 上的隧道与 DNS 记录。此操作不可撤销。",
                if running {
                    "该配置的隧道正在运行，将先停止。"
                } else {
                    "该配置当前未运行。"
                }
            ),
            confirm_label: "删除配置".into(),
            action: ConfirmAction::DeleteProfile(id.to_string()),
        });
    }

    fn ask_delete_ingress(&mut self, id: &str, index: usize, host: &str) {
        self.confirm = Some(ConfirmDialog {
            title: "删除这条入口规则？".into(),
            message: format!(
                "域名：{}

尚未保存的修改会一并丢失；删除后需点「保存并校验配置」才会写入磁盘。",
                if host.trim().is_empty() { "（空域名）" } else { host }
            ),
            confirm_label: "删除规则".into(),
            action: ConfirmAction::DeleteIngress(id.to_string(), index),
        });
    }

    fn ask_clear_logs(&mut self) {
        self.confirm = Some(ConfirmDialog {
            title: "清空界面日志？".into(),
            message: "只清空当前窗口里显示的日志，不会删除磁盘上的 logs/ 文件。".into(),
            confirm_label: "清空".into(),
            action: ConfirmAction::ClearLogs,
        });
    }

    fn ask_uninstall_service(&mut self) {
        self.confirm = Some(ConfirmDialog {
            title: "卸载 Cloudflare 服务？".into(),
            message: "会停止系统里的 cloudflared 服务，所有依赖该服务的隧道都会断开；已安装的隧道配置不会被删除。".into(),
            confirm_label: "卸载服务".into(),
            action: ConfirmAction::UninstallService,
        });
    }

    fn ask_exit(&mut self) {
        self.confirm = Some(ConfirmDialog {
            title: "退出控制面板？".into(),
            message: format!(
                "当前有 {} 条隧道正在运行，退出会立即停止它们。",
                self.running_count()
            ),
            confirm_label: "退出并停止".into(),
            action: ConfirmAction::Exit,
        });
    }

    fn run_confirmed(&mut self, action: ConfirmAction, ctx: &egui::Context) {
        match action {
            ConfirmAction::DeleteProfile(id) => self.handle(Act::DeleteProfile(id), ctx),
            ConfirmAction::DeleteIngress(id, i) => self.handle(Act::DeleteIngress(id, i), ctx),
            ConfirmAction::DeleteTunnel(name) => self.handle(Act::DeleteTunnel(name), ctx),
            ConfirmAction::ClearLogs => self.handle(Act::ClearLogs, ctx),
            ConfirmAction::UninstallService => self.op_service(false),
            ConfirmAction::Exit => self.quit(ctx),
        }
    }

    fn ui_confirm(&mut self, ctx: &egui::Context) {
        if self.confirm.is_none() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm = None;
            return;
        }
        let Some(d) = self.confirm.clone() else { return };
        let pal = theme::palette(self.dark);
        let mut action = None;
        egui::Modal::new(egui::Id::new("confirm_modal"))
            .backdrop_color(egui::Color32::from_black_alpha(140))
            .frame(
                egui::Frame::new()
                    .fill(pal.panel)
                    .stroke(egui::Stroke::new(1.0_f32, pal.control_border))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_max_width(460.0);
                ui.heading(&d.title);
                ui.add_space(8.0);
                ui.add(egui::Label::new(&d.message).wrap());
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        self.confirm = None;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(&d.confirm_label)
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(theme::danger(self.dark)),
                        )
                        .clicked()
                    {
                        action = Some(d.action.clone());
                    }
                });
            });
        if let Some(a) = action {
            self.confirm = None;
            self.run_confirmed(a, ctx);
        }
    }

    // ---------- 二维码 ----------

    fn ensure_qr(&mut self, ctx: &egui::Context, url: &str) {
        if self.qr_for.as_deref() == Some(url) && self.qr.is_some() {
            return;
        }
        let Ok(code) = qrcode::QrCode::new(url.as_bytes()) else {
            return;
        };
        let w = code.width();
        let colors = code.to_colors();
        let scale = 4usize;
        let quiet = 2usize;
        let side = (w + quiet * 2) * scale;
        let mut img = egui::ColorImage::filled([side, side], egui::Color32::WHITE);
        for y in 0..w {
            for x in 0..w {
                if colors[y * w + x] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = (x + quiet) * scale + dx;
                            let py = (y + quiet) * scale + dy;
                            img.pixels[py * side + px] = egui::Color32::BLACK;
                        }
                    }
                }
            }
        }
        self.qr = Some(ctx.load_texture("qr", img, egui::TextureOptions::NEAREST));
        self.qr_for = Some(url.to_string());
    }

    // ---------- 界面 ----------

    fn ui_sidebar(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let p = theme::palette(self.dark);
        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(SIDEBAR_W)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("隧道面板");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small(format!("v{}", env!("CARGO_PKG_VERSION")));
                    });
                });
                ui.small("Cloudflare Tunnel 控制台");
                if self.any_running() {
                    ui.add_space(4.0);
                    let n = self.running_count();
                    ui.colored_label(theme::success(self.dark), format!("{n} 条隧道运行中"));
                }
                ui.add_space(10.0);

                ui.label(egui::RichText::new("隧道配置").strong());
                ui.add_space(4.0);
                let items: Vec<(String, String, String, RunState, Option<String>)> = self
                    .cfg
                    .profiles
                    .iter()
                    .map(|prof| {
                        let inst = self.instances.get(&prof.id);
                        (
                            prof.id.clone(),
                            prof.name.clone(),
                            prof.mode_label().to_string(),
                            inst.map(|i| i.state).unwrap_or(RunState::Idle),
                            self.url_for(&prof.id),
                        )
                    })
                    .collect();

                egui::ScrollArea::vertical()
                    .id_salt("profiles")
                    .max_height((ui.available_height() - 190.0).max(120.0))
                    .show(ui, |ui| {
                        for (id, name, label, state, url) in items {
                            if self
                                .renaming
                                .as_ref()
                                .map(|(rid, _)| rid == &id)
                                .unwrap_or(false)
                            {
                                let (_, mut draft) = self.renaming.take().unwrap();
                                let mut commit = false;
                                let mut cancel = false;
                                ui.vertical(|ui| {
                                    let resp = ui.add(
                                        egui::TextEdit::singleline(&mut draft)
                                            .desired_width(f32::INFINITY)
                                            .hint_text("配置名称"),
                                    );
                                    resp.request_focus();
                                    ui.horizontal(|ui| {
                                        commit = ui
                                            .small_button(
                                                egui::RichText::new("保存")
                                                    .color(theme::palette(self.dark).text),
                                            )
                                            .clicked()
                                            || resp.lost_focus()
                                            || ui.input(|i| i.key_pressed(egui::Key::Enter));
                                        cancel = ui
                                            .small_button(
                                                egui::RichText::new("取消")
                                                    .color(theme::palette(self.dark).text),
                                            )
                                            .clicked();
                                    });
                                });
                                if commit {
                                    let trimmed = draft.trim().to_string();
                                    let clash = self.cfg.profiles.iter().any(|q| {
                                        q.id != id && q.name.eq_ignore_ascii_case(&trimmed)
                                    });
                                    if trimmed.is_empty() {
                                        self.set_error("配置名称不能为空");
                                        self.renaming = Some((id, draft));
                                    } else if clash {
                                        self.set_error("已有同名配置，请换一个名称");
                                        self.renaming = Some((id, draft));
                                    } else if let Some(prof) = self.cfg.profile_mut(&id) {
                                        prof.name = trimmed;
                                        self.touch();
                                        self.save_now();
                                    }
                                } else if cancel {
                                    self.renaming = None;
                                } else {
                                    self.renaming = Some((id, draft));
                                }
                                continue;
                            }

                            let selected = self.cfg.last_profile == id;
                            let pal = theme::palette(self.dark);
                            ui.horizontal(|ui| {
                                let width = SIDEBAR_W - 24.0 - 44.0;
                                let (rect, resp) = ui
                                    .allocate_exact_size(egui::vec2(width, 64.0), egui::Sense::click());
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(7),
                                        theme::ACCENT.gamma_multiply(if self.dark { 0.20 } else { 0.14 }),
                                    );
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(7),
                                        pal.input,
                                    );
                                }
                                let painter = ui.painter();
                                painter.text(
                                    rect.min + egui::vec2(10.0, 7.0),
                                    egui::Align2::LEFT_TOP,
                                    elide(&name, 16),
                                    egui::FontId::proportional(14.0),
                                    pal.text,
                                );
                                painter.text(
                                    rect.min + egui::vec2(10.0, 27.0),
                                    egui::Align2::LEFT_TOP,
                                    format!("{label} · {}", state.label()),
                                    egui::FontId::proportional(11.5),
                                    pal.muted,
                                );
                                if let Some(u) = &url {
                                    painter.text(
                                        rect.min + egui::vec2(10.0, 45.0),
                                        egui::Align2::LEFT_TOP,
                                        elide(&host_of(u), 24),
                                        egui::FontId::proportional(11.0),
                                        theme::accent_text(self.dark),
                                    );
                                }
                                painter.circle_filled(
                                    egui::pos2(rect.right() - 12.0, rect.top() + 14.0),
                                    4.0,
                                    state.color(self.dark),
                                );
                                if resp.clicked() && !selected {
                                    self.cfg.last_profile = id.clone();
                                    self.token_input = self
                                        .cfg
                                        .profile(&id)
                                        .and_then(|q| config::open(&q.token_enc))
                                        .unwrap_or_default();
                                    self.token_loaded_for = id.clone();
                                    self.qr = None;
                                    self.touch();
                                }
                                if ui
                                    .small_button(
                                        egui::RichText::new("改名").color(pal.text).size(11.5),
                                    )
                                    .on_hover_text("重命名配置")
                                    .clicked()
                                {
                                    self.renaming = Some((id.clone(), name.clone()));
                                }
                            });
                        }
                    });

                ui.add_space(6.0);
                if ui
                    .add_sized(
                        [ui.available_width(), 32.0],
                        egui::Button::new(
                            egui::RichText::new("+ 新建隧道")
                                .color(theme::palette(self.dark).text)
                                .size(13.5),
                        ),
                    )
                    .clicked()
                {
                    acts.push(Act::NewProfile);
                }
                if self.any_running()
                    && ui
                        .add_sized(
                            [ui.available_width(), 30.0],
                            egui::Button::new(
                                egui::RichText::new("全部停止")
                                    .color(theme::danger(self.dark))
                                    .size(13.5),
                            )
                            .fill(theme::danger(self.dark).gamma_multiply(if self.dark { 0.18 } else { 0.10 })),
                        )
                        .clicked()
                {
                    acts.push(Act::StopAll);
                }
                ui.separator();
                if ui
                    .add_sized(
                        [ui.available_width(), 30.0],
                        egui::Button::new(
                            egui::RichText::new(if self.logs_open {
                                "收起日志  >"
                            } else {
                                "运行日志  >"
                            })
                            .color(theme::palette(self.dark).text),
                        ),
                    )
                    .clicked()
                {
                    self.logs_open = !self.logs_open;
                }
                if ui
                    .add_sized(
                        [ui.available_width(), 30.0],
                        egui::Button::new(
                            egui::RichText::new(if self.settings_view {
                                "< 返回隧道"
                            } else {
                                "设置"
                            })
                            .color(theme::palette(self.dark).text),
                        ),
                    )
                    .clicked()
                {
                    self.settings_view = !self.settings_view;
                }
            });
    }

    fn ui_header(
        &mut self,
        ui: &mut egui::Ui,
        pid: &str,
        p: &Profile,
        state: RunState,
        acts: &mut Vec<Act>,
    ) {
        let pal = theme::palette(self.dark);
        ui.horizontal(|ui| {
            ui.heading(&p.name);
            theme::pill(ui, p.mode_label(), theme::ACCENT);
            ui.colored_label(state.color(self.dark), state.label());
            if self.running_count() > 1 {
                ui.small(format!("（共 {} 条运行中）", self.running_count()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dark_btn = if self.dark { "浅色" } else { "深色" };
                if ui
                    .small_button(egui::RichText::new(dark_btn).color(pal.text))
                    .on_hover_text("切换明暗主题")
                    .clicked()
                {
                    self.dark = !self.dark;
                    self.cfg.ui.theme = if self.dark { "dark".into() } else { "light".into() };
                    theme::apply(ui.ctx(), self.dark);
                    self.touch();
                }
                if state.running() {
                    if ui
                        .add(egui::Button::new("停止").fill(theme::danger(self.dark).gamma_multiply(0.15)))
                        .clicked()
                    {
                        acts.push(Act::Stop(pid.to_string()));
                    }
                } else if ui
                    .add(
                        egui::Button::new(egui::RichText::new("启动隧道").color(pal.on_accent))
                            .fill(theme::ACCENT),
                    )
                    .clicked()
                {
                    acts.push(Act::Start(pid.to_string()));
                }
                ui.small(if self.cf.is_ready() {
                    format!("cloudflared {}", self.cf.version_text())
                } else {
                    "未找到 cloudflared".into()
                });
            });
        });
        if let Some(u) = self.url_for(pid) {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.small("地址");
                let host = host_of(&u);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(host)
                            .size(12.0)
                            .color(theme::accent_text(self.dark)),
                    )
                    .selectable(true),
                );
            });
        }
        if let Some(err) = self.error_msg.clone() {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(theme::danger(self.dark).gamma_multiply(if self.dark { 0.16 } else { 0.10 }))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.colored_label(theme::danger(self.dark), "错误");
                        ui.colored_label(theme::danger(self.dark), &err);
                        if ui.small_button("知道了").clicked() {
                            self.error_msg = None;
                        }
                    });
                });
        }
    }

    fn ui_cloudflared_card(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("cloudflared 运行文件").strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mut path = self.cf.path.clone();
                ui.add(
                    egui::TextEdit::singleline(&mut path)
                        .desired_width((ui.available_width() - 250.0).max(160.0))
                        .hint_text("cloudflared.exe 路径"),
                );
                if path != self.cf.path {
                    self.cf.path = path;
                    self.cf.refresh_version();
                    self.cfg.cloudflared_path = config::store_path(&self.cf.path);
                    self.cf_notice = None;
                    self.touch();
                }
                if ui.button("选择…").clicked() {
                    acts.push(Act::BrowseExe);
                }
                if ui.button("自动检测").clicked() {
                    acts.push(Act::DetectExe);
                }
                if self.cf.is_ready() {
                    ui.colored_label(theme::success(self.dark), "已就绪");
                } else {
                    ui.colored_label(theme::danger(self.dark), "未检测到");
                }
            });
            if let Some(n) = self.cf_notice.clone() {
                ui.colored_label(theme::warn(self.dark), n);
            }
            ui.small(if self.cf.is_ready() {
                format!("版本：{}", self.cf.version_text())
            } else {
                "尚未找到 cloudflared.exe".into()
            });
            if let Some((w, total)) = self.download {
                let frac = total
                    .map(|t| (w as f32 / t.max(1) as f32).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                ui.add(egui::ProgressBar::new(frac).show_percentage());
            } else if !self.cf.is_ready() {
                ui.horizontal(|ui| {
                    if ui.button("一键下载官方 cloudflared").clicked() {
                        acts.push(Act::Download);
                    }
                    ui.hyperlink_to("GitHub Releases", cloudflared::DOWNLOAD_URL);
                });
                ui.small("下载后会用 GitHub 官方公布的 SHA256 校验；也可手动放到面板同目录并改名 cloudflared.exe。");
            }
        });
    }

    fn ui_url_card(
        &mut self,
        ui: &mut egui::Ui,
        url: Option<String>,
        acts: &mut Vec<Act>,
        placeholder: &str,
    ) {
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("公网地址").strong());
                if let Some(u) = url.clone() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("复制").clicked() {
                            acts.push(Act::Copy(u.clone()));
                        }
                        if ui.small_button("打开").clicked() {
                            acts.push(Act::OpenUrl(u.clone()));
                        }
                    });
                }
            });
            ui.add_space(4.0);
            match url {
                Some(u) => {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&u).size(17.0).strong())
                            .selectable(true)
                            .wrap(),
                    );
                    self.ensure_qr(ui.ctx(), &u);
                    if let Some(tex) = &self.qr {
                        ui.add_space(8.0);
                        ui.add(egui::Image::new((tex.id(), egui::vec2(140.0, 140.0))));
                    }
                }
                None => {
                    ui.colored_label(theme::muted_color(ui.ctx()), placeholder);
                }
            }
        });
    }

    fn ui_page_quick(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Profile,
        locked: bool,
        url: Option<String>,
        acts: &mut Vec<Act>,
    ) {
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("本地服务").strong());
            ui.add_space(4.0);
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.label("地址");
                    ui.add(
                        egui::TextEdit::singleline(&mut p.quick.target)
                            .desired_width(f32::INFINITY)
                            .hint_text("8000 或 http://localhost:8000"),
                    );
                });
                ui.small("支持端口号、localhost:端口 或完整 http(s) 地址。");
                ui.add_space(8.0);
                ui.label("邮箱白名单（可选）");
                ui.add(
                    egui::TextEdit::singleline(&mut p.quick.allowed_mail)
                        .desired_width(f32::INFINITY)
                        .hint_text("逗号分隔；支持 *@example.com；留空则任何人可访问"),
                );
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), "运行中无法修改，停止后可编辑。");
            }
            if !self.cf.raw_version.is_empty() && !core::supports_allowed_mail(self.cf.version) {
                ui.colored_label(
                    theme::warn(self.dark),
                    "当前 cloudflared 版本不支持邮箱白名单（需 2026.10+）",
                );
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(
            ui,
            url,
            acts,
            "启动后这里会显示 trycloudflare.com 临时地址与二维码",
        );

        ui.add_space(10.0);
        self.ui_stats(ui, &p.id);

        ui.add_space(10.0);
        egui::Frame::new()
            .fill(theme::warn(self.dark).gamma_multiply(if self.dark { 0.12 } else { 0.10 }))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.colored_label(theme::warn(self.dark), "快速隧道的边界");
                ui.label(
                    egui::RichText::new(
                        "• 临时地址，每次重启都会变化，无可用性承诺\n\
                         • 单隧道最多 200 个并发请求，超出返回 429\n\
                         • 不支持 SSE（text/event-stream）\n\
                         • 仅供测试与开发，生产请用命名隧道",
                    )
                    .color(theme::palette(self.dark).text)
                    .size(12.0),
                );
            });
    }

    fn ui_page_token(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Profile,
        locked: bool,
        url: Option<String>,
        acts: &mut Vec<Act>,
    ) {
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("隧道令牌").strong());
            ui.add_space(4.0);
            if self.token_loaded_for != p.id {
                self.token_input = config::open(&p.token_enc).unwrap_or_default();
                self.token_loaded_for = p.id.clone();
            }
            ui.add_enabled_ui(!locked, |ui| {
                let mut shown = self.token_input.clone();
                ui.add(
                    egui::TextEdit::singleline(&mut shown)
                        .password(true)
                        .desired_width(f32::INFINITY)
                        .hint_text("粘贴 Cloudflare 后台生成的 eyJ… 令牌"),
                );
                if shown != self.token_input {
                    self.token_input = shown;
                }
                ui.horizontal(|ui| {
                    if ui.button("加密保存").clicked() {
                        acts.push(Act::SaveToken);
                    }
                    ui.small(if p.token_enc.is_empty() {
                        "当前未保存令牌"
                    } else {
                        "已保存（DPAPI 加密，仅当前 Windows 用户可解密）"
                    });
                });
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), "运行中无法修改令牌。");
            }
            ui.add_space(6.0);
            ui.small("在 Cloudflare 后台 Networking > Tunnels 创建隧道，复制安装命令里的 eyJ… 令牌；公网域名也在后台配置。");
            if ui.link("打开 Cloudflare 隧道控制台").clicked() {
                acts.push(Act::OpenUrl("https://one.dash.cloudflare.com/".into()));
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(ui, url, acts, "令牌隧道的域名在 Cloudflare 后台绑定；本地托管的域名取自下方入口规则");

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Windows 服务（常驻）").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("刷新状态").clicked() {
                        acts.push(Act::RefreshService);
                    }
                });
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.small("状态：");
                let color = if self.service_state.contains("运行中") {
                    theme::success(self.dark)
                } else if self.service_state == "未安装" {
                    theme::muted_color(ui.ctx())
                } else {
                    theme::warn(self.dark)
                };
                ui.colored_label(color, &self.service_state);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("安装为服务").clicked() {
                    acts.push(Act::ServiceInstall);
                }
                if ui.button("卸载服务").clicked() {
                    self.ask_uninstall_service();
                }
                if !crate::winutil::is_admin() {
                    ui.small("安装/卸载会弹出 UAC 提权");
                }
            });
            ui.small(format!(
                "安装将绑定当前配置「{}」的令牌。官方服务全机只有一个 cloudflared 服务，多隧道无法同时常驻。",
                p.name
            ));
        });

        ui.add_space(10.0);
        self.ui_stats(ui, &p.id);
    }

    fn ui_page_local(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Profile,
        locked: bool,
        url: Option<String>,
        acts: &mut Vec<Act>,
    ) {
        let cert = cloudflared::cert_path();
        let logged_in = cert.is_file();
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Cloudflare 账号授权").strong());
                if logged_in {
                    ui.colored_label(theme::success(self.dark), "已授权");
                } else {
                    ui.colored_label(theme::warn(self.dark), "未登录");
                }
            });
            ui.small(format!("cert.pem：{}", cert.display()));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .button(if logged_in { "重新登录" } else { "浏览器授权登录" })
                    .clicked()
                {
                    acts.push(Act::Login);
                }
                if ui.small_button("打开目录").clicked() {
                    acts.push(Act::OpenCertDir);
                }
            });
            if let Some(u) = self.login_url.clone() {
                ui.add_space(4.0);
                ui.small("如果浏览器没有自动打开，请手动访问：");
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&u).size(12.0)).selectable(true));
                    if ui.small_button("打开").clicked() {
                        acts.push(Act::OpenUrl(u.clone()));
                    }
                });
            }
        });

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("命名隧道").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("刷新列表").clicked() {
                        acts.push(Act::ListTunnels);
                    }
                });
            });
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_tunnel_name)
                            .desired_width(220.0)
                            .hint_text("新隧道名称，如 office"),
                    );
                    if ui.button("创建").clicked() && !self.new_tunnel_name.trim().is_empty() {
                        acts.push(Act::CreateTunnel(self.new_tunnel_name.trim().to_string()));
                    }
                    if self.op_busy > 0 {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                if self.tunnels.is_empty() {
                    ui.small("未加载列表。点击「刷新列表」读取当前账号下的命名隧道（需要先完成授权）。");
                } else {
                    let list = self.tunnels.clone();
                    egui::ScrollArea::vertical()
                        .id_salt("tunnels")
                        .max_height(150.0)
                        .show(ui, |ui| {
                            for t in list {
                                let selected = p.local.tunnel_id == t.id;
                                let conn = if t.connections.trim().is_empty() {
                                    "-"
                                } else {
                                    &t.connections
                                };
                                let label = format!("{}  ·  {}  ·  {}", t.name, t.id, conn);
                                if ui.selectable_label(selected, label).clicked() {
                                    p.local.tunnel_name = t.name.clone();
                                    p.local.tunnel_id = t.id.clone();
                                }
                            }
                        });
                }
                ui.small(format!(
                    "当前选择：{}",
                    if p.local.tunnel_name.is_empty() {
                        "（未选择）".to_string()
                    } else {
                        format!("{} / {}", p.local.tunnel_name, p.local.tunnel_id)
                    }
                ));
                ui.horizontal(|ui| {
                    let name = p.local.tunnel_name.clone();
                    let del = ui.add_enabled(
                        !name.is_empty(),
                        egui::Button::new(
                            egui::RichText::new("删除选中隧道")
                                .color(theme::danger(self.dark)),
                        )
                        .small(),
                    );
                    if del.clicked() {
                        self.confirm = Some(ConfirmDialog {
                            title: format!("删除 Cloudflare 隧道「{name}」？"),
                            message: "仅删除云端隧道，不会自动删除已添加的 DNS 路由。DNS 记录需要到 Cloudflare 后台或使用 cloudflared tunnel cleanup 清理。此操作不可撤销。".into(),
                            confirm_label: "删除隧道".into(),
                            action: ConfirmAction::DeleteTunnel(name),
                        });
                    }
                });
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), "运行中无法修改隧道选择与入口规则。");
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(ui, url, acts, "运行后这里显示 ingress 中配置的域名");

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("入口规则（ingress）").strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(!locked, egui::Button::new("＋ 添加")).clicked() {
                        p.local.ingress.push(IngressRow {
                            hostname: String::new(),
                            service: "http://localhost:8000".into(),
                            no_tls_verify: false,
                            http_host_header: String::new(),
                        });
                    }
                });
            });
            ui.small("域名 -> 本地服务。保存时会自动补 http_status:404 兜底，并调用 cloudflared 官方校验。");
            ui.add_space(6.0);
            let mut remove: Option<(usize, String)> = None;
            if p.local.ingress.is_empty() {
                ui.small("还没有入口规则，点右上角「＋ 添加」创建一条。");
            }
            let avail = ui.available_width();
            let wide = avail >= 700.0;
            let profile_id = p.id.clone();
            ui.add_enabled_ui(!locked, |ui| {
                if wide {
                    ui.horizontal(|ui| {
                        ui.small("域名");
                        ui.add_space(6.0);
                        ui.small("本地服务");
                        ui.add_space(6.0);
                        ui.small("跳过证书校验");
                    });
                }
                for (i, row) in p.local.ingress.iter_mut().enumerate() {
                    let host = row.hostname.clone();
                    if wide {
                        ui.horizontal(|ui| {
                            let host_w = (avail * 0.34).clamp(200.0, 320.0);
                            let svc_w = (avail - host_w - 190.0).max(240.0);
                            ui.add_sized(
                                [host_w, 28.0],
                                egui::TextEdit::singleline(&mut row.hostname)
                                    .hint_text("app.example.com"),
                            );
                            ui.add_sized(
                                [svc_w, 28.0],
                                egui::TextEdit::singleline(&mut row.service)
                                    .hint_text("http://localhost:8000"),
                            );
                            theme::checkbox(ui, &mut row.no_tls_verify, "跳过证书校验");
                            if ui
                                .button(
                                    egui::RichText::new("删除")
                                        .color(theme::danger(self.dark)),
                                )
                                .clicked()
                            {
                                remove = Some((i, host.clone()));
                            }
                        });
                    } else {
                        ui.small("域名");
                        ui.add_sized(
                            [ui.available_width(), 28.0],
                            egui::TextEdit::singleline(&mut row.hostname)
                                .hint_text("app.example.com"),
                        );
                        ui.small("本地服务");
                        ui.add_sized(
                            [ui.available_width(), 28.0],
                            egui::TextEdit::singleline(&mut row.service)
                                .hint_text("http://localhost:8000"),
                        );
                        ui.horizontal(|ui| {
                            theme::checkbox(ui, &mut row.no_tls_verify, "跳过证书校验");
                            if ui
                                .button(
                                    egui::RichText::new("删除")
                                        .color(theme::danger(self.dark)),
                                )
                                .clicked()
                            {
                                remove = Some((i, host.clone()));
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
            });
            if let Some((i, host)) = remove {
                if host.trim().is_empty() {
                    p.local.ingress.remove(i);
                } else {
                    self.ask_delete_ingress(&profile_id, i, &host);
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!locked, egui::Button::new("保存并校验配置"))
                    .clicked()
                {
                    acts.push(Act::SaveLocal);
                }
                if ui
                    .add_enabled(!locked, egui::Button::new("为第一条规则加 DNS 路由"))
                    .clicked()
                {
                    if let Some(row) = p.local.ingress.first() {
                        if !row.hostname.trim().is_empty() && !p.local.tunnel_name.trim().is_empty()
                        {
                            acts.push(Act::Route(
                                p.local.tunnel_name.clone(),
                                row.hostname.trim().to_string(),
                            ));
                        }
                    }
                }
            });
        });

        ui.add_space(10.0);
        self.ui_stats(ui, &p.id);
    }

    fn ui_stats(&mut self, ui: &mut egui::Ui, pid: &str) {
        let (ready_conn, total, concurrent, errors, history) = match self.instances.get(pid) {
            Some(i) => (
                i.ready.ready_connections,
                i.metrics.total_requests,
                i.metrics.concurrent_requests,
                i.metrics.request_errors,
                i.history.clone(),
            ),
            None => (0, 0, 0, 0, VecDeque::new()),
        };
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                stat(ui, "就绪连接", &ready_conn.to_string());
                ui.separator();
                stat(ui, "累计请求", &total.to_string());
                ui.separator();
                stat(ui, "当前并发", &concurrent.to_string());
                ui.separator();
                stat(ui, "请求错误", &errors.to_string());
            });
            if history.len() > 1 {
                ui.add_space(6.0);
                sparkline(ui, &history, self.dark);
            }
        });
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui, p: &mut Profile, locked: bool) {
        egui::CollapsingHeader::new("高级运行参数")
            .default_open(false)
            .show(ui, |ui| {
                ui.add_enabled_ui(!locked, |ui| {
                    egui::Grid::new("adv_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("传输协议");
                            egui::ComboBox::from_id_salt("protocol")
                                .selected_text(&p.advanced.protocol)
                                .show_ui(ui, |ui| {
                                    for v in ["auto", "quic", "http2", "h2mux"] {
                                        ui.selectable_value(&mut p.advanced.protocol, v.into(), v);
                                    }
                                });
                            ui.end_row();

                            ui.label("边缘 IP 版本");
                            egui::ComboBox::from_id_salt("edge_ip")
                                .selected_text(&p.advanced.edge_ip_version)
                                .show_ui(ui, |ui| {
                                    for v in ["auto", "4", "6"] {
                                        ui.selectable_value(
                                            &mut p.advanced.edge_ip_version,
                                            v.into(),
                                            v,
                                        );
                                    }
                                });
                            ui.end_row();

                            ui.label("连接区域");
                            theme::checkbox(ui, &mut p.advanced.us_region, "仅使用美国区域（--region us）");
                            ui.end_row();

                            ui.label("重试次数");
                            ui.add(egui::DragValue::new(&mut p.advanced.retries).range(1..=20));
                            ui.end_row();

                            ui.label("退出宽限（秒）");
                            ui.add(egui::DragValue::new(&mut p.advanced.grace_period).range(1..=120));
                            ui.end_row();

                            ui.label("日志级别");
                            egui::ComboBox::from_id_salt("loglevel")
                                .selected_text(&p.advanced.loglevel)
                                .show_ui(ui, |ui| {
                                    for v in ["debug", "info", "warn", "error"] {
                                        ui.selectable_value(&mut p.advanced.loglevel, v.into(), v);
                                    }
                                });
                            ui.end_row();
                        });
                });
            });
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        ui.heading("设置");
        ui.add_space(8.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("外观与行为").strong());
            ui.add_space(6.0);
            egui::Grid::new("ui_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label("主题");
                    egui::ComboBox::from_id_salt("theme")
                        .selected_text(match self.cfg.ui.theme.as_str() {
                            "light" => "浅色",
                            "dark" => "深色",
                            _ => "跟随系统",
                        })
                        .show_ui(ui, |ui| {
                            let cur = self.cfg.ui.theme.clone();
                            for (v, label) in
                                [("system", "跟随系统"), ("dark", "深色"), ("light", "浅色")]
                            {
                                if ui.selectable_label(cur == v, label).clicked() && cur != v {
                                    self.cfg.ui.theme = v.into();
                                    self.dark = resolve_dark(v, ui.ctx());
                                    theme::apply(ui.ctx(), self.dark);
                                    self.touch();
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("关闭窗口时");
                    egui::ComboBox::from_id_salt("close_action")
                        .selected_text(if self.cfg.ui.close_action == "exit" {
                            "退出程序"
                        } else {
                            "最小化到托盘"
                        })
                        .show_ui(ui, |ui| {
                            let cur = self.cfg.ui.close_action.clone();
                            for (v, label) in
                                [("tray", "最小化到托盘"), ("exit", "退出程序（断开隧道）")]
                            {
                                if ui.selectable_label(cur == v, label).clicked() && cur != v {
                                    self.cfg.ui.close_action = v.into();
                                    self.touch();
                                }
                            }
                        });
                    ui.end_row();

                    ui.label("开机自启");
                    let mut auto = self.autostart;
                    if theme::checkbox(ui, &mut auto, "登录 Windows 后自动启动").changed() {
                        match crate::winutil::set_autostart(auto) {
                            Ok(_) => {
                                self.autostart = auto;
                                self.notify(if auto {
                                    "已设置开机自启"
                                } else {
                                    "已取消开机自启"
                                });
                            }
                            Err(e) => {
                                self.autostart = !auto;
                                self.set_error(e);
                            }
                        }
                    }
                    ui.end_row();

                    ui.label("启动后自动运行上次隧道");
                    if theme::checkbox(ui, &mut self.cfg.autostart_last_tunnel, "").changed()
                    {
                        self.touch();
                    }
                    ui.end_row();

                    ui.label("日志脱敏");
                    if theme::checkbox(ui, &mut self.cfg.ui.mask_sensitive, "隐藏邮箱与令牌").changed()
                    {
                        self.touch();
                    }
                    ui.end_row();
                });
        });

        ui.add_space(10.0);
        self.ui_cloudflared_card(ui, acts);

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("文件位置").strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.small("存储：");
                ui.colored_label(theme::ACCENT, config::storage_label());
                if ui.small_button("打开目录").clicked() {
                    acts.push(Act::OpenConfigDir);
                }
            });
            ui.horizontal(|ui| {
                ui.small("配置：");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(config::config_path().display().to_string()).size(12.0),
                    )
                    .selectable(true)
                    .wrap(),
                );
            });
            ui.horizontal(|ui| {
                ui.small("日志：");
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(config::log_dir().display().to_string()).size(12.0),
                    )
                    .selectable(true)
                    .wrap(),
                );
                if ui.small_button("导出当前日志").clicked() {
                    acts.push(Act::ExportLogs);
                }
            });
            ui.horizontal(|ui| {
                let portable = config::portable_mode();
                if ui
                    .small_button(egui::RichText::new(if portable {
                        "改用用户目录"
                    } else {
                        "改为便携（EXE 同目录）"
                    })
                    .color(theme::palette(self.dark).text))
                    .clicked()
                {
                    acts.push(Act::ToggleStorage);
                }
                if ui
                    .small_button(
                        egui::RichText::new("导出不含令牌的配置")
                            .color(theme::palette(self.dark).text),
                    )
                    .clicked()
                {
                    acts.push(Act::ExportPortable);
                }
            });
            if config::portable_mode() {
                ui.small("便携模式：配置文件就在 EXE 同目录，连同 EXE 一起复制即可带走。");
            } else {
                ui.small("当前使用 %APPDATA%；改为可写目录即自动便携。");
            }
            ui.small("注意：令牌用 DPAPI 加密，复制到另一台电脑后需要重新粘贴。");
        });

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new("关于").strong());
            ui.small(format!(
                "Cloudflare 隧道控制面板 v{} · cloudflared {}",
                env!("CARGO_PKG_VERSION"),
                self.cf.version_text()
            ));
            ui.small("非官方工具，仅调用官方 cloudflared.exe；流量走 Cloudflare 官方隧道网络。");
            ui.add_space(6.0);
            ui.hyperlink_to(
                "GitHub 仓库：loongsg/cf-tunnel-gui",
                "https://github.com/loongsg/cf-tunnel-gui",
            );
            ui.hyperlink_to(
                "Releases：下载最新版本",
                "https://github.com/loongsg/cf-tunnel-gui/releases",
            );
            ui.hyperlink_to(
                "问题反馈：提交 Issue",
                "https://github.com/loongsg/cf-tunnel-gui/issues",
            );
            if ui.small_button("复制仓库链接").clicked() {
                ui.ctx()
                    .copy_text("https://github.com/loongsg/cf-tunnel-gui".to_owned());
                self.notify("已复制仓库链接");
            }
        });
        ui.add_space(8.0);
        let can_delete = self.cfg.profiles.len() > 1;
        let del = ui.add_enabled(
            can_delete,
            egui::Button::new(
                egui::RichText::new("删除当前隧道配置").color(theme::danger(self.dark)),
            ),
        );
        if del.clicked() {
            let id = self.cfg.selected_id();
            self.ask_delete_profile(&id);
        }
        if !can_delete {
            del.on_hover_text("至少保留一个配置");
        }
    }

    fn ui_logs(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("运行日志").strong());
            let names: Vec<(String, String)> = self
                .cfg
                .profiles
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect();
            let cur_label = if self.log_profile == "全部" {
                "全部配置".to_string()
            } else {
                names
                    .iter()
                    .find(|(id, _)| id == &self.log_profile)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "全部配置".into())
            };
            egui::ComboBox::from_id_salt("log_profile")
                .selected_text(cur_label)
                .width(110.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.log_profile, "全部".into(), "全部配置");
                    for (id, name) in names {
                        ui.selectable_value(&mut self.log_profile, id.clone(), name);
                    }
                });
            egui::ComboBox::from_id_salt("log_filter")
                .selected_text(&self.log_filter)
                .width(80.0)
                .show_ui(ui, |ui| {
                    for v in ["全部", "info", "warn", "error", "debug"] {
                        ui.selectable_value(&mut self.log_filter, v.into(), v);
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.log_search)
                    .desired_width(140.0)
                    .hint_text("搜索"),
            );
            theme::checkbox(ui, &mut self.log_paused, "暂停滚动");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("清空界面日志").clicked() {
                    self.ask_clear_logs();
                }
                if ui.small_button("导出").clicked() {
                    acts.push(Act::ExportLogs);
                }
                if ui.small_button("收起").clicked() {
                    self.logs_open = false;
                }
            });
        });
        ui.separator();
        let filter = self.log_filter.clone();
        let prof = self.log_profile.clone();
        let search = self.log_search.to_lowercase();
        let dark = self.dark;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .stick_to_bottom(!self.log_paused)
            .show(ui, |ui| {
                for e in &self.log_entries {
                    if prof != "全部" && e.pid != prof {
                        continue;
                    }
                    if filter != "全部"
                        && e.log.level != filter
                        && !(filter == "warn" && e.log.level == "warning")
                    {
                        continue;
                    }
                    if !search.is_empty() && !e.log.message.to_lowercase().contains(&search) {
                        continue;
                    }
                    let color = match e.log.level.as_str() {
                        "error" | "fatal" => theme::danger(self.dark),
                        "warn" => theme::warn(self.dark),
                        "debug" => theme::muted_color(ui.ctx()),
                        _ => {
                            if dark {
                                egui::Color32::from_rgb(0xC8, 0xCC, 0xD1)
                            } else {
                                egui::Color32::from_rgb(0x33, 0x39, 0x40)
                            }
                        }
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "[{}] [{}] {}",
                                short_time(&e.log.time),
                                e.source,
                                e.log.message
                            ))
                            .color(color)
                            .size(12.0)
                            .monospace(),
                        )
                        .selectable(true)
                        .wrap(),
                    );
                }
            });
    }
}

impl eframe::App for PanelApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_frame {
            self.first_frame = false;
            if let Some(n) = self.cf_notice.clone() {
                self.notify(n);
            }
            if self.start_hidden {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            }
            let runnable = self
                .cfg
                .selected()
                .map(|p| match p.mode.as_str() {
                    "quick" => true,
                    "token" => !config::open(&p.token_enc).unwrap_or_default().is_empty(),
                    "local" => !p.local.tunnel_id.trim().is_empty(),
                    _ => false,
                })
                .unwrap_or(false);
            if self.cfg.autostart_last_tunnel && runnable {
                let id = self.cfg.selected_id();
                self.start(&id);
            }
        }

        if self.cfg.ui.theme == "system" {
            let system_dark = resolve_dark("system", ctx);
            if system_dark != self.dark {
                self.dark = system_dark;
            }
        }
        if self.dark != ctx.style().visuals.dark_mode {
            theme::apply(ctx, self.dark);
        }

        if let Some(r) = ctx.input(|i| i.viewport().outer_rect) {
            let v = [r.min.x, r.min.y, r.width(), r.height()];
            let changed = match self.cfg.ui.window {
                Some(o) => {
                    (o[0] - v[0]).abs() > 3.0
                        || (o[1] - v[1]).abs() > 3.0
                        || (o[2] - v[2]).abs() > 3.0
                        || (o[3] - v[3]).abs() > 3.0
                }
                None => true,
            };
            if changed {
                self.cfg.ui.window = Some(v);
                self.window_dirty = Some(Instant::now());
            }
        }
        if let Some(t) = self.window_dirty {
            if t.elapsed() > Duration::from_secs(2) {
                let _ = config::save(&self.cfg);
                self.window_dirty = None;
            }
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            if self.exit_requested {
                self.shutdown_all();
                self.save_now();
            } else if self.cfg.ui.close_action == "exit" {
                if self.running_count() > 0 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    self.ask_exit();
                } else {
                    self.shutdown_all();
                    self.save_now();
                }
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                self.notify("已最小化到系统托盘");
            }
        }

        while let Ok(a) = self.tray_rx.try_recv() {
            match a {
                crate::tray::TrayAction::Show => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                crate::tray::TrayAction::StartLast => {
                    let id = self.cfg.selected_id();
                    self.start(&id);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
                crate::tray::TrayAction::Stop => self.stop_all(),
                crate::tray::TrayAction::Exit => {
                    if self.running_count() > 0 {
                        self.ask_exit();
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    } else {
                        self.quit(ctx);
                    }
                }
            }
        }

        self.drain_op_events();

        let pids: Vec<String> = self.rxs.keys().cloned().collect();
        for pid in pids {
            let events: Vec<Event> = match self.rxs.get(&pid) {
                Some(rx) => std::iter::from_fn(|| rx.try_recv().ok()).collect(),
                None => Vec::new(),
            };
            for ev in events {
                self.handle_event(&pid, ev);
            }
        }

        let pids: Vec<String> = self.instances.keys().cloned().collect();
        for pid in pids {
            let mut exited = None;
            if let Some(inst) = self.instances.get_mut(&pid) {
                if let Some(child) = &mut inst.child {
                    match child.try_wait() {
                        Ok(Some(status)) => exited = Some(status.code()),
                        Ok(None) => {
                            if inst.state == RunState::Stopping
                                && inst
                                    .stop_deadline
                                    .map(|d| Instant::now() > d)
                                    .unwrap_or(false)
                            {
                                let _ = child.kill();
                            }
                        }
                        Err(_) => {}
                    }
                }
            }
            if let Some(code) = exited {
                self.on_child_exit(&pid, code);
            }
        }

        if let Some(t) = self.dirty {
            if t.elapsed() > Duration::from_millis(700) {
                let _ = config::save(&self.cfg);
                self.dirty = None;
            }
        }

        let mut acts: Vec<Act> = Vec::new();
        if !self.exit_requested {
            self.ui_sidebar(ctx, &mut acts);

            let pid = self.cfg.selected_id();
            let p = self.cfg.selected().cloned();
            let state = self.inst(&pid).map(|i| i.state).unwrap_or(RunState::Idle);
            let pal = theme::palette(self.dark);

            egui::TopBottomPanel::top("header")
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .inner_margin(egui::Margin::symmetric(18, 12)),
                )
                .show(ctx, |ui| {
                    if let Some(profile) = &p {
                        self.ui_header(ui, &pid, profile, state, &mut acts);
                    }
                });

            if self.logs_open {
                egui::TopBottomPanel::bottom("logs")
                    .resizable(true)
                    .default_height(240.0)
                    .min_height(120.0)
                    .frame(
                        egui::Frame::new()
                            .fill(pal.panel)
                            .inner_margin(egui::Margin::symmetric(14, 8)),
                    )
                    .show(ctx, |ui| self.ui_logs(ui, &mut acts));
            }

            egui::CentralPanel::default()
                .frame(
                    egui::Frame::new()
                        .fill(pal.bg)
                        .inner_margin(egui::Margin::symmetric(18, 6)),
                )
                .show(ctx, |ui| {
                    let Some(mut p) = p.clone() else { return };
                    let url = self.url_for(&pid);
                    let locked = state.running();
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if self.settings_view {
                                self.ui_settings(ui, &mut acts);
                            } else {
                                ui.horizontal(|ui| {
                                    ui.small("模式");
                                    for (m, label) in [
                                        ("quick", "快速隧道"),
                                        ("token", "Token 命名隧道"),
                                        ("local", "本地托管隧道"),
                                    ] {
                                        if ui
                                            .add_enabled(
                                                !locked,
                                                egui::Button::new(label).selected(p.mode == m),
                                            )
                                            .clicked()
                                            && p.mode != m
                                        {
                                            p.mode = m.into();
                                            self.touch();
                                        }
                                    }
                                    if locked {
                                        ui.colored_label(
                                            theme::muted_color(ui.ctx()),
                                            "运行中，停止后可切换模式",
                                        );
                                    }
                                });
                                ui.add_space(8.0);
                                match p.mode.as_str() {
                                    "token" => {
                                        self.ui_page_token(ui, &mut p, locked, url, &mut acts)
                                    }
                                    "local" => {
                                        self.ui_page_local(ui, &mut p, locked, url, &mut acts)
                                    }
                                    _ => self.ui_page_quick(ui, &mut p, locked, url, &mut acts),
                                }
                                ui.add_space(10.0);
                                self.ui_advanced(ui, &mut p, locked);
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(
                                            egui::RichText::new("保存配置")
                                                .color(theme::palette(self.dark).text),
                                        )
                                        .clicked()
                                    {
                                        acts.push(Act::SaveConfig);
                                    }
                                    let can_delete = self.cfg.profiles.len() > 1;
                                    let del = ui.add_enabled(
                                        can_delete,
                                        egui::Button::new(
                                            egui::RichText::new("删除此配置")
                                                .color(theme::danger(self.dark)),
                                        )
                                        .small(),
                                    );
                                    if del.clicked() {
                                        self.ask_delete_profile(&p.id);
                                    }
                                    if !can_delete {
                                        del.on_hover_text("至少保留一个配置");
                                    }
                                    ui.small(format!("配置 ID：{}", p.id));
                                });
                            }
                            ui.add_space(12.0);
                        });
                    let changed = self
                        .cfg
                        .profile(&pid)
                        .map(|old| *old != p)
                        .unwrap_or(false);
                    if changed {
                        if let Some(slot) = self.cfg.profile_mut(&pid) {
                            *slot = p;
                            self.touch();
                        }
                    }
                });
        }

        for a in acts {
            self.handle(a, ctx);
        }

        self.ui_confirm(ctx);

        if let Some((msg, at)) = self.toast.clone() {
            if at.elapsed() > Duration::from_secs(2) {
                self.toast = None;
            } else {
                let pal = theme::palette(self.dark);
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(pal.panel)
                            .stroke(egui::Stroke::new(1.0_f32, pal.border))
                            .corner_radius(egui::CornerRadius::same(8))
                            .inner_margin(egui::Margin::symmetric(14, 8))
                            .show(ui, |ui| {
                                ui.colored_label(pal.text, &msg);
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }

        if self.any_running() {
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            ctx.request_repaint_after(Duration::from_millis(800));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::palette(self.dark).bg.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown_all();
        self.save_now();
    }
}

fn stat(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.small(label);
        ui.label(egui::RichText::new(value).size(18.0).strong());
    });
}

fn sparkline(ui: &mut egui::Ui, data: &VecDeque<u64>, dark: bool) {
    let pal = theme::palette(dark);
    let desired = egui::vec2(ui.available_width(), 46.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(6), pal.input);
    let max = data.iter().copied().max().unwrap_or(1).max(1) as f32;
    let n = data.len().max(2);
    let pts: Vec<egui::Pos2> = data
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + rect.width() * (i as f32 / (n - 1) as f32);
            let y = rect.bottom() - 6.0 - (rect.height() - 12.0) * (*v as f32 / max);
            egui::pos2(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(
        pts,
        egui::Stroke::new(2.0_f32, theme::ACCENT),
    ));
}

fn short_time(rfc3339: &str) -> String {
    rfc3339
        .split('T')
        .nth(1)
        .unwrap_or(rfc3339)
        .trim_end_matches('Z')
        .to_string()
}

fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn host_of(url: &str) -> String {
    url.trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/')
        .to_string()
}

fn now_tag() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    d.to_string()
}

fn open_log_file() -> Option<std::fs::File> {
    config::ensure_dirs();
    let path = config::log_dir().join(format!("panel-{}.log", now_tag()));
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()
}

fn extract_url(line: &str) -> Option<String> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"https://[^\s]+").unwrap());
    re.find(line)
        .map(|m| m.as_str().trim_end_matches([')', ',']).to_string())
}

fn quick_config_conflict() -> bool {
    #[cfg(windows)]
    {
        cloudflared::cert_path()
            .parent()
            .map(|d| d.join("config.yaml").exists() || d.join("config.yml").exists())
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn send_ctrl_break(pid: u32) {
    use windows_sys::Win32::System::Console::*;
    use windows_sys::Win32::System::Threading::Sleep;

    unsafe extern "system" fn ignore_handler(_: u32) -> i32 {
        1
    }

    unsafe {
        FreeConsole();
        if AttachConsole(pid) != 0 {
            SetConsoleCtrlHandler(Some(ignore_handler), 1);
            GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, 0);
            Sleep(150);
            SetConsoleCtrlHandler(Some(ignore_handler), 0);
            FreeConsole();
        }
    }
}

pub fn run() -> eframe::Result {
    let mut cfg = config::load();
    config::ensure_dirs();
    config::logs_prune();
    if !config::config_path().exists() {
        let _ = config::save(&cfg);
    }
    let saved = cfg.cloudflared_path.clone();
    let cf = Cloudflared::detect_with(&saved);
    let mut cf_notice = None;
    if Cloudflared::fell_back(&saved) {
        cf_notice = Some(format!(
            "上次保存的 cloudflared 路径已失效，已回退到：{}",
            if cf.path.is_empty() {
                "（未找到）"
            } else {
                cf.path.as_str()
            }
        ));
        cfg.cloudflared_path = config::store_path(&cf.path);
    }
    if cfg.cloudflared_path.is_empty() && cf.is_ready() {
        cfg.cloudflared_path = config::store_path(&cf.path);
    }
    let window = cfg.ui.window;
    let start_hidden = std::env::args().any(|a| a == "--minimized");

    let (tray_tx, tray_rx) = channel();
    crate::tray::spawn(tray_tx);

    let mut vb = egui::ViewportBuilder::default()
        .with_inner_size([1000.0, 780.0])
        .with_min_inner_size([900.0, 580.0])
        .with_title(APP_TITLE);
    if let Some([x, y, w, h]) = window {
        vb = vb
            .with_position([x, y])
            .with_inner_size([w.max(900.0), h.max(580.0)]);
    }
    if start_hidden {
        vb = vb.with_visible(false);
    }

    eframe::run_native(
        "cloudflared-panel",
        eframe::NativeOptions {
            viewport: vb,
            ..Default::default()
        },
        Box::new(move |cc| {
            crate::fonts::install(&cc.egui_ctx);
            Ok(Box::new(PanelApp::new(
                cc, cfg, cf, cf_notice, tray_rx, start_hidden,
            )))
        }),
    )
}
