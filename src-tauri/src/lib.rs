// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
mod autostart;
mod commands;
pub mod db;
pub mod nut;
pub mod shutdown;
pub mod update_core;
pub mod updater;

use commands::NutState;
use std::sync::Arc;
use tokio::sync::Mutex;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_log::Builder::default().build())
        .manage(NutState(Arc::new(Mutex::new(None)), Default::default()))
        .manage(commands::PollingState::default())
        .manage(updater::UpdateState::default())
        .manage(commands::ShutdownState::default())
        .setup(|app| {
            // Initialize Database
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("failed to get app data dir");
            std::fs::create_dir_all(&app_data_dir)?;
            let db = crate::db::NutDB::new(&app_data_dir);
            if let Err(e) = db.init() {
                eprintln!("Failed to init DB: {}", e);
            }
            app.manage(commands::DbState(Arc::new(Mutex::new(Some(db)))));

            // English defaults; the frontend replaces them with the UI language on start-up
            // (command `set_tray_labels`).
            let show_item = MenuItem::with_id(app, "show", "Show Main Window", true, None::<&str>)?;
            let hide_item = MenuItem::with_id(app, "hide", "Hide to Tray", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Exit Application", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&show_item, &hide_item, &quit_item])?;
            app.manage(commands::TrayMenuState {
                show: show_item,
                hide: hide_item,
                quit: quit_item,
            });

            let _tray = TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&tray_menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "quit" => {
                        app.exit(0);
                    }
                    "show" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    "hide" => {
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.hide();
                        }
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
                        let app = tray.app_handle();
                        if let Some(window) = app.get_webview_window("main") {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                })
                .build(app)?;

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connect_nut,
            commands::start_background_polling,
            commands::trigger_system_stop,
            commands::abort_system_stop,
            commands::scan_nut_network,
            commands::list_ups_on_server,
            commands::list_ups_commands,
            commands::run_ups_command,
            commands::get_chart_data,
            commands::get_history_stats,
            commands::clean_history_data,
            commands::set_tray_labels,
            commands::test_nut_connection,
            commands::get_power_capabilities,
            autostart::autostart_status,
            autostart::set_autostart,
            updater::check_update,
            updater::download_update,
            updater::install_update,
            updater::discard_update
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|app, event| {
            // The process ends without dropping the state: delete a download that still waits.
            if let tauri::RunEvent::Exit = event {
                app.state::<updater::UpdateState>().discard();
            }
        });
}
