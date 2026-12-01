//! Windows 平台杂项：单实例、开机自启、管理员检测、提权助手、服务安装。

use std::sync::{Mutex, OnceLock};

#[cfg(windows)]
pub(crate) fn wide(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut v: Vec<u16> = std::ffi::OsStr::new(s).encode_wide().collect();
    v.push(0);
    v
}

#[cfg(windows)]
pub fn already_running() -> bool {
    use windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS;
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    static HANDLE: OnceLock<Mutex<Option<usize>>> = OnceLock::new();
    let slot = HANDLE.get_or_init(|| Mutex::new(None));
    let name = wide("Global\\CloudflareTunnelPanelV2");

    unsafe {
        let h = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if h.is_null() {
            return false;
        }
        if windows_sys::Win32::Foundation::GetLastError() == ERROR_ALREADY_EXISTS {
            if let Some(hwnd) = find_main_window() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            return true;
        }
        *slot.lock().unwrap() = Some(h as usize);
        false
    }
}

#[cfg(not(windows))]
pub fn already_running() -> bool {
    false
}

#[cfg(windows)]
pub fn show_main_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let Some(hwnd) = find_main_window() else { return };
        // 被 `SW_HIDE` 隐藏过的窗口要 `SW_SHOW`，最小化到任务栏的要 `SW_RESTORE`，
        // 两种状态都走一遍，比只调用其中一个更稳。
        ShowWindow(hwnd, SW_SHOW);
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        // TOPMOST → NOTOPMOST 是提升 `SetForegroundWindow` 成功率的常见做法：
        // 前台锁定时，前一次置顶会先夺取焦点，后一次再恢复普通层级。
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        if SetForegroundWindow(hwnd) == 0 {
            // 前台锁定（例如刚点过托盘菜单）时 SetForegroundWindow 会静默失败：
            // 临时把当前线程的输入队列挂到目标线程，再试一次，成功后立即解除。
            use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
            use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
            let mut pid: u32 = 0;
            let target_tid = GetWindowThreadProcessId(hwnd, &mut pid);
            let self_tid = GetCurrentThreadId();
            if target_tid != 0 && target_tid != self_tid
                && AttachThreadInput(self_tid, target_tid, 1) != 0
            {
                SetForegroundWindow(hwnd);
                AttachThreadInput(self_tid, target_tid, 0);
            }
        }
        BringWindowToTop(hwnd);
    }
}


/// 单实例查找必须覆盖所有已注册语言标题，不能写死中文。
#[cfg(windows)]
fn find_main_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    for title in crate::i18n::all_window_titles() {
        let wide_title = wide(&title);
        let hwnd = unsafe { FindWindowW(std::ptr::null(), wide_title.as_ptr()) };
        if !hwnd_is_null(hwnd) {
            return Some(hwnd);
        }
    }
    None
}

#[cfg(windows)]
fn hwnd_is_null(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    hwnd.is_null()
}

#[cfg(not(windows))]
pub fn show_main_window() {}

#[cfg(windows)]
pub fn is_admin() -> bool {
    use windows_sys::Win32::UI::Shell::IsUserAnAdmin;
    unsafe { IsUserAnAdmin() != 0 }
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    false
}

#[cfg(windows)]
pub fn open_url(url: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let op = wide("open");
    let file = wide(url);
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
pub fn open_url(_url: &str) {}

/// 打开 Windows 事件查看器（优先 System32 下的绝对路径）。
#[cfg(windows)]
pub fn open_event_viewer() {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let exe = std::path::Path::new(&root)
        .join("System32")
        .join("eventvwr.exe");
    if exe.is_file() {
        open_url(&exe.to_string_lossy());
    } else {
        open_url("eventvwr.exe");
    }
}

#[cfg(not(windows))]
pub fn open_event_viewer() {}

// ---------- 开机自启 ----------

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "CloudflareTunnelPanel";

#[cfg(windows)]
pub fn autostart_enabled() -> bool {
    use windows_sys::Win32::System::Registry::*;
    let key = wide(RUN_KEY);
    let value = wide(RUN_VALUE);
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        ) != 0
        {
            return false;
        }
        let mut ty: u32 = 0;
        let mut buf = [0u16; 512];
        let mut cb = (buf.len() * 2) as u32;
        let rc = RegQueryValueExW(
            hkey,
            value.as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut cb,
        );
        let _ = RegCloseKey(hkey);
        if rc != 0 {
            return false;
        }
        let s = String::from_utf16_lossy(&buf[..(cb as usize / 2).saturating_sub(1)]);
        !s.trim().is_empty()
    }
}

