//! Имена клавиш, виртуальные коды и подписи на кнопках.

use windows::Win32::Globalization::LCIDToLocaleName;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Разбирает имя клавиши: `ctrl`, `f5`, `a`, `с` (русская буква — та же физическая клавиша), `vk:233`.
pub fn parse(name: &str) -> Option<u16> {
    let n = name.trim().to_lowercase();
    let vk = match n.as_str() {
        "shift" | "lshift" => VK_LSHIFT,
        "rshift" => VK_RSHIFT,
        "ctrl" | "control" | "lctrl" => VK_LCONTROL,
        "rctrl" => VK_RCONTROL,
        "alt" | "lalt" => VK_LMENU,
        "ralt" | "altgr" => VK_RMENU,
        "win" | "lwin" => VK_LWIN,
        "rwin" => VK_RWIN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "space" => VK_SPACE,
        "backspace" | "bksp" | "back" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pgup" | "pageup" => VK_PRIOR,
        "pgdn" | "pagedown" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "caps" | "capslock" => VK_CAPITAL,
        "numlock" => VK_NUMLOCK,
        "scrolllock" => VK_SCROLL,
        "printscreen" | "prtsc" => VK_SNAPSHOT,
        "pause" => VK_PAUSE,
        "apps" | "contextmenu" => VK_APPS,
        "volup" => VK_VOLUME_UP,
        "voldown" => VK_VOLUME_DOWN,
        "mute" => VK_VOLUME_MUTE,
        "play" | "playpause" => VK_MEDIA_PLAY_PAUSE,
        "next" => VK_MEDIA_NEXT_TRACK,
        "prev" => VK_MEDIA_PREV_TRACK,
        "stop" => VK_MEDIA_STOP,
        "num+" => VK_ADD,
        "num-" => VK_SUBTRACT,
        "num*" => VK_MULTIPLY,
        "num/" => VK_DIVIDE,
        "num." => VK_DECIMAL,
        "plus" => VK_OEM_PLUS,
        "minus" => VK_OEM_MINUS,
        _ => return parse_other(&n),
    };
    Some(vk.0)
}

fn parse_other(n: &str) -> Option<u16> {
    if let Some(code) = n.strip_prefix("vk:") {
        return code.trim().parse().ok();
    }
    if let Some(d) = n.strip_prefix("num").and_then(|r| r.parse::<u16>().ok())
        && d <= 9
    {
        return Some(VK_NUMPAD0.0 + d);
    }
    if let Some(d) = n.strip_prefix('f').and_then(|r| r.parse::<u16>().ok())
        && (1..=24).contains(&d)
    {
        return Some(VK_F1.0 + d - 1);
    }
    let mut chars = n.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    let vk = match c {
        'a'..='z' | '0'..='9' => return Some(c.to_ascii_uppercase() as u16),
        ';' | 'ж' => VK_OEM_1,
        '=' => VK_OEM_PLUS,
        ',' | 'б' => VK_OEM_COMMA,
        '-' => VK_OEM_MINUS,
        '.' | 'ю' => VK_OEM_PERIOD,
        '/' => VK_OEM_2,
        '`' | 'ё' => VK_OEM_3,
        '[' | 'х' => VK_OEM_4,
        '\\' => VK_OEM_5,
        ']' | 'ъ' => VK_OEM_6,
        '\'' | 'э' => VK_OEM_7,
        _ => return russian_letter(c),
    };
    Some(vk.0)
}

/// Русская буква → латинская буква на той же клавише (раскладка ЙЦУКЕН).
fn russian_letter(c: char) -> Option<u16> {
    const RU: &str = "йцукенгшщзфывапролдячсмитьжэхъбюё";
    const EN: &str = "qwertyuiopasdfghjklzxcvbnm";
    let i = RU.chars().position(|r| r == c)?;
    EN.chars().nth(i).map(|e| e.to_ascii_uppercase() as u16)
}

pub fn is_modifier(vk: u16) -> bool {
    matches!(
        VIRTUAL_KEY(vk),
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN
    )
}

pub fn is_delete(vk: u16) -> bool {
    matches!(VIRTUAL_KEY(vk), VK_BACK | VK_DELETE)
}

