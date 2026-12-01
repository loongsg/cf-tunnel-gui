//! egui 界面 + cloudflared 多实例管理。

use crate::cloudflared::{self, Cloudflared};
use crate::config::{self, Config, IngressRow, Profile};
use crate::core::{self, LogLine, Metrics, ReadyInfo, TunnelInfo};
use crate::i18n;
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
    fn label_key(self) -> &'static str {
        match self {
            RunState::Idle => "run.idle",
            RunState::Starting => "run.starting",
            RunState::Running => "run.running",
            RunState::Stopping => "run.stopping",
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
    Deleted(Result<String, String>),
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
    RouteAll,
    DeleteTunnel(String),
    SaveLocal,
    ValidateLocal,
    Download,
    ServiceInstall,
    ServiceInstallLocal,
    ServiceSyncLocal,
    ServiceUninstall,
    ServiceRestart,
    /// 读取 sc qc cloudflared 原文用于排查服务启动失败。
    ServiceDiag,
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
    ReloginBackup,
    ClearLogs,
    UninstallService,
    InstallLocalService,
    Exit,
}

#[derive(Clone)]
struct ConfirmDialog {
    title_key: &'static str,
    title_args: Vec<(String, String)>,
    message_key: &'static str,
    message_args: Vec<(String, String)>,
    /// 有计数时走单复数语言包。
    message_n: Option<i64>,
    confirm_key: &'static str,
    action: ConfirmAction,
}

impl ConfirmDialog {
    fn title(&self) -> String {
        i18n::tfv(self.title_key, &self.title_args)
    }
    fn message(&self) -> String {
        let text = match self.message_n {
            Some(n) => i18n::tn(self.message_key, n),
            None => i18n::t(self.message_key),
        };
        let args: Vec<(&str, &str)> = self
            .message_args
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        interpolate_text(text, &args)
    }
    fn confirm_label(&self) -> String {
        i18n::t(self.confirm_key)
    }
}

