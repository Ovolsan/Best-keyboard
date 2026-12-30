//! Значок в области уведомлений и всплывающие сообщения.

use crate::config::Color;
use crate::render::{Gfx, Rect, Surface};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, IDI_APPLICATION, LoadIconW};

const ID: u32 = 1;

pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    callback: u32,
    added: bool,
}

impl Tray {
    pub fn new(hwnd: HWND, callback: u32, gfx: &Gfx) -> Tray {
        let icon = resource_icon().or_else(|_| make_icon(gfx)).or_else(|_| unsafe { LoadIconW(None, IDI_APPLICATION) }).unwrap_or_default();
        let mut tray = Tray { hwnd, icon, callback, added: false };
        tray.add();
        tray
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            ..Default::default()
        }
    }

    /// Добавляет значок (и заново — после перезапуска Проводника).
    pub fn add(&mut self) {
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        d.uCallbackMessage = self.callback;
        d.hIcon = self.icon;
        copy(&mut d.szTip, "Best keyboard");
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &d) }.as_bool();
    }

    pub fn notify(&self, title: &str, text: &str, warning: bool) {
        let mut d = self.data();
        d.uFlags = NIF_INFO;
        d.dwInfoFlags = if warning { NIIF_WARNING } else { NIIF_INFO };
        copy(&mut d.szInfoTitle, title);
        copy(&mut d.szInfo, text);
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&mut self) {
        if self.added {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
            self.added = false;
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        unsafe {
            let _ = DestroyIcon(self.icon);
        }
    }
}

/// Копирует строку в поле фиксированной длины, обрезая её при необходимости.
fn copy(dst: &mut [u16], s: &str) {
    let units: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..units.len()].copy_from_slice(&units);
    dst[units.len()] = 0;
}

/// Значок программы из ресурсов exe (assets/icon.ico) в размере значка трея.
fn resource_icon() -> windows::core::Result<HICON> {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXSMICON, SM_CYSMICON};
    unsafe {
        let module = GetModuleHandleW(None)?;
        let h = LoadImageW(
            Some(module.into()),
            windows::core::PCWSTR(1 as _),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )?;
        Ok(HICON(h.0))
    }
}

/// Запасной значок (если в exe нет ресурса): тёмная клавиатура с тремя рядами клавиш.
fn make_icon(gfx: &Gfx) -> windows::core::Result<HICON> {
    let mut s = Surface::new(gfx)?;
    s.paint(gfx, 32, 32, |p| {
        p.round_rect(Rect { l: 1.0, t: 4.0, r: 31.0, b: 28.0 }, 5.0, Color::rgba(0x032E3DFF));
        let key = Color::rgba(0xCBE6FAFF);
        for row in 0..2 {
            for col in 0..4 {
                let l = 5.0 + col as f32 * 6.0;
                let t = 8.0 + row as f32 * 6.0;
                p.round_rect(Rect { l, t, r: l + 4.5, b: t + 4.0 }, 1.0, key);
            }
        }
        p.round_rect(Rect { l: 9.0, t: 20.0, r: 23.0, b: 24.0 }, 1.0, key);
    })?;
    s.to_icon()
}
