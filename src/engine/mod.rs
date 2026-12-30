//! Общий движок панели — без окон и системных вызовов, один для Windows и Android:
//! касания и жесты (`touch`), модификаторы (`mods`), вид кнопок (`look` → список рисования `draw`).
//! Система передаёт касания и выполняет то, что движок вернул: действия, таймеры, перетаскивание.

pub mod autocap;
pub mod draw;
pub mod look;
pub mod mods;
pub mod touch;

/// Раскладка, по которой подписываются кнопки: язык, включён ли Shift и что печатает клавиша.
pub trait Layout {
    /// Язык заглавными: "EN", "RU".
    fn lang(&self) -> &str;
    fn shift(&self) -> bool;
    /// Подпись клавиши: служебное имя или символ, который она напечатает (с Shift или без).
    fn key(&self, vk: u16, shift: bool) -> String;
}

/// Раскладка по таблицам `keys::char_for` — для систем, где раскладка — сама клавиатура (Android).
pub struct TableLayout {
    pub lang: String,
    pub shift: bool,
    pub caps: bool,
}

impl Layout for TableLayout {
    fn lang(&self) -> &str {
        &self.lang
    }

    fn shift(&self) -> bool {
        self.shift
    }

    fn key(&self, vk: u16, shift: bool) -> String {
        crate::keys::name_label(vk)
            .or_else(|| crate::keys::char_for(vk, &self.lang, shift, self.caps))
            .unwrap_or_else(|| format!("#{vk}"))
    }
}
