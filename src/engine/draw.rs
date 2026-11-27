//! Что нарисовать: прямоугольники, надписи, значки — одинаково для Direct2D (Windows) и Canvas (Android).
//! Подгонка надписи под `max_w`×`max_h` — у рисовальщика: он знает свои шрифты.

use crate::config::Color;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Rect {
    pub fn w(&self) -> f32 {
        self.r - self.l
    }

    pub fn h(&self) -> f32 {
        self.b - self.t
    }

    pub fn inset(&self, d: f32) -> Rect {
        Rect { l: self.l + d, t: self.t + d, r: self.r - d, b: self.b - d }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Start,
    Center,
    End,
}

/// Как нарисовать надпись. Если она не влезает в `max_w`×`max_h`, шрифт уменьшается.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub bold: bool,
    pub h: Align,
    pub v: Align,
    pub color: Color,
    pub max_w: f32,
    pub max_h: f32,
    /// Рисовать шрифтом значков.
    pub icon: bool,
}

/// Один шаг рисования.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    RoundRect { rect: Rect, radius: f32, color: Color },
    StrokeRoundRect { rect: Rect, radius: f32, color: Color, width: f32 },
    Ellipse { rect: Rect, color: Color },
    Text { text: String, rect: Rect, style: TextStyle },
    /// Картинка из папки настроек, вписанная в `rect`; одноцветный SVG окрашивается `tint`.
    Image { path: String, rect: Rect, tint: Color },
}
