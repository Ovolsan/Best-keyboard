//! Окно панели: расположение кнопок, касания и отрисовка.

use crate::action::{Action, Lang, ScaleTo};
use crate::config::{Color, Icon, KeyDef, PanelDef, Theme};
use crate::gesture::{Circle, Dir};
use crate::keys::{self, Labels};
use crate::render::{Align, Gfx, Painter, Rect, Surface, TextStyle};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::HWND;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mouse,
    Pen,
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Нажата, ещё не сдвинулась дальше порога.
    Pressed,
    /// Сдвинулась: при отпускании сработает свайп `dir`.
    Swiping,
    /// Слайдер: действие повторяется по ходу движения, отпускание ничего не добавляет.
    Sliding,
    /// Обвели круг: при отпускании сработает круговой жест (`true` — по часовой).
    Circled(bool),
    /// Долгое нажатие повторяет действие.
    Repeating,
    /// Долгое нажатие уже сработало, отпускание ничего не делает.
    LongDone,
    /// Перетаскивание панели.
    Dragging,
    /// Палец или перо на тачпаде.
    Pad,
}

/// Жест на тачпаде: от первого касания до того, как подняты все пальцы.
pub struct PadGesture {
    pub key: usize,
    /// Скорость курсора этого тачпада.
    pub speed: f32,
    pub started: Instant,
    /// Сколько пальцев было одновременно (1 — курсор и щелчок, 2 — прокрутка и правый щелчок).
    pub fingers: usize,
    /// Сколько всего проведено, пикселей: от этого зависит, касание это или движение.
    pub travel: f32,
    /// Левая кнопка мыши зажата (подержали палец — перетаскивание).
    pub button: bool,
    /// Дробные остатки сдвига курсора и прокрутки.
    pub rest: (f32, f32),
    pub wheel: (f32, f32),
    /// Ось прокрутки двумя пальцами (`true` — вбок), выбирается по первому движению.
    pub axis: Option<bool>,
    pub last_move: Instant,
}

impl PadGesture {
    pub fn new(key: usize, speed: f32) -> PadGesture {
        let now = Instant::now();
        PadGesture { key, speed, started: now, fingers: 1, travel: 0.0, button: false, rest: (0.0, 0.0), wheel: (0.0, 0.0), axis: None, last_move: now }
    }
}

/// Одно касание пальцем, пером или кнопкой мыши.
pub struct Touch {
    pub id: u32,
    pub kind: Kind,
    pub key: Option<usize>,
    pub start: (i32, i32),
    pub last: (i32, i32),
    /// Положение окна в начале перетаскивания.
    pub origin: (i32, i32),
    pub phase: Phase,
    pub dir: Option<Dir>,
    /// Клавиши, зажатые этой кнопкой (`hold:`).
    pub held: Vec<u16>,
    pub circle: Circle,
    /// Слайдер: ось (`true` — горизонталь) и точка, от которой отсчитывается следующий шаг.
    pub slide: Option<(bool, f32)>,
}

/// Состояние модификатора, включённого с панели.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModState {
    /// До следующей клавиши.
    Latched,
    /// Зафиксирован двойным касанием.
    Locked,
    /// Включён кнопкой `toggle:`.
    Toggled,
}

/// Всё, что нужно панели для отрисовки, кроме неё самой.
pub struct View<'a> {
    pub gfx: &'a Gfx,
    pub theme: &'a Theme,
    pub bold: bool,
    pub labels: &'a Labels,
    pub mods: &'a [(u16, ModState)],
    pub names: &'a HashMap<String, String>,
    pub shown: &'a [String],
}

pub struct Panel {
    pub id: String,
    pub def: PanelDef,
    pub hwnd: HWND,
    surface: Surface,
    pub dpi: u32,
    /// Масштаб, который выбрал пользователь (поверх масштаба экрана).
    pub scale: f32,
    pub pos: (i32, i32),
    pub visible: bool,
    pub hover: Option<usize>,
    pub touches: Vec<Touch>,
    pub pad: Option<PadGesture>,
}

impl Panel {
    pub fn new(id: String, def: PanelDef, hwnd: HWND, surface: Surface, dpi: u32, scale: f32, pos: (i32, i32)) -> Panel {
        Panel { id, def, hwnd, surface, dpi, scale, pos, visible: false, hover: None, touches: Vec::new(), pad: None }
    }

