//! Размер окна редактора (и настроек — это то же окно) между запусками: размер, «развёрнуто»,
//! «во весь экран». Положение не запоминается: мониторы бывают другие. Только Windows.

use eframe::egui;
use std::cell::RefCell;
use std::path::Path;
use std::time::{Duration, Instant};

const FILE: &str = "editor_window.txt";
/// Пока окно тянут, размер меняется каждый кадр: записать, когда он постоит.
const SETTLE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct State {
    pub size: [f32; 2],
    pub maximized: bool,
    pub fullscreen: bool,
}

pub const DEFAULT: State = State { size: [1180.0, 780.0], maximized: false, fullscreen: false };

/// Что было в прошлый раз (или размер по умолчанию).
pub fn load(dir: &Path) -> State {
    std::fs::read_to_string(dir.join(FILE)).ok().and_then(|s| parse(&s)).unwrap_or(DEFAULT)
}

fn parse(s: &str) -> Option<State> {
    let mut st = DEFAULT;
    for line in s.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "width" => st.size[0] = v.parse().ok().filter(|w: &f32| w.is_finite() && *w >= 200.0)?,
            "height" => st.size[1] = v.parse().ok().filter(|h: &f32| h.is_finite() && *h >= 200.0)?,
            "maximized" => st.maximized = v == "true",
            "fullscreen" => st.fullscreen = v == "true",
            _ => {}
        }
    }
    Some(st)
}

fn text(st: &State) -> String {
    format!(
        "# Окно редактора Best keyboard: пишет сам редактор.\nwidth = {}\nheight = {}\nmaximized = {}\nfullscreen = {}\n",
        st.size[0].round(),
        st.size[1].round(),
        st.maximized,
        st.fullscreen
    )
}

struct Tracker {
    saved: Option<State>,
    now: Option<State>,
    changed: Option<Instant>,
}

thread_local! {
    static TRACK: RefCell<Tracker> = const { RefCell::new(Tracker { saved: None, now: None, changed: None }) };
}

/// Каждый кадр: заметить, что окно поменяли, и записать, когда оно постоит (или сразу при закрытии).
pub fn track(ctx: &egui::Context, dir: &Path) {
    let (inner, maximized, fullscreen, minimized, closing) = ctx.input(|i| {
        let v = i.viewport();
        (v.inner_rect, v.maximized.unwrap_or(false), v.fullscreen.unwrap_or(false), v.minimized.unwrap_or(false), v.close_requested())
    });
    TRACK.with_borrow_mut(|t| {
        if t.saved.is_none() {
            t.saved = Some(load(dir));
            t.now = t.saved;
        }
        let mut st = t.now.unwrap_or(DEFAULT);
        if !minimized {
            st.maximized = maximized;
            st.fullscreen = fullscreen;
            // Размер «обычного» окна: развёрнутое и во весь экран его не меняют.
            if !maximized && !fullscreen
                && let Some(r) = inner
                && r.width() >= 200.0
                && r.height() >= 200.0
            {
                st.size = [r.width(), r.height()];
            }
        }
        if t.now != Some(st) {
            t.now = Some(st);
            t.changed = Some(Instant::now());
        }
        let due = t.changed.is_some_and(|c| closing || c.elapsed() >= SETTLE);
        if due && t.saved != t.now {
            let _ = std::fs::write(dir.join(FILE), text(&st));
            t.saved = t.now;
            t.changed = None;
        } else if t.changed.is_some() && t.saved != t.now {
            ctx.request_repaint_after(SETTLE);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let st = State { size: [900.0, 640.0], maximized: true, fullscreen: false };
        assert_eq!(parse(&text(&st)), Some(st));
        assert_eq!(parse("width = 5\n"), None, "слишком маленькое — по умолчанию");
    }
}
