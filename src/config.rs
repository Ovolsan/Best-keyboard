//! Файлы настроек: общие настройки, панели и сохранённое положение окон.
//!
//! ```text
//! config/
//!   settings.toml   — шрифт, цвета, чувствительность жестов
//!   state.toml      — где стоят панели и какие показаны (пишет программа)
//!   panels/*.toml   — по файлу на панель; имя файла = id панели
//! ```

use crate::action::{self, Action};
use crate::gesture::Dir;
use crate::keys;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    /// `0xRRGGBBAA`
    pub const fn rgba(v: u32) -> Color {
        Color {
            r: ((v >> 24) & 0xFF) as f32 / 255.0,
            g: ((v >> 16) & 0xFF) as f32 / 255.0,
            b: ((v >> 8) & 0xFF) as f32 / 255.0,
            a: (v & 0xFF) as f32 / 255.0,
        }
    }

    pub fn parse(s: &str) -> Option<Color> {
        let hex = s.trim().strip_prefix('#')?;
        let v = u32::from_str_radix(hex, 16).ok()?;
        match hex.len() {
            6 => Some(Color::rgba(v << 8 | 0xFF)),
            8 => Some(Color::rgba(v)),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Color, D::Error> {
        let s = String::deserialize(d)?;
        Color::parse(&s).ok_or_else(|| D::Error::custom(format!("цвет «{s}»: нужен вид #RRGGBB или #RRGGBBAA")))
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub font: String,
    pub bold: bool,
    /// Сколько нужно провести пером или мышью, чтобы нажатие стало свайпом, в долях ячейки.
    pub swipe_distance: f32,
    /// То же для пальца: палец толще и дрожит сильнее.
    pub swipe_distance_touch: f32,
    pub long_press_ms: u32,
    pub repeat_interval_ms: u32,
    pub double_tap_ms: u32,
    /// Шаг слайдера по умолчанию: через сколько долей ячейки повторяется действие.
    pub slide_step: f32,
    /// Круговые жесты по клавишам.
    pub circles: bool,
    /// На сколько градусов нужно обвести, чтобы жест засчитался кругом.
    pub circle_degrees: f32,
    /// Перетаскиваемая панель прилипает к краям экрана и других панелей.
    pub snap: bool,
    /// Наборы панелей: имя → id панелей.
    pub sets: BTreeMap<String, Vec<String>>,
    /// Звук нажатий на панелях.
    pub sound: bool,
    /// Громкость звуков программы, 0–100.
    pub sound_volume: u32,
    /// Свои WAV-файлы (путь от папки настроек); пусто — встроенный щелчок, `none` — без звука.
    pub sound_key: String,
    pub sound_delete: String,
    pub sound_system: String,
    /// Заглавная сама: Shift на одно нажатие в начале новой строки и после «. », «? », «! ».
    pub auto_shift: bool,
    /// Значок клавиатуры возле текстового курсора.
    pub caret_icon: bool,
    /// Через сколько секунд значок прячется (0 — не прятать).
    pub caret_icon_timeout: f32,
    /// Какую панель открывает значок.
    pub caret_icon_panel: String,
    /// Ставить открытую панель под курсором (иначе — на её обычное место).
    pub caret_panel_near: bool,
    /// Размер значка, точки.
    pub caret_icon_size: f32,
    /// `false` — внутри панелей отключаются «зажатие пером = правый клик», флики и круги-отклики Windows.
    pub pen_windows_gestures: bool,
    /// Раз в сутки спрашивать GitHub, нет ли новой версии: Windows — при запуске программы,
    /// Android — при открытии окна приложения.
    pub check_updates: bool,
    pub theme: Theme,
    /// Только для Android: на Windows не используется (там языки — раскладки системы).
    pub android: AndroidSettings,
}

/// Раздел `[android]` settings.toml: то, чего нет у Windows-версии.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AndroidSettings {
    /// Языки клавиатуры по порядку: переключаются свайпом по пробелу и кнопкой `lang`.
    pub langs: Vec<String>,
    /// Высота рядов панели внизу экрана, проценты.
    pub height: u32,
    /// Плавающие панели вместо одной внизу во всю ширину.
    pub floating: bool,
    pub vibrate: bool,
    /// В полях для чисел — панель `numpad`.
    pub numpad_auto: bool,
    /// Первая панель; пусто — как у значка у курсора (`caret_icon_panel`).
    pub start_panel: String,
    /// Панели поверх экрана: коснулись поля ввода — клавиатура появляется сама, ушли — прячется.
    pub keyboard_on_focus: bool,
}

impl Default for AndroidSettings {
    fn default() -> AndroidSettings {
        AndroidSettings {
            langs: vec!["EN".into(), "RU".into()],
            height: 100,
            floating: false,
            vibrate: true,
            numpad_auto: true,
            start_panel: String::new(),
            keyboard_on_focus: true,
        }
    }
}

impl AndroidSettings {
    /// Языки без повторов и пустых, в верхнем регистре; хотя бы один.
    pub fn lang_list(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in &self.langs {
            let l = l.trim().to_uppercase();
            if !l.is_empty() && !out.contains(&l) {
                out.push(l);
            }
        }
        if out.is_empty() {
            out.push("EN".into());
        }
        out
    }
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            font: "Segoe UI".into(),
            bold: false,
            swipe_distance: 0.4,
            swipe_distance_touch: 0.5,
            long_press_ms: 450,
            repeat_interval_ms: 40,
            double_tap_ms: 350,
            slide_step: 0.25,
            circles: true,
            circle_degrees: 300.0,
            snap: true,
            sets: BTreeMap::new(),
            sound: false,
            sound_volume: 40,
            sound_key: String::new(),
            sound_delete: String::new(),
            sound_system: String::new(),
            auto_shift: false,
            caret_icon: true,
            caret_icon_timeout: 4.0,
            caret_icon_panel: "keyboard".into(),
            caret_panel_near: false,
            caret_icon_size: 34.0,
            pen_windows_gestures: false,
            check_updates: true,
            theme: Theme::default(),
            android: AndroidSettings::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub background: Color,
    pub key: Color,
    pub key_accent: Color,
    pub key_hover: Color,
    pub key_pressed: Color,
    pub key_latched: Color,
    pub key_locked: Color,
    pub text: Color,
    pub text_pressed: Color,
    pub hint: Color,
    pub hint_active: Color,
    pub border: Color,
    /// Скругление клавиш в долях ячейки.
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Theme {
        Theme {
            background: Color::rgba(0x01202BFF),
            key: Color::rgba(0x032E3DFF),
            key_accent: Color::rgba(0x0A4F66FF),
            key_hover: Color::rgba(0x3F3F3FFF),
            key_pressed: Color::rgba(0xCBE6FAFF),
            key_latched: Color::rgba(0x5A848FFF),
            key_locked: Color::rgba(0xCBE6FAFF),
            text: Color::rgba(0xD5D5D5FF),
            text_pressed: Color::rgba(0x000000FF),
            hint: Color::rgba(0x8FB3BFFF),
            hint_active: Color::rgba(0xFFFFFFFF),
            border: Color::rgba(0x5A848FFF),
            radius: 0.12,
        }
    }
}

/// Где поставить панель при первом показе.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    #[default]
    Center,
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelDef {
    pub name: String,
    /// Размер ячейки при масштабе 100%, в точках.
    pub unit: f32,
    pub gap: f32,
    pub padding: f32,
    pub opacity: f32,
    pub background: bool,
    /// Не прятать кнопкой «показать/спрятать панели».
    pub pinned: bool,
    /// Показывать при первом запуске.
    pub visible: bool,
    pub place: Place,
    /// Своя чувствительность свайпа для этой панели (иначе — из общих настроек).
    pub swipe_distance: Option<f32>,
    /// Показывать панель, пока активна одна из этих программ (`krita.exe`, `*photoshop*`).
    pub apps: Vec<String>,
    /// Своя панель для раскладки: язык заглавными ("RU") → id панели. Включили этот язык —
    /// на месте этой панели показывается та.
    pub lang_panels: BTreeMap<String, String>,
    /// Эта панель — клавиатура для раскладки (язык заглавными): по ней редактор показывает символы.
    pub lang: Option<String>,
    pub keys: Vec<KeyDef>,
}

impl PanelDef {
    /// Подходит ли программа (имя exe) под список `apps`. Регистр не важен, `*` — любые символы.
    pub fn matches_app(&self, exe: &str) -> bool {
        let exe = exe.to_lowercase();
        self.apps.iter().any(|p| wildcard(&p.to_lowercase(), &exe))
    }

    /// Какую панель показывать вместо этой в раскладке `lang`; `None` — эту же.
    pub fn panel_for_lang(&self, lang: &str) -> Option<&str> {
        self.lang_panels.get(&lang.trim().to_uppercase()).map(String::as_str)
    }
}

/// Сравнение с шаблоном, где `*` — любая последовательность символов.
pub fn wildcard(pattern: &str, s: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == s;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !s.starts_with(first) || !s[first.len()..].ends_with(last) || s.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &s[first.len()..s.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

/// Слайдер: пока ведёте по клавише, действие повторяется через каждые `step` долей ячейки.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slider {
    pub left: Vec<Action>,
    pub right: Vec<Action>,
    pub up: Vec<Action>,
    pub down: Vec<Action>,
    pub step: Option<f32>,
}

impl Slider {
    pub fn horizontal(&self) -> bool {
        !self.left.is_empty() || !self.right.is_empty()
    }

    pub fn vertical(&self) -> bool {
        !self.up.is_empty() || !self.down.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KeyDef {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub label: Option<String>,
    pub tap: Vec<Action>,
    pub long: Vec<Action>,
    pub repeat: bool,
    pub swipes: [Option<Swipe>; 8],
    pub slider: Option<Slider>,
    /// Круг по часовой стрелке. Если не задан, у буквенных клавиш — та же клавиша с Shift.
    pub cw: Option<Vec<Action>>,
    /// Круг против часовой стрелки.
    pub ccw: Option<Vec<Action>>,
    pub accent: bool,
    pub round: bool,
    /// Размер шрифта в долях ячейки.
    pub font: Option<f32>,
    pub icon: Option<Icon>,
    /// Размер значка в долях меньшей стороны кнопки (иначе — сам по себе).
    pub icon_size: Option<f32>,
    /// Сдвиг значка от центра в долях кнопки: [вправо, вниз].
    pub icon_offset: [f32; 2],
    /// Что кнопка показывает и делает, пока включён Shift.
    pub shift: Option<Box<Layer>>,
    /// Свои слои для раскладок (язык "RU", "EN"…).
    pub langs: Vec<LangLayer>,
    /// Тачпад: кнопка водит курсор мыши; значение — скорость курсора.
    pub touchpad: Option<f32>,
}

/// Значок: символ шрифта значков Windows или своя картинка (путь от папки настроек).
#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Glyph(char),
    Image(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Swipe {
    pub actions: Vec<Action>,
    pub label: Option<String>,
    pub icon: Option<Icon>,
}

/// Слой кнопки (Shift или раскладка): заданное здесь заменяет обычное, остальное — как без слоя.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub label: Option<String>,
    pub icon: Option<Icon>,
    pub tap: Vec<Action>,
    pub swipes: [Option<Swipe>; 8],
}

/// Слой одной раскладки: свой обычный слой и свой слой Shift.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LangLayer {
    /// Язык раскладки заглавными: "RU", "EN", "UK".
    pub lang: String,
    pub base: Layer,
    pub shift: Option<Layer>,
}

/// Как выглядит кнопка: подпись, значок и действие, из которого берётся автоподпись.
pub struct Face<'a> {
    pub label: Option<&'a str>,
    pub icon: Option<&'a Icon>,
    pub tap: &'a [Action],
    /// Действие из слоя Shift — выполняется с отпущенным Shift.
    pub shifted: bool,
}

impl KeyDef {
    /// Слои, которые действуют сейчас, от самого частного: раскладка+Shift, Shift, раскладка.
    /// Второе значение — слой Shift (его действия выполняются с отпущенным Shift).
    /// Обычный слой кнопки в список не входит: он последний запасной.
    fn layers(&self, shift: bool, lang: &str) -> impl Iterator<Item = (&Layer, bool)> {
        let own = self.langs.iter().find(|l| l.lang.eq_ignore_ascii_case(lang));
        let lang_shift = own.and_then(|l| l.shift.as_ref()).filter(|_| shift).map(|l| (l, true));
        let common_shift = self.shift.as_deref().filter(|_| shift).map(|l| (l, true));
        lang_shift.into_iter().chain(common_shift).chain(own.map(|l| (&l.base, false)))
    }

    pub fn swipe(&self, d: Dir) -> Option<&Swipe> {
        self.swipes[d as usize].as_ref()
    }

    /// Свайп с учётом Shift и раскладки. Второе значение — взят ли он из слоя Shift.
    /// С Shift работают только свайпы слоёв Shift (своей раскладки и общего): не вписанный туда свайп
    /// с Shift ничего не делает, свайпы обычного слоя не подставляются.
    pub fn swipe_for(&self, d: Dir, shift: bool, lang: &str) -> Option<(&Swipe, bool)> {
        let found = self.layers(shift, lang).filter(|(_, sh)| *sh == shift).find_map(|(l, sh)| l.swipes[d as usize].as_ref().map(|s| (s, sh)));
        if shift {
            return found;
        }
        found.or_else(|| self.swipe(d).map(|s| (s, false)))
    }

    /// Нажатие с учётом Shift и раскладки. Второе значение — взято ли оно из слоя Shift.
    pub fn tap_for(&self, shift: bool, lang: &str) -> (&[Action], bool) {
        self.layers(shift, lang)
            .find(|(l, _)| !l.tap.is_empty())
            .map(|(l, sh)| (l.tap.as_slice(), sh))
            .unwrap_or((&self.tap, false))
    }

    /// Вид кнопки — из самого частного слоя, где задана подпись, значок или нажатие.
    pub fn face_for(&self, shift: bool, lang: &str) -> Face<'_> {
        let found = self.layers(shift, lang).find(|(l, _)| l.label.is_some() || l.icon.is_some() || !l.tap.is_empty());
        match found {
            Some((l, sh)) if !l.tap.is_empty() => Face { label: l.label.as_deref(), icon: l.icon.as_ref(), tap: &l.tap, shifted: sh },
            Some((l, _)) => {
                let (tap, shifted) = self.tap_for(shift, lang);
                Face { label: l.label.as_deref(), icon: l.icon.as_ref(), tap, shifted }
            }
            None => Face { label: self.label.as_deref(), icon: self.icon.as_ref(), tap: &self.tap, shifted: false },
        }
    }

    pub fn has_swipes(&self) -> bool {
        self.swipes.iter().any(Option::is_some)
    }

    pub fn has_swipes_for(&self, shift: bool, lang: &str) -> bool {
        Dir::ALL.into_iter().any(|d| self.swipe_for(d, shift, lang).is_some())
    }

    /// Что сделать на круговой жест; `None` — у клавиши нет кругового жеста.
    pub fn circle(&self, clockwise: bool) -> Option<Vec<Action>> {
        let explicit = if clockwise { &self.cw } else { &self.ccw };
        if let Some(a) = explicit {
            return Some(a.clone());
        }
        match self.tap.as_slice() {
            [Action::Keys(vks)] if clockwise && vks.len() == 1 && !keys::is_modifier(vks[0]) => {
                let shift = keys::parse("shift")?;
                Some(vec![Action::Keys(vec![shift, vks[0]])])
            }
            _ => None,
        }
    }

    /// Кнопка удерживает клавиши, пока её держат (`hold:`).
    pub fn holds(&self) -> Option<&[u16]> {
        match self.tap.as_slice() {
            [Action::Hold(vks)] => Some(vks),
            _ => None,
        }
    }
}

// --- Формат файлов ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelFile {
    name: Option<String>,
    #[serde(default = "d_unit")]
    unit: f32,
    #[serde(default = "d_gap")]
    gap: f32,
    #[serde(default = "d_padding")]
    padding: f32,
    #[serde(default = "d_one")]
    opacity: f32,
    #[serde(default = "d_true")]
    background: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    visible: bool,
    #[serde(default)]
    place: Place,
    swipe_distance: Option<f32>,
    #[serde(default)]
    apps: Vec<String>,
    /// `lang_panels = { ru = "keyboard ru" }`.
    #[serde(default)]
    lang_panels: BTreeMap<String, String>,
    lang: Option<String>,
    #[serde(default, rename = "key")]
    keys: Vec<KeyFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyFile {
    at: [f32; 2],
    #[serde(default = "d_size")]
    size: [f32; 2],
    label: Option<String>,
    tap: Option<ActionFile>,
    long: Option<ActionFile>,
    #[serde(default)]
    repeat: bool,
    n: Option<ActionFile>,
    ne: Option<ActionFile>,
    e: Option<ActionFile>,
    se: Option<ActionFile>,
    s: Option<ActionFile>,
    sw: Option<ActionFile>,
    w: Option<ActionFile>,
    nw: Option<ActionFile>,
    slider: Option<SliderFile>,
    cw: Option<ActionFile>,
    ccw: Option<ActionFile>,
    #[serde(default)]
    style: Style,
    #[serde(default)]
    shape: Shape,
    font: Option<f32>,
    icon: Option<String>,
    icon_size: Option<f32>,
    icon_offset: Option<[f32; 2]>,
    shift: Option<LayerFile>,
    /// Слои раскладок: `lang.ru = { nw = "text:ё", shift = { … } }`.
    lang: Option<std::collections::BTreeMap<String, LangFile>>,
    #[serde(default)]
    touchpad: bool,
    touchpad_speed: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LangFile {
    label: Option<String>,
    icon: Option<String>,
    tap: Option<ActionFile>,
    n: Option<ActionFile>,
    ne: Option<ActionFile>,
    e: Option<ActionFile>,
    se: Option<ActionFile>,
    s: Option<ActionFile>,
    sw: Option<ActionFile>,
    w: Option<ActionFile>,
    nw: Option<ActionFile>,
    shift: Option<LayerFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LayerFile {
    label: Option<String>,
    icon: Option<String>,
    tap: Option<ActionFile>,
    n: Option<ActionFile>,
    ne: Option<ActionFile>,
    e: Option<ActionFile>,
    se: Option<ActionFile>,
    s: Option<ActionFile>,
    sw: Option<ActionFile>,
    w: Option<ActionFile>,
    nw: Option<ActionFile>,
}

const IMAGE_EXTS: [&str; 9] = [".png", ".jpg", ".jpeg", ".bmp", ".ico", ".gif", ".tif", ".tiff", ".svg"];

/// `"E8C8"` (код значка), сам символ, или картинка: `"icons/кот.png"` / `"file:…"` (путь от папки настроек).
pub fn parse_icon(s: &str) -> Option<Icon> {
    let s = s.trim();
    if let Some(p) = s.strip_prefix("file:") {
        return Some(Icon::Image(p.trim().to_string()));
    }
    let lower = s.to_lowercase();
    if IMAGE_EXTS.iter().any(|e| lower.ends_with(e)) {
        return Some(Icon::Image(s.to_string()));
    }
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(Icon::Glyph(c));
    }
    let hex = s.trim_start_matches("U+").trim_start_matches("u+").trim_start_matches("0x");
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(Icon::Glyph)
}

fn icon_of(s: Option<&String>) -> Result<Option<Icon>, String> {
    match s {
        Some(s) => parse_icon(s).map(Some).ok_or_else(|| format!("значок «{s}»: нужен код (E8C8) или файл картинки")),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SliderFile {
    left: Option<ActionFile>,
    right: Option<ActionFile>,
    up: Option<ActionFile>,
    down: Option<ActionFile>,
    step: Option<f32>,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Style {
    #[default]
    Normal,
    Accent,
}

#[derive(Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Shape {
    #[default]
    Rect,
    Round,
}

/// `"ctrl+c"`, `["text:вс", "space"]` или `{ do = "ctrl+a", label = "Всё" }`.
#[derive(Deserialize)]
#[serde(untagged)]
enum ActionFile {
    Steps(Steps),
    Labeled {
        #[serde(rename = "do")]
        act: Steps,
        label: Option<String>,
        icon: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Steps {
    One(String),
    Many(Vec<String>),
}

fn d_unit() -> f32 {
    34.0
}
fn d_gap() -> f32 {
    3.0
}
fn d_padding() -> f32 {
    4.0
}
fn d_one() -> f32 {
    1.0
}
fn d_true() -> bool {
    true
}
fn d_size() -> [f32; 2] {
    [1.0, 1.0]
}

impl ActionFile {
    fn into_parts(self) -> (Steps, Option<String>, Option<String>) {
        match self {
            ActionFile::Steps(s) => (s, None, None),
            ActionFile::Labeled { act, label, icon } => (act, label, icon),
        }
    }
}

/// Восемь свайпов из полей n…nw.
fn parse_swipes(src: [Option<ActionFile>; 8], at: &dyn Fn(&str, String) -> String) -> Result<[Option<Swipe>; 8], String> {
    let mut swipes: [Option<Swipe>; 8] = Default::default();
    for (d, src) in Dir::ALL.into_iter().zip(src) {
        if let Some(a) = src {
            let (steps, label, icon) = a.into_parts();
            let actions = parse_steps(steps).map_err(|e| at(d.key(), e))?;
            let icon = icon_of(icon.as_ref()).map_err(|e| at(d.key(), e))?;
            swipes[d as usize] = Some(Swipe { actions, label, icon });
        }
    }
    Ok(swipes)
}

/// Слой из файла; `name` — как он называется в сообщениях об ошибках (`shift`, `lang.ru`).
fn parse_layer(s: LayerFile, name: &str, at: &dyn Fn(&str, String) -> String) -> Result<Layer, String> {
    let at_layer = |what: &str, e: String| at(&format!("{name}.{what}"), e);
    let tap = match s.tap {
        Some(a) => parse_steps(a.into_parts().0).map_err(|e| at_layer("tap", e))?,
        None => Vec::new(),
    };
    Ok(Layer {
        label: s.label,
        icon: icon_of(s.icon.as_ref()).map_err(|e| at_layer("icon", e))?,
        tap,
        swipes: parse_swipes([s.n, s.ne, s.e, s.se, s.s, s.sw, s.w, s.nw], &at_layer)?,
    })
}

fn parse_steps(steps: Steps) -> Result<Vec<Action>, String> {
    let list = match steps {
        Steps::One(s) => vec![s],
        Steps::Many(v) => v,
    };
    list.iter().map(|s| action::parse(s)).collect()
}

fn convert_panel(id: &str, f: PanelFile) -> Result<PanelDef, String> {
    let mut keys = Vec::with_capacity(f.keys.len());
    for (i, k) in f.keys.into_iter().enumerate() {
        let at = |what: &str, e: String| format!("кнопка №{} ({what}): {e}", i + 1);
        let tap = match k.tap {
            Some(a) => parse_steps(a.into_parts().0).map_err(|e| at("tap", e))?,
            None => Vec::new(),
        };
        let long = match k.long {
            Some(a) => parse_steps(a.into_parts().0).map_err(|e| at("long", e))?,
            None => Vec::new(),
        };
        let swipes = parse_swipes([k.n, k.ne, k.e, k.se, k.s, k.sw, k.w, k.nw], &at)?;
        let shift = k.shift.map(|s| parse_layer(s, "shift", &at)).transpose()?.map(Box::new);
        let mut langs = Vec::new();
        for (code, l) in k.lang.unwrap_or_default() {
            let name = format!("lang.{code}");
            let shift = l.shift.map(|s| parse_layer(s, &format!("{name}.shift"), &at)).transpose()?;
            let base = LayerFile { label: l.label, icon: l.icon, tap: l.tap, n: l.n, ne: l.ne, e: l.e, se: l.se, s: l.s, sw: l.sw, w: l.w, nw: l.nw };
            langs.push(LangLayer { lang: code.trim().to_uppercase(), base: parse_layer(base, &name, &at)?, shift });
        }
        let opt = |what: &str, a: Option<ActionFile>| -> Result<Option<Vec<Action>>, String> {
            a.map(|a| parse_steps(a.into_parts().0).map_err(|e| at(what, e))).transpose()
        };
        let cw = opt("cw", k.cw)?;
        let ccw = opt("ccw", k.ccw)?;
        let slider = match k.slider {
            Some(s) => {
                let slider = Slider {
                    left: opt("slider.left", s.left)?.unwrap_or_default(),
                    right: opt("slider.right", s.right)?.unwrap_or_default(),
                    up: opt("slider.up", s.up)?.unwrap_or_default(),
                    down: opt("slider.down", s.down)?.unwrap_or_default(),
                    step: s.step.map(|v| v.max(0.05)),
                };
                if !slider.horizontal() && !slider.vertical() {
                    return Err(at("slider", "нужно хотя бы одно из left, right, up, down".into()));
                }
                Some(slider)
            }
            None => None,
        };
        if k.size[0] <= 0.0 || k.size[1] <= 0.0 {
            return Err(at("size", "размер должен быть больше нуля".into()));
        }
        let icon = icon_of(k.icon.as_ref()).map_err(|e| at("icon", e))?;
        keys.push(KeyDef {
            x: k.at[0],
            y: k.at[1],
            w: k.size[0],
            h: k.size[1],
            label: k.label,
            tap,
            long,
            repeat: k.repeat,
            swipes,
            slider,
            cw,
            ccw,
            accent: k.style == Style::Accent,
            round: k.shape == Shape::Round,
            font: k.font,
            icon,
            icon_size: k.icon_size.map(|v| v.clamp(0.05, 2.0)),
            icon_offset: k.icon_offset.unwrap_or_default(),
            shift,
            langs,
            touchpad: k.touchpad.then(|| k.touchpad_speed.unwrap_or(1.0).clamp(0.1, 10.0)),
        });
    }
    Ok(PanelDef {
        name: f.name.unwrap_or_else(|| id.to_string()),
        unit: f.unit.clamp(8.0, 400.0),
        gap: f.gap.max(0.0),
        padding: f.padding.max(0.0),
        opacity: f.opacity.clamp(0.1, 1.0),
        background: f.background,
        pinned: f.pinned,
        visible: f.visible,
        place: f.place,
        swipe_distance: f.swipe_distance.map(|v| v.clamp(0.05, 3.0)),
        apps: f.apps,
        lang_panels: f.lang_panels.into_iter().map(|(l, id)| (l.trim().to_uppercase(), id)).collect(),
        lang: f.lang.map(|l| l.trim().to_uppercase()),
        keys,
    })
}

/// Разбирает текст файла панели — для проверки в редакторе.
pub fn parse_panel(id: &str, text: &str) -> Result<PanelDef, String> {
    let f: PanelFile = toml::from_str(text).map_err(|e| short(&e))?;
    convert_panel(id, f)
}

// --- Загрузка ----------------------------------------------------------------------------------

pub struct Loaded {
    pub settings: Settings,
    pub panels: Vec<(String, PanelDef)>,
    pub errors: Vec<String>,
}

/// Читает настройки и все панели. Сломанный файл не мешает остальным: ошибка попадает в `errors`.
pub fn load(dir: &Path) -> Loaded {
    let mut errors = Vec::new();
    let settings = match fs::read_to_string(dir.join("settings.toml")) {
        Ok(text) => toml::from_str(&text).unwrap_or_else(|e| {
            errors.push(format!("settings.toml: {}", short(&e)));
            Settings::default()
        }),
        Err(_) => Settings::default(),
    };
    let mut panels = Vec::new();
    for path in panel_files(dir) {
        let id = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let parsed = fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| toml::from_str::<PanelFile>(&text).map_err(|e| short(&e)))
            .and_then(|f| convert_panel(&id, f));
        match parsed {
            Ok(def) => panels.push((id, def)),
            Err(e) => errors.push(format!("{file}: {e}")),
        }
    }
    Loaded { settings, panels, errors }
}

fn panel_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir.join("panels"))
        .map(|rd| {
            rd.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}

fn short(e: &toml::de::Error) -> String {
    e.to_string().lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(" ")
}

/// Снимок времени изменения файлов: если он поменялся, настройки перечитываются.
pub fn fingerprint(dir: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let mut files = panel_files(dir);
    files.push(dir.join("settings.toml"));
    files
        .into_iter()
        .map(|p| {
            let t = fs::metadata(&p).and_then(|m| m.modified()).ok();
            (p, t)
        })
        .collect()
}

const DEFAULT_SETTINGS: &str = include_str!("../defaults/settings.toml");
const DEFAULT_PANELS: &[(&str, &str)] = &[
    ("keyboard.toml", include_str!("../defaults/panels/keyboard.toml")),
    ("keyboard mini.toml", include_str!("../defaults/panels/keyboard mini.toml")),
    ("numpad.toml", include_str!("../defaults/panels/numpad.toml")),
    ("base.toml", include_str!("../defaults/panels/base.toml")),
    ("float.toml", include_str!("../defaults/panels/float.toml")),
    ("touchpad.toml", include_str!("../defaults/panels/touchpad.toml")),
];
/// Картинки значков, на которые ссылаются панели по умолчанию.
const DEFAULT_ICONS: &[(&str, &[u8])] = &[("microsoft-windows.svg", include_bytes!("../defaults/icons/microsoft-windows.svg"))];

/// При первом запуске создаёт папку настроек с панелями по умолчанию.
pub fn ensure_defaults(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let settings = dir.join("settings.toml");
    if !settings.exists() {
        fs::write(settings, DEFAULT_SETTINGS)?;
    }
    let panels = dir.join("panels");
    if !panels.exists() {
        fs::create_dir_all(&panels)?;
        for (name, text) in DEFAULT_PANELS {
            fs::write(panels.join(name), text)?;
        }
    }
    // Значки дописываются и в старую папку настроек — не заменяя свои файлы.
    let icons = dir.join("icons");
    for (name, bytes) in DEFAULT_ICONS {
        let path = icons.join(name);
        if !path.exists() {
            fs::create_dir_all(&icons)?;
            fs::write(path, bytes)?;
        }
    }
    Ok(())
}

/// Короткий ключ папки настроек: одна копия программы и один редактор на папку.
pub fn dir_key(dir: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()).hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Добавляет или заменяет набор панелей в settings.toml, не трогая остальное (и комментарии).
pub fn write_set(dir: &Path, name: &str, ids: &[String]) -> Result<(), String> {
    let path = dir.join("settings.toml");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("settings.toml: {e}"))?;
    if !doc.contains_key("sets") {
        doc["sets"] = toml_edit::table();
    }
    let arr: toml_edit::Array = ids.iter().map(String::as_str).collect();
    doc["sets"][name] = toml_edit::value(arr);
    fs::write(&path, doc.to_string()).map_err(|e| format!("settings.toml: {e}"))
}

/// Имя файла панели из того, что набрал человек: без недопустимых в именах файлов символов,
/// без точек и пробелов по краям, строчными буквами. Пустая строка — ничего не осталось.
pub fn panel_id_from(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control())
        .collect();
    cleaned.trim().trim_matches('.').trim().to_lowercase()
}

/// Переименовывает файл панели `old` в `new` (уже очищенное имя) и чинит ссылки на неё: действия
/// `panel:` `show:` `hide:` `switch:` и `lang_panels` во всех панелях, `[sets]` и `start_panel` в
/// settings.toml, положение в state.toml. Комментарии в файлах сохраняются.
pub fn rename_panel(dir: &Path, old: &str, new: &str) -> Result<(), String> {
    let panels = dir.join("panels");
    if new.is_empty() {
        return Err("пустое имя файла".into());
    }
    let to = panels.join(format!("{new}.toml"));
    // На Windows имена без учёта регистра: «Base» → «base» — тот же файл, это не занято.
    if (to.exists() && !old.eq_ignore_ascii_case(new)) || panels.join(format!("{new}.toml.deleted")).exists() {
        return Err(format!("panels\\{new}.toml уже есть"));
    }
    fs::rename(panels.join(format!("{old}.toml")), &to).map_err(|e| format!("не переименовать: {e}"))?;

    let mut errors = Vec::new();
    let mut fix = |path: &Path, only: Option<&[&str]>| {
        let Ok(text) = fs::read_to_string(path) else { return };
        let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else { return };
        let mut changed = false;
        for (key, item) in doc.as_table_mut().iter_mut() {
            if only.is_none_or(|o| o.contains(&key.get())) {
                changed |= rename_refs(item, old, new, key.get() == "sets" || key.get() == "lang_panels");
            }
        }
        if changed && let Err(e) = fs::write(path, doc.to_string()) {
            errors.push(format!("{}: {e}", path.display()));
        }
    };
    if let Ok(rd) = fs::read_dir(&panels) {
        for p in rd.filter_map(|e| e.ok().map(|e| e.path())) {
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")) {
                fix(&p, None);
            }
        }
    }
    fix(&dir.join("settings.toml"), Some(&["sets", "android"]));

    let mut state = load_state(dir);
    if let Some(s) = state.panels.remove(old) {
        state.panels.insert(new.to_string(), s);
    }
    for g in &mut state.group {
        if g == old {
            *g = new.to_string();
        }
    }
    if dir.join("state.toml").exists() {
        save_state(dir, &state);
    }
    if errors.is_empty() { Ok(()) } else { Err(format!("ссылки не исправлены: {}", errors.join("; "))) }
}

/// Ссылки на панель `old` внутри значения: действия с её именем; `ids` — здесь сами строки — имена
/// панелей (наборы, `lang_panels`, `start_panel`).
fn rename_refs(item: &mut toml_edit::Item, old: &str, new: &str, ids: bool) -> bool {
    match item {
        toml_edit::Item::Value(v) => rename_in_value(v, old, new, ids),
        toml_edit::Item::Table(t) => {
            let mut changed = false;
            for (k, it) in t.iter_mut() {
                let ids = ids || k.get() == "lang_panels" || k.get() == "start_panel";
                changed |= rename_refs(it, old, new, ids);
            }
            changed
        }
        toml_edit::Item::ArrayOfTables(a) => {
            let mut changed = false;
            for t in a.iter_mut() {
                for (k, it) in t.iter_mut() {
                    let ids = ids || k.get() == "lang_panels";
                    changed |= rename_refs(it, old, new, ids);
                }
            }
            changed
        }
        toml_edit::Item::None => false,
    }
}

fn rename_in_value(v: &mut toml_edit::Value, old: &str, new: &str, ids: bool) -> bool {
    match v {
        toml_edit::Value::String(s) => {
            let cur = s.value().as_str();
            let replaced = if ids {
                (cur == old).then(|| new.to_string())
            } else {
                cur.split_once(':').and_then(|(head, arg)| {
                    let h = head.trim().to_lowercase();
                    (matches!(h.as_str(), "panel" | "show" | "hide" | "switch") && arg.trim() == old).then(|| format!("{head}:{new}"))
                })
            };
            match replaced {
                Some(r) => {
                    let decor = s.decor().clone();
                    *s = toml_edit::Formatted::new(r);
                    *s.decor_mut() = decor;
                    true
                }
                None => false,
            }
        }
        toml_edit::Value::Array(a) => {
            let mut changed = false;
            for x in a.iter_mut() {
                changed |= rename_in_value(x, old, new, ids);
            }
            changed
        }
        toml_edit::Value::InlineTable(t) => {
            let mut changed = false;
            for (k, x) in t.iter_mut() {
                changed |= rename_in_value(x, old, new, ids || k.get() == "lang_panels");
            }
            changed
        }
        _ => false,
    }
}

/// Значения раздела `[android]` в settings.toml, не трогая остальное (и комментарии).
/// `only_new` — записать только те, которых в файле ещё нет (перенос старых настроек).
pub fn write_android(dir: &Path, values: &[(&str, toml_edit::Value)], only_new: bool) -> Result<(), String> {
    let path = dir.join("settings.toml");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("settings.toml: {e}"))?;
    if !doc.contains_key("android") {
        doc["android"] = toml_edit::table();
    }
    for (k, v) in values {
        if only_new && doc["android"].get(k).is_some() {
            continue;
        }
        doc["android"][k] = toml_edit::Item::Value(v.clone());
    }
    fs::write(&path, doc.to_string()).map_err(|e| format!("settings.toml: {e}"))
}

// --- Состояние окон ----------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub panels: BTreeMap<String, PanelState>,
    /// Какие панели вернуть кнопкой «показать панели».
    #[serde(default)]
    pub group: Vec<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct PanelState {
    pub x: i32,
    pub y: i32,
    pub visible: bool,
    #[serde(default = "d_one")]
    pub scale: f32,
}

pub fn load_state(dir: &Path) -> State {
    fs::read_to_string(dir.join("state.toml"))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_state(dir: &Path, state: &State) {
    if let Ok(text) = toml::to_string(state) {
        let header = "# Положение и видимость панелей. Файл пишет программа.\n\n";
        let _ = fs::write(dir.join("state.toml"), format!("{header}{text}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(Color::parse("#FF0000"), Some(Color::rgba(0xFF0000FF)));
        assert_eq!(Color::parse("#00000080").map(|c| (c.a * 255.0).round()), Some(128.0));
        assert_eq!(Color::parse("red"), None);
    }

    #[test]
    fn default_files_parse() {
        let s: Settings = toml::from_str(DEFAULT_SETTINGS).expect("settings.toml");
        assert!(s.swipe_distance > 0.0);
        for (name, text) in DEFAULT_PANELS {
            let f: PanelFile = toml::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let def = convert_panel(name, f).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(!def.keys.is_empty(), "{name}: нет кнопок");
        }
    }

    /// Раздел [android]: перенос не трогает уже заданное, обычная запись — меняет; комментарии остаются.
    #[test]
    fn write_android_section() {
        let dir = std::env::temp_dir().join(format!("bk-android-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.toml"), "# мой\nfont = \"Comfortaa\"\n\n[android]\nheight = 120\n").unwrap();
        write_android(&dir, &[("height", 90i64.into()), ("vibrate", false.into())], true).unwrap();
        let s = load(&dir).settings;
        assert_eq!((s.android.height, s.android.vibrate), (120, false));
        write_android(&dir, &[("floating", true.into())], false).unwrap();
        let text = fs::read_to_string(dir.join("settings.toml")).unwrap();
        assert!(text.contains("# мой"));
        assert!(load(&dir).settings.android.floating);
        assert_eq!(load(&dir).settings.android.lang_list(), ["EN", "RU"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Свои настройки (папка из `BK_CONFIG`, например dist\config) читаются без ошибок.
    #[test]
    fn user_config_loads() {
        let Ok(dir) = std::env::var("BK_CONFIG") else { return };
        let loaded = load(Path::new(&dir));
        assert!(loaded.errors.is_empty(), "{}", loaded.errors.join("\n"));
        assert!(!loaded.panels.is_empty(), "{dir}: нет панелей");
    }

    #[test]
    fn key_forms() {
        let text = r#"
            [[key]]
            at = [0, 0]
            tap = "ctrl+c"
            n = { do = "ctrl+a", label = "Всё" }
            s = ["text:вс", "space"]
        "#;
        let f: PanelFile = toml::from_str(text).unwrap();
        let def = convert_panel("t", f).unwrap();
        let k = &def.keys[0];
        assert_eq!(k.swipe(Dir::N).unwrap().label.as_deref(), Some("Всё"));
        assert_eq!(k.swipe(Dir::S).unwrap().actions.len(), 2);
        assert!(k.swipe(Dir::E).is_none());
        // У сочетания клавиш кругового жеста по умолчанию нет.
        assert!(k.circle(true).is_none() && k.circle(false).is_none());
    }

    #[test]
    fn shift_layer_and_icons() {
        let text = r#"
            [[key]]
            at = [0, 0]
            tap = "a"
            n = "ctrl+a"
            shift = { label = "Ж", tap = "text:ж", s = { do = "text:!", icon = "E8C8" } }
            icon = "icons/кот.png"
            icon_size = 0.5
        "#;
        let def = convert_panel("t", toml::from_str(text).unwrap()).unwrap();
        let k = &def.keys[0];
        assert!(!k.tap_for(false, "EN").1);
        assert_eq!(k.tap_for(true, "EN"), (&[Action::Text("ж".into())][..], true));
        // Свайп вниз есть только в слое Shift, вверх — только в обычном.
        assert!(k.swipe_for(Dir::S, false, "EN").is_none());
        assert_eq!(k.swipe_for(Dir::S, true, "EN").map(|(s, l)| (s.icon.clone(), l)), Some((Some(Icon::Glyph('\u{E8C8}')), true)));
        // С Shift свайп обычного слоя не срабатывает: в слое Shift вверх ничего не вписано.
        assert!(k.swipe_for(Dir::N, true, "EN").is_none());
        assert_eq!(k.icon, Some(Icon::Image("icons/кот.png".into())));
        assert_eq!(parse_icon("file:a b.png"), Some(Icon::Image("a b.png".into())));
        assert_eq!(parse_icon("E765"), Some(Icon::Glyph('\u{E765}')));
        let bad = "[[key]]\nat = [0, 0]\nicon = \"не значок\"\n";
        assert!(convert_panel("t", toml::from_str(bad).unwrap()).is_err());
    }

    #[test]
    fn language_layers() {
        let text = r#"
            [[key]]
            at = [0, 0]
            tap = "q"
            nw = "`"
            shift = { nw = "text:~" }
            lang.ru = { label = "Й", nw = "text:ё", shift = { nw = "text:Ё" } }
            lang.uk = { tap = "text:ї" }
        "#;
        let def = convert_panel("t", toml::from_str(text).unwrap()).unwrap();
        let k = &def.keys[0];
        assert_eq!(k.langs.len(), 2);
        let nw = |shift, lang| k.swipe_for(Dir::NW, shift, lang).map(|(s, l)| (s.actions.clone(), l));
        let text = |s: &str| vec![Action::Text(s.into())];
        // Своя раскладка важнее общего, слой Shift раскладки — важнее всего.
        assert_eq!(nw(false, "RU"), Some((text("ё"), false)));
        assert_eq!(nw(true, "RU"), Some((text("Ё"), true)));
        assert_eq!(nw(true, "EN"), Some((text("~"), true)));
        assert_eq!(nw(false, "EN").map(|(_, l)| l), Some(false));
        // В украинской раскладке свайпа нет — берётся общий; Shift без своего слоя — общий слой Shift.
        assert_eq!(nw(true, "UK"), Some((text("~"), true)));
        assert_eq!(k.tap_for(false, "UK").0, text("ї").as_slice());
        assert_eq!(k.face_for(false, "RU").label, Some("Й"));
        assert_eq!(k.face_for(false, "EN").label, None);
        // В слое раскладки нет своего нажатия — подпись своя, нажатие общее.
        assert_eq!(k.face_for(true, "RU").label, Some("Й"));
    }

    #[test]
    fn write_set_keeps_comments() {
        let dir = std::env::temp_dir().join(format!("bk-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("settings.toml"), "# мой комментарий\nfont = \"Arial\"\n").unwrap();
        write_set(&dir, "Набор 1", &["keyboard".into(), "base".into()]).unwrap();
        let text = fs::read_to_string(dir.join("settings.toml")).unwrap();
        let s: Settings = toml::from_str(&text).unwrap();
        assert!(text.contains("# мой комментарий"));
        assert_eq!(s.sets["Набор 1"], vec!["keyboard", "base"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rename_panel_fixes_refs() {
        let dir = std::env::temp_dir().join(format!("bk-rename-{}", std::process::id()));
        let panels = dir.join("panels");
        fs::create_dir_all(&panels).unwrap();
        fs::write(dir.join("settings.toml"), "# коммент\nfont = \"num\"\n[sets]\nA = [\"num\", \"base\"]\n[android]\nstart_panel = \"num\"\n").unwrap();
        fs::write(panels.join("num.toml"), "name = \"Цифры\"\n[[key]]\nat = [0, 0]\ntap = \"switch:num\"\n").unwrap();
        fs::write(
            panels.join("base.toml"),
            "name = \"База\"\nlang_panels = { ru = \"num\" }\n[[key]]\nat = [0, 0]\nlabel = \"num\"\ntap = \"panel:num\" # мой\nhold = [\"show:num\", \"text:panel:num\"]\n",
        )
        .unwrap();
        fs::write(dir.join("state.toml"), "group = [\"num\"]\n[panels.num]\nx = 1\ny = 2\nvisible = true\n").unwrap();

        rename_panel(&dir, "num", "цифры").unwrap();
        assert!(!panels.join("num.toml").exists());
        assert!(fs::read_to_string(panels.join("цифры.toml")).unwrap().contains("\"switch:цифры\""));
        let base = fs::read_to_string(panels.join("base.toml")).unwrap();
        assert!(base.contains("ru = \"цифры\""));
        assert!(base.contains("label = \"num\""));
        assert!(base.contains("tap = \"panel:цифры\" # мой"));
        assert!(base.contains("[\"show:цифры\", \"text:panel:num\"]"));
        let s = fs::read_to_string(dir.join("settings.toml")).unwrap();
        assert!(s.contains("font = \"num\"") && s.contains("# коммент"));
        assert!(s.contains("[\"цифры\", \"base\"]") && s.contains("start_panel = \"цифры\""));
        let st = load_state(&dir);
        assert_eq!(st.group, vec!["цифры"]);
        assert_eq!(st.panels["цифры"].x, 1);
        // Занятое имя — отказ, файл на месте.
        assert!(rename_panel(&dir, "цифры", "base").is_err());
        assert!(panels.join("цифры.toml").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn slider_and_circles() {
        let text = r#"
            [[key]]
            at = [0, 0]
            tap = "space"
            slider = { left = "left", right = "right", step = 0.2 }
            ccw = "ctrl+z"

            [[key]]
            at = [1, 0]
            tap = "a"

            [[key]]
            at = [2, 0]
            tap = "mod:shift"
            slider = {}
        "#;
        let f: PanelFile = toml::from_str(text).unwrap();
        assert!(convert_panel("t", f).unwrap_err().contains("slider"));

        let ok = text.rsplit_once("[[key]]").unwrap().0;
        let def = convert_panel("t", toml::from_str(ok).unwrap()).unwrap();
        let s = def.keys[0].slider.as_ref().unwrap();
        assert!(s.horizontal() && !s.vertical());
        assert_eq!(s.step, Some(0.2));
        assert!(def.keys[0].circle(false).is_some());
        assert!(matches!(def.keys[1].circle(true).as_deref(), Some([Action::Keys(v)]) if v.len() == 2));
    }

    #[test]
    fn touchpad_speed() {
        let text = r#"
            [[key]]
            at = [0, 0]
            size = [4, 3]
            touchpad = true

            [[key]]
            at = [4, 0]
            touchpad = true
            touchpad_speed = 2.5
        "#;
        let def = convert_panel("t", toml::from_str(text).unwrap()).unwrap();
        assert_eq!(def.keys[0].touchpad, Some(1.0));
        assert_eq!(def.keys[1].touchpad, Some(2.5));
    }

    #[test]
    fn panels_for_languages() {
        let text = r#"
            lang_panels = { ru = "mini ru", Uk = "mini uk" }

            [[key]]
            at = [0, 0]
            tap = "q"
        "#;
        let def = convert_panel("mini", toml::from_str(text).unwrap()).unwrap();
        assert_eq!(def.panel_for_lang("RU"), Some("mini ru"));
        assert_eq!(def.panel_for_lang("uk"), Some("mini uk"));
        assert_eq!(def.panel_for_lang("EN"), None);
        let ru = convert_panel("mini ru", toml::from_str("lang = \"ru\"\n").unwrap()).unwrap();
        assert_eq!(ru.lang.as_deref(), Some("RU"));
    }
}