fn interpolate_text(mut text: String, args: &[(&str, &str)]) -> String {
    for (k, v) in args {
        text = text.replace(&format!("{{{k}}}"), v);
    }
    text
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
    /// 托盘唤回后的关闭保护窗口：这段时间内收到的 `close_requested` 视为残留请求。
    restore_guard_until: Option<Instant>,
    /// 窗口当前是否处于“最小化到托盘”的隐藏状态。
    hidden: bool,

    service_state: cloudflared::ServiceStatus,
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
        crate::tray::set_ctx(&cc.egui_ctx);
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
            log_filter: "all".into(),
            log_profile: "all".into(),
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
            restore_guard_until: None,
            hidden: false,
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

    /// 把主窗口从托盘/隐藏状态拉回前台。
    ///
    /// 先让 Win32 直接把窗口显示出来（不依赖 eframe 是否跑帧），
    /// 再补一次 Viewport 指令同步窗口状态，并开启一个 250ms 的关闭保护窗口，
    /// 用来吞掉显示瞬间可能残留的关闭请求。
    fn restore_window(&mut self, ctx: &egui::Context) {
        crate::winutil::show_main_window();
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        // 隐藏期间系统可能已积压了一次关闭请求，这里先主动取消。
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if self.hidden {
            self.hidden = false;
        }
        self.restore_guard_until = Some(Instant::now() + Duration::from_millis(250));
        ctx.request_repaint();
    }

    /// 关闭保护是否仍在时间窗内；过期即恢复，不需要等帧。
    fn restore_guard_active(&mut self) -> bool {
        match self.restore_guard_until {
            Some(t) if Instant::now() < t => true,
            Some(_) => {
                self.restore_guard_until = None;
                false
            }
            None => false,
        }
    }

    fn save_now(&mut self) {
        if let Err(e) = config::save(&self.cfg) {
            self.set_error(e);
        }
        self.dirty = None;
    }

    fn cf_path(&mut self) -> Option<String> {
        if self.cf.is_ready() {
            // 服务 ImagePath 必须是绝对路径，这里统一归一化后再交给服务安装/提权流程。
            match config::resolve_path(self.cf.path.trim()) {
                Some(abs) => Some(abs),
                None => {
                    self.set_error(i18n::t("error.cf_not_found_settings"));
                    None
                }
            }
        } else {
            self.set_error(i18n::t("error.cf_not_found_settings"));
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
            self.set_error(i18n::t("error.profile_not_found"));
            return;
        };
        if !self.cf.is_ready() {
            self.set_error(i18n::t("error.cf_not_found"));
            return;
        }
        if p.mode == "quick"
            && !p.quick.allowed_mail.trim().is_empty()
            && !core::supports_allowed_mail(self.cf.version)
        {
            self.set_error(i18n::t("error.mail_version"));
            return;
        }
        if p.mode == "quick" && quick_config_conflict() {
            self.set_error(i18n::t("error.quick_conflict"));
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
                            self.set_error(i18n::tf("error.duplicate_named", &[("name", &q.name)]));
                            return;
                        }
                    }
                }
            }
        }

        let local_cfg_path = if p.mode == "local" {
            if let Err(e) = cloudflared::validate_local_profile(&p) {
                self.set_error(e);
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
        let envs = match cloudflared::run_env_vars(&p) {
            Ok(v) => v,
            Err(e) => {
                self.set_error(e);
                return;
            }
        };

        let mut cmd = Command::new(self.cf.path.trim());
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &envs {
            cmd.env(k, v);
        }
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
                self.set_error(i18n::tf("error.spawn", &[("error", &e.to_string())]));
                return;
            }
        };
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if stdout.is_none() && stderr.is_none() {
            let _ = child.kill();
            self.set_error(i18n::t("error.no_output"));
            return;
        }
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

        if let Some(reader) = stdout {
            spawn_output_reader(reader, tx.clone());
        }
        if let Some(reader) = stderr {
            spawn_output_reader(reader, tx.clone());
        }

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
            let recent: Vec<String> = self
                .log_entries
                .iter()
                .rev()
                .filter(|e| e.pid == id)
                .take(12)
                .map(|e| format!("[{}] {}", e.log.level, e.log.message))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let raw_detail = if recent.is_empty() {
                i18n::t("error.exit_detail")
            } else {
                recent.join("\n")
            };
            let detail = diagnostic_hint(&raw_detail);
            let name = self
                .cfg
                .profile(id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| id.into());
            self.set_error(i18n::tf(
                "error.runtime_exit",
                &[
                    ("name", &name),
                    (
                        "code",
                        &code
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| i18n::t("error.runtime_unknown_code")),
                    ),
                    ("detail", &detail),
                ],
            ));
            self.logs_open = true;
            self.log_profile = id.to_string();
            self.log_filter = "all".into();
            self.log_search.clear();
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

    fn drain_op_events(&mut self, ctx: &egui::Context) {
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
                    self.notify(i18n::t("toast.login_url"));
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
                    self.notify(i18n::tn("toast.tunnels_count", n as i64));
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
                    self.notify(i18n::tf(
                        "toast.created_tunnel",
                        &[("name", &name), ("id", &id)],
                    ));
                    self.op_list();
                    self.touch();
                }
                OpEvent::Created(Err(e)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    self.set_error(e);
                }
                OpEvent::Deleted(Ok(name)) => {
                    self.op_busy = self.op_busy.saturating_sub(1);
                    for p in self.cfg.profiles.iter_mut() {
                        if p.local.tunnel_name == name {
                            p.local.tunnel_name.clear();
                            p.local.tunnel_id.clear();
                        }
                    }
                    self.notify(i18n::tf("toast.tunnel_deleted", &[("name", &name)]));
                    self.op_list();
                    self.touch();
                }
                OpEvent::Deleted(Err(e)) => {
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
                    // 失败的安装/重启同样会改变服务状态（例如装出来了但没起来），
                    // 不能只在成功分支刷新，否则卡片会一直停在旧状态。
                    self.service_state = cloudflared::service_status();
                    ctx.request_repaint();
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
        let backup = match cloudflared::backup_existing_cert() {
            Ok(backup) => backup,
            Err(e) => {
                self.set_error(e);
                return;
            }
        };
        let tx = self.op_tx.clone();
        let tx_lines = tx.clone();
        self.spawn_op(move || {
            let (ltx, lrx) = channel::<String>();
            let child = cloudflared::spawn_streaming(&exe, &cloudflared::login_args(), ltx);
            let mut child = match child {
                Ok(c) => c,
                Err(e) => {
                    if let Some(backup) = &backup {
                        let _ = cloudflared::restore_cert(backup);
                    }
                    let _ = tx.send(OpEvent::LoginDone(Err(e)));
                    return;
                }
            };
            let cert = cloudflared::cert_path();
            let deadline = Instant::now() + Duration::from_secs(300);
            let mut recent: VecDeque<String> = VecDeque::new();
            let finish = |status: Option<std::process::ExitStatus>, recent: &VecDeque<String>| {
                if cert.is_file() {
                    let _ = tx.send(OpEvent::LoginDone(Ok(i18n::t("toast.login_complete"))));
                    return;
                }
                if let Some(backup) = &backup {
                    let _ = cloudflared::restore_cert(backup);
                }
                let code = status.map(|s| format!("{:?}", s.code())).unwrap_or_else(|| i18n::t("error.runtime_unknown_code"));
                let tail = recent.iter().cloned().collect::<Vec<_>>().join("\n");
                let backup_text = backup
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let msg = if core::is_existing_cert_error(&tail) {
                    i18n::tf(
                        "error.cert_existing",
                        &[
                            ("code", &code),
                            ("output", &tail),
                            ("backup", &backup_text),
                        ],
                    )
                } else {
                    i18n::tf(
                        "error.login_incomplete_detail",
                        &[("code", &code), ("output", &tail)],
                    )
                };
                let _ = tx.send(OpEvent::LoginDone(Err(msg)));
            };
            loop {
                match lrx.recv_timeout(Duration::from_millis(400)) {
                    Ok(line) => {
                        let line = config::redact(&line);
                        if line.contains("https://") {
                            if let Some(url) = extract_url(&line) {
                                let _ = tx_lines.send(OpEvent::LoginUrl(url));
                            }
                        }
                        recent.push_back(line);
                        while recent.len() > 12 {
                            recent.pop_front();
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if let Ok(Some(status)) = child.try_wait() {
                            finish(Some(status), &recent);
                            return;
                        }
                        if Instant::now() > deadline {
                            let _ = child.kill();
                            if !cert.is_file() {
                                if let Some(backup) = &backup {
                                    let _ = cloudflared::restore_cert(backup);
                                }
                            }
                            let _ =
                                tx.send(OpEvent::LoginDone(Err(i18n::t("error.login_timeout"))));
                            return;
                        }
                    }
                    Err(_) => match child.try_wait() {
                        Ok(Some(status)) => {
                            finish(Some(status), &recent);
                            return;
                        }
                        Ok(None) => {
                            if !cert.is_file() {
                                if let Some(backup) = &backup {
                                    let _ = cloudflared::restore_cert(backup);
                                }
                            }
                            let msg = i18n::tf(
                                "error.login_incomplete_detail",
                                &[
                                    ("code", &i18n::t("error.runtime_unknown_code")),
                                    ("output", &recent.iter().cloned().collect::<Vec<_>>().join("\n")),
                                ],
                            );
                            let _ = tx.send(OpEvent::LoginDone(Err(msg)));
                            return;
                        }
                        Err(e) => {
                            if let Some(backup) = &backup {
                                let _ = cloudflared::restore_cert(backup);
                            }
                            let msg = i18n::tf("error.spawn_cloudflared", &[("error", &e.to_string())]);
                            let _ = tx.send(OpEvent::LoginDone(Err(msg)));
                            return;
                        }
                    },
                }
            }
        });
    }

    fn op_list(&mut self) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::list_args(), &[]).and_then(
                |text| {
                    let list = core::parse_tunnel_list(&text);
                    if list.is_empty() {
                        Err(i18n::tf(
                            "error.list_empty_output",
                            &[("output", &diagnostic_tail(&text))],
                        ))
                    } else {
                        Ok(list)
                    }
                },
            );
            let _ = tx.send(OpEvent::Tunnels(r));
        });
    }

    fn op_create(&mut self, name: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::create_args(&name), &[]).and_then(
                |t| {
                    core::parse_create_output(&t)
                        .map(|id| (name.clone(), id))
                        .ok_or_else(|| i18n::t("error.parse_tunnel_id"))
                },
            );
            let _ = tx.send(OpEvent::Created(r));
        });
    }

    fn op_route(&mut self, name: String, host: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::route_args(&name, &host), &[])
                .map(|_| i18n::tf("toast.route_added", &[("host", &host), ("name", &name)]))
                .map_err(|e| {
                    if core::is_dns_record_conflict(&e) {
                        i18n::tf("error.dns_conflict", &[("host", &host)])
                    } else {
                        e
                    }
                });
            let _ = tx.send(OpEvent::Msg(r));
        });
    }

    fn op_route_all(&mut self) {
        let Some(exe) = self.cf_path() else { return };
        let Some(profile) = self.cfg.selected().cloned() else { return };
        let rows: Vec<(String, String)> = profile
            .local
            .ingress
            .iter()
            .filter(|r| !r.hostname.trim().is_empty() && !r.service.trim().is_empty())
            .map(|r| (profile.local.tunnel_name.trim().to_string(), r.hostname.trim().to_string()))
            .collect();
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            if rows.is_empty() {
                let _ = tx.send(OpEvent::Msg(Err(i18n::t("error.ingress_empty"))));
                return;
            }
            let mut succeeded = 0usize;
            for (name, host) in rows {
                match cloudflared::run_capture(&exe, &cloudflared::route_args(&name, &host), &[]) {
                    Ok(_) => succeeded += 1,
                    Err(e) => {
                        let msg = if core::is_dns_record_conflict(&e) {
                            i18n::tf("error.dns_conflict", &[("host", &host)])
                        } else {
                            e
                        };
                        let _ = tx.send(OpEvent::Msg(Err(msg)));
                        return;
                    }
                }
            }
            let _ = tx.send(OpEvent::Msg(Ok(i18n::tf(
                "toast.route_all_added",
                &[("n", &succeeded.to_string())],
            ))));
        });
    }

    fn op_delete(&mut self, name: String) {
        let Some(exe) = self.cf_path() else { return };
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::run_capture(&exe, &cloudflared::delete_args(&name), &[])
                .map(|_| name.clone());
            let _ = tx.send(OpEvent::Deleted(r));
        });
    }

    fn op_save_local(&mut self, p: &Profile) {
        let Some(exe) = self.cf_path() else { return };
        if let Err(e) = cloudflared::validate_local_profile(p) {
            self.set_error(e);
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
                .map(|_| {
                    i18n::tf(
                        "toast.local_saved",
                        &[("path", &path.display().to_string())],
                    )
                });
            let _ = tx.send(OpEvent::Msg(r));
        });
    }

    fn op_validate_local(&mut self, p: &Profile) {
        let Some(exe) = self.cf_path() else { return };
        if let Err(e) = cloudflared::validate_local_profile(p) {
            self.set_error(e);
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
                .map(|_| i18n::t("toast.local_validated"));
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
                    let msg = i18n::tf(
                        "toast.downloaded",
                        &[
                            ("version", &info.version),
                            ("path", &dest.display().to_string()),
                        ],
                    );
                    let _ = tx.send(OpEvent::DownloadDone(Ok(msg)));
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
            self.set_error(i18n::tf("error.service_no_token", &[("name", &pname)]));
            return;
        }
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = crate::winutil::elevate_service(install, &exe, &token);
            let _ = tx.send(OpEvent::Service(r));
        });
    }

    fn op_service_restart(&mut self) {
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = cloudflared::service_restart()
                .map(|_| i18n::t("toast.service_restarted"));
            let _ = tx.send(OpEvent::Service(r));
        });
    }

    /// 本地托管隧道安装/同步 Windows 服务：仅传递路径与配置，不涉及令牌。
    fn op_service_local(&mut self, sync_only: bool) {
        let Some(exe) = self.cf_path() else { return };
        let Some(p) = self.cfg.selected().cloned() else { return };
        let dir = crate::winutil::local_service_dir();
        let cert = cloudflared::cert_path();
        if !cert.is_file() {
            self.set_error(i18n::tf(
                "error.local_service_cert",
                &[("path", &dir.to_string_lossy())],
            ));
            return;
        }
        let tunnel_id = p.local.tunnel_id.trim().to_string();
        if tunnel_id.is_empty() {
            self.set_error(i18n::t("error.local_service_tunnel"));
            return;
        }
        let creds = cloudflared::resolve_credentials_path(&tunnel_id)
            .unwrap_or_else(|| cloudflared::credentials_path(&tunnel_id));
        if !creds.is_file() {
            self.set_error(i18n::tf(
                "error.local_service_creds",
                &[("path", &dir.to_string_lossy())],
            ));
            return;
        }
        let tx = self.op_tx.clone();
        self.spawn_op(move || {
            let r = crate::winutil::elevate_local_service(sync_only, &exe, &p, &cert, &creds);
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
                let name = i18n::tf("profile.default_new_name", &[("n", &n.to_string())]);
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
                    self.notify(i18n::t("toast.at_least_one"));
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
            Act::RouteAll => self.op_route_all(),
            Act::DeleteTunnel(n) => self.op_delete(n),
            Act::SaveLocal => {
                if let Some(p) = self.cfg.selected().cloned() {
                    self.op_save_local(&p);
                }
            }
            Act::ValidateLocal => {
                if let Some(p) = self.cfg.selected().cloned() {
                    self.op_validate_local(&p);
                }
            }
            Act::Download => self.op_download(),
            Act::ServiceInstall => self.op_service(true),
            Act::ServiceInstallLocal => self.op_service_local(false),
            Act::ServiceSyncLocal => self.op_service_local(true),
            Act::ServiceUninstall => self.op_service(false),
            Act::ServiceRestart => self.op_service_restart(),
            Act::ServiceDiag => {
                let text = cloudflared::service_config_text();
                self.set_error(text);
            }
            Act::RefreshService => {
                self.service_state = cloudflared::service_status();
                self.notify(i18n::t("toast.service_refreshed"));
            }
            Act::BrowseExe => {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter(i18n::t("filter.executable"), &["exe"])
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
                    i18n::tf("toast.cf_detected", &[("version", &self.cf.version_text())])
                } else {
                    i18n::t("error.cf_not_found_short")
                });
                self.touch();
            }
            Act::Copy(s) => {
                ctx.copy_text(s);
                self.notify(i18n::t("toast.copied"));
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
                    Ok(_) => self.notify(i18n::tf(
                        "toast.log_exported",
                        &[("path", &path.display().to_string())],
                    )),
                    Err(e) => {
                        self.set_error(i18n::tf("error.export", &[("error", &e.to_string())]))
                    }
                }
            }
            Act::ClearLogs => {
                self.log_entries.clear();
                self.notify(i18n::t("toast.logs_cleared"));
            }
            Act::OpenConfigDir => config::open_folder(&config::config_dir()),
            Act::ToggleStorage => {
                if self.running_count() > 0 {
                    self.set_error(i18n::t("error.stop_before_storage"));
                    return;
                }
                let to_portable = !config::portable_mode();
                match config::set_storage_portable(to_portable) {
                    Ok(_) => self.notify(if to_portable {
                        i18n::t("toast.storage_portable")
                    } else {
                        i18n::t("toast.storage_appdata")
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
                    Ok(_) => self.notify(i18n::tf(
                        "toast.export_config",
                        &[("path", &path.display().to_string())],
                    )),
                    Err(e) => {
                        self.set_error(i18n::tf("error.export", &[("error", &e.to_string())]))
                    }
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
                self.notify(i18n::t("toast.token_saved"));
            }
            Act::SaveConfig => self.save_now(),
            Act::Quit => self.quit(ctx),
        }
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.exit_requested = true;
        self.restore_guard_until = None;
        self.shutdown_all();
        self.save_now();
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn ask_delete_profile(&mut self, id: &str) {
        if self.cfg.profiles.len() <= 1 {
            self.notify(i18n::t("toast.at_least_one"));
            return;
        }
        let Some(p) = self.cfg.profile(id) else {
            return;
        };
        let name = p.name.clone();
        let running = self.running(id);
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.delete_profile.title",
            title_args: vec![("name".into(), name)],
            message_key: if running {
                "confirm.delete_profile.message_running"
            } else {
                "confirm.delete_profile.message_idle"
            },
            message_args: Vec::new(),
            message_n: None,
            confirm_key: "confirm.delete_profile.confirm",
            action: ConfirmAction::DeleteProfile(id.to_string()),
        });
    }

    fn ask_delete_ingress(&mut self, id: &str, index: usize, host: &str) {
        let host = if host.trim().is_empty() {
            i18n::t("confirm.delete_ingress.empty_host")
        } else {
            host.to_string()
        };
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.delete_ingress.title",
            title_args: Vec::new(),
            message_key: "confirm.delete_ingress.message",
            message_args: vec![("host".into(), host)],
            message_n: None,
            confirm_key: "confirm.delete_ingress.confirm",
            action: ConfirmAction::DeleteIngress(id.to_string(), index),
        });
    }

    fn ask_clear_logs(&mut self) {
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.clear_logs.title",
            title_args: Vec::new(),
            message_key: "confirm.clear_logs.message",
            message_args: Vec::new(),
            message_n: None,
            confirm_key: "confirm.clear_logs.confirm",
            action: ConfirmAction::ClearLogs,
        });
    }

    fn ask_uninstall_service(&mut self) {
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.uninstall_service.title",
            title_args: Vec::new(),
            message_key: "confirm.uninstall_service.message",
            message_args: Vec::new(),
            message_n: None,
            confirm_key: "confirm.uninstall_service.confirm",
            action: ConfirmAction::UninstallService,
        });
    }

    /// 安装本地托管隧道的服务前，先说清“会往系统目录写东西 + 要管理员权限”。
    fn ask_install_local_service(&mut self) {
        let path = crate::winutil::local_service_dir().to_string_lossy().to_string();
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.install_local_service.title",
            title_args: Vec::new(),
            message_key: "confirm.install_local_service.message",
            message_args: vec![("path".into(), path)],
            message_n: None,
            confirm_key: "confirm.install_local_service.confirm",
            action: ConfirmAction::InstallLocalService,
        });
    }

    fn ask_exit(&mut self) {
        let n = self.running_count() as i64;
        self.confirm = Some(ConfirmDialog {
            title_key: "confirm.exit.title",
            title_args: Vec::new(),
            message_key: "confirm.exit.message",
            message_args: Vec::new(),
            message_n: Some(n),
            confirm_key: "confirm.exit.confirm",
            action: ConfirmAction::Exit,
        });
    }

    fn run_confirmed(&mut self, action: ConfirmAction, ctx: &egui::Context) {
        match action {
            ConfirmAction::DeleteProfile(id) => self.handle(Act::DeleteProfile(id), ctx),
            ConfirmAction::DeleteIngress(id, i) => self.handle(Act::DeleteIngress(id, i), ctx),
            ConfirmAction::DeleteTunnel(name) => self.handle(Act::DeleteTunnel(name), ctx),
            ConfirmAction::ReloginBackup => self.handle(Act::Login, ctx),
            ConfirmAction::ClearLogs => self.handle(Act::ClearLogs, ctx),
            ConfirmAction::UninstallService => self.op_service(false),
            ConfirmAction::InstallLocalService => self.op_service_local(false),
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
        let Some(d) = self.confirm.clone() else {
            return;
        };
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
                ui.heading(d.title());
                ui.add_space(8.0);
                ui.add(egui::Label::new(d.message()).wrap());
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if ui.button(i18n::t("confirm.cancel")).clicked() {
                        self.confirm = None;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(d.confirm_label()).color(egui::Color32::WHITE),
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

    fn switch_language(&mut self, ctx: &egui::Context, choice: &str) {
        let resolved = i18n::set_language(choice);
        self.cfg.ui.language = if choice.eq_ignore_ascii_case("auto") {
            "auto".into()
        } else {
            resolved.into()
        };
        crate::fonts::install(ctx, resolved);
        crate::tray::set_tooltip(&i18n::t("tray.tooltip"));
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(i18n::window_title()));
        ctx.request_repaint();
        self.touch();
        self.save_now();
    }

    fn ui_language_switch(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let pal = theme::palette(self.dark);
        let code = i18n::current();
        let label = if code == "zh-CN" {
            i18n::t("language.code_zh")
        } else {
            i18n::t("language.code_en")
        };
        let main_w = if code == "zh-CN" { 62.0 } else { 52.0 };
        let arrow_w = 16.0;
        let total_w = main_w + arrow_w;

        // 强制 LTR：侧栏标题行本身是 RTL 布局，否则箭头会被排到按钮左侧。
        ui.allocate_ui_with_layout(
            egui::vec2(total_w, 22.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let bg_rect = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(total_w, 22.0));
                let hovered = ui.rect_contains_pointer(bg_rect);
                let bg = if hovered {
                    theme::ACCENT.gamma_multiply(if self.dark { 0.18 } else { 0.10 })
                } else {
                    pal.input
                };
                ui.painter().rect(
                    bg_rect,
                    egui::CornerRadius::same(5),
                    bg,
                    egui::Stroke::new(1.0_f32, pal.control_border),
                    egui::StrokeKind::Inside,
                );

                let (main, main_resp) =
                    ui.allocate_exact_size(egui::vec2(main_w, 22.0), egui::Sense::click());
                let color = if main_resp.hovered() || hovered {
                    theme::ACCENT
                } else {
                    pal.text
                };
                paint_globe(
                    ui.painter(),
                    egui::pos2(main.left() + 11.0, main.center().y),
                    7.0,
                    color,
                );
                ui.painter().text(
                    egui::pos2(main.left() + 22.0, main.center().y),
                    egui::Align2::LEFT_CENTER,
                    &label,
                    egui::FontId::proportional(12.0),
                    color,
                );

                // 分体按钮的分隔线。
                let split_x = main.right();
                ui.painter().line_segment(
                    [
                        egui::pos2(split_x, bg_rect.top() + 4.0),
                        egui::pos2(split_x, bg_rect.bottom() - 4.0),
                    ],
                    egui::Stroke::new(1.0_f32, pal.control_border),
                );

                let (arrow, arrow_resp) =
                    ui.allocate_exact_size(egui::vec2(arrow_w, 22.0), egui::Sense::click());
                let arrow_color = if arrow_resp.hovered() || hovered {
                    theme::ACCENT
                } else {
                    pal.muted
                };
                let c = arrow.center();
                let stroke = egui::Stroke::new(1.5_f32, arrow_color);
                ui.painter().line_segment(
                    [egui::pos2(c.x - 3.2, c.y - 1.3), egui::pos2(c.x, c.y + 1.6)],
                    stroke,
                );
                ui.painter().line_segment(
                    [egui::pos2(c.x, c.y + 1.6), egui::pos2(c.x + 3.2, c.y - 1.3)],
                    stroke,
                );

                let tip = i18n::t("language.switch_tooltip");
                if main_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&tip)
                    .clicked()
                {
                    let next = if code == "zh-CN" { "en-US" } else { "zh-CN" };
                    self.switch_language(ctx, next);
                }
                let _ = arrow_resp
                    .clone()
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(&tip);
                egui::Popup::menu(&arrow_resp).width(180.0).show(|ui| {
                    let current_pref = if self.cfg.ui.language == "auto" {
                        "auto"
                    } else {
                        i18n::current()
                    };
                    if ui
                        .selectable_label(current_pref == "auto", i18n::t("language.system"))
                        .clicked()
                    {
                        self.switch_language(ctx, "auto");
                        ui.close();
                    }
                    ui.separator();
                    for lang in i18n::LANGUAGES {
                        let selected = current_pref == lang.code;
                        let text = format!("{}  ·  {}", lang.native_name, lang.code);
                        if ui.selectable_label(selected, text).clicked() {
                            self.switch_language(ctx, lang.code);
                            ui.close();
                        }
                    }
                });
            },
        );
    }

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
                    let title_size = if i18n::current() == "en-US" {
                        18.0
                    } else {
                        20.0
                    };
                    ui.label(
                        egui::RichText::new(i18n::t("sidebar.title"))
                            .size(title_size)
                            .strong(),
                    );
                    ui.add_space(6.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.small(format!("v{}", env!("CARGO_PKG_VERSION")));
                        ui.add_space(2.0);
                        self.ui_language_switch(ui, ctx);
                    });
                });
                ui.small(i18n::t("app.subtitle"));
                if self.any_running() {
                    ui.add_space(4.0);
                    let n = self.running_count();
                    ui.colored_label(
                        theme::success(self.dark),
                        i18n::tn("sidebar.running_count", n as i64),
                    );
                }
                ui.add_space(10.0);

                ui.label(egui::RichText::new(i18n::t("sidebar.profiles")).strong());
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
                            i18n::t(prof.mode_short_key()),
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
                                            .hint_text(i18n::t("sidebar.profile_name_hint")),
                                    );
                                    resp.request_focus();
                                    ui.horizontal(|ui| {
                                        commit = ui
                                            .small_button(
                                                egui::RichText::new(i18n::t("sidebar.save"))
                                                    .color(theme::palette(self.dark).text),
                                            )
                                            .clicked()
                                            || resp.lost_focus()
                                            || ui.input(|i| i.key_pressed(egui::Key::Enter));
                                        cancel = ui
                                            .small_button(
                                                egui::RichText::new(i18n::t("sidebar.cancel"))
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
                                        self.set_error(i18n::t("error.empty_name"));
                                        self.renaming = Some((id, draft));
                                    } else if clash {
                                        self.set_error(i18n::t("error.duplicate_name"));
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
                            let en = i18n::current() == "en-US";
                            ui.horizontal(|ui| {
                                let width = ui.available_width();
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(width, 64.0),
                                    egui::Sense::click(),
                                );
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(7),
                                        theme::ACCENT.gamma_multiply(if self.dark {
                                            0.20
                                        } else {
                                            0.14
                                        }),
                                    );
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        egui::CornerRadius::same(7),
                                        pal.input,
                                    );
                                }

                                let rename_label = i18n::t("sidebar.rename");
                                let btn_w = if en { 64.0 } else { 46.0 };
                                let btn_rect = egui::Rect::from_min_size(
                                    egui::pos2(rect.right() - 12.0 - btn_w, rect.top() + 8.0),
                                    egui::vec2(btn_w, 22.0),
                                );
                                let dot_pos = egui::pos2(btn_rect.left() - 12.0, btn_rect.top() + 11.0);
                                let text_left = rect.min.x + 12.0;
                                let name_max = if en { 14 } else { 8 };
                                let host_max = if en { 20 } else { 16 };

                                let painter = ui.painter();
                                painter.text(
                                    egui::pos2(text_left, rect.top() + 7.0),
                                    egui::Align2::LEFT_TOP,
                                    elide(&name, name_max),
                                    egui::FontId::proportional(14.0),
                                    pal.text,
                                );
                                painter.text(
                                    egui::pos2(text_left, rect.top() + 27.0),
                                    egui::Align2::LEFT_TOP,
                                    format!("{} · {}", label, i18n::t(state.label_key())),
                                    egui::FontId::proportional(11.5),
                                    pal.muted,
                                );
                                if let Some(u) = &url {
                                    painter.text(
                                        egui::pos2(text_left, rect.top() + 45.0),
                                        egui::Align2::LEFT_TOP,
                                        elide(&host_of(u), host_max),
                                        egui::FontId::proportional(11.0),
                                        theme::accent_text(self.dark),
                                    );
                                }
                                painter.circle_filled(dot_pos, 4.0, state.color(self.dark));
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
                                let rename_resp = ui.put(
                                    btn_rect,
                                    egui::Button::new(
                                        egui::RichText::new(rename_label).size(11.5).color(pal.text),
                                    )
                                    .small()
                                    .fill(pal.input)
                                    .stroke(egui::Stroke::new(1.0_f32, pal.control_border)),
                                );
                                if rename_resp
                                    .on_hover_text(i18n::t("sidebar.rename_tooltip"))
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
                            egui::RichText::new(i18n::t("sidebar.new"))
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
                                egui::RichText::new(i18n::t("sidebar.stop_all"))
                                    .color(theme::danger(self.dark))
                                    .size(13.5),
                            )
                            .fill(
                                theme::danger(self.dark).gamma_multiply(if self.dark {
                                    0.18
                                } else {
                                    0.10
                                }),
                            ),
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
                                i18n::t("sidebar.logs_open")
                            } else {
                                i18n::t("sidebar.logs_close")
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
                                i18n::t("sidebar.back")
                            } else {
                                i18n::t("sidebar.settings")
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
            theme::pill(ui, &i18n::t(p.mode_label_key()), theme::ACCENT);
            ui.colored_label(state.color(self.dark), i18n::t(state.label_key()));
            if self.running_count() > 1 {
                ui.small(i18n::tf(
                    "header.total_running",
                    &[("n", &self.running_count().to_string())],
                ));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dark_btn = i18n::t(if self.dark {
                    "header.light"
                } else {
                    "header.dark"
                });
                if ui
                    .small_button(egui::RichText::new(dark_btn).color(pal.text))
                    .on_hover_text(i18n::t("header.theme_tooltip"))
                    .clicked()
                {
                    self.dark = !self.dark;
                    self.cfg.ui.theme = if self.dark {
                        "dark".into()
                    } else {
                        "light".into()
                    };
                    theme::apply(ui.ctx(), self.dark);
                    self.touch();
                }
                if state.running() {
                    if ui
                        .add(
                            egui::Button::new(i18n::t("header.stop"))
                                .fill(theme::danger(self.dark).gamma_multiply(0.15)),
                        )
                        .clicked()
                    {
                        acts.push(Act::Stop(pid.to_string()));
                    }
                } else if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new(i18n::t("header.start")).color(pal.on_accent),
                        )
                        .fill(theme::ACCENT),
                    )
                    .clicked()
                {
                    acts.push(Act::Start(pid.to_string()));
                }
            });
        });
        ui.add_space(2.0);
        ui.small(if self.cf.is_ready() {
            format!("cloudflared {}", self.cf.version_text())
        } else {
            i18n::t("header.not_found")
        });
        if let Some(u) = self.url_for(pid) {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.small(i18n::t("header.address"));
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
                        ui.colored_label(theme::danger(self.dark), i18n::t("header.error"));
                        ui.colored_label(theme::danger(self.dark), &err);
                        if ui.small_button(i18n::t("header.dismiss")).clicked() {
                            self.error_msg = None;
                        }
                    });
                });
        }
    }

    fn ui_cloudflared_card(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(i18n::t("cloudflared.card_title")).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let mut path = self.cf.path.clone();
                ui.add(
                    egui::TextEdit::singleline(&mut path)
                        .desired_width((ui.available_width() - 190.0).max(140.0))
                        .hint_text(i18n::t("cloudflared.path_hint")),
                );
                if path != self.cf.path {
                    self.cf.path = path;
                    self.cf.refresh_version();
                    self.cfg.cloudflared_path = config::store_path(&self.cf.path);
                    self.cf_notice = None;
                    self.touch();
                }
                if ui.button(i18n::t("cloudflared.choose")).clicked() {
                    acts.push(Act::BrowseExe);
                }
                if ui.button(i18n::t("cloudflared.detect")).clicked() {
                    acts.push(Act::DetectExe);
                }
            });
            ui.horizontal(|ui| {
                if self.cf.is_ready() {
                    ui.colored_label(theme::success(self.dark), i18n::t("cloudflared.ready"));
                } else {
                    ui.colored_label(
                        theme::danger(self.dark),
                        i18n::t("cloudflared.not_detected"),
                    );
                }
                ui.small(if self.cf.is_ready() {
                    i18n::tf(
                        "cloudflared.version",
                        &[("version", &self.cf.version_text())],
                    )
                } else {
                    i18n::t("cloudflared.not_found_long")
                });
            });
            if let Some(n) = self.cf_notice.clone() {
                ui.colored_label(theme::warn(self.dark), n);
            }
            if let Some((w, total)) = self.download {
                let frac = total
                    .map(|t| (w as f32 / t.max(1) as f32).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                ui.add(egui::ProgressBar::new(frac).show_percentage());
            } else if !self.cf.is_ready() {
                ui.horizontal(|ui| {
                    if ui.button(i18n::t("cloudflared.download")).clicked() {
                        acts.push(Act::Download);
                    }
                    ui.hyperlink_to("GitHub Releases", cloudflared::DOWNLOAD_URL);
                });
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t("cloudflared.download_hint")).small(),
                    )
                    .wrap(),
                );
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
                ui.label(egui::RichText::new(i18n::t("url.title")).strong());
                if let Some(u) = url.clone() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(i18n::t("url.copy")).clicked() {
                            acts.push(Act::Copy(u.clone()));
                        }
                        if ui.small_button(i18n::t("url.open")).clicked() {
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
            ui.label(egui::RichText::new(i18n::t("quick.title")).strong());
            ui.add_space(4.0);
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.label(i18n::t("quick.address"));
                    ui.add(
                        egui::TextEdit::singleline(&mut p.quick.target)
                            .desired_width(f32::INFINITY)
                            .hint_text(i18n::t("quick.address_hint")),
                    );
                });
                ui.small(i18n::t("quick.address_help"));
                ui.add_space(8.0);
                ui.label(i18n::t("quick.mail"));
                ui.add(
                    egui::TextEdit::singleline(&mut p.quick.allowed_mail)
                        .desired_width(f32::INFINITY)
                        .hint_text(i18n::t("quick.mail_hint")),
                );
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), i18n::t("quick.locked"));
            }
            if !self.cf.raw_version.is_empty() && !core::supports_allowed_mail(self.cf.version) {
                ui.colored_label(theme::warn(self.dark), i18n::t("quick.old_version"));
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(ui, url, acts, &i18n::t("quick.placeholder"));

        ui.add_space(10.0);
        self.ui_stats(ui, &p.id);

        ui.add_space(10.0);
        egui::Frame::new()
            .fill(theme::warn(self.dark).gamma_multiply(if self.dark { 0.12 } else { 0.10 }))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.colored_label(theme::warn(self.dark), i18n::t("quick.boundary_title"));
                ui.label(
                    egui::RichText::new(i18n::t("quick.boundary_body"))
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
            ui.label(egui::RichText::new(i18n::t("token.title")).strong());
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
                        .hint_text(i18n::t("token.hint")),
                );
                if shown != self.token_input {
                    self.token_input = shown;
                }
                ui.horizontal(|ui| {
                    if ui.button(i18n::t("token.save")).clicked() {
                        acts.push(Act::SaveToken);
                    }
                    ui.small(if p.token_enc.is_empty() {
                        i18n::t("token.empty")
                    } else {
                        i18n::t("token.saved")
                    });
                });
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), i18n::t("token.locked"));
            }
            ui.add_space(6.0);
            ui.small(i18n::t("token.help"));
            if ui.link(i18n::t("token.console")).clicked() {
                acts.push(Act::OpenUrl("https://one.dash.cloudflare.com/".into()));
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(ui, url, acts, &i18n::t("token.url_placeholder"));

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("service.title")).strong());
                // 诊断按钮放在标题旁，避免英文长按钮在窄窗口里把右侧「刷新」挤出边界。
                if ui
                    .small_button("?")
                    .on_hover_text(format!(
                        "{} — {}",
                        i18n::t("service.diagnostics"),
                        i18n::t("service.diagnostics_tip")
                    ))
                    .clicked()
                {
                    acts.push(Act::ServiceDiag);
                }
                // 与诊断按钮一样靠左排：右对齐在宽表格把内容撑出视口时会被裁掉。
                if ui.small_button(i18n::t("service.refresh")).clicked() {
                    acts.push(Act::RefreshService);
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.small(i18n::t("service.status"));
                let color = if self.service_state.is_running() {
                    theme::success(self.dark)
                } else if self.service_state.is_not_installed() {
                    theme::muted_color(ui.ctx())
                } else {
                    theme::warn(self.dark)
                };
                let service_label = self.service_state.label();
                ui.colored_label(color, &service_label);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let is_local = p.mode == "local";
                if ui.button(i18n::t("service.install")).clicked() {
                    if is_local {
                        self.ask_install_local_service();
                    } else {
                        acts.push(Act::ServiceInstall);
                    }
                }
                if ui.button(i18n::t("service.uninstall")).clicked() {
                    self.ask_uninstall_service();
                }
                if ui.button(i18n::t("service.restart")).clicked() {
                    acts.push(Act::ServiceRestart);
                }
                if is_local && !self.service_state.is_not_installed() {
                    if ui.button(i18n::t("service.sync_local")).clicked() {
                        acts.push(Act::ServiceSyncLocal);
                    }
                }
                if !crate::winutil::is_admin() {
                    ui.small(i18n::t("service.uac"));
                }
            });
            if p.mode == "local" {
                ui.small(i18n::t("service.local_install_note"));
                ui.small(i18n::tf(
                    "service.local_dir_tip",
                    &[(
                        "path",
                        &crate::winutil::local_service_dir().to_string_lossy(),
                    )],
                ));
                ui.small(i18n::t("service.sync_local_tip"));
            }
            ui.small(i18n::tf("service.bind_note", &[("name", &p.name)]));
            ui.small(i18n::t("service.event_viewer"));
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
                ui.label(egui::RichText::new(i18n::t("local.auth_title")).strong());
                if logged_in {
                    ui.colored_label(theme::success(self.dark), i18n::t("local.authorized"));
                } else {
                    ui.colored_label(theme::warn(self.dark), i18n::t("local.not_logged_in"));
                }
            });
            ui.small(i18n::tf(
                "local.cert_path",
                &[("path", &cert.display().to_string())],
            ));
            ui.small(i18n::t("local.cert_guard"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui
                    .button(if logged_in {
                        i18n::t("local.relogin")
                    } else {
                        i18n::t("local.login")
                    })
                    .clicked()
                {
                    if logged_in {
                        self.confirm = Some(ConfirmDialog {
                            title_key: "confirm.relogin_backup.title",
                            title_args: Vec::new(),
                            message_key: "confirm.relogin_backup.message",
                            message_args: vec![("path".into(), cert.display().to_string())],
                            message_n: None,
                            confirm_key: "confirm.relogin_backup.confirm",
                            action: ConfirmAction::ReloginBackup,
                        });
                    } else {
                        acts.push(Act::Login);
                    }
                }
                if ui.small_button(i18n::t("local.open_dir")).clicked() {
                    acts.push(Act::OpenCertDir);
                }
            });
            if let Some(u) = self.login_url.clone() {
                ui.add_space(4.0);
                ui.small(i18n::t("local.manual_url"));
                ui.horizontal(|ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&u).size(12.0)).selectable(true));
                    if ui.small_button(i18n::t("local.open")).clicked() {
                        acts.push(Act::OpenUrl(u.clone()));
                    }
                });
            }
        });

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("local.named_tunnels")).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(i18n::t("local.refresh_list")).clicked() {
                        acts.push(Act::ListTunnels);
                    }
                });
            });
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_tunnel_name)
                            .desired_width(220.0)
                            .hint_text(i18n::t("local.new_name_hint")),
                    );
                    if ui.button(i18n::t("local.create")).clicked()
                        && !self.new_tunnel_name.trim().is_empty()
                    {
                        acts.push(Act::CreateTunnel(self.new_tunnel_name.trim().to_string()));
                    }
                    if self.op_busy > 0 {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                if self.tunnels.is_empty() {
                    ui.small(i18n::t("local.empty_list"));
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
                let selected = if p.local.tunnel_name.is_empty() {
                    i18n::t("local.none_selected")
                } else {
                    format!("{} / {}", p.local.tunnel_name, p.local.tunnel_id)
                };
                ui.small(i18n::tf("local.selected", &[("value", &selected)]));
                if !p.local.tunnel_id.is_empty() {
                    let cred = cloudflared::resolve_credentials_path(&p.local.tunnel_id)
                        .unwrap_or_else(|| cloudflared::credentials_path(&p.local.tunnel_id));
                    if cred.is_file() {
                        ui.small(i18n::tf("local.cred_path", &[("path", &cred.display().to_string())]));
                    } else {
                        ui.colored_label(
                            theme::warn(self.dark),
                            i18n::tf("local.cred_missing", &[("path", &cred.display().to_string())]),
                        );
                    }
                }
                ui.horizontal(|ui| {
                    let name = p.local.tunnel_name.clone();
                    let del = ui.add_enabled(
                        !name.is_empty(),
                        egui::Button::new(
                            egui::RichText::new(i18n::t("local.delete_selected"))
                                .color(theme::danger(self.dark)),
                        )
                        .small(),
                    );
                    if del.clicked() {
                        self.confirm = Some(ConfirmDialog {
                            title_key: "local.delete_title",
                            title_args: vec![("name".into(), name.clone())],
                            message_key: "local.delete_message",
                            message_args: Vec::new(),
                            message_n: None,
                            confirm_key: "local.delete_confirm",
                            action: ConfirmAction::DeleteTunnel(name),
                        });
                    }
                });
            });
            if locked {
                ui.colored_label(theme::muted_color(ui.ctx()), i18n::t("local.locked"));
            }
        });

        ui.add_space(10.0);
        self.ui_url_card(ui, url, acts, &i18n::t("local.url_placeholder"));

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("ingress.title")).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(!locked, egui::Button::new(i18n::t("ingress.add")))
                        .clicked()
                    {
                        p.local.ingress.push(IngressRow {
                            hostname: String::new(),
                            path: String::new(),
                            service: "http://localhost:8000".into(),
                            no_tls_verify: false,
                            http_host_header: String::new(),
                        });
                    }
                });
            });
            ui.small(i18n::t("ingress.help"));
            ui.add_space(6.0);
            let mut remove: Option<(usize, String)> = None;
            if p.local.ingress.is_empty() {
                ui.small(i18n::t("ingress.empty"));
            }
            let avail = ui.available_width();
            let wide = avail >= 700.0;
            let profile_id = p.id.clone();
            ui.add_enabled_ui(!locked, |ui| {
                if wide {
                    ui.horizontal(|ui| {
                        ui.small(i18n::t("ingress.hostname"));
                        ui.add_space(6.0);
                        ui.small(i18n::t("ingress.path"));
                        ui.add_space(6.0);
                        ui.small(i18n::t("ingress.service"));
                        ui.add_space(6.0);
                        ui.small(i18n::t("ingress.no_tls"));
                    });
                }
                for (i, row) in p.local.ingress.iter_mut().enumerate() {
                    let host = row.hostname.clone();
                    if wide {
                        ui.horizontal(|ui| {
                            let host_w = (avail * 0.28).clamp(170.0, 260.0);
                            let path_w = (avail * 0.18).clamp(110.0, 170.0);
                            let svc_w = (avail - host_w - path_w - 190.0).max(200.0);
                            ui.add_sized(
                                [host_w, 28.0],
                                egui::TextEdit::singleline(&mut row.hostname)
                                    .hint_text("app.example.com"),
                            );
                            ui.add_sized(
                                [path_w, 28.0],
                                egui::TextEdit::singleline(&mut row.path)
                                    .hint_text(i18n::t("ingress.path_hint")),
                            );
                            ui.add_sized(
                                [svc_w, 28.0],
                                egui::TextEdit::singleline(&mut row.service)
                                    .hint_text("http://localhost:8000"),
                            );
                            theme::checkbox(ui, &mut row.no_tls_verify, &i18n::t("ingress.no_tls"));
                            if ui
                                .button(
                                    egui::RichText::new(i18n::t("ingress.delete"))
                                        .color(theme::danger(self.dark)),
                                )
                                .clicked()
                            {
                                remove = Some((i, host.clone()));
                            }
                        });
                    } else {
                        ui.small(i18n::t("ingress.hostname"));
                        ui.add_sized(
                            [ui.available_width(), 28.0],
                            egui::TextEdit::singleline(&mut row.hostname)
                                .hint_text("app.example.com"),
                        );
                        ui.small(i18n::t("ingress.path"));
                        ui.add_sized(
                            [ui.available_width(), 28.0],
                            egui::TextEdit::singleline(&mut row.path)
                                .hint_text(i18n::t("ingress.path_hint")),
                        );
                        ui.small(i18n::t("ingress.service"));
                        ui.add_sized(
                            [ui.available_width(), 28.0],
                            egui::TextEdit::singleline(&mut row.service)
                                .hint_text("http://localhost:8000"),
                        );
                        ui.horizontal(|ui| {
                            theme::checkbox(ui, &mut row.no_tls_verify, &i18n::t("ingress.no_tls"));
                            if ui
                                .button(
                                    egui::RichText::new(i18n::t("ingress.delete"))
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
                    .add_enabled(!locked, egui::Button::new(i18n::t("ingress.save")))
                    .clicked()
                {
                    acts.push(Act::SaveLocal);
                }
                if ui
                    .add_enabled(!locked, egui::Button::new(i18n::t("ingress.validate")))
                    .clicked()
                {
                    acts.push(Act::ValidateLocal);
                }
                if ui
                    .add_enabled(!locked, egui::Button::new(i18n::t("ingress.route")))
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
                if ui
                    .add_enabled(!locked, egui::Button::new(i18n::t("ingress.route_all")))
                    .clicked()
                {
                    acts.push(Act::RouteAll);
                }
            });
        });

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(i18n::t("service.title")).strong());
                // 诊断按钮放在标题旁，避免英文长按钮在窄窗口里把右侧「刷新」挤出边界。
                if ui
                    .small_button("?")
                    .on_hover_text(format!(
                        "{} — {}",
                        i18n::t("service.diagnostics"),
                        i18n::t("service.diagnostics_tip")
                    ))
                    .clicked()
                {
                    acts.push(Act::ServiceDiag);
                }
                // 与诊断按钮一样靠左排：右对齐在宽表格把内容撑出视口时会被裁掉。
                if ui.small_button(i18n::t("service.refresh")).clicked() {
                    acts.push(Act::RefreshService);
                }
            });
            ui.horizontal(|ui| {
                ui.small(i18n::t("service.status"));
                let color = if self.service_state.is_running() {
                    theme::success(self.dark)
                } else if self.service_state.is_not_installed() {
                    theme::muted_color(ui.ctx())
                } else {
                    theme::warn(self.dark)
                };
                ui.colored_label(color, self.service_state.label());
            });
            ui.horizontal(|ui| {
                if ui.button(i18n::t("service.install")).clicked() {
                    self.ask_install_local_service();
                }
                if ui.button(i18n::t("service.uninstall")).clicked() {
                    self.ask_uninstall_service();
                }
                if ui.button(i18n::t("service.restart")).clicked() {
                    acts.push(Act::ServiceRestart);
                }
                if !self.service_state.is_not_installed()
                    && ui.button(i18n::t("service.sync_local")).clicked()
                {
                    acts.push(Act::ServiceSyncLocal);
                }
                if !crate::winutil::is_admin() {
                    ui.small(i18n::t("service.uac"));
                }
            });
            ui.small(i18n::t("service.local_install_note"));
            ui.small(i18n::tf(
                "service.local_dir_tip",
                &[(
                    "path",
                    &crate::winutil::local_service_dir().to_string_lossy(),
                )],
            ));
            ui.small(i18n::t("service.sync_local_tip"));
            ui.small(i18n::t("service.event_viewer"));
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
                stat(ui, &i18n::t("stats.ready"), &ready_conn.to_string());
                ui.separator();
                stat(ui, &i18n::t("stats.total"), &total.to_string());
                ui.separator();
                stat(ui, &i18n::t("stats.concurrent"), &concurrent.to_string());
                ui.separator();
                stat(ui, &i18n::t("stats.errors"), &errors.to_string());
            });
            if history.len() > 1 {
                ui.add_space(6.0);
                sparkline(ui, &history, self.dark);
            }
        });
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui, p: &mut Profile, locked: bool) {
        egui::CollapsingHeader::new(i18n::t("advanced.title"))
            .default_open(false)
            .show(ui, |ui| {
                ui.add_enabled_ui(!locked, |ui| {
                    egui::Grid::new("adv_grid")
                        .num_columns(2)
                        .spacing([16.0, 8.0])
                        .show(ui, |ui| {
                            ui.label(i18n::t("advanced.protocol"));
                            egui::ComboBox::from_id_salt("protocol")
                                .selected_text(&p.advanced.protocol)
                                .show_ui(ui, |ui| {
                                    for v in ["auto", "quic", "http2", "h2mux"] {
                                        ui.selectable_value(&mut p.advanced.protocol, v.into(), v);
                                    }
                                });
                            ui.end_row();

                            ui.label(i18n::t("advanced.edge_ip"));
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

                            ui.label(i18n::t("advanced.region"));
                            theme::checkbox(
                                ui,
                                &mut p.advanced.us_region,
                                &i18n::t("advanced.us_region"),
                            );
                            ui.end_row();

                            ui.label(i18n::t("advanced.retries"));
                            ui.add(egui::DragValue::new(&mut p.advanced.retries).range(1..=20));
                            ui.end_row();

                            ui.label(i18n::t("advanced.grace"));
                            ui.add(
                                egui::DragValue::new(&mut p.advanced.grace_period).range(1..=120),
                            );
                            ui.end_row();

                            ui.label(i18n::t("advanced.loglevel"));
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
        ui.heading(i18n::t("settings.title"));
        ui.add_space(8.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(i18n::t("settings.appearance")).strong());
            ui.add_space(6.0);
            egui::Grid::new("ui_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label(i18n::t("settings.theme"));
                    egui::ComboBox::from_id_salt("theme")
                        .selected_text(match self.cfg.ui.theme.as_str() {
                            "light" => i18n::t("settings.theme_light"),
                            "dark" => i18n::t("settings.theme_dark"),
                            _ => i18n::t("settings.theme_system"),
                        })
                        .show_ui(ui, |ui| {
                            let cur = self.cfg.ui.theme.clone();
                            for (v, label) in [
                                ("system", i18n::t("settings.theme_system")),
                                ("dark", i18n::t("settings.theme_dark")),
                                ("light", i18n::t("settings.theme_light")),
                            ] {
                                if ui.selectable_label(cur == v, label).clicked() && cur != v {
                                    self.cfg.ui.theme = v.into();
                                    self.dark = resolve_dark(v, ui.ctx());
                                    theme::apply(ui.ctx(), self.dark);
                                    self.touch();
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(i18n::t("settings.close_action"));
                    egui::ComboBox::from_id_salt("close_action")
                        .selected_text(if self.cfg.ui.close_action == "exit" {
                            i18n::t("settings.close_exit_plain")
                        } else {
                            i18n::t("settings.close_tray")
                        })
                        .show_ui(ui, |ui| {
                            let cur = self.cfg.ui.close_action.clone();
                            for (v, label) in [
                                ("tray", i18n::t("settings.close_tray")),
                                ("exit", i18n::t("settings.close_exit")),
                            ] {
                                if ui.selectable_label(cur == v, label).clicked() && cur != v {
                                    self.cfg.ui.close_action = v.into();
                                    self.touch();
                                }
                            }
                        });
                    ui.end_row();

                    ui.label(i18n::t("settings.autostart"));
                    let mut auto = self.autostart;
                    if theme::checkbox(ui, &mut auto, &i18n::t("settings.autostart_check"))
                        .changed()
                    {
                        match crate::winutil::set_autostart(auto) {
                            Ok(_) => {
                                self.autostart = auto;
                                self.notify(if auto {
                                    i18n::t("settings.autostart_on")
                                } else {
                                    i18n::t("settings.autostart_off")
                                });
                            }
                            Err(e) => {
                                self.autostart = !auto;
                                self.set_error(e);
                            }
                        }
                    }
                    ui.end_row();

                    ui.label(i18n::t("settings.start_last"));
                    if theme::checkbox(ui, &mut self.cfg.autostart_last_tunnel, "").changed() {
                        self.touch();
                    }
                    ui.end_row();

                    ui.label(i18n::t("settings.mask"));
                    if theme::checkbox(
                        ui,
                        &mut self.cfg.ui.mask_sensitive,
                        &i18n::t("settings.mask_check"),
                    )
                    .changed()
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
            ui.label(egui::RichText::new(i18n::t("settings.file_location")).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.small(i18n::t("settings.storage"));
                ui.colored_label(theme::ACCENT, i18n::t(config::storage_label_key()));
                if ui.small_button(i18n::t("settings.open_dir")).clicked() {
                    acts.push(Act::OpenConfigDir);
                }
            });
            ui.horizontal(|ui| {
                ui.small(i18n::t("settings.config"));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(config::config_path().display().to_string()).size(12.0),
                    )
                    .selectable(true)
                    .wrap(),
                );
            });
            ui.horizontal(|ui| {
                ui.small(i18n::t("settings.logs"));
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(config::log_dir().display().to_string()).size(12.0),
                    )
                    .selectable(true)
                    .wrap(),
                );
                if ui.small_button(i18n::t("settings.export_logs")).clicked() {
                    acts.push(Act::ExportLogs);
                }
            });
            ui.horizontal(|ui| {
                let portable = config::portable_mode();
                if ui
                    .small_button(
                        egui::RichText::new(if portable {
                            i18n::t("settings.switch_user")
                        } else {
                            i18n::t("settings.switch_portable")
                        })
                        .color(theme::palette(self.dark).text),
                    )
                    .clicked()
                {
                    acts.push(Act::ToggleStorage);
                }
                if ui
                    .small_button(
                        egui::RichText::new(i18n::t("settings.export_config"))
                            .color(theme::palette(self.dark).text),
                    )
                    .clicked()
                {
                    acts.push(Act::ExportPortable);
                }
            });
            if config::portable_mode() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t("settings.portable_note")).small(),
                    )
                    .wrap(),
                );
            } else {
                ui.add(
                    egui::Label::new(egui::RichText::new(i18n::t("settings.appdata_note")).small())
                        .wrap(),
                );
            }
            ui.add(
                egui::Label::new(egui::RichText::new(i18n::t("settings.dpapi_note")).small())
                    .wrap(),
            );
        });

        ui.add_space(10.0);
        theme::card(self.dark).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(i18n::t("about.title")).strong());
            ui.small(i18n::tf(
                "about.version",
                &[
                    ("version", env!("CARGO_PKG_VERSION")),
                    ("cf", &self.cf.version_text()),
                ],
            ));
            ui.add(
                egui::Label::new(egui::RichText::new(i18n::t("about.disclaimer")).small()).wrap(),
            );
            ui.add_space(6.0);
            let docs = if i18n::current() == "en-US" {
                "https://github.com/loongsg/cf-tunnel-gui/blob/main/README.en.md"
            } else {
                "https://github.com/loongsg/cf-tunnel-gui/blob/main/README.md"
            };
            ui.hyperlink_to(i18n::t("about.docs"), docs);
            ui.hyperlink_to(
                i18n::t("about.repo"),
                "https://github.com/loongsg/cf-tunnel-gui",
            );
            ui.hyperlink_to(
                i18n::t("about.releases"),
                "https://github.com/loongsg/cf-tunnel-gui/releases",
            );
            ui.hyperlink_to(
                i18n::t("about.issues"),
                "https://github.com/loongsg/cf-tunnel-gui/issues",
            );
            if ui.small_button(i18n::t("about.copy_repo")).clicked() {
                ui.ctx()
                    .copy_text("https://github.com/loongsg/cf-tunnel-gui".to_owned());
                self.notify(i18n::t("about.copied_repo"));
            }
        });
        ui.add_space(8.0);
        let can_delete = self.cfg.profiles.len() > 1;
        let del = ui.add_enabled(
            can_delete,
            egui::Button::new(
                egui::RichText::new(i18n::t("settings.delete_profile"))
                    .color(theme::danger(self.dark)),
            ),
        );
        if del.clicked() {
            let id = self.cfg.selected_id();
            self.ask_delete_profile(&id);
        }
        if !can_delete {
            del.on_hover_text(i18n::t("settings.keep_one"));
        }
    }

    fn ui_logs(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Act>) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(i18n::t("logs.title")).strong());
            let names: Vec<(String, String)> = self
                .cfg
                .profiles
                .iter()
                .map(|p| (p.id.clone(), p.name.clone()))
                .collect();
            let cur_label = if self.log_profile == "all" {
                i18n::t("logs.all_profiles")
            } else {
                names
                    .iter()
                    .find(|(id, _)| id == &self.log_profile)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| i18n::t("logs.all_profiles"))
            };
            egui::ComboBox::from_id_salt("log_profile")
                .selected_text(cur_label)
                .width(110.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.log_profile,
                        "all".into(),
                        i18n::t("logs.all_profiles"),
                    );
                    for (id, name) in names {
                        ui.selectable_value(&mut self.log_profile, id.clone(), name);
                    }
                });
            let filter_label = if self.log_filter == "all" {
                i18n::t("logs.all_levels")
            } else {
                self.log_filter.clone()
            };
            egui::ComboBox::from_id_salt("log_filter")
                .selected_text(filter_label)
                .width(80.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.log_filter,
                        "all".into(),
                        i18n::t("logs.all_levels"),
                    );
                    for v in ["info", "warn", "error", "debug"] {
                        ui.selectable_value(&mut self.log_filter, v.into(), v);
                    }
                });
            ui.add(
                egui::TextEdit::singleline(&mut self.log_search)
                    .desired_width(140.0)
                    .hint_text(i18n::t("logs.search")),
            );
            theme::checkbox(ui, &mut self.log_paused, &i18n::t("logs.pause"));
            if ui.small_button(i18n::t("logs.collapse")).clicked() {
                self.logs_open = false;
            }
            if ui.small_button(i18n::t("logs.export")).clicked() {
                acts.push(Act::ExportLogs);
            }
            if ui.small_button(i18n::t("logs.clear")).clicked() {
                self.ask_clear_logs();
            }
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
                    if prof != "all" && e.pid != prof {
                        continue;
                    }
                    if filter != "all"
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
            if self.restore_guard_active() {
                // 刚被托盘拉起来时，系统可能还挂着上一次的关闭请求：这段时间窗内
                // 视为残留请求，压掉并立刻重绘，让下一次真实点击照常生效。
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                ctx.request_repaint();
            } else if self.exit_requested {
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
                self.hidden = true;
                self.notify(i18n::t("toast.minimized"));
            }
        }

        while let Ok(a) = self.tray_rx.try_recv() {
            match a {
                crate::tray::TrayAction::Show => {
                    self.restore_window(ctx);
                }
                crate::tray::TrayAction::StartLast => {
                    self.restore_window(ctx);
                    let id = self.cfg.selected_id();
                    self.start(&id);
                }
                crate::tray::TrayAction::Stop => self.stop_all(),
                crate::tray::TrayAction::Exit => {
                    // 没有隧道在跑时不需要确认，也不要把窗口亮出来再关掉——那样
                    // 会出现一个来不及重绘的空白窗口。
                    if self.running_count() > 0 {
                        self.restore_window(ctx);
                        self.ask_exit();
                    } else {
                        self.quit(ctx);
                    }
                }
            }
        }

        if self.hidden {
            // 窗口隐藏后系统不再发重绘消息，靠心跳保证托盘消息能被及时消费。
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }

        self.drain_op_events(ctx);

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
                                    ui.small(i18n::t("editor.mode"));
                                    for (m, label) in [
                                        ("quick", i18n::t("mode.quick")),
                                        ("token", i18n::t("mode.token")),
                                        ("local", i18n::t("mode.local")),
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
                                            i18n::t("editor.locked"),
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
                                            egui::RichText::new(i18n::t("editor.save"))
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
                                            egui::RichText::new(i18n::t("editor.delete"))
                                                .color(theme::danger(self.dark)),
                                        )
                                        .small(),
                                    );
                                    if del.clicked() {
                                        self.ask_delete_profile(&p.id);
                                    }
                                    if !can_delete {
                                        del.on_hover_text(i18n::t("settings.keep_one"));
                                    }
                                    ui.small(i18n::tf("editor.id", &[("id", &p.id)]));
                                });
                            }
                            ui.add_space(12.0);
                        });
                    let changed = self.cfg.profile(&pid).map(|old| *old != p).unwrap_or(false);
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