    /// Пикселей в одной точке настроек.
    pub fn k(&self) -> f32 {
        self.dpi as f32 / 96.0 * self.scale
    }

    pub fn size(&self) -> (i32, i32) {
        let (w, h) = self.def.keys.iter().fold((0f32, 0f32), |(w, h), k| (w.max(k.x + k.w), h.max(k.y + k.h)));
        let (u, p, k) = (self.def.unit, self.def.padding, self.k());
        (((w * u + 2.0 * p) * k).ceil() as i32, ((h * u + 2.0 * p) * k).ceil() as i32)
    }

    pub fn key_rect(&self, i: usize) -> Rect {
        let key = &self.def.keys[i];
        let k = self.k();
        let (u, p, g) = (self.def.unit * k, self.def.padding * k, self.def.gap * k / 2.0);
        Rect {
            l: p + key.x * u + g,
            t: p + key.y * u + g,
            r: p + (key.x + key.w) * u - g,
            b: p + (key.y + key.h) * u - g,
        }
    }

    /// Кнопка под точкой окна. Касание в зазоре между кнопками достаётся ближайшей.
    pub fn key_at(&self, x: i32, y: i32) -> Option<usize> {
        let (fx, fy) = (x as f32, y as f32);
        let n = self.def.keys.len();
        let half_gap = self.def.gap * self.k() / 2.0 + 0.5;
        (0..n)
            .find(|&i| self.key_rect(i).contains(fx, fy))
            .or_else(|| (0..n).find(|&i| self.key_rect(i).inset(-half_gap).contains(fx, fy)))
    }

    pub fn clear_images(&self) {
        self.surface.clear_images();
    }

    pub fn is_dragging(&self) -> bool {
        self.touches.iter().any(|t| t.phase == Phase::Dragging)
    }

    pub fn render(&mut self, v: &View) -> windows::core::Result<()> {
        let (w, h) = self.size();
        let k = self.k();
        let u = self.def.unit * k;
        let theme = v.theme;
        let items: Vec<KeyLook> = (0..self.def.keys.len()).map(|i| self.look(i, v)).collect();
        let full = Rect { l: 0.0, t: 0.0, r: w as f32, b: h as f32 };
        let background = self.def.background;
        let dragging = self.is_dragging();
        let radius = theme.radius * u;
        let outer = radius + self.def.padding * k;
        self.surface.paint(v.gfx, w, h, |p| {
            if background {
                p.round_rect(full.inset(0.5), outer, theme.background);
            }
            for it in &items {
                draw_key(p, it, theme, radius);
            }
            if dragging {
                p.stroke_round_rect(full.inset(k), outer, theme.border, 2.0 * k);
            }
        })?;
        let alpha = (self.def.opacity * 255.0).round() as u8;
        self.surface.present(self.hwnd, alpha)
    }

