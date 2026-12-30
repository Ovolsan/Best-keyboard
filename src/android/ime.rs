//! Клавиатура Android на общем движке. Java (класс `Native`) передаёт сюда касания и размеры панели,
//! а получает список рисования и команды: напечатать текст, нажать клавишу, показать панель, таймер…
//!
//! Обмен — строками: строка на команду (или на шаг рисования), поля через табуляцию; в тексте
//! `\`, табуляция и перевод строки экранируются (`\\`, `\t`, `\n`).

use crate::action::{Action, Lang, ScaleTo};
use crate::config::{self, Color, PanelDef, Place, Settings};
use crate::engine::TableLayout;
use crate::engine::draw::{Align, Prim, Rect};
use crate::engine::look::{self, KeyState, LookCtx};
use crate::engine::mods::{ModState, Mods};
use crate::engine::touch::{Effect, Env, Geo, Keypad, Rules, SecondFinger};
use crate::keys::{self, vk::*};
use jni_sys::{JNIEnv, jclass, jfloat, jint, jlong, jstring};
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fmt::Write;
use std::path::PathBuf;
use std::sync::Mutex;

struct Ime {
    settings: Settings,
    panels: HashMap<String, PanelDef>,
    order: Vec<String>,
    names: HashMap<String, String>,
    mods: Mods,
    langs: Vec<String>,
    lang: String,
    caps: bool,
    /// Касания каждой панели (по id панели).
    pads: HashMap<String, Keypad>,
    /// Жест на тачпаде панели (по id панели): от первого касания, пока не подняты все пальцы.
    touchpads: HashMap<String, PadGesture>,
}

/// Жест на тачпаде — как на Windows: один палец ведёт стрелку, касание — нажатие, подержали —
/// «кнопка зажата» (перетаскивание), двумя пальцами — прокрутка, касание двумя — долгое нажатие.
/// Нажимает за нас служба специальных возможностей (`PointerService.java`).
struct PadGesture {
    speed: f32,
    started: u64,
    /// Сколько пальцев было одновременно.
    fingers: usize,
    /// Пальцы на тачпаде сейчас и где каждый был в последний раз.
    touches: HashMap<u32, (f32, f32)>,
    /// Сколько всего проведено, пикселей: касание это или движение.
    travel: f32,
    /// Подержали палец — «кнопка зажата».
    button: bool,
    /// Прокрутка двумя пальцами: на сколько провели (пикселей экрана).
    scroll: (f32, f32),
    last_move: u64,
}

static IME: Mutex<Option<Ime>> = Mutex::new(None);

// --- Строки Java ---------------------------------------------------------------------------------

unsafe fn from_java(env: *mut JNIEnv, s: jstring) -> String {
    if s.is_null() {
        return String::new();
    }
    unsafe {
        let f = (**env).v1_2;
        let chars = (f.GetStringUTFChars)(env, s, std::ptr::null_mut());
        if chars.is_null() {
            return String::new();
        }
        let out = CStr::from_ptr(chars).to_string_lossy().into_owned();
        (f.ReleaseStringUTFChars)(env, s, chars);
        out
    }
}

/// Строка для Java. Символы вне BMP (эмодзи) в модифицированном UTF-8 Java идут парами — переводим.
fn to_java(env: *mut JNIEnv, s: &str) -> jstring {
    let mut m = Vec::with_capacity(s.len());
    for c in s.chars() {
        let mut buf = [0u16; 2];
        for u in c.encode_utf16(&mut buf) {
            let u = *u as u32;
            if u == 0 {
                m.extend_from_slice(&[0xC0, 0x80]);
            } else if u < 0x80 {
                m.push(u as u8);
            } else if u < 0x800 {
                m.extend_from_slice(&[(0xC0 | (u >> 6)) as u8, (0x80 | (u & 0x3F)) as u8]);
            } else {
                m.extend_from_slice(&[(0xE0 | (u >> 12)) as u8, (0x80 | ((u >> 6) & 0x3F)) as u8, (0x80 | (u & 0x3F)) as u8]);
            }
        }
    }
    let c = CString::new(m).unwrap_or_default();
    unsafe { ((**env).v1_2.NewStringUTF)(env, c.as_ptr()) }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n")
}

fn argb(c: Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (b(c.a) << 24) | (b(c.r) << 16) | (b(c.g) << 8) | b(c.b)
}

fn align(a: Align) -> u8 {
    match a {
        Align::Start => 0,
        Align::Center => 1,
        Align::End => 2,
    }
}

// --- Загрузка ------------------------------------------------------------------------------------