#[cfg(not(windows))]
pub fn autostart_enabled() -> bool {
    false
}

#[cfg(windows)]
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    let key = wide(RUN_KEY);
    let value = wide(RUN_VALUE);
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) != 0 {
            return Err(crate::i18n::t("error.registry_open"));
        }
        let rc = if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmdline = format!("\"{}\" --minimized", exe.to_string_lossy());
            let data: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
            RegSetValueExW(
                hkey,
                value.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(hkey, value.as_ptr())
        };
        let _ = RegCloseKey(hkey);
        if rc != 0 && rc != 2 {
            return Err(crate::i18n::tf(
                "error.registry_write",
                &[("code", &rc.to_string())],
            ));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool) -> Result<(), String> {
    Err(crate::i18n::t("error.windows_only"))
}

// ---------- 服务安装（提权） ----------

pub const ARG_SERVICE_INSTALL: &str = "--service-install";
pub const ARG_SERVICE_UNINSTALL: &str = "--service-uninstall";
pub const ARG_SERVICE_INSTALL_LOCAL: &str = "--service-install-local";
pub const ARG_SERVICE_SYNC_LOCAL: &str = "--service-sync-local";
pub const ARG_SERVICE_START: &str = "--service-start";
pub const ARG_SERVICE_STOP: &str = "--service-stop";
pub const ARG_SERVICE_RESTART: &str = "--service-restart";

/// Windows 服务的运行账户是 LocalSystem，它的 profile 目录固定在这里；
/// 官方文档要求把 cert.pem 与 `<Tunnel-ID>.json` 放进该目录。
#[cfg(windows)]
pub fn local_service_dir() -> std::path::PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    std::path::Path::new(&root)
        .join("System32")
        .join("config")
        .join("systemprofile")
        .join(".cloudflared")
}

#[cfg(not(windows))]
pub fn local_service_dir() -> std::path::PathBuf {
    std::path::PathBuf::new()
}

/// 去掉 `\\?\` 前缀，写进 `ImagePath` 时更直观，也避免个别工具不认。
fn strip_verbatim(path: &str) -> String {
    path.strip_prefix("\\\\?\\").unwrap_or(path).to_string()
}

/// 把 cloudflared 路径归一化成绝对路径，并确认文件真的存在。
///
/// `config.json` 里可能存的是相对路径（便携模式把同目录的 `cloudflared.exe`
/// 存成 `"cloudflared.exe"`）；一旦原样写进服务 `ImagePath`，SCM 会从 System32
/// 去找这个相对路径，直接报“系统找不到指定的文件”（错误 2）。
#[cfg(windows)]
pub fn absolute_exe(path: &str) -> Result<std::path::PathBuf, String> {
    let raw = path.trim();
    if raw.is_empty() {
        return Err(crate::i18n::t("error.cloudflared_path_missing"));
    }
    let p = std::path::Path::new(raw);
    if p.is_absolute() {
        let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if canon.is_file() {
            return Ok(std::path::PathBuf::from(strip_verbatim(
                &canon.to_string_lossy(),
            )));
        }
        return Err(crate::i18n::tf(
            "error.cloudflared_abs_missing",
            &[("tried", raw)],
        ));
    }
    let mut tried: Vec<String> = Vec::new();
    for cand in crate::config::absolute_candidates(p) {
        let shown = cand.to_string_lossy().into_owned();
        if cand.is_file() {
            let canon = std::fs::canonicalize(&cand).unwrap_or(cand);
            return Ok(std::path::PathBuf::from(strip_verbatim(
                &canon.to_string_lossy(),
            )));
        }
        tried.push(shown);
    }
    Err(crate::i18n::tf(
        "error.cloudflared_abs_missing",
        &[("tried", &tried.join("\n"))],
    ))
}

