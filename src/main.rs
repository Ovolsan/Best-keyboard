//! Best keyboard — экранная клавиатура и панели кнопок для Windows со свайпами.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action;
mod app;
mod config;
mod gesture;
mod input;
mod keys;
mod panel;
mod render;
mod tray;

use std::path::PathBuf;

fn main() {
    // При аварии отпускаем всё, что держали нажатым, чтобы в системе не залип Shift или Ctrl.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        input::release_all();
        default_hook(info);
    }));
    if let Err(e) = app::run(config_dir()) {
        app::fatal(&format!("Не удалось запустить Best keyboard:\n{e}"));
    }
}

/// Папка настроек: `--config <путь>` или `config` рядом с программой.
fn config_dir() -> PathBuf {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--config"
            && let Some(path) = args.next()
        {
            return PathBuf::from(path);
        }
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("config")))
        .unwrap_or_else(|| PathBuf::from("config"))
}