/// Перечитать настройки и панели из `dir`; `lang` — язык, на котором остановились. Возвращает ошибки
/// (пусто — всё хорошо).
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_load(env: *mut JNIEnv, _c: jclass, dir: jstring, lang: jstring) -> jstring {
    let dir = PathBuf::from(unsafe { from_java(env, dir) });
    let loaded = config::load(&dir);
    let langs = loaded.settings.android.lang_list();
    let want = unsafe { from_java(env, lang) }.to_uppercase();
    let lang = if langs.contains(&want) { want } else { langs[0].clone() };
    let mut panels = HashMap::new();
    let mut order = Vec::new();
    let mut names = HashMap::new();
    for (id, def) in loaded.panels {
        names.insert(id.clone(), def.name.clone());
        order.push(id.clone());
        panels.insert(id, def);
    }
    let mut g = IME.lock().unwrap();
    // Модификаторы и касания переживают перечитывание (оно бывает между полями ввода).
    let (mods, caps, pads) = match g.take() {
        Some(old) => (old.mods, old.caps, old.pads),
        None => (Mods::default(), false, HashMap::new()),
    };
    *g = Some(Ime { settings: loaded.settings, panels, order, names, mods, langs, lang, caps, pads, touchpads: HashMap::new() });
    to_java(env, &loaded.errors.join("\n"))
}

/// Панели: строка на панель — id, название, ширина и высота в клетках, клетка, зазор, отступ,
/// непрозрачность, фон, место, закреплена, показывать сразу, язык, клавиатуры для раскладок (RU=id;UK=id),
/// программы для автопоказа (`apps`, через `;`; на Android — имена пакетов).
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_panels(env: *mut JNIEnv, _c: jclass) -> jstring {
    let g = IME.lock().unwrap();
    let Some(ime) = g.as_ref() else { return to_java(env, "") };
    let mut out = String::new();
    for id in &ime.order {
        let p = &ime.panels[id];
        let (w, h) = p.keys.iter().fold((0f32, 0f32), |(w, h), k| (w.max(k.x + k.w), h.max(k.y + k.h)));
        let lp: Vec<String> = p.lang_panels.iter().map(|(l, id)| format!("{l}={}", id.replace(';', ""))).collect();
        let place = match p.place {
            Place::Center => "center",
            Place::Top => "top",
            Place::Bottom => "bottom",
            Place::Left => "left",
            Place::Right => "right",
            Place::TopLeft => "top-left",
            Place::TopRight => "top-right",
            Place::BottomLeft => "bottom-left",
            Place::BottomRight => "bottom-right",
        };
        let _ = writeln!(
            out,
            "{}\t{}\t{w}\t{h}\t{}\t{}\t{}\t{}\t{}\t{place}\t{}\t{}\t{}\t{}\t{}",
            esc(id),
            esc(&p.name),
            p.unit,
            p.gap,
            p.padding,
            p.opacity,
            p.background as u8,
            p.pinned as u8,
            p.visible as u8,
            p.lang.as_deref().unwrap_or(""),
            esc(&lp.join(";")),
            esc(&p.apps.join(";")),
        );
    }
    to_java(env, &out)
}

/// Плавающие панели из меню клавиатуры: записать в settings.toml. Возвращает ошибку или пусто.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_setFloating(env: *mut JNIEnv, _c: jclass, dir: jstring, on: jni_sys::jboolean) -> jstring {
    let dir = PathBuf::from(unsafe { from_java(env, dir) });
    let r = config::write_android(&dir, &[("floating", on.into())], false);
    to_java(env, &r.err().unwrap_or_default())
}

/// Перенос настроек прежнего экрана Android в settings.toml (только тех, которых в файле ещё нет).
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_migrate(
    env: *mut JNIEnv,
    _c: jclass,
    dir: jstring,
    langs: jstring,
    height: jint,
    floating: jni_sys::jboolean,
    vibrate: jni_sys::jboolean,
    numpad: jni_sys::jboolean,
    start: jstring,
) -> jstring {
    let dir = PathBuf::from(unsafe { from_java(env, dir) });
    let langs: toml_edit::Array = unsafe { from_java(env, langs) }
        .split([',', ';', ' '])
        .map(|l| l.trim().to_uppercase())
        .filter(|l| !l.is_empty())
        .collect();
    let start = unsafe { from_java(env, start) };
    let values = [
        ("langs", toml_edit::Value::Array(langs)),
        ("height", (height as i64).into()),
        ("floating", floating.into()),
        ("vibrate", vibrate.into()),
        ("numpad_auto", numpad.into()),
        ("start_panel", start.into()),
    ];
    let r = config::write_android(&dir, &values, true);
    to_java(env, &r.err().unwrap_or_default())
}

