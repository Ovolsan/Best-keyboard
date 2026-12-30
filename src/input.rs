//! Отправка нажатий в систему через SendInput.
//!
//! Программа помнит, какие клавиши она сейчас держит нажатыми, чтобы отпустить их
//! при выходе или аварии: иначе в системе «залипнет» Shift или Ctrl.

use crate::keys;
use std::sync::Mutex;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Метка наших событий в `dwExtraInfo` («BKEY»).
pub const TAG: usize = 0x424B_4559;

static HELD: Mutex<Vec<u16>> = Mutex::new(Vec::new());
/// Кнопки мыши, которые держит тачпад.
static BUTTONS: Mutex<Vec<Button>> = Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn flags(self, up: bool) -> MOUSE_EVENT_FLAGS {
        match (self, up) {
            (Button::Left, false) => MOUSEEVENTF_LEFTDOWN,
            (Button::Left, true) => MOUSEEVENTF_LEFTUP,
            (Button::Right, false) => MOUSEEVENTF_RIGHTDOWN,
            (Button::Right, true) => MOUSEEVENTF_RIGHTUP,
            (Button::Middle, false) => MOUSEEVENTF_MIDDLEDOWN,
            (Button::Middle, true) => MOUSEEVENTF_MIDDLEUP,
        }
    }
}

fn mouse_event(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: TAG },
        },
    }
}

fn key_event(vk: u16, up: bool) -> INPUT {
    let sc = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX) };
    let mut flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
    if sc & 0xFF00 == 0xE000 || keys::is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: (sc & 0xFF) as u16,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG,
            },
        },
    }
}

fn unicode_event(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: unit, dwFlags: flags, time: 0, dwExtraInfo: TAG },
        },
    }
}

fn send(events: &[INPUT]) {
    if !events.is_empty() {
        unsafe { SendInput(events, size_of::<INPUT>() as i32) };
    }
}

fn held() -> std::sync::MutexGuard<'static, Vec<u16>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn is_held(vk: u16) -> bool {
    held().contains(&vk)
}

pub fn press(vk: u16) {
    send(&[key_event(vk, false)]);
    let mut h = held();
    if !h.contains(&vk) {
        h.push(vk);
    }
}

pub fn release(vk: u16) {
    send(&[key_event(vk, true)]);
    held().retain(|&k| k != vk);
}

/// Нажимает сочетание. Клавиши, которые программа уже держит (зафиксированный Shift), не трогает.
pub fn combo(vks: &[u16]) {
    let keys: Vec<u16> = vks.iter().copied().filter(|&vk| !is_held(vk)).collect();
    let mut events: Vec<INPUT> = keys.iter().map(|&vk| key_event(vk, false)).collect();
    events.extend(keys.iter().rev().map(|&vk| key_event(vk, true)));
    send(&events);
}

/// Печатает текст символами Юникода — не зависит от раскладки. Перевод строки и Tab — обычными клавишами.
/// Длинный текст идёт кусками с паузой: на слабом компьютере программа не успевает разобрать
/// сотни знаков разом, и они путаются или теряются.
const TEXT_CHUNK: usize = 12;
const TEXT_PAUSE_MS: u32 = 12;

pub fn text(s: &str) {
    let chars: Vec<char> = s.chars().collect();
    for (n, chunk) in chars.chunks(TEXT_CHUNK).enumerate() {
        if n > 0 {
            unsafe { windows::Win32::System::Threading::Sleep(TEXT_PAUSE_MS) };
        }
        text_now(chunk);
    }
}

fn text_now(chars: &[char]) {
    let mut events = Vec::new();
    for &c in chars {
        match c {
            '\n' => events.extend([key_event(VK_RETURN.0, false), key_event(VK_RETURN.0, true)]),
            '\t' => events.extend([key_event(VK_TAB.0, false), key_event(VK_TAB.0, true)]),
            '\r' => {}
            _ => {
                let mut buf = [0u16; 2];
                for &unit in c.encode_utf16(&mut buf).iter() {
                    events.push(unicode_event(unit, false));
                    events.push(unicode_event(unit, true));
                }
            }
        }
    }
    send(&events);
}

