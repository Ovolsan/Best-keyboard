//! Как выглядит кнопка: цвет по состоянию, подпись (своя или по действию), подписи свайпов в углах,
//! значок. Результат — список рисования (`Prim`), одинаковый для всех систем.

use crate::action::{Action, Lang, ScaleTo};
use crate::config::{Color, Icon, KeyDef, Theme};
use crate::engine::Layout;
use crate::engine::draw::{Align, Prim, Rect, TextStyle};
use crate::engine::mods::ModState;
use crate::engine::touch::{Phase, Touch};
use crate::gesture::Dir;
use crate::keys;
use std::collections::HashMap;

/// Всё, что нужно для вида кнопок, кроме самой кнопки.
pub struct LookCtx<'a> {
    pub theme: &'a Theme,
    pub bold: bool,
    pub layout: &'a dyn Layout,
    pub mods: &'a [(u16, ModState)],
    /// Названия панелей по id — для подписей `panel:`, `switch:`.
    pub names: &'a HashMap<String, String>,
    /// Какие панели сейчас показаны — кнопка `panel:` такой панели подсвечена.
    pub shown: &'a [String],
    /// Пикселей в ячейке: от неё размеры шрифтов.
    pub unit: f32,
    /// Скругление кнопок, пикселей.
    pub radius: f32,
}

/// Что сейчас с кнопкой, кроме касания.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyState {
    /// Под пером или мышью (без касания).
    pub hover: bool,
    /// Тачпад держит левую кнопку мыши (Windows).
    pub grabbed: bool,
    /// Палец на тачпаде (Windows).
    pub pad: bool,
}

/// Подпись свайпа в углу кнопки: текст и/или значок.
struct Hint {
    dir: Dir,
    text: String,
    icon: Option<Icon>,
    active: bool,
}

/// Фон панели (рисуется первым).
pub fn panel_background(full: Rect, outer: f32, theme: &Theme, out: &mut Vec<Prim>) {
    out.push(Prim::RoundRect { rect: full.inset(0.5), radius: outer, color: theme.background });
}

/// Рамка вокруг панели, пока её тащат (рисуется последней, поверх кнопок); `k` — пикселей в точке.
pub fn drag_frame(full: Rect, outer: f32, k: f32, theme: &Theme, out: &mut Vec<Prim>) {
    out.push(Prim::StrokeRoundRect { rect: full.inset(k), radius: outer, color: theme.border, width: 2.0 * k });
}