/// Общие настройки для Java: шрифт, жирность, цвет фона, звук, первая панель, наборы, раздел `[android]`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_settings(env: *mut JNIEnv, _c: jclass) -> jstring {
    let g = IME.lock().unwrap();
    let Some(ime) = g.as_ref() else { return to_java(env, "") };
    let s = &ime.settings;
    let mut out = format!(
        "font\t{}\nbold\t{}\nbackground\t{}\nsound\t{}\nvolume\t{}\nstart\t{}\nlang\t{}\n",
        esc(&s.font),
        s.bold as u8,
        argb(s.theme.background) as i32,
        s.sound as u8,
        s.sound_volume,
        esc(&s.caret_icon_panel),
        ime.lang
    );
    for (name, ids) in &s.sets {
        let _ = writeln!(out, "set\t{}\t{}", esc(name), ids.iter().map(|i| esc(i)).collect::<Vec<_>>().join("\t"));
    }
    let a = &s.android;
    let _ = writeln!(
        out,
        "langs\t{}\nheight\t{}\nfloating\t{}\nvibrate\t{}\nnumpad\t{}\nstartpanel\t{}\nonfocus\t{}\ncaret\t{}\t{}\t{}\t{}",
        ime.langs.join("\t"),
        a.height,
        a.floating as u8,
        a.vibrate as u8,
        a.numpad_auto as u8,
        esc(&a.start_panel),
        a.keyboard_on_focus as u8,
        s.caret_icon as u8,
        s.caret_icon_timeout,
        s.caret_panel_near as u8,
        s.caret_icon_size,
    );
    to_java(env, &out)
}

/// Новое поле ввода: модификаторы на одно нажатие и удержанные — сбросить, касания — забыть.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_reset(_env: *mut JNIEnv, _c: jclass) {
    if let Some(ime) = IME.lock().unwrap().as_mut() {
        ime.mods.list.retain(|(_, s)| !matches!(s, ModState::Latched | ModState::Held));
        ime.pads.clear();
        ime.touchpads.clear();
    }
}

// --- Размеры панели ------------------------------------------------------------------------------

/// Размеры панели в пикселях от Java: ячейка по осям, отступ, половина зазора, «ячейка» для шрифтов,
/// сдвиг панели в координатах касаний.
#[derive(Clone, Copy)]
struct Size {
    ux: f32,
    uy: f32,
    pad: f32,
    half_gap: f32,
    unit: f32,
    ox: f32,
    oy: f32,
}

impl Size {
    fn key_rect(&self, def: &PanelDef, i: usize, offset: bool) -> Rect {
        let k = &def.keys[i];
        let (ox, oy) = if offset { (self.ox, self.oy) } else { (0.0, 0.0) };
        Rect {
            l: ox + self.pad + k.x * self.ux + self.half_gap,
            t: oy + self.pad + k.y * self.uy + self.half_gap,
            r: ox + self.pad + (k.x + k.w) * self.ux - self.half_gap,
            b: oy + self.pad + (k.y + k.h) * self.uy - self.half_gap,
        }
    }

    /// Тачпад под точкой (координаты касаний).
    fn pad_at(&self, def: &PanelDef, x: f32, y: f32) -> Option<usize> {
        (0..def.keys.len()).find(|&i| def.keys[i].touchpad.is_some() && self.key_rect(def, i, true).contains(x, y))
    }

    /// Кнопка под точкой (координаты касаний). Касание в зазоре достаётся ближайшей; тачпад — пустое место.
    fn key_at(&self, def: &PanelDef, x: f32, y: f32) -> Option<usize> {
        let n = def.keys.len();
        let hit = (0..n).find(|&i| self.key_rect(def, i, true).contains(x, y)).or_else(|| {
            let mut best = None;
            let mut best_d = self.half_gap * 2.0 + 1.0;
            for i in 0..n {
                let r = self.key_rect(def, i, true);
                let dx = (r.l - x).max(x - r.r).max(0.0);
                let dy = (r.t - y).max(y - r.b).max(0.0);
                let d = dx.hypot(dy);
                if d < best_d {
                    (best, best_d) = (Some(i), d);
                }
            }
            best
        });
        hit.filter(|&i| def.keys[i].touchpad.is_none())
    }
}

// --- Рисование -----------------------------------------------------------------------------------