/// Клавиша печатает символ: буква, цифра, знак, пробел, цифровой блок.
pub fn is_char_key(vk: u16) -> bool {
    matches!(vk, 0x30..=0x39 | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2) || vk == VK_SPACE.0
}

pub fn is_shift(vk: u16) -> bool {
    matches!(VIRTUAL_KEY(vk), VK_SHIFT | VK_LSHIFT | VK_RSHIFT)
}

/// Клавиши, которым нужен флаг «расширенная» (стрелки, правые модификаторы и т.п.).
pub fn is_extended(vk: u16) -> bool {
    matches!(
        VIRTUAL_KEY(vk),
        VK_RCONTROL
            | VK_RMENU
            | VK_LWIN
            | VK_RWIN
            | VK_APPS
            | VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_DIVIDE
            | VK_NUMLOCK
            | VK_SNAPSHOT
    )
}

/// Подпись для служебной клавиши. Для букв, цифр и знаков — `None`: их подпись зависит от раскладки.
pub fn name_label(vk: u16) -> Option<String> {
    let v = VIRTUAL_KEY(vk);
    if (VK_F1.0..=VK_F24.0).contains(&vk) {
        return Some(format!("F{}", vk - VK_F1.0 + 1));
    }
    if (VK_NUMPAD0.0..=VK_NUMPAD9.0).contains(&vk) {
        return Some((vk - VK_NUMPAD0.0).to_string());
    }
    let s = match v {
        VK_ESCAPE => "Esc",
        VK_TAB => "Tab",
        VK_RETURN => "Enter",
        VK_SPACE => "",
        VK_BACK => "⌫",
        VK_DELETE => "Del",
        VK_INSERT => "Ins",
        VK_HOME => "Home",
        VK_END => "End",
        VK_PRIOR => "PgUp",
        VK_NEXT => "PgDn",
        VK_UP => "↑",
        VK_DOWN => "↓",
        VK_LEFT => "←",
        VK_RIGHT => "→",
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => "Shift",
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => "Ctrl",
        VK_MENU | VK_LMENU | VK_RMENU => "Alt",
        VK_LWIN | VK_RWIN => "Win",
        VK_APPS => "☰",
        VK_CAPITAL => "Caps",
        VK_NUMLOCK => "Num",
        VK_SCROLL => "Scroll",
        VK_SNAPSHOT => "PrtSc",
        VK_PAUSE => "Pause",
        VK_VOLUME_UP => "🔊",
        VK_VOLUME_DOWN => "🔉",
        VK_VOLUME_MUTE => "🔇",
        VK_MEDIA_PLAY_PAUSE => "⏯",
        VK_MEDIA_NEXT_TRACK => "⏭",
        VK_MEDIA_PREV_TRACK => "⏮",
        VK_MEDIA_STOP => "⏹",
        VK_ADD => "+",
        VK_SUBTRACT => "−",
        VK_MULTIPLY => "×",
        VK_DIVIDE => "÷",
        VK_DECIMAL => ".",
        _ => return None,
    };
    Some(s.to_string())
}

/// Подпись латиницей — для сочетаний вроде `Ctrl+C`, в любой раскладке.
pub fn latin_label(vk: u16) -> String {
    if let Some(s) = name_label(vk) {
        return if s.is_empty() { "Space".into() } else { s };
    }
    let c = match VIRTUAL_KEY(vk) {
        VK_OEM_1 => ';',
        VK_OEM_PLUS => '=',
        VK_OEM_COMMA => ',',
        VK_OEM_MINUS => '-',
        VK_OEM_PERIOD => '.',
        VK_OEM_2 => '/',
        VK_OEM_3 => '`',
        VK_OEM_4 => '[',
        VK_OEM_5 => '\\',
        VK_OEM_6 => ']',
        VK_OEM_7 => '\'',
        _ if (0x30..=0x39).contains(&vk) || (0x41..=0x5A).contains(&vk) => vk as u8 as char,
        _ => return format!("#{vk}"),
    };
    c.to_string()
}