#[cfg(not(windows))]
pub fn absolute_exe(_path: &str) -> Result<std::path::PathBuf, String> {
    Err(crate::i18n::t("error.windows_only"))
}

#[cfg(windows)]
pub fn service_helper_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let install = args.iter().any(|a| a == ARG_SERVICE_INSTALL);
    let uninstall = args.iter().any(|a| a == ARG_SERVICE_UNINSTALL);
    let install_local = args.iter().any(|a| a == ARG_SERVICE_INSTALL_LOCAL);
    let sync_local = args.iter().any(|a| a == ARG_SERVICE_SYNC_LOCAL);
    let start_svc = args.iter().any(|a| a == ARG_SERVICE_START);
    let stop_svc = args.iter().any(|a| a == ARG_SERVICE_STOP);
    let restart_svc = args.iter().any(|a| a == ARG_SERVICE_RESTART);
    if !install && !uninstall && !install_local && !sync_local && !start_svc && !stop_svc && !restart_svc
    {
        return None;
    }
    let cf = std::env::var("CFP_CLOUDFLARED").unwrap_or_default();
    let token = std::env::var("CFP_TUNNEL_TOKEN").unwrap_or_default();
    let result_file = std::env::var("CFP_RESULT_FILE").unwrap_or_default();

    let result = if start_svc || stop_svc || restart_svc {
        let (op, done) = if start_svc {
            (crate::cloudflared::service_start(), "service.started")
        } else if stop_svc {
            (crate::cloudflared::service_stop(), "service.stopped")
        } else {
            (crate::cloudflared::service_restart(), "service.restarted")
        };
        op.map(|_| crate::i18n::t(done))
        .map_err(|e| crate::config::redact(&e))
    } else if install_local || sync_local {
        install_local_service(&cf, sync_local)
    } else if cf.trim().is_empty() {
        Err(crate::i18n::t("error.cloudflared_path_missing"))
    } else if install {
        if token.trim().is_empty() {
            Err(crate::i18n::t("error.token_missing"))
        } else {
            crate::cloudflared::run_capture(&cf, &["service".into(), "install".into(), token], &[])
                .map(|_| {
                    write_marker_from_env();
                    crate::i18n::t("service.install_success")
                })
        }
    } else {
        crate::cloudflared::run_capture(&cf, &["service".into(), "uninstall".into()], &[])
            .map(|_| crate::i18n::t("service.uninstall_success"))
    };

    let payload = match &result {
        Ok(msg) => serde_json::json!({ "ok": true, "message": msg }),
        Err(e) => serde_json::json!({ "ok": false, "message": e }),
    };
    if !result_file.is_empty() {
        let _ = std::fs::write(&result_file, payload.to_string());
    }
    Some(if result.is_ok() { 0 } else { 1 })
}

#[cfg(not(windows))]
pub fn service_helper_if_requested() -> Option<i32> {
    None
}

/// 备份同名文件后复制，避免覆盖已有内容后无法回退。
#[cfg(windows)]
fn copy_with_backup(src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    if dest.exists() {
        let bak = std::path::PathBuf::from(format!("{}.bak", dest.to_string_lossy()));
        let _ = std::fs::remove_file(&bak);
        std::fs::rename(dest, &bak).map_err(|e| {
            crate::i18n::tf("error.service_dir", &[("error", &e.to_string())])
        })?;
    }
    std::fs::copy(src, dest)
        .map(|_| ())
        .map_err(|e| crate::i18n::tf("error.service_dir", &[("error", &e.to_string())]))
}