/// Список рисования панели `panel` (координаты панели). `shown` — какие панели показаны (через \n).
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_draw(
    env: *mut JNIEnv,
    _c: jclass,
    panel: jstring,
    shown: jstring,
    width: jfloat,
    height: jfloat,
    ux: jfloat,
    uy: jfloat,
    pad: jfloat,
    half_gap: jfloat,
    unit: jfloat,
    floating: jint,
) -> jstring {
    let id = unsafe { from_java(env, panel) };
    let shown: Vec<String> = unsafe { from_java(env, shown) }.lines().map(str::to_string).collect();
    let g = IME.lock().unwrap();
    let Some(ime) = g.as_ref() else { return to_java(env, "") };
    let Some(def) = ime.panels.get(&id) else { return to_java(env, "") };
    let size = Size { ux, uy, pad, half_gap, unit, ox: 0.0, oy: 0.0 };
    let theme = &ime.settings.theme;
    let layout = TableLayout { lang: ime.lang.clone(), shift: ime.mods.shift_on(), caps: ime.caps };
    let radius = theme.radius * ux.min(uy);
    let ctx = LookCtx { theme, bold: ime.settings.bold, layout: &layout, mods: &ime.mods.list, names: &ime.names, shown: &shown, unit, radius };
    let full = Rect { l: 0.0, t: 0.0, r: width, b: height };
    let outer = radius + pad;
    let keypad = ime.pads.get(&id);
    let mut prims = Vec::new();
    if floating != 0 {
        if def.background {
            look::panel_background(full, outer, theme, &mut prims);
        }
    } else {
        // Внизу во всю ширину — сплошной фон до краёв.
        prims.push(Prim::RoundRect { rect: full, radius: 0.0, color: theme.background });
    }
    for i in 0..def.keys.len() {
        let touch = keypad.and_then(|kp| kp.touches.iter().find(|t| t.key == Some(i)));
        look::key_prims(&def.keys[i], size.key_rect(def, i, false), touch, KeyState::default(), &ctx, &mut prims);
    }
    if keypad.is_some_and(Keypad::is_dragging) {
        look::drag_frame(full, outer, unit / def.unit.max(1.0), theme, &mut prims);
    }
    let mut out = String::new();
    for p in &prims {
        let r = |r: &Rect| format!("{}\t{}\t{}\t{}", r.l, r.t, r.r, r.b);
        let _ = match p {
            Prim::RoundRect { rect, radius, color } => writeln!(out, "R\t{}\t{radius}\t{}", r(rect), argb(*color) as i32),
            Prim::StrokeRoundRect { rect, radius, color, width } => writeln!(out, "S\t{}\t{radius}\t{}\t{width}", r(rect), argb(*color) as i32),
            Prim::Ellipse { rect, color } => writeln!(out, "E\t{}\t{}", r(rect), argb(*color) as i32),
            Prim::Text { text, rect, style } => writeln!(
                out,
                "T\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                r(rect),
                style.size,
                style.bold as u8,
                align(style.h),
                align(style.v),
                argb(style.color) as i32,
                style.max_w,
                style.max_h,
                style.icon as u8,
                esc(text)
            ),
            Prim::Image { path, rect, tint } => writeln!(out, "I\t{}\t{}\t{}", r(rect), argb(*tint) as i32, esc(path)),
        };
    }
    to_java(env, &out)
}

// --- Касания -------------------------------------------------------------------------------------

/// Что сделать с касанием: 0 — коснулись, 1 — повели, 2 — подняли, 3 — отменили, 4 — таймер.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_touch(
    env: *mut JNIEnv,
    _c: jclass,
    panel: jstring,
    what: jint,
    id: jint,
    finger: jint,
    x: jfloat,
    y: jfloat,
    geo: jni_sys::jfloatArray,
    floating: jint,
    now: jlong,
) -> jstring {
    let pid = unsafe { from_java(env, panel) };
    // Размеры — массивом float: ux, uy, pad, halfGap, unit, ox, oy, minThreshold, minStep.
    let mut v = [0f32; 9];
    unsafe {
        ((**env).v1_2.GetFloatArrayRegion)(env, geo, 0, 9, v.as_mut_ptr());
    }
    let size = Size { ux: v[0], uy: v[1], pad: v[2], half_gap: v[3], unit: v[4], ox: v[5], oy: v[6] };
    let mut g = IME.lock().unwrap();
    let Some(ime) = g.as_mut() else { return to_java(env, "") };
    let out = ime.touch(&pid, what, id as u32, finger != 0, x, y, size, (v[7], v[8]), floating != 0, now as u64);
    to_java(env, &out)
}

/// Заглавная сама: текст перед курсором (`known` — поле его дало и это обычный текст, не адрес и не
/// пароль). В начале поля, новой строки и после «. », «? », «! » — Shift на одно нажатие, если он
/// включён в настройках (`auto_shift`); иначе снять Shift, который включила она же. Команды для Java.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_autoShift(env: *mut JNIEnv, _c: jclass, before: jstring, known: jni_sys::jboolean) -> jstring {
    let before = unsafe { from_java(env, before) };
    let mut g = IME.lock().unwrap();
    let Some(ime) = g.as_mut() else { return to_java(env, "") };
    let want = ime.settings.auto_shift && known && (before.is_empty() || crate::engine::autocap::wants_capital(&before));
    let changed = ime.mods.auto_shift(want);
    to_java(env, if changed { "refresh\n" } else { "" })
}

/// Язык из меню клавиатуры (код или NEXT/PREV): сменить и вернуть команды.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_Native_lang(env: *mut JNIEnv, _c: jclass, code: jstring) -> jstring {
    let code = unsafe { from_java(env, code) };
    let mut g = IME.lock().unwrap();
    let Some(ime) = g.as_mut() else { return to_java(env, "") };
    let mut out = String::new();
    ime.switch_language(&code, &mut out);
    out.push_str("refresh\n");
    to_java(env, &out)
}

