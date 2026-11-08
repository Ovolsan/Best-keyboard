//! Приложение: общее состояние, окна панелей, касания, действия и цикл сообщений.
//!
//! Всё работает в одном потоке. Обработчики окон берут состояние через `with_app`;
//! если оно уже занято (Windows прислала сообщение изнутри другого обработчика),
//! сообщение уходит обработчику по умолчанию.

use crate::action::Action;
use crate::config::{self, PanelDef, PanelState, Place, Settings, State};
use crate::gesture;
use crate::input;
use crate::keys::{self, Labels};
use crate::panel::{Kind, ModState, Panel, Phase, Touch, View};
use crate::render::{Gfx, Surface};
use crate::tray::Tray;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::DataExchange::GlobalAddAtomW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::Input::Pointer::{EnableMouseInPointer, GetPointerType};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, Result, w};

const MAIN_CLASS: PCWSTR = w!("BestKeyboard.Main");
const PANEL_CLASS: PCWSTR = w!("BestKeyboard.Panel");

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_MENU: u32 = WM_APP + 2;
const WM_APP_SHOW: u32 = WM_APP + 3;

const TIMER_POLL: usize = 1;
const TIMER_RELOAD: usize = 2;
const TIMER_SEQ: usize = 3;
/// Таймеры касаний на окнах панелей: база + номер указателя.
const TIMER_TOUCH: usize = 0x1000;

const CMD_PANEL: usize = 1000;
const CMD_GROUP: usize = 900;
const CMD_RELOAD: usize = 901;
const CMD_FOLDER: usize = 902;
const CMD_QUIT: usize = 999;

const WM_TABLET_QUERYSYSTEMGESTURESTATUS: u32 = 0x02CC;
/// Отключить «зажатие = правый клик», отклики касания и кнопки пера, флики и плавную прокрутку.
const TABLET_FLAGS: u32 = 0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000;
const PA_NOACTIVATE: isize = 3;
const INPUTLANGCHANGE_FORWARD: usize = 0x2;
const HKL_NEXT: isize = 1;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Флаги указателя в старшем слове wParam.
const PF_INCONTACT: u32 = 0x4;
const PF_SECONDBUTTON: u32 = 0x20;
const PF_CANCELED: u32 = 0x8000;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static PEN_GESTURES_OFF: AtomicBool = AtomicBool::new(true);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Выполняет `f` над приложением, если оно сейчас не занято.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut guard) => guard.as_mut().map(f),
        Err(_) => None,
    })
}

pub fn fatal(text: &str) {
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("Best keyboard"), MB_OK | MB_ICONERROR);
    }
}