/// Отпускает всё, что программа держит нажатым.
pub fn release_all() {
    let vks: Vec<u16> = held().drain(..).collect();
    let events: Vec<INPUT> = vks.iter().rev().map(|&vk| key_event(vk, true)).collect();
    send(&events);
    let buttons: Vec<Button> = BUTTONS.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect();
    for b in buttons {
        send(&[mouse_event(0, 0, 0, b.flags(true))]);
    }
}

// --- Мышь (тачпад) ---------------------------------------------------------------------------

pub fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|_| (p.x, p.y))
}

/// Переставить курсор без мышиного ввода: программы видят движение, но Windows не показывает
/// курсор, спрятанный касанием (иначе на каждом кадре касания он мигает — то стрелка, то форма окна).
pub fn cursor_to(x: i32, y: i32) {
    let (vx, vy, vw, vh) = desktop();
    unsafe {
        let _ = SetCursorPos(x.clamp(vx, vx + vw - 1), y.clamp(vy, vy + vh - 1));
    }
}

/// Курсор спрятан, потому что последним был ввод касанием (Windows прячет стрелку при касании).
pub fn cursor_hidden() -> bool {
    let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
    unsafe { GetCursorInfo(&mut ci) }.is_ok() && ci.flags.0 & CURSOR_SHOWING.0 == 0
}

/// Весь рабочий стол (все мониторы): левый верхний угол и размер.
fn desktop() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
        )
    }
}

/// Точка, прижатая к рабочему столу.
pub fn clamp_to_desktop(x: f32, y: f32) -> (f32, f32) {
    let (vx, vy, vw, vh) = desktop();
    (x.clamp(vx as f32, (vx + vw - 1) as f32), y.clamp(vy as f32, (vy + vh - 1) as f32))
}

/// Ставит курсор в точку экрана событием мыши: так он и двигается в программах, и снова
/// показывается, если Windows спрятала его из-за касания. Абсолютным положением — скорость
/// не зависит от настроек мыши Windows («повышенная точность» разгоняла бы относительный сдвиг).
pub fn mouse_move_to(x: i32, y: i32) {
    let (vx, vy, vw, vh) = desktop();
    let x = x.clamp(vx, vx + vw - 1);
    let y = y.clamp(vy, vy + vh - 1);
    // Нормированные координаты 0…65535 по всему виртуальному рабочему столу (все мониторы).
    let nx = ((x - vx) as i64 * 65535 / (vw - 1) as i64) as i32;
    let ny = ((y - vy) as i64 * 65535 / (vh - 1) as i64) as i32;
    send(&[mouse_event(nx, ny, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
}

pub fn mouse_down(b: Button) {
    send(&[mouse_event(0, 0, 0, b.flags(false))]);
    let mut held = BUTTONS.lock().unwrap_or_else(|e| e.into_inner());
    if !held.contains(&b) {
        held.push(b);
    }
}

pub fn mouse_up(b: Button) {
    send(&[mouse_event(0, 0, 0, b.flags(true))]);
    BUTTONS.lock().unwrap_or_else(|e| e.into_inner()).retain(|&x| x != b);
}

pub fn click(b: Button) {
    send(&[mouse_event(0, 0, 0, b.flags(false)), mouse_event(0, 0, 0, b.flags(true))]);
}

/// Колесо: `delta` в единицах WHEEL_DELTA (120 — один щелчок колеса); `horizontal` — вбок.
pub fn wheel(delta: i32, horizontal: bool) {
    if delta != 0 {
        send(&[mouse_event(0, 0, delta, if horizontal { MOUSEEVENTF_HWHEEL } else { MOUSEEVENTF_WHEEL })]);
    }
}