fn paint_globe(painter: &egui::Painter, center: egui::Pos2, radius: f32, color: egui::Color32) {
    let stroke = egui::Stroke::new(1.3_f32, color);
    painter.circle_stroke(center, radius, stroke);
    // 竖向椭圆经线。
    let mut left = Vec::new();
    let mut right = Vec::new();
    for i in 0..=16 {
        let t = i as f32 / 16.0 * std::f32::consts::TAU;
        let y = center.y - radius * t.cos();
        let dx = radius * 0.50 * t.sin();
        left.push(egui::pos2(center.x - dx, y));
        right.push(egui::pos2(center.x + dx, y));
    }
    painter.add(egui::Shape::line(left, stroke));
    painter.add(egui::Shape::line(right, stroke));
    // 两条纬线。
    for dy in [-0.38_f32, 0.38] {
        let y = center.y + radius * dy;
        let half = radius * (1.0 - dy * dy).sqrt() * 0.96;
        painter.line_segment(
            [
                egui::pos2(center.x - half, y),
                egui::pos2(center.x + half, y),
            ],
            stroke,
        );
    }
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

fn diagnostic_tail(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let mut tail_lines: Vec<&str> = lines.into_iter().rev().take(12).collect();
    tail_lines.reverse();
    config::redact(&tail_lines.join("\n"))
}

fn diagnostic_hint(detail: &str) -> String {
    let mut hints = Vec::new();
    if !detail.contains("Registered tunnel connection") {
        hints.push(i18n::t("error.edge_network_hint"));
    }
    if detail.contains("connection refused") || detail.contains("dial tcp") {
        hints.push(i18n::t("error.origin_hint"));
    }
    if core::looks_like_quic_failure(detail) {
        hints.push(i18n::t("error.quic_hint"));
    }
    if core::is_dns_record_conflict(detail) {
        hints.push(i18n::t("error.dns_conflict_hint"));
    }
    if hints.is_empty() {
        detail.to_string()
    } else {
        format!("{detail}\n{}", hints.join("\n"))
    }
}

fn spawn_output_reader<R: std::io::Read + Send + 'static>(reader: R, tx: Sender<Event>) {
    std::thread::spawn(move || {
        use std::io::BufRead;
        let reader = std::io::BufReader::new(reader);
        for line in reader.lines() {
            let Ok(line) = line else { break };
            let line = line.trim().to_string();
            if line.is_empty() {
                continue;
            }
            let log = core::parse_log_line(&line).unwrap_or_else(|| LogLine {
                level: if line.starts_with("ERR") || line.starts_with("ERROR") {
                    "error".into()
                } else if line.starts_with("WRN") || line.starts_with("WARN") {
                    "warn".into()
                } else {
                    "info".into()
                },
                message: line,
                time: String::new(),
            });
            if let Some(url) = core::extract_quick_url(&log.message) {
                let _ = tx.send(Event::Url(url));
            }
            if core::is_registered_connection(&log.message) {
                let _ = tx.send(Event::Connected);
            }
            let _ = tx.send(Event::Log(log));
        }
    });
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
    // 首次运行还没有 config.json 时，默认配置名按系统语言生成。
    i18n::init("auto");
    let mut cfg = config::load();
    i18n::init(&cfg.ui.language);
    config::ensure_dirs();
    config::logs_prune();
    if !config::config_path().exists() {
        let _ = config::save(&cfg);
    }
    let saved = cfg.cloudflared_path.clone();
    let cf = Cloudflared::detect_with(&saved);
    let mut cf_notice = None;
    if Cloudflared::fell_back(&saved) {
        let fallback_path = if cf.path.is_empty() {
            i18n::t("error.not_found")
        } else {
            cf.path.clone()
        };
        cf_notice = Some(i18n::tf(
            "error.cf_fallback",
            &[("path", fallback_path.as_str())],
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
        .with_title(i18n::window_title());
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
            crate::fonts::install(&cc.egui_ctx, i18n::current());
            Ok(Box::new(PanelApp::new(
                cc,
                cfg,
                cf,
                cf_notice,
                tray_rx,
                start_hidden,
            )))
        }),
    )
}