pub fn run(dir: PathBuf) -> Result<()> {
    unsafe {
        // Второй запуск не создаёт ещё одну копию, а показывает панели первой.
        let _instance = CreateMutexW(None, false, w!("Local\\BestKeyboard.Instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(main) = FindWindowW(MAIN_CLASS, None) {
                let _ = PostMessageW(Some(main), WM_APP_SHOW, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Мышь, перо и палец приходят одинаковыми сообщениями WM_POINTER*.
        EnableMouseInPointer(true)?;

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let cursor = LoadCursorW(None, IDC_ARROW)?;
        let classes: [(PCWSTR, WNDPROC); 2] = [(MAIN_CLASS, Some(main_proc)), (PANEL_CLASS, Some(panel_proc))];
        for (class, proc) in classes {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: proc,
                hInstance: hinst,
                hCursor: cursor,
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                return Err(windows::core::Error::from_thread());
            }
        }
        let main = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            MAIN_CLASS,
            w!("Best keyboard"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        )?;
        let taskbar_created = RegisterWindowMessageW(w!("TaskbarCreated"));
        TASKBAR_CREATED.store(taskbar_created, Ordering::Relaxed);
        // Программа работает от администратора, а Проводник и обычные программы — нет.
        // Windows не пропускает их сообщения вверх, поэтому явно разрешаем нужные:
        // перезапуск Проводника (вернуть значок), «показать панели» и закрытие.
        for m in [taskbar_created, WM_APP_SHOW, WM_CLOSE] {
            let _ = ChangeWindowMessageFilterEx(main, m, MSGFLT_ALLOW, None);
        }

        let app = App::new(dir, main, hinst)?;
        APP.with(|cell| *cell.borrow_mut() = Some(app));
        with_app(|app| app.start());

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        with_app(|app| app.shutdown());
        APP.with(|cell| cell.borrow_mut().take());
    }
    Ok(())
}

struct Deferred {
    due: Instant,
    panel: String,
    steps: Vec<Action>,
}

enum MenuItem {
    Cmd(usize, String, bool),
    Separator,
}

struct App {
    dir: PathBuf,
    settings: Settings,
    panels: Vec<Panel>,
    state: State,
    names: HashMap<String, String>,
    gfx: Gfx,
    main: HWND,
    hinst: HINSTANCE,
    tray: Tray,
    pid: u32,
    mods: Vec<(u16, ModState)>,
    last_sticky: HashMap<u16, Instant>,
    labels: Labels,
    deferred: Vec<Deferred>,
    fingerprint: Vec<(PathBuf, Option<SystemTime>)>,
    closed: bool,
}

impl App {
    fn new(dir: PathBuf, main: HWND, hinst: HINSTANCE) -> Result<App> {
        let mut errors = Vec::new();
        if let Err(e) = config::ensure_defaults(&dir) {
            errors.push(format!("Не удалось создать папку настроек {}: {e}", dir.display()));
        }
        let loaded = config::load(&dir);
        errors.extend(loaded.errors);
        let gfx = Gfx::new(&loaded.settings.font)?;
        let tray = Tray::new(main, WM_APP_TRAY, &gfx);
        let pid = unsafe { GetCurrentProcessId() };
        PEN_GESTURES_OFF.store(!loaded.settings.pen_windows_gestures, Ordering::Relaxed);
        let mut app = App {
            state: config::load_state(&dir),
            fingerprint: config::fingerprint(&dir),
            dir,
            settings: loaded.settings,
            panels: Vec::new(),
            names: HashMap::new(),
            gfx,
            main,
            hinst,
            tray,
            pid,
            mods: Vec::new(),
            last_sticky: HashMap::new(),
            labels: Labels::read(None, pid, false),
            deferred: Vec::new(),
            closed: false,
        };
        app.build_panels(loaded.panels, &mut errors);
        app.report(&errors, false);
        Ok(app)
    }

    fn start(&mut self) {
        unsafe {
            SetTimer(Some(self.main), TIMER_POLL, 250, None);
            SetTimer(Some(self.main), TIMER_RELOAD, 1000, None);
        }
    }

    fn report(&self, errors: &[String], reloaded: bool) {
        if !errors.is_empty() {
            self.tray.notify("Ошибки в настройках", &errors.join("\n"), true);
        } else if reloaded {
            self.tray.notify("Best keyboard", "Настройки перечитаны", false);
        }
    }

    // --- Панели ------------------------------------------------------------------------------

    fn build_panels(&mut self, defs: Vec<(String, PanelDef)>, errors: &mut Vec<String>) {
        self.names = defs.iter().map(|(id, d)| (id.clone(), d.name.clone())).collect();
        for (id, def) in defs {
            match self.create_panel(id.clone(), def) {
                Ok(p) => self.panels.push(p),
                Err(e) => errors.push(format!("{id}: окно не создалось: {e}")),
            }
        }
        for i in 0..self.panels.len() {
            let p = &self.panels[i];
            let visible = self.state.panels.get(&p.id).map(|s| s.visible).unwrap_or(p.def.visible);
            if visible {
                self.show(i);
            }
        }
    }

    fn create_panel(&self, id: String, def: PanelDef) -> Result<Panel> {
        let saved = self.state.panels.get(&id).copied();
        let pos = saved.map(|s| (s.x, s.y)).unwrap_or((0, 0));
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        unsafe {
            let hwnd = CreateWindowExW(
                ex,
                PANEL_CLASS,
                &HSTRING::from(def.name.as_str()),
                WS_POPUP,
                pos.0,
                pos.1,
                1,
                1,
                None,
                None,
                Some(self.hinst),
                None,
            )?;
            if !self.settings.pen_windows_gestures {
                quiet_pen(hwnd);
            }
            let dpi = GetDpiForWindow(hwnd).max(96);
            let surface = Surface::new(&self.gfx)?;
            let scale = saved.map(|s| s.scale).unwrap_or(1.0).clamp(0.3, 4.0);
            let mut panel = Panel::new(id, def, hwnd, surface, dpi, scale, pos);
            if saved.is_none() || !on_screen(panel.pos, panel.size()) {
                place(&mut panel);
            }
            Ok(panel)
        }
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.panels.iter().position(|p| p.id == id)
    }

    fn show(&mut self, i: usize) {
        if !on_screen(self.panels[i].pos, self.panels[i].size()) {
            place(&mut self.panels[i]);
        }
        self.panels[i].visible = true;
        self.render(i);
        let hwnd = self.panels[i].hwnd;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        self.remember(i);
    }

    fn hide(&mut self, i: usize) {
        self.cancel_touches(i);
        self.panels[i].visible = false;
        self.panels[i].hover = None;
        unsafe {
            let _ = ShowWindow(self.panels[i].hwnd, SW_HIDE);
        }
        self.remember(i);
    }

    fn set_visible(&mut self, i: usize, visible: bool) {
        if visible { self.show(i) } else { self.hide(i) }
        self.save();
    }

    fn remember(&mut self, i: usize) {
        let p = &self.panels[i];
        let s = PanelState { x: p.pos.0, y: p.pos.1, visible: p.visible, scale: p.scale };
        self.state.panels.insert(p.id.clone(), s);
    }

    fn save(&self) {
        config::save_state(&self.dir, &self.state);
    }

    /// Прячет все незакреплённые панели или возвращает спрятанные.
    fn toggle_group(&mut self) {
        let shown: Vec<usize> = (0..self.panels.len()).filter(|&i| self.panels[i].visible && !self.panels[i].def.pinned).collect();
        if shown.is_empty() {
            self.show_group();
            return;
        }
        self.state.group = shown.iter().map(|&i| self.panels[i].id.clone()).collect();
        for i in shown {
            self.hide(i);
        }
        self.save();
        self.render_all();
    }

    fn show_group(&mut self) {
        let mut ids = self.state.group.clone();
        if ids.iter().all(|id| self.find(id).is_none()) {
            ids = self.panels.iter().filter(|p| p.def.visible && !p.def.pinned).map(|p| p.id.clone()).collect();
        }
        for id in ids {
            if let Some(i) = self.find(&id) {
                self.show(i);
            }
        }
        self.save();
        self.render_all();
    }

    /// Ставит панель `id` на место панели `from`, выравнивая по нижнему левому углу.
    fn switch(&mut self, from: usize, id: &str) {
        let Some(to) = self.find(id) else { return self.unknown_panel(id) };
        if to == from {
            return;
        }
        let (x, y) = self.panels[from].pos;
        let from_h = self.panels[from].size().1;
        self.hide(from);
        let to_h = self.panels[to].size().1;
        self.panels[to].pos = (x, y + from_h - to_h);
        move_window(&self.panels[to]);
        self.show(to);
        self.save();
    }

    fn unknown_panel(&self, id: &str) {
        self.tray.notify("Нет такой панели", &format!("Панель «{id}» не найдена в папке panels"), true);
    }

    fn render(&mut self, i: usize) {
        if !self.panels[i].visible {
            return;
        }
        let shown: Vec<String> = self.panels.iter().filter(|p| p.visible).map(|p| p.id.clone()).collect();
        let view = View {
            gfx: &self.gfx,
            theme: &self.settings.theme,
            bold: self.settings.bold,
            labels: &self.labels,
            mods: &self.mods,
            names: &self.names,
            shown: &shown,
        };
        if let Err(e) = self.panels[i].render(&view) {
            eprintln!("Не удалось нарисовать {}: {e}", self.panels[i].id);
        }
    }

    fn render_all(&mut self) {
        for i in 0..self.panels.len() {
            self.render(i);
        }
    }

    // --- Касания -----------------------------------------------------------------------------

    fn pointer(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let i = self.panels.iter().position(|p| p.hwnd == hwnd)?;
        let id = (wp.0 & 0xFFFF) as u32;
        let flags = ((wp.0 >> 16) & 0xFFFF) as u32;
        let x = (lp.0 & 0xFFFF) as i16 as i32;
        let y = ((lp.0 >> 16) & 0xFFFF) as i16 as i32;
        match msg {
            WM_POINTERDOWN => self.pointer_down(i, id, flags, x, y),
            WM_POINTERUPDATE => self.pointer_move(i, id, flags, x, y),
            WM_POINTERUP => self.pointer_up(i, id, flags),
            WM_POINTERLEAVE => self.pointer_leave(i, id),
            WM_POINTERCAPTURECHANGED => self.cancel_touch(i, id),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn pointer_down(&mut self, i: usize, id: u32, flags: u32, x: i32, y: i32) {
        if flags & PF_SECONDBUTTON != 0 {
            // Правая кнопка мыши или кнопка на пере — меню.
            unsafe {
                let _ = PostMessageW(Some(self.main), WM_APP_MENU, WPARAM(0), LPARAM(0));
            }
            return;
        }
        let kind = pointer_kind(id);
        let long_ms = self.settings.long_press_ms;
        let p = &mut self.panels[i];
        let key = p.key_at(x - p.pos.0, y - p.pos.1);
        let mut touch = Touch {
            id,
            kind,
            key,
            start: (x, y),
            last: (x, y),
            origin: p.pos,
            phase: if key.is_some() { Phase::Pressed } else { Phase::Dragging },
            dir: None,
            held: Vec::new(),
            circle: Default::default(),
            slide: None,
        };
        if kind == Kind::Mouse {
            unsafe { SetCapture(p.hwnd) };
        }
        if let Some(k) = key {
            let def = &p.def.keys[k];
            if let Some(vks) = def.holds() {
                for &vk in vks {
                    if !input::is_held(vk) {
                        input::press(vk);
                        touch.held.push(vk);
                    }
                }
            } else if def.repeat || !def.long.is_empty() {
                unsafe { SetTimer(Some(p.hwnd), TIMER_TOUCH + id as usize, long_ms, None) };
            }
        }
        p.hover = None;
        p.touches.retain(|t| t.id != id);
        let holds = !touch.held.is_empty();
        p.touches.push(touch);
        if holds {
            self.refresh();
        } else {
            self.render(i);
        }
    }

    fn pointer_move(&mut self, i: usize, id: u32, flags: u32, x: i32, y: i32) {
        let s = &self.settings;
        let p = &mut self.panels[i];
        let unit = p.def.unit * p.k();
        let distance = p.def.swipe_distance.unwrap_or(s.swipe_distance);
        let Some(t) = p.touches.iter_mut().find(|t| t.id == id) else {
            // Перо над панелью или мышь без нажатия — подсветка кнопки.
            if flags & PF_INCONTACT == 0 {
                let hover = p.key_at(x - p.pos.0, y - p.pos.1);
                if hover != p.hover {
                    p.hover = hover;
                    self.render(i);
                }
            }
            return;
        };
        t.last = (x, y);
        let (dx, dy) = ((x - t.start.0) as f32, (y - t.start.1) as f32);
        // Палец толще пера, поэтому для него порог свайпа свой (в той же пропорции и на панелях со своим порогом).
        let threshold = unit
            * match t.kind {
                Kind::Touch => distance * s.swipe_distance_touch / s.swipe_distance.max(0.01),
                _ => distance,
            };
        let mut changed = false;
        let mut dragged = false;
        let mut slid: Vec<Vec<Action>> = Vec::new();
        match t.phase {
            Phase::Dragging => {
                p.pos = (t.origin.0 + dx as i32, t.origin.1 + dy as i32);
                dragged = true;
            }
            Phase::Pressed | Phase::Swiping | Phase::Circled(_) => {
                let Some(k) = t.key else { return };
                let def = &p.def.keys[k];
                if def.holds().is_some() {
                    return;
                }
                if s.circles {
                    t.circle.update(x as f32, y as f32, (unit * 0.08).max(2.0));
                }
                let far = dx.hypot(dy) >= threshold;
                if far {
                    // Сдвиг отменяет долгое нажатие.
                    unsafe {
                        let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + id as usize);
                    }
                }
                let circled = s.circles.then(|| t.circle.done(s.circle_degrees)).flatten().filter(|&cw| def.circle(cw).is_some());
                let horizontal = dx.abs() >= dy.abs();
                let slides = def.slider.as_ref().is_some_and(|sl| if horizontal { sl.horizontal() } else { sl.vertical() });
                let (phase, dir) = match t.phase {
                    // Обведённый круг уже не отменяется: можно спокойно довести линию.
                    Phase::Circled(cw) => (Phase::Circled(cw), None),
                    _ if circled.is_some() => (Phase::Circled(circled == Some(true)), None),
                    _ if far && slides => {
                        let start = if horizontal { t.start.0 } else { t.start.1 } as f32;
                        t.slide = Some((horizontal, start));
                        (Phase::Sliding, None)
                    }
                    _ if far && def.has_swipes() => (Phase::Swiping, gesture::pick(dx, dy, |d| def.swipe(d).is_some())),
                    _ => (Phase::Pressed, None),
                };
                if phase != t.phase || dir != t.dir {
                    t.phase = phase;
                    t.dir = dir;
                    changed = true;
                }
            }
            Phase::Sliding | Phase::Repeating | Phase::LongDone => {}
        }
        if t.phase == Phase::Sliding
            && let Some(k) = t.key
            && let Some(sl) = &p.def.keys[k].slider
            && let Some((horizontal, mut anchor)) = t.slide
        {
            let pos = if horizontal { x } else { y } as f32;
            let step = sl.step.unwrap_or(s.slide_step) * unit;
            let (back, fwd) = if horizontal { (&sl.left, &sl.right) } else { (&sl.up, &sl.down) };
            while pos - anchor >= step && slid.len() < 100 {
                anchor += step;
                slid.push(fwd.clone());
            }
            while anchor - pos >= step && slid.len() < 100 {
                anchor -= step;
                slid.push(back.clone());
            }
            t.slide = Some((horizontal, anchor));
        }
        if dragged {
            move_window(p);
        }
        for actions in &slid {
            self.slide_step(i, actions);
        }
        if !slid.is_empty() {
            self.refresh();
        } else if changed {
            self.render(i);
        }
    }

    /// Один шаг слайдера. Модификаторы на одно нажатие не сбрасываются до конца движения:
    /// со включённым Shift слайдер по пробелу выделяет текст.
    fn slide_step(&mut self, i: usize, actions: &[Action]) {
        for a in actions {
            match a {
                Action::Keys(vks) => input::combo(vks),
                Action::Text(s) => input::text(s),
                Action::Wait(_) => {}
                other => self.exec(i, other),
            }
        }
    }

    fn pointer_up(&mut self, i: usize, id: u32, flags: u32) {
        let p = &mut self.panels[i];
        let Some(n) = p.touches.iter().position(|t| t.id == id) else { return };
        let t = p.touches.remove(n);
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + id as usize);
            if t.kind == Kind::Mouse {
                let _ = ReleaseCapture();
            }
        }
        for &vk in &t.held {
            input::release(vk);
        }
        let mut todo = Vec::new();
        if flags & PF_CANCELED == 0
            && let Some(k) = t.key
        {
            let def = &p.def.keys[k];
            match t.phase {
                Phase::Pressed if def.holds().is_none() => {
                    // Без свайпов кнопка ведёт себя как обычная: отпустил за её пределами — отмена.
                    let slack = p.def.gap * p.k();
                    let inside = p.key_rect(k).inset(-slack).contains((t.last.0 - p.pos.0) as f32, (t.last.1 - p.pos.1) as f32);
                    if inside || def.has_swipes() {
                        todo = def.tap.clone();
                    }
                }
                Phase::Swiping => {
                    todo = match t.dir.and_then(|d| def.swipe(d)) {
                        Some(s) => s.actions.clone(),
                        None => def.tap.clone(),
                    };
                }
                Phase::Circled(cw) => todo = def.circle(cw).unwrap_or_default(),
                _ => {}
            }
        }
        if t.phase == Phase::Sliding {
            self.release_latched();
        }
        if t.phase == Phase::Dragging {
            self.remember(i);
            self.save();
        }
        if !todo.is_empty() {
            self.run_actions(i, &todo);
        } else if !t.held.is_empty() {
            self.refresh();
        } else {
            self.render(i);
        }
    }

    fn pointer_leave(&mut self, i: usize, id: u32) {
        let p = &mut self.panels[i];
        if p.touches.iter().all(|t| t.id != id) && p.hover.is_some() {
            p.hover = None;
            self.render(i);
        }
    }

    fn cancel_touch(&mut self, i: usize, id: u32) {
        let p = &mut self.panels[i];
        let Some(n) = p.touches.iter().position(|t| t.id == id) else { return };
        let t = p.touches.remove(n);
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + id as usize);
        }
        for &vk in &t.held {
            input::release(vk);
        }
        self.render(i);
    }

    fn cancel_touches(&mut self, i: usize) {
        let ids: Vec<u32> = self.panels[i].touches.iter().map(|t| t.id).collect();
        for id in ids {
            self.cancel_touch(i, id);
        }
    }

    /// Долгое нажатие: повтор, своё действие или перетаскивание панели.
    fn touch_timer(&mut self, i: usize, id: u32) {
        let repeat_ms = self.settings.repeat_interval_ms.max(10);
        let p = &mut self.panels[i];
        let (hwnd, pos) = (p.hwnd, p.pos);
        let timer = TIMER_TOUCH + id as usize;
        let stop = || unsafe {
            let _ = KillTimer(Some(hwnd), timer);
        };
        let Some(t) = p.touches.iter_mut().find(|t| t.id == id) else { return stop() };
        let Some(k) = t.key else { return stop() };
        let def = &p.def.keys[k];
        let todo = match t.phase {
            Phase::Pressed if def.repeat => {
                t.phase = Phase::Repeating;
                unsafe { SetTimer(Some(hwnd), timer, repeat_ms, None) };
                def.tap.clone()
            }
            Phase::Repeating => def.tap.clone(),
            Phase::Pressed if matches!(def.long.as_slice(), [Action::Move]) => {
                stop();
                t.phase = Phase::Dragging;
                t.start = t.last;
                t.origin = pos;
                Vec::new()
            }
            Phase::Pressed => {
                stop();
                t.phase = Phase::LongDone;
                def.long.clone()
            }
            _ => {
                stop();
                Vec::new()
            }
        };
        if todo.is_empty() {
            self.render(i);
        } else {
            self.run_actions(i, &todo);
        }
    }

    fn dpi_changed(&mut self, hwnd: HWND, wp: WPARAM, lp: LPARAM) -> Option<()> {
        let i = self.panels.iter().position(|p| p.hwnd == hwnd)?;
        let p = &mut self.panels[i];
        p.dpi = (wp.0 & 0xFFFF) as u32;
        if !p.is_dragging() {
            let r = unsafe { *(lp.0 as *const RECT) };
            p.pos = (r.left, r.top);
            move_window(p);
        }
        self.render(i);
        Some(())
    }

    // --- Действия ----------------------------------------------------------------------------

    fn run_actions(&mut self, from: usize, actions: &[Action]) {
        for (n, a) in actions.iter().enumerate() {
            if let Action::Wait(ms) = a {
                let steps = actions[n + 1..].to_vec();
                if !steps.is_empty() {
                    let due = Instant::now() + Duration::from_millis(*ms as u64);
                    self.deferred.push(Deferred { due, panel: self.panels[from].id.clone(), steps });
                    unsafe { SetTimer(Some(self.main), TIMER_SEQ, 10, None) };
                }
                break;
            }
            self.exec(from, a);
        }
        self.refresh();
    }

    fn exec(&mut self, from: usize, a: &Action) {
        match a {
            Action::Keys(vks) | Action::Hold(vks) => {
                input::combo(vks);
                self.release_latched();
            }
            Action::Text(s) => {
                input::text(s);
                self.release_latched();
            }
            Action::Sticky(vk) => self.sticky(*vk),
            Action::Toggle(vk) => self.toggle_mod(*vk),
            Action::Wait(_) | Action::Move => {}
            Action::Run(cmd) => {
                let _ = std::process::Command::new("cmd").arg("/C").raw_arg(cmd).creation_flags(CREATE_NO_WINDOW).spawn();
            }
            Action::PanelToggle(id) => match self.find(id) {
                Some(i) => self.set_visible(i, !self.panels[i].visible),
                None => self.unknown_panel(id),
            },
            Action::PanelShow(id) => match self.find(id) {
                Some(i) => self.set_visible(i, true),
                None => self.unknown_panel(id),
            },
            Action::PanelHide(id) => match self.find(id) {
                Some(i) => self.set_visible(i, false),
                None => self.unknown_panel(id),
            },
            Action::Switch(id) => self.switch(from, id),
            Action::HideSelf => self.set_visible(from, false),
            Action::TogglePanels => self.toggle_group(),
            Action::NextLanguage => unsafe {
                let fg = GetForegroundWindow();
                if !fg.is_invalid() {
                    let _ = PostMessageW(Some(fg), WM_INPUTLANGCHANGEREQUEST, WPARAM(INPUTLANGCHANGE_FORWARD), LPARAM(HKL_NEXT));
                }
            },
            Action::Menu => unsafe {
                let _ = PostMessageW(Some(self.main), WM_APP_MENU, WPARAM(0), LPARAM(0));
            },
            Action::Quit => unsafe {
                let _ = PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
        }
    }

    fn mod_state(&self, vk: u16) -> Option<ModState> {
        self.mods.iter().find(|(k, _)| *k == vk).map(|(_, s)| *s)
    }

    fn set_mod(&mut self, vk: u16, state: Option<ModState>) {
        self.mods.retain(|(k, _)| *k != vk);
        if let Some(s) = state {
            self.mods.push((vk, s));
        }
    }

    /// Касание — до следующей клавиши, быстрое второе касание — фиксация, ещё касание — выключить.
    fn sticky(&mut self, vk: u16) {
        let now = Instant::now();
        let window = Duration::from_millis(self.settings.double_tap_ms as u64);
        let double = self.last_sticky.get(&vk).is_some_and(|t| now.duration_since(*t) < window);
        self.last_sticky.insert(vk, now);
        match self.mod_state(vk) {
            None => {
                input::press(vk);
                self.set_mod(vk, Some(ModState::Latched));
            }
            Some(ModState::Latched) if double => self.set_mod(vk, Some(ModState::Locked)),
            Some(_) => {
                input::release(vk);
                self.set_mod(vk, None);
            }
        }
    }

    fn toggle_mod(&mut self, vk: u16) {
        if self.mod_state(vk).is_some() {
            input::release(vk);
            self.set_mod(vk, None);
        } else {
            input::press(vk);
            self.set_mod(vk, Some(ModState::Toggled));
        }
    }

    fn release_latched(&mut self) {
        for &(vk, s) in &self.mods {
            if s == ModState::Latched {
                input::release(vk);
            }
        }
        self.mods.retain(|(_, s)| *s != ModState::Latched);
    }

    /// Перечитывает раскладку и Shift и перерисовывает все панели.
    fn refresh(&mut self) {
        let shift = self.mods.iter().any(|(vk, _)| keys::is_shift(*vk));
        self.labels = Labels::read(Some(&self.labels), self.pid, shift);
        self.render_all();
    }

    // --- Таймеры главного окна ---------------------------------------------------------------

    fn main_timer(&mut self, id: usize) {
        match id {
            TIMER_POLL => self.poll(),
            TIMER_RELOAD => {
                let now = config::fingerprint(&self.dir);
                if now != self.fingerprint {
                    self.reload(false);
                }
            }
            TIMER_SEQ => self.run_deferred(),
            _ => {}
        }
    }

    /// Раз в четверть секунды: сменилась ли раскладка, Shift, ушёл ли курсор с панели.
    fn poll(&mut self) {
        let shift = self.mods.iter().any(|(vk, _)| keys::is_shift(*vk));
        let labels = Labels::read(Some(&self.labels), self.pid, shift);
        let mut dirty = labels != self.labels;
        self.labels = labels;
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        for p in &mut self.panels {
            if p.hover.is_some() && p.touches.is_empty() {
                let (w, h) = p.size();
                let inside = (p.pos.0..p.pos.0 + w).contains(&cursor.x) && (p.pos.1..p.pos.1 + h).contains(&cursor.y);
                if !inside {
                    p.hover = None;
                    dirty = true;
                }
            }
        }
        if dirty {
            self.render_all();
        }
    }

    fn run_deferred(&mut self) {
        let now = Instant::now();
        let (due, rest): (Vec<Deferred>, Vec<Deferred>) = std::mem::take(&mut self.deferred).into_iter().partition(|d| d.due <= now);
        self.deferred = rest;
        for d in due {
            if let Some(i) = self.find(&d.panel) {
                self.run_actions(i, &d.steps);
            }
        }
        if self.deferred.is_empty() {
            unsafe {
                let _ = KillTimer(Some(self.main), TIMER_SEQ);
            }
        }
    }

    /// Перечитывает настройки и пересоздаёт панели, сохраняя их положение.
    fn reload(&mut self, manual: bool) {
        self.fingerprint = config::fingerprint(&self.dir);
        let loaded = config::load(&self.dir);
        for i in 0..self.panels.len() {
            self.cancel_touches(i);
            self.remember(i);
        }
        self.save();
        for p in self.panels.drain(..) {
            unsafe {
                let _ = DestroyWindow(p.hwnd);
            }
        }
        self.deferred.clear();
        self.settings = loaded.settings;
        self.gfx.set_font(&self.settings.font);
        PEN_GESTURES_OFF.store(!self.settings.pen_windows_gestures, Ordering::Relaxed);
        let mut errors = loaded.errors;
        self.build_panels(loaded.panels, &mut errors);
        self.report(&errors, manual);
    }

    // --- Меню и выход ------------------------------------------------------------------------

    fn menu_items(&self) -> Vec<MenuItem> {
        let mut items: Vec<MenuItem> =
            self.panels.iter().enumerate().map(|(i, p)| MenuItem::Cmd(CMD_PANEL + i, p.def.name.clone(), p.visible)).collect();
        items.push(MenuItem::Separator);
        items.push(MenuItem::Cmd(CMD_GROUP, "Показать / спрятать панели".into(), false));
        items.push(MenuItem::Cmd(CMD_RELOAD, "Перечитать настройки".into(), false));
        items.push(MenuItem::Cmd(CMD_FOLDER, "Открыть папку настроек".into(), false));
        items.push(MenuItem::Separator);
        items.push(MenuItem::Cmd(CMD_QUIT, "Выход".into(), false));
        items
    }

    fn menu_command(&mut self, cmd: usize) {
        match cmd {
            CMD_GROUP => self.toggle_group(),
            CMD_RELOAD => self.reload(true),
            CMD_FOLDER => {
                let _ = std::process::Command::new("explorer").arg(&self.dir).spawn();
            }
            CMD_QUIT => unsafe {
                let _ = PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            c if c >= CMD_PANEL && c - CMD_PANEL < self.panels.len() => {
                let i = c - CMD_PANEL;
                self.set_visible(i, !self.panels[i].visible);
                self.render_all();
            }
            _ => {}
        }
    }

    /// Сохраняет положение панелей и отпускает все клавиши. Можно звать несколько раз.
    fn shutdown(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        for i in 0..self.panels.len() {
            self.cancel_touches(i);
            self.remember(i);
        }
        self.save();
        input::release_all();
        self.mods.clear();
        self.tray.remove();
    }
}

// --- Вспомогательное -----------------------------------------------------------------------------

fn pointer_kind(id: u32) -> Kind {
    let mut t = POINTER_INPUT_TYPE::default();
    match unsafe { GetPointerType(id, &mut t) } {
        Ok(()) if t == PT_PEN => Kind::Pen,
        Ok(()) if t == PT_TOUCH => Kind::Touch,
        _ => Kind::Mouse,
    }
}

fn move_window(p: &Panel) {
    unsafe {
        let _ = SetWindowPos(p.hwnd, None, p.pos.0, p.pos.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// Хотя бы центр панели виден на каком-нибудь мониторе.
fn on_screen(pos: (i32, i32), size: (i32, i32)) -> bool {
    let center = POINT { x: pos.0 + size.0 / 2, y: pos.1 + size.1 / 2 };
    unsafe { !MonitorFromPoint(center, MONITOR_DEFAULTTONULL).is_invalid() }
}

/// Ставит панель на основной монитор по её настройке `place`.
fn place(p: &mut Panel) {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(mon, &mut mi);
    }
    let wa = mi.rcWork;
    let (w, h) = p.size();
    let m = (8.0 * p.k()) as i32;
    let (left, right, cx) = (wa.left + m, wa.right - w - m, (wa.left + wa.right - w) / 2);
    let (top, bottom, cy) = (wa.top + m, wa.bottom - h - m, (wa.top + wa.bottom - h) / 2);
    p.pos = match p.def.place {
        Place::Center => (cx, cy),
        Place::Top => (cx, top),
        Place::Bottom => (cx, bottom),
        Place::Left => (left, cy),
        Place::Right => (right, cy),
        Place::TopLeft => (left, top),
        Place::TopRight => (right, top),
        Place::BottomLeft => (left, bottom),
        Place::BottomRight => (right, bottom),
    };
    move_window(p);
}

/// Отключает для окна системные жесты пера и касания: зажатие = правый клик, флики, круги-отклики.
fn quiet_pen(hwnd: HWND) {
    unsafe {
        let name = w!("MicrosoftTabletPenServiceProperty");
        GlobalAddAtomW(name);
        let _ = SetPropW(hwnd, name, Some(HANDLE(TABLET_FLAGS as usize as *mut c_void)));
        let off = BOOL(0);
        for f in [
            FEEDBACK_PEN_PRESSANDHOLD,
            FEEDBACK_TOUCH_PRESSANDHOLD,
            FEEDBACK_PEN_RIGHTTAP,
            FEEDBACK_TOUCH_RIGHTTAP,
            FEEDBACK_PEN_BARRELVISUALIZATION,
            FEEDBACK_PEN_TAP,
            FEEDBACK_PEN_DOUBLETAP,
            FEEDBACK_TOUCH_TAP,
            FEEDBACK_TOUCH_DOUBLETAP,
            FEEDBACK_TOUCH_CONTACTVISUALIZATION,
            FEEDBACK_GESTURE_PRESSANDTAP,
        ] {
            let _ = SetWindowFeedbackSetting(hwnd, f, 0, size_of::<BOOL>() as u32, Some(&off as *const BOOL as *const c_void));
        }
    }
}

fn show_menu(main: HWND) {
    let Some(items) = with_app(|app| app.menu_items()) else { return };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for item in &items {
            let _ = match item {
                MenuItem::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                MenuItem::Cmd(id, text, checked) => {
                    let check = if *checked { MF_CHECKED } else { MF_UNCHECKED };
                    AppendMenuW(menu, MF_STRING | check, *id, &HSTRING::from(text.as_str()))
                }
            };
        }
        let prev = GetForegroundWindow();
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Без этого меню не закрывается кликом мимо. После меню фокус возвращается окну, где печатали.
        let _ = SetForegroundWindow(main);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, pt.x, pt.y, None, main, None).0;
        let _ = PostMessageW(Some(main), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        if !prev.is_invalid() && prev != main {
            let _ = SetForegroundWindow(prev);
        }
        if cmd > 0 {
            with_app(|app| app.menu_command(cmd as usize));
        }
    }
}

extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_APP_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP => {
                    with_app(|app| app.toggle_group());
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_APP_MENU => {
            show_menu(hwnd);
            return LRESULT(0);
        }
        WM_APP_SHOW => {
            with_app(|app| app.show_group());
            return LRESULT(0);
        }
        WM_TIMER => {
            with_app(|app| app.main_timer(wp.0));
            return LRESULT(0);
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        WM_ENDSESSION if wp.0 != 0 => {
            with_app(|app| app.shutdown());
            return LRESULT(0);
        }
        WM_DESTROY => {
            with_app(|app| app.shutdown());
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            with_app(|app| app.tray.add());
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // Окно панели никогда не забирает фокус у программы, в которой печатают.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_POINTERACTIVATE => return LRESULT(PA_NOACTIVATE),
        WM_TABLET_QUERYSYSTEMGESTURESTATUS if PEN_GESTURES_OFF.load(Ordering::Relaxed) => {
            return LRESULT(TABLET_FLAGS as isize);
        }
        WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED => {
            if let Some(Some(r)) = with_app(|app| app.pointer(hwnd, msg, wp, lp)) {
                return r;
            }
        }
        WM_TIMER if wp.0 >= TIMER_TOUCH => {
            let id = (wp.0 - TIMER_TOUCH) as u32;
            let handled = with_app(|app| {
                if let Some(i) = app.panels.iter().position(|p| p.hwnd == hwnd) {
                    app.touch_timer(i, id);
                }
            });
            if handled.is_some() {
                return LRESULT(0);
            }
        }
        WM_DPICHANGED => {
            if let Some(Some(())) = with_app(|app| app.dpi_changed(hwnd, wp, lp)) {
                return LRESULT(0);
            }
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
