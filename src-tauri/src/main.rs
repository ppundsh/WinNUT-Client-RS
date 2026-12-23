// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // The release workflow's self-check: decided before any window exists.
    use ups_client_lib::updater::{verify_update_cli, UPDATES};
    if let Some(code) = verify_update_cli(&UPDATES, std::env::args_os()) {
        std::process::exit(code);
    }
    ups_client_lib::run()
}