/// 用注册表 API 直接写 `ImagePath`，避免 `sc config` 的引号与空格转义坑。
/// 写完立刻用 `sc qc` 读回校验，确保 SCM 看到的就是我们期望的命令行。
#[cfg(windows)]
fn set_service_image_path(
    exe: &std::path::Path,
    config: &std::path::Path,
) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::*;
    let exe_str = strip_verbatim(&exe.to_string_lossy());
    let sub = wide("SYSTEM\\CurrentControlSet\\Services\\cloudflared");
    let value_name = wide("ImagePath");
    let cmdline = format!(
        "\"{}\" --config=\"{}\" tunnel run",
        exe_str,
        config.to_string_lossy()
    );
    let data: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_SET_VALUE, &mut hkey) != 0 {
            return Err(crate::i18n::t("error.service_registry_open"));
        }
        let rc = RegSetValueExW(
            hkey,
            value_name.as_ptr(),
            0,
            REG_EXPAND_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        let _ = RegCloseKey(hkey);
        if rc != 0 {
            return Err(crate::i18n::tf(
                "error.service_registry_write",
                &[("code", &rc.to_string())],
            ));
        }
    }

    // 读回校验：写进去和 SCM 读到的必须一致，否则会在 `sc start` 才暴露成错误 2。
    let readback = crate::cloudflared::service_image_path().unwrap_or_default();
    let normalized = readback.replace('"', "").replace("\\\\", "\\");
    if normalized.trim().is_empty() || !normalized.contains(&exe_str) {
        return Err(crate::i18n::tf(
            "error.service_image_path",
            &[("expected", &cmdline), ("actual", &readback)],
        ));
    }
    Ok(())
}

/// Token 安装成功后把归属写进注册表；写失败只影响归属显示，不影响服务。
#[cfg(windows)]
fn write_marker_from_env() {
    let id = std::env::var("CFP_MARK_ID").unwrap_or_default();
    if id.is_empty() {
        return;
    }
    let marker = crate::service_owner::Marker {
        profile_id: id,
        profile_name: std::env::var("CFP_MARK_NAME").unwrap_or_default(),
        mode: std::env::var("CFP_MARK_MODE").unwrap_or_default(),
        tunnel_id: std::env::var("CFP_MARK_TUNNEL").unwrap_or_default(),
        config_path: std::env::var("CFP_MARK_CONFIG").unwrap_or_default(),
        installed_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    };
    let _ = crate::service_owner::write_marker(&marker);
}

