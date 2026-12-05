//! Имена клавиш, виртуальные коды и подписи на кнопках.
//!
//! Коды — виртуальные клавиши Windows (просто числа): файлы панелей общие для Windows и Android.
//! Подпись буквы по раскладке системы — только на Windows (`Labels`), на Android — таблицы `char_for`.

/// Коды клавиш с теми же именами, что в Windows (`VK_RETURN`…), но без самой Windows.
pub mod vk {
    #[allow(non_camel_case_types)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct VIRTUAL_KEY(pub u16);

    pub const VK_BACK: VIRTUAL_KEY = VIRTUAL_KEY(0x08);
    pub const VK_TAB: VIRTUAL_KEY = VIRTUAL_KEY(0x09);
    pub const VK_RETURN: VIRTUAL_KEY = VIRTUAL_KEY(0x0D);
    pub const VK_SHIFT: VIRTUAL_KEY = VIRTUAL_KEY(0x10);
    pub const VK_CONTROL: VIRTUAL_KEY = VIRTUAL_KEY(0x11);
    pub const VK_MENU: VIRTUAL_KEY = VIRTUAL_KEY(0x12);
    pub const VK_PAUSE: VIRTUAL_KEY = VIRTUAL_KEY(0x13);
    pub const VK_CAPITAL: VIRTUAL_KEY = VIRTUAL_KEY(0x14);
    pub const VK_ESCAPE: VIRTUAL_KEY = VIRTUAL_KEY(0x1B);
    pub const VK_SPACE: VIRTUAL_KEY = VIRTUAL_KEY(0x20);
    pub const VK_PRIOR: VIRTUAL_KEY = VIRTUAL_KEY(0x21);
    pub const VK_NEXT: VIRTUAL_KEY = VIRTUAL_KEY(0x22);
    pub const VK_END: VIRTUAL_KEY = VIRTUAL_KEY(0x23);
    pub const VK_HOME: VIRTUAL_KEY = VIRTUAL_KEY(0x24);
    pub const VK_LEFT: VIRTUAL_KEY = VIRTUAL_KEY(0x25);
    pub const VK_UP: VIRTUAL_KEY = VIRTUAL_KEY(0x26);
    pub const VK_RIGHT: VIRTUAL_KEY = VIRTUAL_KEY(0x27);
    pub const VK_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(0x28);
    pub const VK_SNAPSHOT: VIRTUAL_KEY = VIRTUAL_KEY(0x2C);
    pub const VK_INSERT: VIRTUAL_KEY = VIRTUAL_KEY(0x2D);
    pub const VK_DELETE: VIRTUAL_KEY = VIRTUAL_KEY(0x2E);
    pub const VK_LWIN: VIRTUAL_KEY = VIRTUAL_KEY(0x5B);
    pub const VK_RWIN: VIRTUAL_KEY = VIRTUAL_KEY(0x5C);
    pub const VK_APPS: VIRTUAL_KEY = VIRTUAL_KEY(0x5D);
    pub const VK_NUMPAD0: VIRTUAL_KEY = VIRTUAL_KEY(0x60);
    pub const VK_NUMPAD7: VIRTUAL_KEY = VIRTUAL_KEY(0x67);
    pub const VK_NUMPAD9: VIRTUAL_KEY = VIRTUAL_KEY(0x69);
    pub const VK_MULTIPLY: VIRTUAL_KEY = VIRTUAL_KEY(0x6A);
    pub const VK_ADD: VIRTUAL_KEY = VIRTUAL_KEY(0x6B);
    pub const VK_SUBTRACT: VIRTUAL_KEY = VIRTUAL_KEY(0x6D);
    pub const VK_DECIMAL: VIRTUAL_KEY = VIRTUAL_KEY(0x6E);
    pub const VK_DIVIDE: VIRTUAL_KEY = VIRTUAL_KEY(0x6F);
    pub const VK_F1: VIRTUAL_KEY = VIRTUAL_KEY(0x70);
    pub const VK_F5: VIRTUAL_KEY = VIRTUAL_KEY(0x74);
    pub const VK_F24: VIRTUAL_KEY = VIRTUAL_KEY(0x87);
    pub const VK_NUMLOCK: VIRTUAL_KEY = VIRTUAL_KEY(0x90);
    pub const VK_SCROLL: VIRTUAL_KEY = VIRTUAL_KEY(0x91);
    pub const VK_LSHIFT: VIRTUAL_KEY = VIRTUAL_KEY(0xA0);
    pub const VK_RSHIFT: VIRTUAL_KEY = VIRTUAL_KEY(0xA1);
    pub const VK_LCONTROL: VIRTUAL_KEY = VIRTUAL_KEY(0xA2);
    pub const VK_RCONTROL: VIRTUAL_KEY = VIRTUAL_KEY(0xA3);
    pub const VK_LMENU: VIRTUAL_KEY = VIRTUAL_KEY(0xA4);
    pub const VK_RMENU: VIRTUAL_KEY = VIRTUAL_KEY(0xA5);
    pub const VK_VOLUME_MUTE: VIRTUAL_KEY = VIRTUAL_KEY(0xAD);
    pub const VK_VOLUME_DOWN: VIRTUAL_KEY = VIRTUAL_KEY(0xAE);
    pub const VK_VOLUME_UP: VIRTUAL_KEY = VIRTUAL_KEY(0xAF);
    pub const VK_MEDIA_NEXT_TRACK: VIRTUAL_KEY = VIRTUAL_KEY(0xB0);
    pub const VK_MEDIA_PREV_TRACK: VIRTUAL_KEY = VIRTUAL_KEY(0xB1);
    pub const VK_MEDIA_STOP: VIRTUAL_KEY = VIRTUAL_KEY(0xB2);
    pub const VK_MEDIA_PLAY_PAUSE: VIRTUAL_KEY = VIRTUAL_KEY(0xB3);
    pub const VK_OEM_1: VIRTUAL_KEY = VIRTUAL_KEY(0xBA);
    pub const VK_OEM_PLUS: VIRTUAL_KEY = VIRTUAL_KEY(0xBB);
    pub const VK_OEM_COMMA: VIRTUAL_KEY = VIRTUAL_KEY(0xBC);
    pub const VK_OEM_MINUS: VIRTUAL_KEY = VIRTUAL_KEY(0xBD);
    pub const VK_OEM_PERIOD: VIRTUAL_KEY = VIRTUAL_KEY(0xBE);
    pub const VK_OEM_2: VIRTUAL_KEY = VIRTUAL_KEY(0xBF);
    pub const VK_OEM_3: VIRTUAL_KEY = VIRTUAL_KEY(0xC0);
    pub const VK_OEM_4: VIRTUAL_KEY = VIRTUAL_KEY(0xDB);
    pub const VK_OEM_5: VIRTUAL_KEY = VIRTUAL_KEY(0xDC);
    pub const VK_OEM_6: VIRTUAL_KEY = VIRTUAL_KEY(0xDD);
    pub const VK_OEM_7: VIRTUAL_KEY = VIRTUAL_KEY(0xDE);
    pub const VK_OEM_102: VIRTUAL_KEY = VIRTUAL_KEY(0xE2);
}