    fn look(&self, i: usize, v: &View) -> KeyLook {
        let key = &self.def.keys[i];
        let t = v.theme;
        let u = self.def.unit * self.k();
        let rect = self.key_rect(i);
        let touch = self.touches.iter().find(|t| t.key == Some(i) && t.phase != Phase::Dragging);
        let swiping = touch.and_then(|t| (t.phase == Phase::Swiping).then_some(t.dir).flatten());
        let mod_state = match key.tap.as_slice() {
            [Action::Sticky(vk) | Action::Toggle(vk)] => v.mods.iter().find(|(m, _)| m == vk).map(|(_, s)| *s),
            _ => None,
        };
        let panel_on = matches!(key.tap.as_slice(), [Action::PanelToggle(id)] if v.shown.contains(id));
        let phase = touch.map(|t| t.phase);
        let grabbed = self.pad.as_ref().is_some_and(|g| g.key == i && g.button);
        let (fill, text) = match (touch, mod_state) {
            // Тачпад под пальцем чуть светлее, с зажатой кнопкой мыши — как зажатый модификатор.
            _ if grabbed => (t.key_latched, t.text),
            _ if phase == Some(Phase::Pad) => (t.key_hover, t.text),
            _ if phase == Some(Phase::Sliding) => (t.key_latched, t.hint_active),
            _ if matches!(phase, Some(Phase::Circled(_))) => (t.key_latched, t.hint_active),
            (Some(_), _) if swiping.is_some() => (t.key_hover, t.text),
            (Some(_), _) => (t.key_pressed, t.text_pressed),
            (None, Some(ModState::Locked | ModState::Toggled)) => (t.key_locked, t.text_pressed),
            (None, Some(ModState::Latched)) => (t.key_latched, t.text),
            _ if panel_on => (t.key_latched, t.text),
            _ if self.hover == Some(i) => (t.key_hover, t.text),
            _ if key.accent => (t.key_accent, t.text),
            _ => (t.key, t.text),
        };
        // Пока круг обведён, на клавише видно, что получится при отпускании.
        let circled = match phase {
            Some(Phase::Circled(cw)) => key.circle(cw).map(|a| circle_label(&a, v)),
            _ => None,
        };
        // Кнопка показывает свой слой раскладки и слой Shift (если они заданы).
        let (shift, lang) = (v.labels.shift, v.labels.lang.as_str());
        // Действия слоя Shift выполняются с отпущенным Shift — и подписи к ним без Shift.
        let plain = Labels { shift: false, ..v.labels.clone() };
        let pv = View { labels: &plain, ..*v };
        let face = key.face_for(shift, lang);
        let icon = face.icon.cloned().filter(|_| circled.is_none());
        // Без своей подписи кнопка подписывается по действию — если панель это разрешает.
        // `label = ""` — подписи нет совсем.
        let auto = || {
            if icon.is_some() || !self.def.auto_labels {
                String::new()
            } else {
                auto_label(face.tap, if face.shifted { &pv } else { v }, false)
            }
        };
        let label = circled.unwrap_or_else(|| face.label.map(str::to_string).unwrap_or_else(auto));
        let sliding = touch.and_then(|t| t.slide.filter(|_| t.phase == Phase::Sliding)).map(|(h, _)| h);
        let hints: Vec<Hint> = Dir::ALL
            .into_iter()
            .filter_map(|d| {
                if key.touchpad.is_some() {
                    return None;
                }
                if let Some((s, shifted)) = key.swipe_for(d, shift, lang) {
                    let text = match (&s.label, &s.icon) {
                        (Some(l), _) => l.clone(),
                        (None, Some(_)) => String::new(),
                        (None, None) if self.def.auto_hints => auto_label(&s.actions, if shifted { &pv } else { v }, true),
                        (None, None) => String::new(),
                    };
                    // Свайп без подписи и значка в углу не виден (и не теснит основную подпись).
                    if text.is_empty() && s.icon.is_none() {
                        return None;
                    }
                    return Some(Hint { dir: d, text, icon: s.icon.clone(), active: swiping == Some(d) });
                }
                // Стрелки по краям показывают, что клавиша — слайдер.
                let sl = key.slider.as_ref()?;
                let (arrow, horizontal, actions) = match d {
                    Dir::W => ("◂", true, &sl.left),
                    Dir::E => ("▸", true, &sl.right),
                    Dir::N => ("▴", false, &sl.up),
                    Dir::S => ("▾", false, &sl.down),
                    _ => return None,
                };
                (!actions.is_empty()).then(|| Hint { dir: d, text: arrow.to_string(), icon: None, active: sliding == Some(horizontal) })
            })
            .collect();
        KeyLook {
            rect,
            round: key.round,
            fill,
            text,
            label_size: label_size(key, &label, u, rect, !hints.is_empty()),
            label,
            hint_size: (u * 0.24).min(rect.h() * 0.28) * if key.round { 0.8 } else { 1.0 },
            hints,
            bold: v.bold,
            icon,
            icon_size: key.icon_size,
            icon_offset: key.icon_offset,
        }
    }
}

struct KeyLook {
    rect: Rect,
    round: bool,
    fill: Color,
    text: Color,
    label: String,
    label_size: f32,
    hints: Vec<Hint>,
    hint_size: f32,
    bold: bool,
    icon: Option<Icon>,
    icon_size: Option<f32>,
    icon_offset: [f32; 2],
}

/// Подпись свайпа в углу кнопки: текст и/или значок.
struct Hint {
    dir: Dir,
    text: String,
    icon: Option<Icon>,
    active: bool,
}