/// 本地托管隧道的服务安装：按官方文档把凭据复制到 systemprofile、生成 config.yml、
/// 安装服务、改写 ImagePath，最后启动服务。
#[cfg(windows)]
fn install_local_service(cf: &str, sync_only: bool) -> Result<String, String> {
    let exe = absolute_exe(cf)?;
    let exe_str = exe.to_string_lossy().into_owned();
    if exe_str.trim().is_empty() {
        return Err(crate::i18n::t("error.cloudflared_path_missing"));
    }
    let profile_json = std::env::var("CFP_LOCAL_PROFILE").unwrap_or_default();
    let cert_src = std::env::var("CFP_CERT_SRC").unwrap_or_default();
    let creds_src = std::env::var("CFP_CREDS_SRC").unwrap_or_default();
    let tunnel_id = std::env::var("CFP_TUNNEL_ID").unwrap_or_default();

    let profile: crate::config::Profile = serde_json::from_str(&profile_json)
        .map_err(|e| crate::i18n::tf("error.local_service_profile", &[("error", &e.to_string())]))?;

    let dir = local_service_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| crate::i18n::tf("error.service_dir", &[("error", &e.to_string())]))?;

    let cert_dest = dir.join("cert.pem");
    let cert_path = std::path::Path::new(cert_src.trim());
    if cert_src.trim().is_empty() || !cert_path.is_file() {
        return Err(crate::i18n::tf(
            "error.local_service_cert",
            &[("path", &cert_dest.to_string_lossy())],
        ));
    }
    copy_with_backup(cert_path, &cert_dest)?;

    let creds_path = std::path::Path::new(creds_src.trim());
    if tunnel_id.trim().is_empty() || creds_src.trim().is_empty() || !creds_path.is_file() {
        return Err(crate::i18n::tf(
            "error.local_service_creds",
            &[("path", &dir.to_string_lossy())],
        ));
    }
    let creds_dest = dir.join(format!("{}.json", tunnel_id.trim()));
    copy_with_backup(creds_path, &creds_dest)?;

    let config = dir.join("config.yml");
    let yaml = crate::cloudflared::local_config_yaml(
        &profile,
        tunnel_id.trim(),
        &creds_dest,
        Some(&dir.join("cloudflared.log")),
    );
    std::fs::write(&config, yaml)
        .map_err(|e| crate::i18n::tf("error.service_dir", &[("error", &e.to_string())]))?;

    // 先校验 ingress，避免服务装好了却因为配置写错反复重启。
    crate::cloudflared::run_capture(
        &exe_str,
        &[
            "tunnel".into(),
            "ingress".into(),
            "validate".into(),
            "--config".into(),
            config.to_string_lossy().to_string(),
        ],
        &[],
    )
    .map_err(|e| {
        crate::i18n::tf(
            "error.local_service_step",
            &[
                ("step", &crate::i18n::t("service.step_validate")),
                ("output", &crate::config::redact(&e)),
            ],
        )
    })?;

    let status = crate::cloudflared::service_status();
    if status.is_not_installed() {
        if sync_only {
            return Err(crate::i18n::t("error.service_not_installed_restart"));
        }
        crate::cloudflared::run_capture(&exe_str, &["service".into(), "install".into()], &[]).map_err(
            |e| {
                crate::i18n::tf(
                    "error.local_service_step",
                    &[
                        ("step", &crate::i18n::t("service.step_install")),
                        ("output", &crate::config::redact(&e)),
                    ],
                )
            },
        )?;
    }
    set_service_image_path(&exe, &config)?;
    let _ = crate::service_owner::write_marker(&crate::service_owner::Marker {
        profile_id: profile.id.clone(),
        profile_name: profile.name.clone(),
        mode: "local".into(),
        tunnel_id: tunnel_id.trim().to_string(),
        config_path: config.to_string_lossy().into_owned(),
        installed_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    });
    crate::cloudflared::service_restart()?;

    Ok(if sync_only {
        crate::i18n::tf(
            "service.local_sync_success",
            &[("path", &config.to_string_lossy())],
        )
    } else {
        crate::i18n::tf(
            "service.local_install_success",
            &[("path", &config.to_string_lossy())],
        )
    })
}

/// 以管理员身份拉起本体执行服务安装/卸载，并读取 `service-result.json` 回传结果。
#[cfg(windows)]
fn run_elevated(arg: &str) -> Result<std::path::PathBuf, String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let result_file = crate::config::config_dir().join("service-result.json");
    let _ = std::fs::remove_file(&result_file);
    std::env::set_var("CFP_RESULT_FILE", result_file.to_string_lossy().to_string());

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let op = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let a = wide(arg);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            a.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (rc as isize) <= 32 {
        return Err(crate::i18n::tf(
            "error.elevate_failed",
            &[("code", &(rc as isize).to_string())],
        ));
    }
    Ok(result_file)
}

#[cfg(windows)]
fn wait_result(result_file: &std::path::Path) -> Result<String, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(result_file) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
                let unknown = crate::i18n::t("error.unknown_result");
                let msg = v
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or(&unknown)
                    .to_string();
                let _ = std::fs::remove_file(result_file);
                return if ok { Ok(msg) } else { Err(msg) };
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err(crate::i18n::t("error.service_timeout"))
}

