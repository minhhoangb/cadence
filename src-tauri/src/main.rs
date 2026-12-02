// Bản release không bật cửa sổ console đen.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod finance;
mod notebook;

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

const MAIN: &str = "main";
const HOTKEY: &str = "ctrl+shift+space";
/// Tham số mà Windows truyền vào khi tự khởi động: chỉ hiện icon khay, không mở cửa sổ.
const HIDDEN_ARG: &str = "--hidden";

/// Chặn việc tạo 2 cửa sổ cùng lúc khi bấm phím tắt liên tục.
static CREATING: AtomicBool = AtomicBool::new(false);
fn finance_qa() -> bool {
    #[cfg(debug_assertions)]
    {
        finance::qa::enabled()
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Hiện cửa sổ chính; nếu đã bị hủy thì tạo lại.
fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        if finance_qa() {
            return;
        }
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    if CREATING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    // Tạo WebView2 ngay trong handler sự kiện có thể bị treo trên Windows, nên tạo ở luồng riêng.
    std::thread::spawn(move || {
        let result = WebviewWindowBuilder::new(&app, MAIN, WebviewUrl::App("index.html".into()))
            .title("Cadence")
            .inner_size(1100.0, 720.0)
            .min_inner_size(760.0, 500.0)
            .center()
            .visible(!finance_qa())
            .build();
        match result {
            Ok(w) => {
                if !finance_qa() {
                    let _ = w.set_focus();
                }
            }
            Err(e) => eprintln!("Could not create the window: {e}"),
        }
        CREATING.store(false, Ordering::SeqCst);
    });
}

/// Ẩn về khay bằng cách HỦY cửa sổ (không chỉ giấu đi): giải phóng toàn bộ WebView2,
/// chỉ còn lại tiến trình Rust nhỏ giữ icon khay và phím tắt.
fn hide_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(MAIN) {
        let _ = w.close();
    }
}

fn toggle_main(app: &AppHandle) {
    match app.get_webview_window(MAIN) {
        Some(w)
            if w.is_visible().unwrap_or(false)
                && !w.is_minimized().unwrap_or(false)
                && w.is_focused().unwrap_or(false) =>
        {
            hide_main(app)
        }
        _ => show_main(app),
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open (Ctrl+Shift+Space)", true, None::<&str>)?;
    let autostart_on = app.autolaunch().is_enabled().unwrap_or(false);
    let autostart = CheckMenuItem::with_id(
        app,
        "autostart",
        "Start with Windows",
        true,
        autostart_on,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &autostart, &separator, &quit])?;

    let autostart_item = autostart.clone();
    let icon = app
        .default_window_icon()
        .cloned()
        .expect("missing app icon in src-tauri/icons");

    TrayIconBuilder::with_id("tray")
        .icon(icon)
        .tooltip("Cadence")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "autostart" => {
                // Mục có dấu tick tự đổi trạng thái khi bấm; ta chỉ cần làm theo.
                let want = autostart_item.is_checked().unwrap_or(false);
                let manager = app.autolaunch();
                let _ = if want {
                    manager.enable()
                } else {
                    manager.disable()
                };
            }
            "quit" => {
                app.state::<finance::workers::Workers>().stop();
                app.exit(0)
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Lần chạy đầu tiên của bản release: bật tự khởi động. Sau đó tôn trọng lựa chọn trong menu khay.
/// (Không làm ở bản dev, để không ghi đường dẫn file debug vào danh sách khởi động của Windows.)
#[cfg(not(debug_assertions))]
fn enable_autostart_first_run(app: &AppHandle) {
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    let marker = dir.join("autostart-initialized");
    if marker.exists() {
        return;
    }
    let _ = app.autolaunch().enable();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(&marker, b"1");
}

fn main() {
    let app = tauri::Builder::default()
        .manage(agent::BridgeState::default())
        .manage(finance::FinanceState::default())
        .manage(finance::workers::Workers::default())
        .invoke_handler(tauri::generate_handler![
            notebook::notebook_metadata,
            notebook::notebook_open_url,
            agent::agent_ready,
            agent::agent_reply,
            finance::finance_query,
            finance::finance_mutate,
            finance::agent_api::finance_agent,
            finance::finance_connect
        ])
        .on_window_event(|window, event| {
            if window.label() == MAIN && matches!(event, tauri::WindowEvent::Destroyed) {
                window
                    .state::<agent::BridgeState>()
                    .ready
                    .store(false, Ordering::SeqCst);
            }
        })
        // Phải đăng ký đầu tiên: mở app lần nữa thì chỉ hiện cửa sổ cũ, không chạy thêm bản mới.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app)
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![HIDDEN_ARG]),
        ))
        .setup(|app| {
            let handle = app.handle().clone();
            #[cfg(debug_assertions)]
            finance::qa::enable(&handle).map_err(|_| {
                std::io::Error::other(
                    "Native QA requires the dedicated Finance QA identifier and directory.",
                )
            })?;

            handle.plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(|app, _shortcut, event| {
                        if event.state() == ShortcutState::Pressed {
                            toggle_main(app);
                        }
                    })
                    .build(),
            )?;
            // Phím tắt có thể đã bị app khác chiếm: báo lỗi nhưng app vẫn chạy bình thường.
            if let Err(e) = handle.global_shortcut().register(HOTKEY) {
                eprintln!("Could not register shortcut {HOTKEY}: {e}");
            }

            build_tray(&handle)?;
            handle
                .state::<finance::workers::Workers>()
                .start(handle.clone());
            #[cfg(debug_assertions)]
            finance::qa::start(handle.clone());
            if let Err(error) = agent::start(&handle) {
                eprintln!("Could not start agent endpoint: {error}");
            }

            #[cfg(not(debug_assertions))]
            enable_autostart_first_run(&handle);

            if !std::env::args().any(|a| a == HIDDEN_ARG) {
                show_main(&handle);
            }
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not start Cadence");

    app.run(|app, event| {
        if matches!(event, RunEvent::Exit) {
            app.state::<finance::workers::Workers>().stop();
        }
        // Đóng cửa sổ cuối cùng không được thoát app: app tiếp tục sống ở khay.
        // Chỉ "Thoát hẳn" trong menu khay (có mã thoát) mới thoát thật.
        if let RunEvent::ExitRequested {
            code: None, api, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}