/// Короткое обозначение модификатора для подписей свайпов: `^C`, `⇧Tab`.
pub fn short_modifier(vk: u16) -> &'static str {
    match VIRTUAL_KEY(vk) {
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => "⇧",
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => "^",
        VK_MENU | VK_LMENU | VK_RMENU => "Alt",
        VK_LWIN | VK_RWIN => "Win",
        _ => "",
    }
}

/// Что сейчас влияет на подписи букв: раскладка активного окна, Shift и Caps Lock.
#[derive(Clone, Debug, PartialEq)]
pub struct Labels {
    pub hkl: HKL,
    pub shift: bool,
    pub caps: bool,
    pub lang: String,
}

impl Labels {
    /// Читает раскладку активного окна. Если активно наше окно (меню), раскладка не меняется.
    pub fn read(prev: Option<&Labels>, own_pid: u32, shift_latched: bool) -> Labels {
        let hkl = unsafe {
            let fg = GetForegroundWindow();
            let mut pid = 0u32;
            let tid = GetWindowThreadProcessId(fg, Some(&mut pid));
            if fg.is_invalid() || pid == own_pid {
                prev.map(|p| p.hkl).unwrap_or_else(|| GetKeyboardLayout(0))
            } else {
                GetKeyboardLayout(tid)
            }
        };
        let shift = shift_latched || unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0;
        let caps = unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0;
        let lang = match prev {
            Some(p) if p.hkl == hkl => p.lang.clone(),
            _ => lang_name(hkl),
        };
        Labels { hkl, shift, caps, lang }
    }

    /// Подпись клавиши: служебное имя или символ, который она напечатает в текущей раскладке.
    pub fn key(&self, vk: u16) -> String {
        name_label(vk)
            .or_else(|| self.char(vk))
            .unwrap_or_else(|| format!("#{vk}"))
    }

    fn char(&self, vk: u16) -> Option<String> {
        let mut state = [0u8; 256];
        if self.shift {
            state[VK_SHIFT.0 as usize] = 0x80;
        }
        if self.caps {
            state[VK_CAPITAL.0 as usize] = 0x01;
        }
        let mut buf = [0u16; 8];
        // Флаг 4: не трогать состояние клавиатуры системы (иначе ломаются «мёртвые» клавиши).
        let n = unsafe {
            let scan = MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_VSC, Some(self.hkl));
            ToUnicodeEx(vk as u32, scan, &state, &mut buf, 4, Some(self.hkl))
        };
        let len = match n {
            n if n > 0 => n as usize,
            n if n < 0 => 1,
            _ => return None,
        };
        let s = String::from_utf16_lossy(&buf[..len]);
        (!s.chars().any(char::is_control)).then_some(s)
    }
}

/// «RU», «EN», «UK» — по языку раскладки.
pub fn lang_name(hkl: HKL) -> String {
    let lcid = (hkl.0 as usize & 0xFFFF) as u32;
    let mut buf = [0u16; 85];
    let n = unsafe { LCIDToLocaleName(lcid, Some(&mut buf), 0) };
    if n <= 1 {
        return "??".into();
    }
    let name = String::from_utf16_lossy(&buf[..n as usize - 1]);
    name.split('-').next().unwrap_or("??").to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names() {
        assert_eq!(parse("Ctrl"), Some(VK_LCONTROL.0));
        assert_eq!(parse("f5"), Some(VK_F5.0));
        assert_eq!(parse("a"), Some(b'A' as u16));
        assert_eq!(parse("7"), Some(b'7' as u16));
        assert_eq!(parse("num7"), Some(VK_NUMPAD7.0));
        assert_eq!(parse("num+"), Some(VK_ADD.0));
        assert_eq!(parse("vk:233"), Some(233));
        assert_eq!(parse("["), Some(VK_OEM_4.0));
        assert_eq!(parse("неизвестно"), None);
    }

    #[test]
    fn russian_letters_map_to_same_keys() {
        assert_eq!(parse("с"), Some(b'C' as u16));
        assert_eq!(parse("в"), Some(b'D' as u16));
        assert_eq!(parse("й"), Some(b'Q' as u16));
        assert_eq!(parse("я"), Some(b'Z' as u16));
        assert_eq!(parse("х"), Some(VK_OEM_4.0));
    }
}