/// Кнопка `key` в прямоугольнике `rect`; `touch` — касание на ней (не перетаскивание).
pub fn key_prims(key: &KeyDef, rect: Rect, touch: Option<&Touch>, state: KeyState, ctx: &LookCtx, out: &mut Vec<Prim>) {
    let t = ctx.theme;
    let u = ctx.unit;
    let touch = touch.filter(|t| t.phase != Phase::Dragging);
    let phase = touch.map(|t| t.phase);
    let swiping = touch.and_then(|t| (t.phase == Phase::Swiping).then_some(t.dir).flatten());
    let mod_state = match key.tap.as_slice() {
        [Action::Sticky(vk) | Action::Toggle(vk)] => ctx.mods.iter().find(|(m, _)| m == vk).map(|(_, s)| *s),
        _ => None,
    };
    let panel_on = matches!(key.tap.as_slice(), [Action::PanelToggle(id)] if ctx.shown.contains(id));
    let (fill, text) = match (touch, mod_state) {
        // Тачпад под пальцем чуть светлее, с зажатой кнопкой мыши — как зажатый модификатор.
        _ if state.grabbed => (t.key_latched, t.text),
        _ if state.pad || phase == Some(Phase::Pad) => (t.key_hover, t.text),
        _ if phase == Some(Phase::Sliding) => (t.key_latched, t.hint_active),
        _ if matches!(phase, Some(Phase::Circled(_))) => (t.key_latched, t.hint_active),
        (Some(_), _) if swiping.is_some() => (t.key_hover, t.text),
        (Some(_), _) => (t.key_pressed, t.text_pressed),
        (None, Some(ModState::Locked | ModState::Toggled | ModState::Held)) => (t.key_locked, t.text_pressed),
        (None, Some(ModState::Latched)) => (t.key_latched, t.text),
        _ if panel_on => (t.key_latched, t.text),
        _ if state.hover => (t.key_hover, t.text),
        _ if key.accent => (t.key_accent, t.text),
        _ => (t.key, t.text),
    };
    // Пока круг обведён, на клавише видно, что получится при отпускании.
    let circled = match phase {
        Some(Phase::Circled(cw)) => key.circle(cw).map(|a| circle_label(&a, ctx)),
        _ => None,
    };
    // Кнопка показывает свой слой раскладки и слой Shift (если они заданы).
    let (shift, lang) = (ctx.layout.shift(), ctx.layout.lang());
    let face = key.face_for(shift, lang);
    let icon = face.icon.cloned().filter(|_| circled.is_none());
    // Действия слоя Shift выполняются с отпущенным Shift — и подписи к ним без Shift.
    let auto = || if icon.is_some() { String::new() } else { auto_label(face.tap, ctx, if face.shifted { Some(false) } else { None }, false) };
    let label = circled.unwrap_or_else(|| face.label.map(str::to_string).unwrap_or_else(auto));
    let sliding = touch.and_then(|t| t.slide.filter(|_| t.phase == Phase::Sliding)).map(|(h, _)| h);
    let hints: Vec<Hint> = Dir::ALL
        .into_iter()
        .filter_map(|d| {
            if key.touchpad.is_some() {
                return None;
            }
            if let Some((s, shifted)) = key.swipe_for(d, shift, lang) {
                // Свайп убран в этом слое (`none`) — подсказки нет.
                if s.actions.iter().all(|a| matches!(a, Action::Nothing)) {
                    return None;
                }
                let text = match (&s.label, &s.icon) {
                    (Some(l), _) => l.clone(),
                    (None, Some(_)) => String::new(),
                    (None, None) => auto_label(&s.actions, ctx, if shifted { Some(false) } else { None }, true),
                };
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
    let hint_size = (u * 0.24).min(rect.h() * 0.28) * if key.round { 0.8 } else { 1.0 };
    let label_size = label_size(key, &label, u, rect, !hints.is_empty());

    // Кнопка.
    if key.round {
        out.push(Prim::Ellipse { rect, color: fill });
    } else {
        out.push(Prim::RoundRect { rect, radius: ctx.radius, color: fill });
    }
    // У круглой кнопки подписи свайпов прижимаются ближе к центру, чтобы не вылезать за круг.
    let inset = if key.round { rect.w().min(rect.h()) * 0.17 } else { hint_size * 0.3 };
    let inner = rect.inset(inset);
    let align = [Align::Start, Align::Center, Align::End];
    for hint in &hints {
        let (col, row) = hint.dir.grid();
        let (h, v) = (align[(col + 1) as usize], align[(row + 1) as usize]);
        let size = if hint.active { hint_size * 1.3 } else { hint_size };
        let color = if hint.active { t.hint_active } else { t.hint };
        if let Some(icon) = &hint.icon {
            icon_prim(icon, inner, size * 1.25, h, v, color, out);
            continue;
        }
        let style = TextStyle {
            size,
            bold: hint.active || ctx.bold,
            h,
            v,
            color,
            max_w: inner.w() * if col == 0 { 0.6 } else if key.round { 0.3 } else { 0.4 },
            max_h: inner.h() * 0.45,
            icon: false,
        };
        out.push(Prim::Text { text: hint.text.clone(), rect: inner, style });
    }
    // Основная подпись отодвигается от подписей свайпов сверху или снизу.
    let top = hints.iter().any(|h| h.dir.grid().1 < 0);
    let bottom = hints.iter().any(|h| h.dir.grid().1 > 0);
    let shift_y = match (top, bottom) {
        (true, false) => hint_size * 0.35,
        (false, true) => -hint_size * 0.35,
        _ => 0.0,
    };
    let sides = hints.iter().any(|h| h.dir.grid().0 != 0);
    let mut lr = Rect { t: rect.t + shift_y, b: rect.b + shift_y, ..rect };
    let mut label_size = label_size;
    if let Some(icon) = &icon {
        // Значок сверху, подпись (если есть) мелко под ним. Свой размер и сдвиг — из настроек кнопки.
        let side = rect.w().min(rect.h());
        let (mut icon_rect, auto) = if label.is_empty() {
            (lr, side * 0.5)
        } else {
            let split = lr.t + lr.h() * 0.62;
            let icon_rect = Rect { b: split, ..lr };
            lr = Rect { t: split - lr.h() * 0.04, ..lr };
            label_size = label_size.min(lr.h() * 0.8);
            (icon_rect, rect.w().min(icon_rect.h()) * 0.62)
        };
        let size = key.icon_size.map(|s| s * side).unwrap_or(auto);
        let (dx, dy) = (key.icon_offset[0] * rect.w(), key.icon_offset[1] * rect.h());
        icon_rect = Rect { l: icon_rect.l + dx, r: icon_rect.r + dx, t: icon_rect.t + dy, b: icon_rect.b + dy };
        if key.icon_size.is_some() {
            // Заданный размер — не ужимаем по высоте половины кнопки.
            let c = ((icon_rect.l + icon_rect.r) / 2.0, (icon_rect.t + icon_rect.b) / 2.0);
            let half = size.max(icon_rect.h()) / 2.0;
            icon_rect = Rect { t: c.1 - half, b: c.1 + half, ..icon_rect };
        }
        icon_prim(icon, icon_rect, size, Align::Center, Align::Center, text, out);
    }
    if !label.is_empty() {
        let style = TextStyle {
            size: label_size,
            bold: ctx.bold,
            h: Align::Center,
            v: Align::Center,
            color: text,
            max_w: rect.w() * match (sides, key.round) {
                (true, true) => 0.3,
                (true, false) => 0.6,
                _ => 0.9,
            },
            max_h: lr.h() * 0.8,
            icon: false,
        };
        out.push(Prim::Text { text: label, rect: lr, style });
    }
}

/// Значок в прямоугольнике: символ шрифта значков размером `size` или картинка, вписанная в квадрат `size`.
fn icon_prim(icon: &Icon, r: Rect, size: f32, h: Align, v: Align, color: Color, out: &mut Vec<Prim>) {
    match icon {
        Icon::Glyph(c) => {
            let style = TextStyle { size, bold: false, h, v, color, max_w: r.w(), max_h: r.h(), icon: true };
            out.push(Prim::Text { text: c.to_string(), rect: r, style });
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
            out.push(Prim::Image { path: path.clone(), rect: Rect { l: x, t: y, r: x + size, b: y + size }, tint: color });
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

/// Подпись результата кругового жеста: «Shift+буква» показывается заглавной буквой.
fn circle_label(actions: &[Action], ctx: &LookCtx) -> String {
    if let [Action::Keys(vks)] = actions
        && let [m, vk] = vks.as_slice()
        && keys::is_shift(*m)
    {
        return ctx.layout.key(*vk, true);
    }
    auto_label(actions, ctx, None, false)
}

/// Подпись по действию, если она не задана в настройках. `shift` — подписать клавиши так,
/// будто Shift в этом положении (None — как сейчас).
pub fn auto_label(actions: &[Action], ctx: &LookCtx, shift: Option<bool>, hint: bool) -> String {
    let l = ctx.layout;
    let sh = shift.unwrap_or_else(|| l.shift());
    let Some(first) = actions.iter().find(|a| !matches!(a, Action::Wait(_))) else { return String::new() };
    let s = match first {
        Action::Keys(vks) if vks.len() == 1 => l.key(vks[0], sh),
        Action::Keys(vks) => {
            let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
            let tail: Vec<String> = rest.iter().map(|&k| keys::latin_label(k)).collect();
            if mods.iter().all(|&m| keys::is_shift(m)) && let [k] = rest.as_slice() && keys::is_char_key(*k) && keys::name_label(*k).is_none() {
                // Shift+2 — это «@» (в своей раскладке): показываем сам символ.
                l.key(*k, true)
            } else if hint {
                let prefix: String = mods.iter().map(|&m| keys::short_modifier(m)).collect();
                format!("{prefix}{}", tail.join("+"))
            } else {
                let mut parts: Vec<String> = mods.iter().filter_map(|&m| keys::name_label(m)).collect();
                parts.extend(tail);
                parts.join("+")
            }
        }
        Action::Text(s) | Action::Paste(s) => s.trim().to_string(),
        Action::Sticky(vk) | Action::Toggle(vk) => l.key(*vk, sh),
        Action::Hold(vks) | Action::Press(vks) | Action::Release(vks) => vks.iter().map(|&k| l.key(k, sh)).collect::<Vec<_>>().join("+"),
        Action::Set(name) => name.clone(),
        Action::Edit => "✎".into(),
        Action::Scale(ScaleTo::Step(f)) => {
            if *f > 1.0 {
                "🔍+".into()
            } else {
                "🔍−".into()
            }
        }
        Action::Scale(ScaleTo::Values(v)) => v.iter().map(|x| format!("{:.0}%", x * 100.0)).collect::<Vec<_>>().join("/"),
        Action::Language(Lang::Next) => l.lang().to_string(),
        Action::Language(Lang::Prev) => format!("◂{}", l.lang()),
        Action::Language(Lang::Code(code)) => code.clone(),
        Action::TogglePanels => "⌨".into(),
        Action::Menu => "☰".into(),
        Action::Move => "✥".into(),
        Action::HideSelf => "✕".into(),
        Action::Quit => "⏻".into(),
        Action::Floating => "⧉".into(),
        Action::Nothing => String::new(),
        Action::Run(_) => "▶".into(),
        Action::PanelToggle(id) | Action::PanelShow(id) | Action::PanelHide(id) | Action::Switch(id) => {
            ctx.names.get(id).cloned().unwrap_or_else(|| id.clone())
        }
        Action::Wait(_) => String::new(),
    };
    if hint && s.is_empty() { "␣".into() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use crate::engine::TableLayout;

    fn texts(out: &[Prim]) -> Vec<String> {
        out.iter().filter_map(|p| if let Prim::Text { text, style, .. } = p { (!style.icon).then(|| text.clone()) } else { None }).collect()
    }

    #[test]
    fn labels_follow_layout_and_layers() {
        let def = config::parse_panel(
            "t",
            "[[key]]\nat = [0, 0]\ntap = \"q\"\nn = \"ctrl+c\"\nlang.ru = { nw = \"text:ё\" }\n\n[[key]]\nat = [1, 0]\ntap = \"mod:shift\"\n",
        )
        .unwrap();
        let theme = Theme::default();
        let names = HashMap::new();
        let draw = |lang: &str, shift: bool, mods: &[(u16, ModState)], key: usize| {
            let layout = TableLayout { lang: lang.into(), shift, caps: false };
            let ctx = LookCtx { theme: &theme, bold: false, layout: &layout, mods, names: &names, shown: &[], unit: 40.0, radius: 4.0 };
            let mut out = Vec::new();
            key_prims(&def.keys[key], Rect { l: 0.0, t: 0.0, r: 40.0, b: 40.0 }, None, KeyState::default(), &ctx, &mut out);
            out
        };
        let en = draw("EN", false, &[], 0);
        assert_eq!(texts(&en), vec!["^C", "q"]);
        assert_eq!(texts(&draw("RU", false, &[], 0)), vec!["^C", "ё", "й"]);
        // С Shift свайпы обычного слоя и слоя раскладки не действуют — и подсказок к ним нет.
        assert_eq!(texts(&draw("RU", true, &[], 0)), vec!["Й"]);
        // Модификатор на одно нажатие подсвечен своим цветом.
        let lshift = crate::keys::parse("shift").unwrap();
        let latched = draw("EN", true, &[(lshift, ModState::Latched)], 1);
        assert!(matches!(latched[0], Prim::RoundRect { color, .. } if color == theme.key_latched));
        assert_eq!(texts(&latched), vec!["Shift"]);
    }
}