impl Ime {
    #[allow(clippy::too_many_arguments)]
    fn touch(&mut self, pid: &str, what: i32, id: u32, finger: bool, x: f32, y: f32, size: Size, mins: (f32, f32), floating: bool, now: u64) -> String {
        let mut out = String::new();
        let Some(def) = self.panels.get(pid).cloned() else { return out };
        if let Some(out) = self.touchpad(pid, &def, what, id, x, y, size, now) {
            return out;
        }
        let key = if what == 0 { size.key_at(&def, x, y) } else { None };
        if what == 0
            && let Some(k) = key
        {
            out.push_str(&format!("feedback\t{}\n", feedback_kind(&def.keys[k].tap)));
        }
        let rect = |i: usize| size.key_rect(&def, i, true);
        let rules = if floating {
            Rules { second_finger: SecondFinger::RollOrDrag(250), drag_empty: true, long_move: true }
        } else {
            Rules { second_finger: SecondFinger::Roll, drag_empty: false, long_move: false }
        };
        let shift = self.mods.shift_on();
        let lang = self.lang.clone();
        let settings = self.settings.clone();
        let env = Env {
            settings: &settings,
            def: &def,
            shift,
            lang: &lang,
            geo: Geo { unit: size.unit, unit_x: size.ux, unit_y: size.uy, key_rect: &rect, slack: size.half_gap * 2.0 + mins.0 * 0.66, min_threshold: mins.0, min_step: mins.1 },
            rules,
            now_ms: now,
            is_held: &|_| false,
        };
        let kp = self.pads.entry(pid.to_string()).or_default();
        let fx = match what {
            0 => kp.down(&env, id, finger, x, y, key),
            1 => kp.moved(&env, id, x, y),
            2 => kp.up(&env, id, false),
            3 => kp.cancel(id),
            _ => kp.timer(&env, id),
        };
        self.apply(fx, now, &mut out);
        out
    }

    /// Касание тачпада: `None` — это не к тачпаду, его разбирает обычный код.
    #[allow(clippy::too_many_arguments)]
    fn touchpad(&mut self, pid: &str, def: &PanelDef, what: i32, id: u32, x: f32, y: f32, size: Size, now: u64) -> Option<String> {
        let mut out = String::new();
        // Сдвиг, при котором это ещё касание, а не движение.
        let slop = (size.unit * 0.15).max(6.0);
        let long_ms = self.settings.long_press_ms as u64;
        match what {
            0 => {
                let g = match self.touchpads.get_mut(pid) {
                    Some(g) => {
                        // Ещё палец — жест двумя пальцами: удержание первого уже не «зажмёт кнопку».
                        for f in g.touches.keys() {
                            let _ = writeln!(out, "cancel\t{f}");
                        }
                        g
                    }
                    None => {
                        // Новый жест — только с тачпада и когда других касаний на панели нет.
                        let k = size.pad_at(def, x, y)?;
                        if self.pads.get(pid).is_some_and(|kp| !kp.touches.is_empty()) {
                            return None;
                        }
                        let speed = def.keys[k].touchpad?;
                        out.push_str("pointer\tshow\n");
                        let _ = writeln!(out, "timer\t{id}\t{long_ms}");
                        let g = PadGesture { speed, started: now, fingers: 0, touches: HashMap::new(), travel: 0.0, button: false, scroll: (0.0, 0.0), last_move: now };
                        self.touchpads.entry(pid.to_string()).or_insert(g)
                    }
                };
                g.touches.insert(id, (x, y));
                g.fingers = g.fingers.max(g.touches.len());
            }
            1 => {
                let g = self.touchpads.get_mut(pid)?;
                let n = g.touches.len().max(1) as f32;
                let last = g.touches.get_mut(&id)?;
                let (dx, dy) = (x - last.0, y - last.1);
                *last = (x, y);
                if dx == 0.0 && dy == 0.0 {
                    return Some(out);
                }
                g.travel += dx.hypot(dy);
                if g.travel > slop {
                    let _ = writeln!(out, "cancel\t{id}");
                }
                if n >= 2.0 && !g.button {
                    // Прокрутка: каждый палец даёт свою долю общего сдвига; содержимое едет за пальцами.
                    g.scroll.0 += dx / n;
                    g.scroll.1 += dy / n;
                } else if g.fingers == 1 || g.button {
                    // Стрелка: медленно — точно, быстро — далеко.
                    let dt = now.saturating_sub(g.last_move) as f32;
                    let v = if dt > 100.0 { 0.0 } else { dx.hypot(dy) / dt.max(4.0) };
                    let gain = g.speed * (1.25 + 2.0 * v.min(2.5));
                    let _ = writeln!(out, "pointer\tmove\t{}\t{}", dx * gain, dy * gain);
                }
                g.last_move = now;
            }
            4 => {
                // Подержали палец на месте — «кнопка зажата» до отпускания.
                let g = self.touchpads.get_mut(pid)?;
                if !g.touches.contains_key(&id) {
                    return None;
                }
                if g.fingers == 1 && !g.button && g.travel <= slop {
                    g.button = true;
                    out.push_str("pointer\tpress\n");
                }
            }
            _ => {
                let g = self.touchpads.get_mut(pid)?;
                g.touches.remove(&id)?;
                let _ = writeln!(out, "cancel\t{id}");
                if !g.touches.is_empty() {
                    return Some(out);
                }
                let g = self.touchpads.remove(pid)?;
                if g.button {
                    out.push_str("pointer\trelease\n");
                } else if what == 2 {
                    let limit = if g.fingers == 1 { long_ms } else { long_ms * 2 };
                    if g.fingers >= 2 && g.scroll.0.hypot(g.scroll.1) > slop {
                        let _ = writeln!(out, "pointer\tscroll\t{}\t{}", g.scroll.0, g.scroll.1);
                    } else if g.travel <= slop * g.fingers as f32 && now.saturating_sub(g.started) < limit {
                        // Касание: одним пальцем — нажатие, двумя и больше — долгое нажатие (как правый щелчок).
                        out.push_str(if g.fingers == 1 { "pointer\tclick\n" } else { "pointer\tlong\n" });
                    }
                }
            }
        }
        Some(out)
    }

