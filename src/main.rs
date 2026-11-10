//! Best keyboard — экранная клавиатура и панели кнопок для Windows со свайпами.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod action;
mod app;
mod autostart;
mod config;
mod editor;
mod gesture;
mod import;
mod input;
mod keys;
mod panel;
mod render;
mod sound;
mod tray;
mod winutil;

use std::path::PathBuf;

/// Ключи запуска:
/// `--config <папка>` — где настройки; `--edit` — открыть редактор
/// (`--panel <id>`, `--key <номер>`, `--settings`).
struct Args {
    config: PathBuf,
    edit: bool,
    panel: Option<String>,
    key: Option<usize>,
    settings: bool,
}

fn args() -> Args {
    let mut a = Args { config: default_config(), edit: false, panel: None, key: None, settings: false };
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        match arg.to_string_lossy().as_ref() {
            "--config" => {
                if let Some(p) = it.next() {
                    a.config = PathBuf::from(p);
                }
            }
            "--edit" => a.edit = true,
            "--panel" => a.panel = it.next().map(|s| s.to_string_lossy().into_owned()),
            "--key" => a.key = it.next().and_then(|s| s.to_string_lossy().parse().ok()),
            "--settings" => a.settings = true,
            _ => {}
        }
    }
    a
}

fn main() {
    let a = args();
    if a.edit {
        let opts = editor::Options { dir: a.config, panel: a.panel, key: a.key, settings: a.settings };
        if let Err(e) = editor::run(opts) {
            app::fatal(&format!("Не удалось открыть редактор:\n{e}"));
        }
        return;
    }
    // При аварии отпускаем всё, что держали нажатым, чтобы в системе не залип Shift или Ctrl.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        input::release_all();
        default_hook(info);
    }));
    if let Err(e) = app::run(a.config) {
        app::fatal(&format!("Не удалось запустить Best keyboard:\n{e}"));
    }
}

/// Папка `config` рядом с программой.
fn default_config() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("config")))
        .unwrap_or_else(|| PathBuf::from("config"))
}
