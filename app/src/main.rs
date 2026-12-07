// No console window in release builds; debug builds keep it for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod devices;
mod logger;
mod model;
mod pages;
mod shell;
mod screencast;
mod store;
mod theme_file;
mod theme;
mod tray;
mod widgets;

use gpui::{
    prelude::*, px, size, App, Application, Bounds, KeyBinding, TitlebarOptions,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations, WindowOptions,
};

use shell::{CloseOverlay, NextPage, PrevPage, SaveTheme, Shell, ToggleHelp};

fn main() {
    logger::init();
    if tray::already_running() {
        return; // the running one shows its window
    }
    log::info!("trcc {} started", env!("CARGO_PKG_VERSION"));
    // started by the logon task: stay in the tray
    let hidden = std::env::args().any(|a| a == "--tray");
    std::thread::spawn(autostart::refresh);
    Application::new().run(move |cx: &mut App| {
        widgets::text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("ctrl-tab", NextPage, None),
            KeyBinding::new("ctrl-shift-tab", PrevPage, None),
            KeyBinding::new("f1", ToggleHelp, None),
            KeyBinding::new("secondary-s", SaveTheme, None),
            KeyBinding::new("escape", CloseOverlay, Some("Shell")),
        ]);

        let bounds = Bounds::centered(None, size(px(1480.), px(860.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("TRCC".into()),
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                window_background: WindowBackgroundAppearance::Blurred,
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(1240.), px(760.))),
                app_id: Some("trcc".into()),
                show: !hidden,
                ..Default::default()
            },
            |window, cx| {
                set_window_icon(window);
                if let Some(h) = hwnd(window) {
                    tray::install(h);
                }
                // Alt+F4 and the taskbar's Close hide to the tray, like the close button
                window.on_window_should_close(cx, |_, _| {
                    tray::quit_requested() || {
                        tray::hide();
                        false
                    }
                });
                cx.new(|cx| Shell::new(window, cx))
            },
        )
        .expect("open main window");
        if !hidden {
            cx.activate(true);
        }
        // Exit from the tray menu (picked on the tray thread)
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
            if tray::quit_requested() {
                tray::remove();
                let _ = cx.update(|cx| cx.quit());
                break;
            }
        })
        .detach();
    });
}

/// Sets the window's own big and small icons from the exe's icon resource (id 1). GPUI only
/// sets the class icon, which the taskbar ignores for this window.
fn set_window_icon(window: &gpui::Window) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED,
        SM_CXICON, SM_CXSMICON, WM_SETICON,
    };
    let Some(hwnd) = hwnd(window) else { return };
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else { return };
    for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
        let px = unsafe { GetSystemMetrics(metric) };
        // SAFETY: resource id 1 is the icon build.rs embeds; LR_SHARED icons need no cleanup
        if let Ok(icon) =
            unsafe { LoadImageW(Some(module.into()), PCWSTR(1 as _), IMAGE_ICON, px, px, LR_SHARED) }
        {
            unsafe {
                SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

fn hwnd(window: &gpui::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return None };
    Some(windows::Win32::Foundation::HWND(h.hwnd.get() as _))
}