    fn apply(&mut self, fx: Vec<Effect>, now: u64, out: &mut String) {
        let mut changed = false;
        for e in fx {
            match e {
                Effect::Run { actions, shift_layer } => {
                    if shift_layer {
                        // Действие из слоя Shift уже «со Shift»: наш Shift на это время отпускается.
                        let ours = self.mods.suspend_shift();
                        self.chain(&actions, now, out);
                        self.mods.restore_shift(&ours);
                    } else {
                        self.chain(&actions, now, out);
                    }
                    changed = true;
                }
                Effect::Slide(actions) => {
                    for a in &actions {
                        match a {
                            Action::Keys(vks) => self.combo(vks, out),
                            Action::Text(s) | Action::Paste(s) => text(s, out),
                            Action::Wait(_) => {}
                            other => self.exec(other, now, out),
                        }
                    }
                    changed = true;
                }
                Effect::SlideEnd => {
                    self.mods.release_latched();
                    changed = true;
                }
                Effect::Press(vks) => {
                    for vk in vks {
                        if keys::is_modifier(vk) {
                            self.mods.hold(vk, true);
                        } else {
                            self.key_event(vk, true, out);
                        }
                    }
                    changed = true;
                }
                Effect::Release(vks) => {
                    for vk in vks {
                        if keys::is_modifier(vk) {
                            self.mods.hold(vk, false);
                        } else {
                            self.key_event(vk, false, out);
                        }
                    }
                    changed = true;
                }
                Effect::Timer(id, ms) => {
                    let _ = writeln!(out, "timer\t{id}\t{ms}");
                }
                Effect::CancelTimer(id) => {
                    let _ = writeln!(out, "cancel\t{id}");
                }
                Effect::DragStart(id) => {
                    let _ = writeln!(out, "dragstart\t{id}");
                }
                Effect::Drag(_, dx, dy) => {
                    let _ = writeln!(out, "drag\t{dx}\t{dy}");
                }
                Effect::DragEnd(_) => out.push_str("dragend\n"),
                Effect::Redraw => out.push_str("redraw\n"),
            }
        }
        if changed {
            // Подписи зависят от Shift и языка — перерисовать все панели.
            out.push_str("refresh\n");
        }
    }

    /// Цепочка шагов; `wait:` — Java откладывает всё, что после.
    fn chain(&mut self, actions: &[Action], now: u64, out: &mut String) {
        for a in actions {
            if let Action::Wait(ms) = a {
                let _ = writeln!(out, "wait\t{ms}");
                continue;
            }
            self.exec(a, now, out);
        }
    }

