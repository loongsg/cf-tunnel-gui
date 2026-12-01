//! 系统托盘：隐藏消息窗口 + Shell_NotifyIcon + 右键菜单。

use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    StartLast,
    Stop,
    Exit,
}

static SENDER: OnceLock<Mutex<Option<Sender<TrayAction>>>> = OnceLock::new();
static REPAINTER: OnceLock<Mutex<Option<eframe::egui::Context>>> = OnceLock::new();
#[cfg(windows)]
static TRAY_HWND: OnceLock<isize> = OnceLock::new();

/// 注册 egui 上下文，用于在托盘线程里主动唤醒一次重绘。
///
/// 窗口隐藏后 Windows 不再产生重绘消息，eframe 就不会继续跑帧，`tray_rx` 也就
/// 永远没人消费——这是“托盘点了没反应”的根因。所以托盘动作必须自己触发重绘。
pub fn set_ctx(ctx: &eframe::egui::Context) {
    if let Some(slot) = REPAINTER.get() {
        *slot.lock().unwrap() = Some(ctx.clone());
        return;
    }
    *REPAINTER.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(ctx.clone());
}

#[cfg_attr(not(windows), allow(dead_code))]
fn request_repaint() {
    if let Some(slot) = REPAINTER.get() {
        if let Some(ctx) = slot.lock().unwrap().as_ref() {
            ctx.request_repaint();
        }
    }
}

#[cfg(windows)]
pub fn spawn(tx: Sender<TrayAction>) {
    *SENDER.get_or_init(|| Mutex::new(None)).lock().unwrap() = Some(tx);
    std::thread::spawn(move || unsafe { run_message_loop() });
}

#[cfg(not(windows))]
pub fn spawn(_tx: Sender<TrayAction>) {}

#[cfg(windows)]
unsafe fn run_message_loop() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let instance = GetModuleHandleW(std::ptr::null());
    let class_name = to_wide("CFPTrayWindow");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: std::ptr::null_mut(),
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    if RegisterClassW(&wc) == 0 {
        return;
    }
    let hwnd = CreateWindowExW(
        0,
        class_name.as_ptr(),
        to_wide("CFPTray").as_ptr(),
        0,
        0,
        0,
        0,
        0,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        instance,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return;
    }
    let _ = TRAY_HWND.set(hwnd as isize);

    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = LoadIconW(instance, 1 as *const u16);
    if nid.hIcon.is_null() {
        nid.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION as *const u16);
    }
    fill_tip(&mut nid.szTip, &crate::i18n::t("tray.tooltip"));
    Shell_NotifyIconW(NIM_ADD, &nid);

    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

#[cfg(windows)]
fn fill_tip(buf: &mut [u16; 128], text: &str) {
    let mut v: Vec<u16> = text.encode_utf16().take(126).collect();
    v.push(0);
    buf[..v.len()].copy_from_slice(&v);
}

#[cfg(windows)]
fn to_wide(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut v: Vec<u16> = std::ffi::OsStr::new(s).encode_wide().collect();
    v.push(0);
    v
}

#[cfg(windows)]
fn send(action: TrayAction) {
    // 1) 直接在托盘线程里把窗口拉起来：不依赖 eframe 是否会跑帧。
    crate::winutil::show_main_window();
    // 2) 再投递给主线程，让应用状态（隐藏标志、退出确认等）跟着一致。
    if let Some(slot) = SENDER.get() {
        if let Some(tx) = slot.lock().unwrap().as_ref() {
            let _ = tx.send(action);
        }
    }
    // 3) 窗口隐藏时没有重绘消息，必须显式请求一帧，否则主线程收不到消息。
    request_repaint();
}

#[cfg(windows)]
const WM_APP: u32 = 0x8000;
#[cfg(windows)]
const WM_TRAY: u32 = 0x8000 + 1;
#[cfg(windows)]
const ID_SHOW: u32 = 1001;
#[cfg(windows)]
const ID_START: u32 = 1002;
#[cfg(windows)]
const ID_STOP: u32 = 1003;
#[cfg(windows)]
const ID_EXIT: u32 = 1004;

#[cfg(windows)]
unsafe extern "system" fn wndproc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIM_DELETE, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    match msg {
        WM_TRAY => {
            match lparam as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => send(TrayAction::Show),
                WM_RBUTTONUP => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

#[cfg(windows)]
pub fn set_tooltip(text: &str) {
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_TIP, NIM_MODIFY, NOTIFYICONDATAW};
    let Some(&hwnd) = TRAY_HWND.get() else { return };
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd as *mut _;
    nid.uID = 1;
    nid.uFlags = NIF_TIP;
    fill_tip(&mut nid.szTip, text);
    unsafe {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

#[cfg(not(windows))]
pub fn set_tooltip(_text: &str) {}

#[cfg(windows)]
unsafe fn show_menu(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let menu = CreatePopupMenu();
    let items = [
        (ID_SHOW, crate::i18n::t("tray.show")),
        (ID_START, crate::i18n::t("tray.start_last")),
        (ID_STOP, crate::i18n::t("tray.stop")),
    ];
    for (id, text) in items {
        AppendMenuW(menu, MF_STRING, id as usize, to_wide(&text).as_ptr());
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(
        menu,
        MF_STRING,
        ID_EXIT as usize,
        to_wide(&crate::i18n::t("tray.exit")).as_ptr(),
    );

    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    ) as u32;
    DestroyMenu(menu);
    PostMessageW(hwnd, WM_NULL, 0, 0);

    match cmd {
        ID_SHOW => send(TrayAction::Show),
        ID_START => send(TrayAction::StartLast),
        ID_STOP => send(TrayAction::Stop),
        ID_EXIT => send(TrayAction::Exit),
        _ => {}
    }
}
