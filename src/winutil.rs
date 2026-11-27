//! Windows 平台杂项：单实例、开机自启、管理员检测、提权助手、服务安装。

use std::sync::{Mutex, OnceLock};

pub const WINDOW_TITLE: &str = "Cloudflare 隧道控制面板";

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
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
            let title = wide(WINDOW_TITLE);
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if !hwnd.is_null() {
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
    let title = wide(WINDOW_TITLE);
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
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
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        ) != 0
        {
            return Err("无法打开注册表 Run 键".into());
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
            return Err(format!("写入注册表失败（错误码 {rc}）"));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
pub fn set_autostart(_enabled: bool) -> Result<(), String> {
    Err("仅 Windows 支持".into())
}

// ---------- 服务安装（提权） ----------

pub const ARG_SERVICE_INSTALL: &str = "--service-install";
pub const ARG_SERVICE_UNINSTALL: &str = "--service-uninstall";

#[cfg(windows)]
pub fn service_helper_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let install = args.iter().any(|a| a == ARG_SERVICE_INSTALL);
    let uninstall = args.iter().any(|a| a == ARG_SERVICE_UNINSTALL);
    if !install && !uninstall {
        return None;
    }
    let cf = std::env::var("CFP_CLOUDFLARED").unwrap_or_default();
    let token = std::env::var("CFP_TUNNEL_TOKEN").unwrap_or_default();
    let result_file = std::env::var("CFP_RESULT_FILE").unwrap_or_default();

    let result = if cf.trim().is_empty() {
        Err("未指定 cloudflared 路径".to_string())
    } else if install {
        if token.trim().is_empty() {
            Err("未提供隧道令牌".into())
        } else {
            crate::cloudflared::run_capture(
                &cf,
                &["service".into(), "install".into(), token],
                &[],
            )
            .map(|_| "服务安装成功".to_string())
        }
    } else {
        crate::cloudflared::run_capture(&cf, &["service".into(), "uninstall".into()], &[])
            .map(|_| "服务已卸载".to_string())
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

/// 以管理员身份执行服务安装/卸载，并等待结果。
#[cfg(windows)]
pub fn elevate_service(install: bool, cloudflared: &str, token: &str) -> Result<String, String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let result_file = crate::config::config_dir().join("service-result.json");
    let _ = std::fs::remove_file(&result_file);

    std::env::set_var("CFP_CLOUDFLARED", cloudflared);
    std::env::set_var("CFP_TUNNEL_TOKEN", token);
    std::env::set_var("CFP_RESULT_FILE", result_file.to_string_lossy().to_string());

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let op = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let arg = wide(if install {
        ARG_SERVICE_INSTALL
    } else {
        ARG_SERVICE_UNINSTALL
    });

    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            arg.as_ptr(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    std::env::remove_var("CFP_TUNNEL_TOKEN");
    if (rc as isize) <= 32 {
        return Err(format!(
            "提权被取消或失败（ShellExecute 返回 {}）",
            rc as isize
        ));
    }

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        if let Ok(text) = std::fs::read_to_string(&result_file) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                let ok = v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false);
                let msg = v
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("未知结果")
                    .to_string();
                let _ = std::fs::remove_file(&result_file);
                return if ok { Ok(msg) } else { Err(msg) };
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err("等待服务安装结果超时（可能仍在后台执行，请稍后刷新状态）".into())
}

#[cfg(not(windows))]
pub fn elevate_service(_install: bool, _cloudflared: &str, _token: &str) -> Result<String, String> {
    Err("仅 Windows 支持".into())
}