    fn exec(&mut self, a: &Action, now: u64, out: &mut String) {
        match a {
            Action::Keys(vks) | Action::Hold(vks) => {
                self.combo(vks, out);
                self.mods.release_latched();
            }
            // На Android вставка — тот же ввод: текст уходит в поле целиком одной командой.
            Action::Text(s) | Action::Paste(s) => {
                text(s, out);
                self.mods.release_latched();
            }
            Action::Sticky(vk) if *vk == VK_CAPITAL.0 => self.caps = !self.caps,
            Action::Toggle(vk) if *vk == VK_CAPITAL.0 => self.caps = !self.caps,
            Action::Sticky(vk) => {
                self.mods.sticky(*vk, now, self.settings.double_tap_ms);
            }
            Action::Toggle(vk) => {
                self.mods.toggle(*vk);
            }
            Action::Press(vks) => {
                for &vk in vks {
                    if keys::is_modifier(vk) {
                        self.mods.hold(vk, true);
                    } else {
                        self.key_event(vk, true, out);
                    }
                }
            }
            Action::Release(vks) => {
                for &vk in vks {
                    if keys::is_modifier(vk) {
                        self.mods.hold(vk, false);
                    } else {
                        self.key_event(vk, false, out);
                    }
                }
            }
            Action::Wait(_) | Action::Move => {}
            Action::Run(cmd) => {
                let _ = writeln!(out, "run\t{}", esc(cmd));
            }
            Action::PanelToggle(id) => {
                let _ = writeln!(out, "panel\ttoggle\t{}", esc(id));
            }
            Action::PanelShow(id) => {
                let _ = writeln!(out, "panel\tshow\t{}", esc(id));
            }
            Action::PanelHide(id) => {
                let _ = writeln!(out, "panel\thide\t{}", esc(id));
            }
            Action::Switch(id) => {
                let _ = writeln!(out, "panel\tswitch\t{}", esc(id));
            }
            Action::HideSelf => out.push_str("hideself\n"),
            Action::TogglePanels => out.push_str("togglepanels\n"),
            Action::Quit => out.push_str("hidekb\n"),
            Action::Floating => out.push_str("floating\n"),
            Action::Nothing => {}
            Action::Set(name) => match self.settings.sets.get(name) {
                Some(ids) => {
                    let _ = writeln!(out, "set\t{}", ids.iter().map(|i| esc(i)).collect::<Vec<_>>().join("\t"));
                }
                None => {
                    let _ = writeln!(out, "toast\tНет набора «{}»", esc(name));
                }
            },
            Action::Edit => out.push_str("edit\n"),
            Action::Menu => out.push_str("menu\n"),
            Action::Scale(ScaleTo::Step(f)) => {
                let _ = writeln!(out, "scale\tstep\t{f}");
            }
            Action::Scale(ScaleTo::Values(v)) => {
                let _ = writeln!(out, "scale\tvalues\t{}", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
            }
            Action::Language(l) => {
                let code = match l {
                    Lang::Next => "NEXT".to_string(),
                    Lang::Prev => "PREV".to_string(),
                    Lang::Code(c) => c.clone(),
                };
                self.switch_language(&code, out);
            }
        }
    }

    fn switch_language(&mut self, code: &str, out: &mut String) {
        let i = self.langs.iter().position(|l| *l == self.lang).unwrap_or(0);
        let n = self.langs.len();
        let next = match code {
            "NEXT" => self.langs[(i + 1) % n].clone(),
            "PREV" => self.langs[(i + n - 1) % n].clone(),
            c if self.langs.iter().any(|l| l == c) || keys::LANGS.contains(&c) => c.to_string(),
            c => {
                let _ = writeln!(out, "toast\tНет языка «{c}»: есть {}", keys::LANGS.join(", "));
                return;
            }
        };
        self.lang = next;
        let _ = writeln!(out, "lang\t{}", self.lang);
    }

    /// Сочетание клавиш вместе с модификаторами, включёнными на панели. Буква без Ctrl/Alt/Win
    /// печатается символом текущего языка; остальное уходит событиями клавиш, как с настоящей клавиатуры.
    fn combo(&mut self, vks: &[u16], out: &mut String) {
        let Some((&last, rest)) = vks.split_last() else { return };
        let mut held: Vec<u16> = self.mods.list.iter().map(|(vk, _)| *vk).filter(|&vk| keys::is_modifier(vk)).collect();
        for &vk in rest {
            if !held.contains(&vk) {
                held.push(vk);
            }
        }
        let shift = held.iter().any(|&vk| keys::is_shift(vk));
        let other = held.iter().any(|&vk| !keys::is_shift(vk));
        if keys::is_modifier(last) {
            return self.send_with_mods(&held, last, out);
        }
        match VIRTUAL_KEY(last) {
            VK_CAPITAL => {
                self.caps = !self.caps;
                return;
            }
            VK_VOLUME_UP => return out.push_str("volume\tup\n"),
            VK_VOLUME_DOWN => return out.push_str("volume\tdown\n"),
            VK_VOLUME_MUTE => return out.push_str("volume\tmute\n"),
            VK_MEDIA_PLAY_PAUSE => return out.push_str("media\t85\n"),
            VK_MEDIA_NEXT_TRACK => return out.push_str("media\t87\n"),
            VK_MEDIA_PREV_TRACK => return out.push_str("media\t88\n"),
            VK_MEDIA_STOP => return out.push_str("media\t86\n"),
            // Enter без модификаторов: в однострочном поле — его действие («Найти», «Далее»), решает Java.
            VK_RETURN if held.is_empty() => return out.push_str("enter\n"),
            _ => {}
        }
        if !other
            && keys::is_char_key(last)
            && let Some(ch) = keys::char_for(last, &self.lang, shift, self.caps)
        {
            return text(&ch, out);
        }
        self.send_with_mods(&held, last, out);
    }

    /// Нажатия модификаторов, клавиша и отпускания: так Shift+стрелки выделяют текст и в EditText.
    fn send_with_mods(&self, held: &[u16], vk: u16, out: &mut String) {
        let code = key_code(vk);
        if code == 0 {
            return;
        }
        let mut meta = 0;
        let mut sent = Vec::new();
        for &m in held {
            if m == vk || key_code(m) == 0 {
                continue;
            }
            meta |= meta_of(m);
            let _ = writeln!(out, "key\t{}\t{meta}\t1", key_code(m));
            sent.push(m);
        }
        let own = if keys::is_modifier(vk) { meta_of(vk) } else { 0 };
        let _ = writeln!(out, "key\t{code}\t{}\t1", meta | own);
        let _ = writeln!(out, "key\t{code}\t{meta}\t0");
        for &m in sent.iter().rev() {
            meta &= !meta_of(m);
            let _ = writeln!(out, "key\t{}\t{meta}\t0", key_code(m));
        }
    }

    /// Нажать или отпустить одну клавишу (`hold:`, `press:`, `release:`) с модификаторами панели.
    fn key_event(&self, vk: u16, down: bool, out: &mut String) {
        let code = key_code(vk);
        if code == 0 {
            return;
        }
        let meta: i32 = self.mods.list.iter().map(|(m, _)| meta_of(*m)).fold(0, |a, b| a | b);
        let _ = writeln!(out, "key\t{code}\t{meta}\t{}", down as u8);
    }
}

fn text(s: &str, out: &mut String) {
    if !s.is_empty() {
        let _ = writeln!(out, "text\t{}", esc(s));
    }
}

/// Звук касания: удаление, Enter, пробел или обычный.
fn feedback_kind(tap: &[Action]) -> &'static str {
    match tap {
        [Action::Keys(v)] if v.len() == 1 && keys::is_delete(v[0]) => "delete",
        [Action::Keys(v)] if v.len() == 1 && v[0] == VK_RETURN.0 => "return",
        [Action::Keys(v)] if v.len() == 1 && v[0] == VK_SPACE.0 => "space",
        _ => "standard",
    }
}