#[cfg(windows)]
pub fn elevate_service(
    install: bool,
    cloudflared: &str,
    token: &str,
    profile: &crate::config::Profile,
    config_path: Option<&std::path::Path>,
) -> Result<String, String> {
    let exe = absolute_exe(cloudflared)?;
    std::env::set_var("CFP_CLOUDFLARED", exe.to_string_lossy().to_string());
    std::env::set_var("CFP_TUNNEL_TOKEN", token);
    std::env::set_var("CFP_MARK_ID", &profile.id);
    std::env::set_var("CFP_MARK_NAME", &profile.name);
    std::env::set_var("CFP_MARK_MODE", &profile.mode);
    std::env::set_var(
        "CFP_MARK_TUNNEL",
        crate::core::token_tunnel_id(token).unwrap_or_default(),
    );
    std::env::set_var(
        "CFP_MARK_CONFIG",
        config_path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let launched = run_elevated(if install {
        ARG_SERVICE_INSTALL
    } else {
        ARG_SERVICE_UNINSTALL
    });
    for key in [
        "CFP_TUNNEL_TOKEN",
        "CFP_CLOUDFLARED",
        "CFP_MARK_ID",
        "CFP_MARK_NAME",
        "CFP_MARK_MODE",
        "CFP_MARK_TUNNEL",
        "CFP_MARK_CONFIG",
    ] {
        std::env::remove_var(key);
    }
    let result_file = launched?;
    wait_result(&result_file)
}

#[cfg(not(windows))]
pub fn elevate_service(
    _install: bool,
    _cloudflared: &str,
    _token: &str,
    _profile: &crate::config::Profile,
    _config_path: Option<&std::path::Path>,
) -> Result<String, String> {
    Err(crate::i18n::t("error.windows_only"))
}

/// 以管理员身份启动/停止/重启已有服务；非管理员时弹 UAC。
#[cfg(windows)]
pub fn elevate_service_control(action: &str) -> Result<String, String> {
    let arg = match action {
        "start" => ARG_SERVICE_START,
        "stop" => ARG_SERVICE_STOP,
        _ => ARG_SERVICE_RESTART,
    };
    let result_file = run_elevated(arg)?;
    wait_result(&result_file)
}

#[cfg(not(windows))]
pub fn elevate_service_control(_action: &str) -> Result<String, String> {
    Err(crate::i18n::t("error.windows_only"))
}

/// 统一入口：管理员直接执行，否则走 UAC 助手。
#[cfg(windows)]
pub fn control_service(action: &str) -> Result<String, String> {
    if is_admin() {
        let (r, done) = match action {
            "start" => (crate::cloudflared::service_start(), "service.started"),
            "stop" => (crate::cloudflared::service_stop(), "service.stopped"),
            _ => (crate::cloudflared::service_restart(), "service.restarted"),
        };
        r.map(|_| crate::i18n::t(done))
    } else {
        elevate_service_control(action)
    }
}

#[cfg(not(windows))]
pub fn control_service(_action: &str) -> Result<String, String> {
    Err(crate::i18n::t("error.windows_only"))
}

/// 本地托管隧道的服务安装/凭据同步（同样走提权）。
#[cfg(windows)]
pub fn elevate_local_service(
    sync_only: bool,
    cloudflared: &str,
    profile: &crate::config::Profile,
    cert: &std::path::Path,
    creds: &std::path::Path,
) -> Result<String, String> {
    // 只把安装需要的字段传过去，不携带任何令牌。
    let mut safe = profile.clone();
    safe.token_enc = String::new();
    let profile_json = serde_json::to_string(&safe).map_err(|e| e.to_string())?;

    let exe = absolute_exe(cloudflared)?;
    std::env::set_var("CFP_CLOUDFLARED", exe.to_string_lossy().to_string());
    std::env::set_var("CFP_LOCAL_PROFILE", profile_json);
    std::env::set_var("CFP_CERT_SRC", cert.to_string_lossy().to_string());
    std::env::set_var("CFP_CREDS_SRC", creds.to_string_lossy().to_string());
    std::env::set_var("CFP_TUNNEL_ID", profile.local.tunnel_id.trim());
    let launched = run_elevated(if sync_only {
        ARG_SERVICE_SYNC_LOCAL
    } else {
        ARG_SERVICE_INSTALL_LOCAL
    });
    for key in [
        "CFP_CLOUDFLARED",
        "CFP_LOCAL_PROFILE",
        "CFP_CERT_SRC",
        "CFP_CREDS_SRC",
        "CFP_TUNNEL_ID",
    ] {
        std::env::remove_var(key);
    }
    let result_file = launched?;
    wait_result(&result_file)
}

#[cfg(not(windows))]
pub fn elevate_local_service(
    _sync_only: bool,
    _cloudflared: &str,
    _profile: &crate::config::Profile,
    _cert: &std::path::Path,
    _creds: &std::path::Path,
) -> Result<String, String> {
    Err(crate::i18n::t("error.windows_only"))
}