/// Значок в прямоугольнике: символ шрифта значков размером `size` или картинка, вписанная в квадрат `size`.
fn draw_icon(p: &Painter, icon: &Icon, r: Rect, size: f32, h: Align, v: Align, color: Color) {
    match icon {
        Icon::Glyph(c) => {
            let style = TextStyle { size, bold: false, h, v, color, max_w: r.w(), max_h: r.h(), icon: true };
            p.text(&c.to_string(), r, &style);
        }
        Icon::Image(path) => {
            let x = match h {
                Align::Start => r.l,
                Align::Center => (r.l + r.r - size) / 2.0,
                Align::End => r.r - size,
            };
            let y = match v {
                Align::Start => r.t,
                Align::Center => (r.t + r.b - size) / 2.0,
                Align::End => r.b - size,
            };
            p.image(path, Rect { l: x, t: y, r: x + size, b: y + size }, color);
        }
    }
}

fn label_size(key: &KeyDef, label: &str, u: f32, rect: Rect, has_hints: bool) -> f32 {
    let size = key.font.map(|f| f * u).unwrap_or_else(|| {
        let longest = label.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        u * match longest {
            0..=2 => 0.46,
            3..=4 => 0.34,
            _ => 0.28,
        }
    });
    if has_hints { size.min(rect.h() * 0.45) } else { size.min(rect.h() * 0.62) }
}

fn draw_key(p: &Painter, it: &KeyLook, t: &Theme, radius: f32) {
    if it.round {
        p.ellipse(it.rect, it.fill);
    } else {
        p.round_rect(it.rect, radius, it.fill);
    }
    // У круглой кнопки подписи свайпов прижимаются ближе к центру, чтобы не вылезать за круг.
    let inset = if it.round { it.rect.w().min(it.rect.h()) * 0.17 } else { it.hint_size * 0.3 };
    let inner = it.rect.inset(inset);
    let align = [Align::Start, Align::Center, Align::End];
    for hint in &it.hints {
        let (col, row) = hint.dir.grid();
        let (h, v) = (align[(col + 1) as usize], align[(row + 1) as usize]);
        let size = if hint.active { it.hint_size * 1.3 } else { it.hint_size };
        let color = if hint.active { t.hint_active } else { t.hint };
        if let Some(icon) = &hint.icon {
            draw_icon(p, icon, inner, size * 1.25, h, v, color);
            continue;
        }
        let style = TextStyle {
            size,
            bold: hint.active || it.bold,
            h,
            v,
            color,
            max_w: inner.w() * if col == 0 { 0.6 } else if it.round { 0.3 } else { 0.4 },
            max_h: inner.h() * 0.45,
            icon: false,
        };
        p.text(&hint.text, inner, &style);
    }
    // Основная подпись отодвигается от подписей свайпов сверху или снизу.
    let top = it.hints.iter().any(|h| h.dir.grid().1 < 0);
    let bottom = it.hints.iter().any(|h| h.dir.grid().1 > 0);
    let shift = match (top, bottom) {
        (true, false) => it.hint_size * 0.35,
        (false, true) => -it.hint_size * 0.35,
        _ => 0.0,
    };
    let sides = it.hints.iter().any(|h| h.dir.grid().0 != 0);
    let mut rect = Rect { t: it.rect.t + shift, b: it.rect.b + shift, ..it.rect };
    let mut label_size = it.label_size;
    if let Some(icon) = &it.icon {
        // Значок сверху, подпись (если есть) мелко под ним. Свой размер и сдвиг — из настроек кнопки.
        let side = it.rect.w().min(it.rect.h());
        let (mut icon_rect, auto) = if it.label.is_empty() {
            (rect, side * 0.5)
        } else {
            let split = rect.t + rect.h() * 0.62;
            let icon_rect = Rect { b: split, ..rect };
            rect = Rect { t: split - rect.h() * 0.04, ..rect };
            label_size = label_size.min(rect.h() * 0.8);
            (icon_rect, it.rect.w().min(icon_rect.h()) * 0.62)
        };
        let size = it.icon_size.map(|s| s * side).unwrap_or(auto);
        let (dx, dy) = (it.icon_offset[0] * it.rect.w(), it.icon_offset[1] * it.rect.h());
        icon_rect = Rect { l: icon_rect.l + dx, r: icon_rect.r + dx, t: icon_rect.t + dy, b: icon_rect.b + dy };
        if it.icon_size.is_some() {
            // Заданный размер — не ужимаем по высоте половины кнопки.
            let c = ((icon_rect.l + icon_rect.r) / 2.0, (icon_rect.t + icon_rect.b) / 2.0);
            let half = size.max(icon_rect.h()) / 2.0;
            icon_rect = Rect { t: c.1 - half, b: c.1 + half, ..icon_rect };
        }
        draw_icon(p, icon, icon_rect, size, Align::Center, Align::Center, it.text);
    }
    let style = TextStyle {
        size: label_size,
        bold: it.bold,
        h: Align::Center,
        v: Align::Center,
        color: it.text,
        max_w: it.rect.w() * match (sides, it.round) {
            (true, true) => 0.3,
            (true, false) => 0.6,
            _ => 0.9,
        },
        max_h: rect.h() * 0.8,
        icon: false,
    };
    p.text(&it.label, rect, &style);
}

