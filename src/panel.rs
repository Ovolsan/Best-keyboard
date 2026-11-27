//! Окно панели: расположение кнопок, касания (общий движок) и отрисовка.

use crate::config::{PanelDef, Theme};
use crate::engine::draw::Prim;
use crate::engine::look::{self, KeyState, LookCtx};
use crate::engine::touch::Keypad;
use crate::keys::Labels;
use crate::render::{Gfx, Rect, Surface};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::HWND;

pub use crate::engine::mods::ModState;
pub use crate::engine::touch::{Phase, Touch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mouse,
    Pen,
    Touch,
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
    /// Где должен быть курсор. Своё положение, а не GetCursorPos: Windows при касании может
    /// переставить стрелку под палец, а курсор тачпада остаётся там, куда его довели.
    pub pos: (f32, f32),
    /// Дробный остаток прокрутки.
    pub wheel: (f32, f32),
    /// Ось прокрутки двумя пальцами (`true` — вбок), выбирается по первому движению.
    pub axis: Option<bool>,
    pub last_move: Instant,
}

impl PadGesture {
    pub fn new(key: usize, speed: f32, pos: (i32, i32)) -> PadGesture {
        let now = Instant::now();
        let pos = (pos.0 as f32, pos.1 as f32);
        PadGesture { key, speed, started: now, fingers: 1, travel: 0.0, button: false, pos, wheel: (0.0, 0.0), axis: None, last_move: now }
    }

    /// Целая точка курсора.
    pub fn point(&self) -> (i32, i32) {
        (self.pos.0.round() as i32, self.pos.1.round() as i32)
    }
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
    /// Касания (общий движок): кнопки, свайпы, перетаскивание; касания тачпада — с фазой `Pad`.
    pub keypad: Keypad,
    /// Чем сделано касание: мышь, перо или палец.
    pub kinds: HashMap<u32, Kind>,
    /// Где стояло окно, когда его начали тащить.
    pub drag_origin: (i32, i32),
    pub pad: Option<PadGesture>,
}

impl Panel {
    pub fn new(id: String, def: PanelDef, hwnd: HWND, surface: Surface, dpi: u32, scale: f32, pos: (i32, i32)) -> Panel {
        Panel {
            id,
            def,
            hwnd,
            surface,
            dpi,
            scale,
            pos,
            visible: false,
            hover: None,
            keypad: Keypad::default(),
            kinds: HashMap::new(),
            drag_origin: pos,
            pad: None,
        }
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
        self.keypad.is_dragging()
    }

    pub fn render(&mut self, v: &View) -> windows::core::Result<()> {
        let (w, h) = self.size();
        let k = self.k();
        let u = self.def.unit * k;
        let theme = v.theme;
        let ctx = LookCtx { theme, bold: v.bold, layout: v.labels, mods: v.mods, names: v.names, shown: v.shown, unit: u, radius: theme.radius * u };
        let full = Rect { l: 0.0, t: 0.0, r: w as f32, b: h as f32 };
        let outer = theme.radius * u + self.def.padding * k;
        let mut prims = Vec::new();
        if self.def.background {
            look::panel_background(full, outer, theme, &mut prims);
        }
        for i in 0..self.def.keys.len() {
            let touch = self.keypad.touches.iter().find(|t| t.key == Some(i) && t.phase != Phase::Dragging);
            let state = KeyState {
                hover: self.hover == Some(i),
                grabbed: self.pad.as_ref().is_some_and(|g| g.key == i && g.button),
                pad: false,
            };
            look::key_prims(&self.def.keys[i], self.key_rect(i), touch, state, &ctx, &mut prims);
        }
        if self.is_dragging() {
            look::drag_frame(full, outer, k, theme, &mut prims);
        }
        self.surface.paint(v.gfx, w, h, |p| {
            for prim in &prims {
                match prim {
                    Prim::RoundRect { rect, radius, color } => p.round_rect(*rect, *radius, *color),
                    Prim::StrokeRoundRect { rect, radius, color, width } => p.stroke_round_rect(*rect, *radius, *color, *width),
                    Prim::Ellipse { rect, color } => p.ellipse(*rect, *color),
                    Prim::Text { text, rect, style } => p.text(text, *rect, style),
                    Prim::Image { path, rect, tint } => p.image(path, *rect, *tint),
                }
            }
        })?;
        let alpha = (self.def.opacity * 255.0).round() as u8;
        self.surface.present(self.hwnd, alpha)
    }
}