/// Флаги модификатора в KeyEvent Android (META_*).
fn meta_of(vk: u16) -> i32 {
    match VIRTUAL_KEY(vk) {
        VK_LSHIFT | VK_SHIFT => 0x1 | 0x40,
        VK_RSHIFT => 0x1 | 0x80,
        VK_LCONTROL | VK_CONTROL => 0x1000 | 0x2000,
        VK_RCONTROL => 0x1000 | 0x4000,
        VK_LMENU | VK_MENU => 0x2 | 0x10,
        VK_RMENU => 0x2 | 0x20,
        VK_LWIN => 0x10000 | 0x20000,
        VK_RWIN => 0x10000 | 0x40000,
        _ => 0,
    }
}

/// Код клавиши Windows → код клавиши Android (KEYCODE_*); 0 — нет такой.
fn key_code(vk: u16) -> i32 {
    match vk {
        0x41..=0x5A => return 29 + (vk - 0x41) as i32,
        0x30..=0x39 => return 7 + (vk - 0x30) as i32,
        0x60..=0x69 => return 144 + (vk - 0x60) as i32,
        0x70..=0x7B => return 131 + (vk - 0x70) as i32,
        _ => {}
    }
    match VIRTUAL_KEY(vk) {
        VK_BACK => 67,
        VK_TAB => 61,
        VK_RETURN => 66,
        VK_ESCAPE => 111,
        VK_SPACE => 62,
        VK_PRIOR => 92,
        VK_NEXT => 93,
        VK_END => 123,
        VK_HOME => 122,
        VK_LEFT => 21,
        VK_UP => 19,
        VK_RIGHT => 22,
        VK_DOWN => 20,
        VK_SNAPSHOT => 120,
        VK_INSERT => 124,
        VK_DELETE => 112,
        VK_APPS => 82,
        VK_MULTIPLY => 155,
        VK_ADD => 157,
        VK_SUBTRACT => 156,
        VK_DECIMAL => 158,
        VK_DIVIDE => 154,
        VK_NUMLOCK => 143,
        VK_SCROLL => 116,
        VK_PAUSE => 121,
        VK_CAPITAL => 115,
        VK_OEM_1 => 74,
        VK_OEM_PLUS => 70,
        VK_OEM_COMMA => 55,
        VK_OEM_MINUS => 69,
        VK_OEM_PERIOD => 56,
        VK_OEM_2 => 76,
        VK_OEM_3 => 68,
        VK_OEM_4 => 71,
        VK_OEM_5 | VK_OEM_102 => 73,
        VK_OEM_6 => 72,
        VK_OEM_7 => 75,
        VK_LSHIFT | VK_SHIFT => 59,
        VK_RSHIFT => 60,
        VK_LCONTROL | VK_CONTROL => 113,
        VK_RCONTROL => 114,
        VK_LMENU | VK_MENU => 57,
        VK_RMENU => 58,
        VK_LWIN => 117,
        VK_RWIN => 118,
        _ => 0,
    }
}
