//! Tray icon, as the original's NotifyIcon: left click shows or hides the window, right click
//! offers Show and Exit. Closing the window only hides it, so the devices keep running.
//! One instance per session: starting trcc again brings back the running one.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS: PCWSTR = w!("trcc_tray");
/// Tray icon events.
const CALLBACK: u32 = WM_APP + 1;
/// Sent by a second instance: show the window.
const SHOW: u32 = WM_APP + 2;
const ID_SHOW: usize = 1;
const ID_EXIT: usize = 2;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static TRAY: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static QUIT: AtomicBool = AtomicBool::new(false);

/// True when another trcc runs in this session; it has been asked to show its window.
pub fn already_running() -> bool {
    // SAFETY: plain Win32 calls; the mutex handle is kept open for the life of the process
    unsafe {
        let _mutex = CreateMutexW(None, false, w!("Local\\trcc-rs"));
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        if let Ok(other) = FindWindowW(CLASS, PCWSTR::null()) {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = PostMessageW(Some(other), SHOW, WPARAM(0), LPARAM(0));
        }
        true
    }
}

/// Adds the tray icon for the main window `main`, on its own thread.
pub fn install(main: HWND) {
    MAIN.store(main.0 as isize, Ordering::Relaxed);
    // SAFETY: the thread owns its window and message loop
    let _ = std::thread::Builder::new().name("tray".into()).spawn(|| unsafe { run() });
}

/// Exit was picked in the tray menu.
pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// Removes the icon now, so no dead icon is left in the tray after exit.
pub fn remove() {
    let tray = TRAY.load(Ordering::Relaxed);
    if tray != 0 {
        // SAFETY: the icon was added for this window and id
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data(HWND(tray as _)));
        }
    }
}

fn main_window() -> HWND {
    HWND(MAIN.load(Ordering::Relaxed) as _)
}

pub fn hide() {
    // SAFETY: hiding a window handle is safe even if it is stale
    unsafe {
        let _ = ShowWindow(main_window(), SW_HIDE);
    }
}

fn show() {
    let h = main_window();
    // SAFETY: as hide()
    unsafe {
        let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(h);
    }
}

unsafe fn data(h: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CALLBACK,
        ..Default::default()
    };
    if let Ok(module) = GetModuleHandleW(None) {
        let px = GetSystemMetrics(SM_CXSMICON);
        // icon id 1 from build.rs; LR_SHARED icons need no cleanup
        if let Ok(icon) = LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, px, px, LR_SHARED) {
            nid.hIcon = HICON(icon.0);
        }
    }
    for (d, s) in nid.szTip.iter_mut().zip("TRCC".encode_utf16()) {
        *d = s;
    }
    nid
}

unsafe fn run() {
    let Ok(module) = GetModuleHandleW(None) else { return };
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc_),
        hInstance: module.into(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    RegisterClassW(&class);
    // a hidden top-level window, not message-only: those miss the TaskbarCreated broadcast
    let Ok(h) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        CLASS,
        w!("TRCC"),
        WINDOW_STYLE(0),
        0,
        0,
        0,
        0,
        None,
        None,
        Some(module.into()),
        None,
    ) else {
        log::warn!("tray: cannot create its window");
        return;
    };
    TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
    TRAY.store(h.0 as isize, Ordering::Relaxed);
    let _ = Shell_NotifyIconW(NIM_ADD, &data(h));
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        CALLBACK => match lp.0 as u32 {
            WM_LBUTTONUP => {
                let m = main_window();
                if IsWindowVisible(m).as_bool() && !IsIconic(m).as_bool() {
                    hide()
                } else {
                    show()
                }
            }
            WM_RBUTTONUP => menu(h),
            _ => {}
        },
        SHOW => show(),
        // Explorer restarted: the icon is gone, add it again
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            let _ = Shell_NotifyIconW(NIM_ADD, &data(h));
        }
        _ => return DefWindowProcW(h, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe fn menu(h: HWND) {
    let Ok(m) = CreatePopupMenu() else { return };
    let _ = AppendMenuW(m, MF_STRING, ID_SHOW, w!("Show TRCC"));
    let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(m, MF_STRING, ID_EXIT, w!("Exit"));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    // without this the menu does not close when clicking elsewhere
    let _ = SetForegroundWindow(h);
    let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, None, h, None);
    let _ = DestroyMenu(m);
    match cmd.0 as usize {
        ID_SHOW => show(),
        ID_EXIT => QUIT.store(true, Ordering::Relaxed),
        _ => {}
    }
}