use vk::*;
#[cfg(windows)]
use windows::Win32::Globalization::LCIDToLocaleName;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, HKL, MAPVK_VK_TO_VSC, MapVirtualKeyExW, ToUnicodeEx,
};
#[cfg(windows)]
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
#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub struct Labels {
    pub hkl: HKL,
    pub shift: bool,
    pub caps: bool,
    pub lang: String,
}

#[cfg(windows)]
impl Labels {
    /// Читает раскладку окна, в которое идёт ввод (фокус активного окна, а не само окно: у программ
    /// со встроенным браузером язык меняется только у него). Если активно наше окно (меню),
    /// раскладка не меняется.
    pub fn read(prev: Option<&Labels>, own_pid: u32, shift_latched: bool) -> Labels {
        let hkl = unsafe {
            let fg = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if fg.is_invalid() || pid == own_pid {
                prev.map(|p| p.hkl).unwrap_or_else(|| GetKeyboardLayout(0))
            } else {
                GetKeyboardLayout(GetWindowThreadProcessId(crate::winutil::input_window(), None))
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

/// Подписи кнопок в общем движке — по раскладке активного окна Windows.
#[cfg(windows)]
impl crate::engine::Layout for Labels {
    fn lang(&self) -> &str {
        &self.lang
    }

    fn shift(&self) -> bool {
        self.shift
    }

    fn key(&self, vk: u16, shift: bool) -> String {
        if shift == self.shift {
            Labels::key(self, vk)
        } else {
            Labels { shift, ..self.clone() }.key(vk)
        }
    }
}

/// «RU», «EN», «UK» — по языку раскладки.
#[cfg(windows)]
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

// --- Раскладки без Windows -----------------------------------------------------------------------
//
// На Android раскладка — сама клавиатура, поэтому символ клавиши берётся из таблиц:
// что печатает физическая клавиша в EN, RU и UK, без Shift и с Shift.

/// Языки, для которых есть таблицы.
pub const LANGS: [&str; 3] = ["EN", "RU", "UK"];

const RU_ROW: &str = "йцукенгшщзфывапролдячсмить";
const UK_ROW: &str = "йцукенгшщзфівапролдячсмить";
const EN_ROW: &str = "qwertyuiopasdfghjklzxcvbnm";

/// Символ клавиши в раскладке `lang` (EN, RU, UK); `None` — клавиша ничего не печатает.
pub fn char_for(vk: u16, lang: &str, shift: bool, caps: bool) -> Option<String> {
    let v = VIRTUAL_KEY(vk);
    if v == VK_SPACE {
        return Some(" ".into());
    }
    if (VK_NUMPAD0.0..=VK_NUMPAD0.0 + 9).contains(&vk) {
        return Some(((b'0' + (vk - VK_NUMPAD0.0) as u8) as char).to_string());
    }
    let pad = match v {
        VK_ADD => Some("+"),
        VK_SUBTRACT => Some("-"),
        VK_MULTIPLY => Some("*"),
        VK_DIVIDE => Some("/"),
        VK_DECIMAL => Some("."),
        _ => None,
    };
    if let Some(p) = pad {
        return Some(p.into());
    }
    let lang = lang.to_uppercase();
    let (cyr, uk) = (lang == "RU" || lang == "UK", lang == "UK");
    if (0x41..=0x5A).contains(&vk) {
        let i = EN_ROW.find((vk as u8 + 32) as char)?;
        let c = if cyr { (if uk { UK_ROW } else { RU_ROW }).chars().nth(i)? } else { (vk as u8 + 32) as char };
        return Some(if shift ^ caps { c.to_uppercase().collect() } else { c.to_string() });
    }
    if (0x30..=0x39).contains(&vk) {
        let d = (vk - 0x30) as usize;
        if !shift {
            return Some(((vk as u8) as char).to_string());
        }
        let row = if cyr { ")!\"№;%:?*(" } else { ")!@#$%^&*(" };
        return row.chars().nth(d).map(|c| c.to_string());
    }
    let pair = if cyr {
        match v {
            VK_OEM_1 => "жЖ",
            VK_OEM_PLUS => "=+",
            VK_OEM_COMMA => "бБ",
            VK_OEM_MINUS => "-_",
            VK_OEM_PERIOD => "юЮ",
            VK_OEM_2 => ".,",
            VK_OEM_3 => if uk { "'₴" } else { "ёЁ" },
            VK_OEM_4 => "хХ",
            VK_OEM_5 => if uk { "ґҐ" } else { "\\/" },
            VK_OEM_6 => if uk { "їЇ" } else { "ъЪ" },
            VK_OEM_7 => if uk { "єЄ" } else { "эЭ" },
            VK_OEM_102 => "\\/",
            _ => return None,
        }
    } else {
        match v {
            VK_OEM_1 => ";:",
            VK_OEM_PLUS => "=+",
            VK_OEM_COMMA => ",<",
            VK_OEM_MINUS => "-_",
            VK_OEM_PERIOD => ".>",
            VK_OEM_2 => "/?",
            VK_OEM_3 => "`~",
            VK_OEM_4 => "[{",
            VK_OEM_5 | VK_OEM_102 => "\\|",
            VK_OEM_6 => "]}",
            VK_OEM_7 => "'\"",
            _ => return None,
        }
    };
    let mut it = pair.chars();
    let (lower, upper) = (it.next()?, it.next()?);
    // Буквы на знаковых клавишах (ж, х, ё…) тоже слушаются Caps Lock.
    let letter = lower.is_alphabetic() && lower.to_uppercase().next() == Some(upper);
    let up = if letter { shift ^ caps } else { shift };
    Some(if up { upper } else { lower }.to_string())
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
    fn layout_tables() {
        assert_eq!(char_for(b'Q' as u16, "EN", false, false).as_deref(), Some("q"));
        assert_eq!(char_for(b'Q' as u16, "RU", true, false).as_deref(), Some("Й"));
        assert_eq!(char_for(b'Q' as u16, "RU", true, true).as_deref(), Some("й"));
        assert_eq!(char_for(b'S' as u16, "UK", false, false).as_deref(), Some("і"));
        assert_eq!(char_for(b'2' as u16, "RU", true, false).as_deref(), Some("\""));
        assert_eq!(char_for(b'3' as u16, "RU", true, false).as_deref(), Some("№"));
        assert_eq!(char_for(VK_OEM_3.0, "RU", false, true).as_deref(), Some("Ё"));
        assert_eq!(char_for(VK_OEM_2.0, "RU", true, false).as_deref(), Some(","));
        assert_eq!(char_for(VK_OEM_6.0, "UK", true, false).as_deref(), Some("Ї"));
        assert_eq!(char_for(VK_ESCAPE.0, "EN", false, false), None);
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
