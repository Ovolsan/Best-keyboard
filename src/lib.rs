//! Best keyboard: общая часть для Windows и Android и платформенные модули.
//!
//! Общее: настройки и панели (`config`), действия (`action`), жесты (`gesture`), имена клавиш
//! (`keys`), импорт (`import`), редактор (`editor`), проверка обновлений (`update`). Только Windows:
//! окна панелей, ввод, трей, отрисовка Direct2D, звук, автозапуск. Только Android: вход в редактор
//! и связь с Java (`android`).
//! Под Android библиотека собирается так: `cargo rustc --lib --crate-type cdylib --target aarch64-linux-android`.

pub mod action;
pub mod config;
pub mod editor;
pub mod engine;
pub mod gesture;
pub mod icons;
pub mod import;
pub mod keys;
pub mod update;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod autostart;
#[cfg(windows)]
pub mod input;
#[cfg(windows)]
pub mod panel;
#[cfg(windows)]
pub mod render;
#[cfg(windows)]
pub mod sound;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod winutil;

#[cfg(target_os = "android")]
mod android;