/// Подпись результата кругового жеста: «Shift+буква» показывается заглавной буквой.
fn circle_label(actions: &[Action], v: &View) -> String {
    if let [Action::Keys(vks)] = actions
        && let [m, vk] = vks.as_slice()
        && keys::is_shift(*m)
    {
        let shifted = Labels { shift: true, ..v.labels.clone() };
        return shifted.key(*vk);
    }
    auto_label(actions, v, false)
}

/// Подпись по действию, если она не задана в настройках.
fn auto_label(actions: &[Action], v: &View, hint: bool) -> String {
    let Some(first) = actions.iter().find(|a| !matches!(a, Action::Wait(_))) else { return String::new() };
    let s = match first {
        Action::Keys(vks) if vks.len() == 1 => v.labels.key(vks[0]),
        Action::Keys(vks) => {
            let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
            let tail: Vec<String> = rest.iter().map(|&k| keys::latin_label(k)).collect();
            if mods.iter().all(|&m| keys::is_shift(m)) && let [k] = rest.as_slice() && keys::is_char_key(*k) && keys::name_label(*k).is_none() {
                // Shift+2 — это «@» (в своей раскладке): показываем сам символ.
                Labels { shift: true, ..v.labels.clone() }.key(*k)
            } else if hint {
                let prefix: String = mods.iter().map(|&m| keys::short_modifier(m)).collect();
                format!("{prefix}{}", tail.join("+"))
            } else {
                let mut parts: Vec<String> = mods.iter().filter_map(|&m| keys::name_label(m)).collect();
                parts.extend(tail);
                parts.join("+")
            }
        }
        Action::Text(s) => s.trim().to_string(),
        Action::Sticky(vk) | Action::Toggle(vk) => v.labels.key(*vk),
        Action::Hold(vks) | Action::Press(vks) | Action::Release(vks) => {
            vks.iter().map(|&k| v.labels.key(k)).collect::<Vec<_>>().join("+")
        }
        Action::Set(name) => name.clone(),
        Action::Edit => "✎".into(),
        Action::Scale(ScaleTo::Step(f)) => if *f > 1.0 { "🔍+".into() } else { "🔍−".into() },
        Action::Scale(ScaleTo::Values(v)) => v.iter().map(|x| format!("{:.0}%", x * 100.0)).collect::<Vec<_>>().join("/"),
        Action::Language(Lang::Next) => v.labels.lang.clone(),
        Action::Language(Lang::Prev) => format!("◂{}", v.labels.lang),
        Action::Language(Lang::Code(code)) => code.clone(),
        Action::TogglePanels => "⌨".into(),
        Action::Menu => "☰".into(),
        Action::Move => "✥".into(),
        Action::HideSelf => "✕".into(),
        Action::Quit => "⏻".into(),
        Action::Run(_) => "▶".into(),
        Action::PanelToggle(id) | Action::PanelShow(id) | Action::PanelHide(id) | Action::Switch(id) => {
            v.names.get(id).cloned().unwrap_or_else(|| id.clone())
        }
        Action::Wait(_) => String::new(),
    };
    if hint && s.is_empty() { "␣".into() } else { s }
}
