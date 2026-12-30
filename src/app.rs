//! Приложение: общее состояние, окна панелей, касания, действия и цикл сообщений.
//!
//! Всё работает в одном потоке. Обработчики окон берут состояние через `with_app`;
//! если оно уже занято (Windows прислала сообщение изнутри другого обработчика),
//! сообщение уходит обработчику по умолчанию.

use crate::action::{Action, Lang, ScaleTo};
use crate::autostart;
use crate::winutil;
use crate::config::{self, PanelDef, PanelState, Place, Settings, State};
use crate::engine::autocap::AutoCap;
use crate::engine::mods::{KeyOp, ModState, Mods};
use crate::engine::touch::{Effect, Env, Geo, Keypad, Rules, SecondFinger, Touch};
use crate::input;
use crate::keys::{self, Labels};
use crate::panel::{Kind, PadGesture, Panel, Phase, View};
use crate::render::{Align, Gfx, Rect as Box2, Surface, TextStyle};
use crate::sound;
use crate::tray::Tray;
use crate::update;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi as gdi;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::GlobalAddAtomW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyboardLayoutList, HKL, ReleaseCapture, SetCapture, VK_SHIFT};
use windows::Win32::UI::Input::Pointer::{EnableMouseInPointer, GetPointerType};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, Result, w};

const MAIN_CLASS: PCWSTR = w!("BestKeyboard.Main");
const PANEL_CLASS: PCWSTR = w!("BestKeyboard.Panel");

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_MENU: u32 = WM_APP + 2;
const WM_APP_SHOW: u32 = WM_APP + 3;
/// Фоновая проверка обновлений закончилась (результат — в UPDATE_RESULT).
const WM_APP_UPDATE: u32 = WM_APP + 4;
/// Щелчок по всплывающему сообщению значка в трее.
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

const TIMER_POLL: usize = 1;
const TIMER_RELOAD: usize = 2;
const TIMER_SEQ: usize = 3;
/// Вскоре после касания тачпада: вернуть и показать курсор, если Windows его спрятала или переставила.
const TIMER_PAD: usize = 4;
/// Таймеры касаний на окнах панелей: база + номер указателя.
const TIMER_TOUCH: usize = 0x1000;

const CMD_PANEL: usize = 1000;
const CMD_SET: usize = 2000;
const CMD_EDIT_HERE: usize = 800;
const CMD_BIGGER: usize = 801;
const CMD_SMALLER: usize = 802;
const CMD_SCALE_RESET: usize = 803;
const CMD_HIDE_HERE: usize = 804;
const CMD_GROUP: usize = 900;
const CMD_RELOAD: usize = 901;
const CMD_FOLDER: usize = 902;
const CMD_EDITOR: usize = 903;
const CMD_SETTINGS: usize = 904;
const CMD_AUTOSTART: usize = 905;
const CMD_SAVE_SET: usize = 906;
const CMD_UPDATE: usize = 907;
const CMD_QUIT: usize = 999;

const WM_TABLET_QUERYSYSTEMGESTURESTATUS: u32 = 0x02CC;
/// Отключить «зажатие = правый клик», отклики касания и кнопки пера, флики и плавную прокрутку.
const TABLET_FLAGS: u32 = 0x0000_0001 | 0x0000_0008 | 0x0000_0010 | 0x0001_0000 | 0x0008_0000 | 0x0010_0000;
const PA_NOACTIVATE: isize = 3;
const INPUTLANGCHANGE_FORWARD: usize = 0x2;
const INPUTLANGCHANGE_BACKWARD: usize = 0x4;
const HKL_NEXT: isize = 1;
const HKL_PREV: isize = 0;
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

/// Ответ фоновой проверки обновлений — забирает главный поток по WM_APP_UPDATE.
static UPDATE_RESULT: std::sync::Mutex<Option<std::result::Result<update::Release, String>>> = std::sync::Mutex::new(None);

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
        // Второй запуск с той же папкой настроек не создаёт ещё одну копию, а показывает панели первой.
        let key = config::dir_key(&dir);
        let title = HSTRING::from(format!("Best keyboard {key}"));
        let _instance = CreateMutexW(None, false, &HSTRING::from(format!("Local\\BestKeyboard.Instance.{key}")))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(main) = FindWindowW(MAIN_CLASS, &title) {
                let _ = PostMessageW(Some(main), WM_APP_SHOW, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // COM нужен декодеру картинок-значков (WIC).
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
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
            &title,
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
    /// Неактивная строка-заголовок.
    Title(String),
    Sub(String, Vec<MenuItem>),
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
    mods: Mods,
    /// Что напечатали панели — для заглавной самой (Shift после «. » и на новой строке).
    autocap: AutoCap,
    /// После `paste:`: когда вернуть в буфер обмена прежний текст, что положили мы и что было.
    clip_restore: Option<(Instant, String, Option<String>)>,
    labels: Labels,
    deferred: Vec<Deferred>,
    fingerprint: Vec<(PathBuf, Option<SystemTime>)>,
    closed: bool,
    /// Панели, которые показаны автоматически по активной программе (их и прятать автоматически).
    auto_shown: HashSet<String>,
    /// Окно, которое было активным при прошлой проверке.
    last_fg: HWND,
    /// Для какой панели и кнопки открыто меню.
    menu_ctx: Option<(usize, Option<usize>)>,
    /// Где показать меню действия `menu` — под кнопкой, с которой его вызвали (экранные координаты).
    /// `None` — у курсора (трей, правый щелчок).
    menu_anchor: Option<RECT>,
    /// Кнопка последнего касания: панель и кнопка (для `menu_anchor`).
    last_down: Option<(usize, Option<usize>)>,
    /// Значок клавиатуры возле текстового курсора.
    caret: Option<CaretIcon>,
    /// Звук нажатий (если включён) и настройки, из которых он собран.
    sound: Option<(sound::Player, SoundKey)>,
    /// Где тачпад оставил курсор в последний раз.
    pad_cursor: Option<(i32, i32)>,
    /// Найдена новая версия (метка выпуска): пункт в меню трея.
    update_available: Option<String>,
    /// Свой курсор тачпада (создаётся при первом касании тачпада).
    pad_pointer: Option<PadPointer>,
}

type SoundKey = (u32, String, String, String);

/// Значок у текстового курсора: маленькое круглое окно, по касанию открывает панель.
struct CaretIcon {
    hwnd: HWND,
    surface: Surface,
    visible: bool,
    shown_at: Instant,
    /// Окно и точка курсора, где значок показывался последний раз: новый показ — только при «прыжке» курсора.
    last: Option<(HWND, POINT)>,
    caret: RECT,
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
        gfx.set_base(&dir);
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
            mods: Mods::default(),
            autocap: AutoCap::default(),
            clip_restore: None,
            labels: Labels::read(None, pid, false),
            deferred: Vec::new(),
            closed: false,
            auto_shown: HashSet::new(),
            last_fg: HWND::default(),
            menu_ctx: None,
            menu_anchor: None,
            last_down: None,
            caret: None,
            sound: None,
            pad_cursor: None,
            update_available: None,
            pad_pointer: None,
        };
        app.caret = app.create_caret_icon().ok();
        app.update_sound();
        app.build_panels(loaded.panels, &mut errors);
        app.report(&errors, false);
        Ok(app)
    }

    fn start(&mut self) {
        unsafe {
            SetTimer(Some(self.main), TIMER_POLL, 250, None);
            // Часто: редактор сохраняет правки, и панель на экране должна обновляться почти сразу.
            SetTimer(Some(self.main), TIMER_RELOAD, 400, None);
        }
        self.check_updates();
    }

    // --- Обновления ------------------------------------------------------------------------------

    /// Раз в сутки (если не выключено в настройках) спрашивает GitHub о новой версии — в фоне:
    /// ответ приходит сообщением WM_APP_UPDATE. Ошибки (нет сети) молча, проверка будет при следующем запуске.
    fn check_updates(&self) {
        if !self.settings.check_updates || !update::UpdateState::load(&self.dir).due() {
            return;
        }
        let main = self.main.0 as isize;
        std::thread::spawn(move || {
            // Пусть при входе в Windows сначала поднимется сеть.
            std::thread::sleep(Duration::from_secs(5));
            let result = update::latest();
            *UPDATE_RESULT.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
            unsafe {
                let _ = PostMessageW(Some(HWND(main as *mut c_void)), WM_APP_UPDATE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn update_checked(&mut self) {
        let Some(Ok(r)) = UPDATE_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let st = update::UpdateState::found(&self.dir, &r);
        if r.is_newer() && st.skip != r.tag {
            let label = update::label(&r.tag);
            self.tray.notify(
                "Доступно обновление Best keyboard",
                &format!("Версия {label}, у вас {}. Нажмите, чтобы открыть «Настройки» → «Обновления».", update::label(update::VERSION)),
                false,
            );
            self.update_available = Some(label);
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
        self.names.extend(defs.iter().map(|(id, d)| (id.clone(), d.name.clone())));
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
        // Панель и её клавиатуры для раскладок показываются и прячутся вместе.
        let members = self.lang_family(i).unwrap_or_else(|| vec![i]);
        // Показали или спрятали вручную — автопоказ по программе этой панелью больше не управляет.
        for &j in &members {
            let id = self.panels[j].id.clone();
            self.auto_shown.remove(&id);
        }
        if visible {
            self.show(i);
            self.sync_lang_panels();
        } else {
            for j in members {
                if j == i || self.panels[j].visible {
                    self.hide(j);
                }
            }
        }
        self.save();
    }

    // --- Клавиатуры для раскладок -------------------------------------------------------------

    /// Панель и её клавиатуры для раскладок (`lang_panels`), основная — первой.
    /// `None` — у панели таких нет и она сама ничья не клавиатура.
    fn lang_family(&self, i: usize) -> Option<Vec<usize>> {
        let id = &self.panels[i].id;
        let main = if self.panels[i].def.lang_panels.is_empty() {
            self.panels.iter().position(|p| p.def.lang_panels.values().any(|v| v == id))?
        } else {
            i
        };
        let mut members = vec![main];
        for v in self.panels[main].def.lang_panels.values() {
            if let Some(j) = self.find(v)
                && !members.contains(&j)
            {
                members.push(j);
            }
        }
        Some(members)
    }

    /// Видна ли панель или одна из клавиатур её группы.
    fn shown_in_family(&self, i: usize) -> bool {
        match self.lang_family(i) {
            Some(members) => members.iter().any(|&j| self.panels[j].visible),
            None => self.panels[i].visible,
        }
    }

    /// В каждой группе с клавиатурами для раскладок показывает клавиатуру текущего языка —
    /// на месте той, что была видна (по нижнему левому углу), остальные прячет.
    fn sync_lang_panels(&mut self) {
        let lang = self.labels.lang.clone();
        let mut changed = false;
        for main in 0..self.panels.len() {
            if self.panels[main].def.lang_panels.is_empty() {
                continue;
            }
            let Some(members) = self.lang_family(main) else { continue };
            let Some(&shown) = members.iter().find(|&&j| self.panels[j].visible) else { continue };
            let target = self.panels[main].def.panel_for_lang(&lang).and_then(|id| self.find(id)).unwrap_or(main);
            if self.panels[target].visible && members.iter().all(|&j| j == target || !self.panels[j].visible) {
                continue;
            }
            // Автопоказ по программе переходит к той клавиатуре, что теперь на экране.
            let ids: Vec<String> = members.iter().map(|&j| self.panels[j].id.clone()).collect();
            if ids.iter().any(|id| self.auto_shown.contains(id)) {
                for id in &ids {
                    self.auto_shown.remove(id);
                }
                self.auto_shown.insert(self.panels[target].id.clone());
            }
            if !self.panels[target].visible {
                let (x, y) = self.panels[shown].pos;
                let from_h = self.panels[shown].size().1;
                let to_h = self.panels[target].size().1;
                self.panels[target].pos = (x, y + from_h - to_h);
                move_window(&self.panels[target]);
                self.show(target);
            }
            for &j in &members {
                if j != target && self.panels[j].visible {
                    self.hide(j);
                }
            }
            changed = true;
        }
        if changed {
            self.save();
        }
    }

    fn remember(&mut self, i: usize) {
        let p = &self.panels[i];
        // Панель, показанная из-за активной программы, при следующем запуске сама не открывается.
        let visible = p.visible && !self.auto_shown.contains(&p.id);
        let s = PanelState { x: p.pos.0, y: p.pos.1, visible, scale: p.scale };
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
        self.sync_lang_panels();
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
            mods: &self.mods.list,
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
        if self.caret.as_ref().is_some_and(|c| c.hwnd == hwnd) {
            if msg == WM_POINTERUP {
                self.caret_tap();
            }
            return Some(LRESULT(0));
        }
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
            // Правая кнопка мыши или кнопка на пере — меню этой панели и кнопки под ней.
            let p = &self.panels[i];
            let key = p.key_at(x - p.pos.0, y - p.pos.1);
            self.menu_anchor = None;
            self.post_menu(Some(i), key);
            return;
        }
        let kind = pointer_kind(id);
        // Тачпад — пальцем или пером. Мышью за тачпад панель просто перетаскивается.
        if kind != Kind::Mouse && self.pad_down(i, id, kind, x, y) {
            return;
        }
        self.click_sound(i, x, y);
        let p = &mut self.panels[i];
        p.kinds.insert(id, kind);
        if kind == Kind::Mouse {
            unsafe { SetCapture(p.hwnd) };
        }
        p.hover = None;
        let key = p.key_at(x - p.pos.0, y - p.pos.1).filter(|&k| p.def.keys[k].touchpad.is_none());
        self.last_down = Some((i, key));
        self.keypad(i, |kp, env| kp.down(env, id, kind == Kind::Touch, x as f32, y as f32, key));
    }

    fn pointer_move(&mut self, i: usize, id: u32, flags: u32, x: i32, y: i32) {
        if self.panels[i].keypad.touches.iter().any(|t| t.id == id && t.phase == Phase::Pad) {
            return self.pad_move(i, id, x, y);
        }
        let p = &mut self.panels[i];
        if p.keypad.find(id).is_none() {
            // Перо над панелью или мышь без нажатия — подсветка кнопки.
            if flags & PF_INCONTACT == 0 {
                let hover = p.key_at(x - p.pos.0, y - p.pos.1);
                if hover != p.hover {
                    p.hover = hover;
                    self.render(i);
                }
            }
            return;
        }
        self.keypad(i, |kp, env| kp.moved(env, id, x as f32, y as f32));
    }

    /// Один шаг слайдера. Модификаторы на одно нажатие не сбрасываются до конца движения:
    /// со включённым Shift слайдер по пробелу выделяет текст.
    fn slide_step(&mut self, i: usize, actions: &[Action]) {
        // Слайдер водит курсор: что перед ним — уже неизвестно.
        self.autocap.reset();
        self.mods.auto_shift(false);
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
        if self.panels[i].keypad.touches.iter().any(|t| t.id == id && t.phase == Phase::Pad) {
            return self.pad_up(i, id, flags & PF_CANCELED != 0);
        }
        let p = &mut self.panels[i];
        if p.kinds.remove(&id) == Some(Kind::Mouse) {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        self.keypad(i, |kp, env| kp.up(env, id, flags & PF_CANCELED != 0));
    }

    fn pointer_leave(&mut self, i: usize, id: u32) {
        let p = &mut self.panels[i];
        if p.keypad.touches.iter().all(|t| t.id != id) && p.hover.is_some() {
            p.hover = None;
            self.render(i);
        }
    }

    fn cancel_touch(&mut self, i: usize, id: u32) {
        if self.panels[i].keypad.touches.iter().any(|t| t.id == id && t.phase == Phase::Pad) {
            return self.pad_up(i, id, true);
        }
        self.panels[i].kinds.remove(&id);
        self.keypad(i, |kp, _| kp.cancel(id));
    }

    fn cancel_touches(&mut self, i: usize) {
        let ids: Vec<u32> = self.panels[i].keypad.touches.iter().map(|t| t.id).collect();
        for id in ids {
            self.cancel_touch(i, id);
        }
    }

    /// Долгое нажатие: повтор, своё действие или перетаскивание панели.
    fn touch_timer(&mut self, i: usize, id: u32) {
        if self.panels[i].keypad.touches.iter().any(|t| t.id == id && t.phase == Phase::Pad) {
            return self.pad_hold(i, id);
        }
        // Таймер Windows повторяется сам: движок заведёт его снова, если нужен повтор.
        unsafe {
            let _ = KillTimer(Some(self.panels[i].hwnd), TIMER_TOUCH + id as usize);
        }
        self.keypad(i, |kp, env| kp.timer(env, id));
    }

    /// Касание панели `i` — общему движку (координаты экрана), затем выполнить то, что он вернул.
    fn keypad(&mut self, i: usize, f: impl FnOnce(&mut Keypad, &Env) -> Vec<Effect>) {
        let shift = self.shift_on();
        let lang = self.labels.lang.clone();
        let p = &mut self.panels[i];
        let k = p.k();
        let (ox, oy) = (p.pos.0 as f32, p.pos.1 as f32);
        let rects: Vec<Box2> = (0..p.def.keys.len())
            .map(|n| {
                let r = p.key_rect(n);
                Box2 { l: r.l + ox, t: r.t + oy, r: r.r + ox, b: r.b + oy }
            })
            .collect();
        let key_rect = |n: usize| rects[n];
        let unit = p.def.unit * k;
        let env = Env {
            settings: &self.settings,
            def: &p.def,
            shift,
            lang: &lang,
            geo: Geo { unit, unit_x: unit, unit_y: unit, key_rect: &key_rect, slack: p.def.gap * k, min_threshold: 0.0, min_step: 2.0 },
            rules: Rules { second_finger: SecondFinger::Drag, drag_empty: true, long_move: true },
            now_ms: now_ms(),
            is_held: &input::is_held,
        };
        let fx = f(&mut p.keypad, &env);
        self.apply(i, fx);
    }

    /// Выполнить то, что вернул движок: действия, удержание, таймеры, перетаскивание, перерисовку.
    fn apply(&mut self, i: usize, fx: Vec<Effect>) {
        let (mut refresh, mut redraw, mut ran) = (false, false, false);
        for e in fx {
            match e {
                Effect::Run { actions, shift_layer } => {
                    // Действия сами перерисовывают все панели.
                    if shift_layer {
                        self.run_shift_layer(i, &actions);
                    } else {
                        self.run_actions(i, &actions);
                    }
                    (ran, refresh, redraw) = (true, false, false);
                }
                Effect::Slide(actions) => {
                    self.slide_step(i, &actions);
                    refresh = true;
                }
                Effect::SlideEnd => {
                    self.release_latched();
                    refresh = true;
                }
                Effect::Press(vks) => {
                    vks.iter().for_each(|&vk| input::press(vk));
                    refresh = true;
                }
                Effect::Release(vks) => {
                    vks.iter().for_each(|&vk| input::release(vk));
                    refresh = true;
                }
                Effect::Timer(id, ms) => unsafe {
                    SetTimer(Some(self.panels[i].hwnd), TIMER_TOUCH + id as usize, ms, None);
                },
                Effect::CancelTimer(id) => unsafe {
                    let _ = KillTimer(Some(self.panels[i].hwnd), TIMER_TOUCH + id as usize);
                },
                Effect::DragStart(_) => {
                    let p = &mut self.panels[i];
                    p.drag_origin = p.pos;
                    redraw = true;
                }
                Effect::Drag(_, dx, dy) => {
                    let o = self.panels[i].drag_origin;
                    let pos = self.snapped(i, (o.0 + dx as i32, o.1 + dy as i32));
                    let p = &mut self.panels[i];
                    p.pos = pos;
                    move_window(p);
                }
                Effect::DragEnd(_) => {
                    self.remember(i);
                    self.save();
                    redraw = true;
                }
                Effect::Redraw => redraw |= !ran,
            }
        }
        if refresh {
            self.refresh();
        } else if redraw {
            self.render(i);
        }
    }

    // --- Тачпад ------------------------------------------------------------------------------
    //
    // Один палец водит курсор, касание — щелчок, подержать и вести — перетаскивание (левая кнопка
    // зажата). Двумя пальцами — прокрутка, касание двумя — правый щелчок, тремя — средний.

    /// Точка над одной из видимых панелей.
    fn over_panels(&self, (x, y): (i32, i32)) -> bool {
        self.panels.iter().any(|p| {
            let (w, h) = p.size();
            p.visible && x >= p.pos.0 && y >= p.pos.1 && x < p.pos.0 + w && y < p.pos.1 + h
        })
    }

    /// После касания тачпада курсор должен быть виден и стоять там, куда его довели: Windows
    /// прячет стрелку при касании и может поставить её под палец.
    fn pad_settle(&mut self) {
        if self.panels.iter().any(|p| p.pad.is_some()) {
            return;
        }
        if let Some(pp) = self.pad_pointer.as_mut() {
            pp.hide();
        }
        let Some(target) = self.pad_cursor else { return };
        let now = input::cursor_pos();
        if now.is_some_and(|c| self.over_panels(c)) {
            input::mouse_move_to(target.0, target.1);
        } else if input::cursor_hidden()
            && let Some((x, y)) = now
        {
            input::mouse_move_to(x, y);
        }
    }

    /// Пока палец на тачпаде, Windows прячет настоящий курсор (касание) — вместо него виден свой.
    /// Если настоящий всё же виден (зажата кнопка, крутится колесо), своего не нужно.
    fn pad_pointer_at(&mut self, pt: (i32, i32)) {
        if self.pad_pointer.is_none() {
            self.pad_pointer = PadPointer::create(self.hinst).ok();
        }
        let hidden = input::cursor_hidden();
        if let Some(pp) = self.pad_pointer.as_mut() {
            if hidden { pp.show_at(pt) } else { pp.hide() }
        }
    }

    /// Сдвиг пальца, при котором это ещё касание, а не движение, пикселей.
    fn pad_slop(&self, i: usize) -> f32 {
        let p = &self.panels[i];
        (p.def.unit * p.k() * 0.15).max(6.0)
    }

    /// Касание тачпада. `false` — касание не к тачпаду, его разбирает обычный код.
    fn pad_down(&mut self, i: usize, id: u32, kind: Kind, x: i32, y: i32) -> bool {
        let long_ms = self.settings.long_press_ms;
        // Откуда вести курсор: где он сейчас, а если Windows уже поставила его под палец
        // (на панель) — туда, где тачпад оставил его в прошлый раз.
        let now = input::cursor_pos().unwrap_or((x, y));
        let start = match self.pad_cursor {
            Some(last) if self.over_panels(now) => last,
            _ => now,
        };
        let p = &mut self.panels[i];
        if p.pad.is_none() {
            // Новый жест — только с тачпада и когда других касаний на панели нет.
            let Some(k) = p.key_at(x - p.pos.0, y - p.pos.1) else { return false };
            let Some(speed) = p.def.keys[k].touchpad else { return false };
            if p.keypad.touches.iter().any(|t| p.kinds.get(&t.id) != Some(&Kind::Mouse)) {
                return false;
            }
            p.pad = Some(PadGesture::new(k, speed, start));
            input::cursor_to(start.0, start.1);
            unsafe { SetTimer(Some(p.hwnd), TIMER_TOUCH + id as usize, long_ms, None) };
        } else {
            // Ещё палец — жест двумя пальцами: удержание первого уже не зажмёт кнопку мыши.
            for t in p.keypad.touches.iter().filter(|t| t.phase == Phase::Pad) {
                unsafe {
                    let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + t.id as usize);
                }
            }
        }
        let key = p.pad.as_ref().map(|g| g.key);
        p.keypad.touches.retain(|t| t.id != id);
        p.keypad.touches.push(Touch::new(id, kind == Kind::Touch, key, x as f32, y as f32, Phase::Pad, now_ms()));
        p.kinds.insert(id, kind);
        let n = p.keypad.touches.iter().filter(|t| t.phase == Phase::Pad).count();
        if let Some(g) = p.pad.as_mut() {
            g.fingers = g.fingers.max(n);
        }
        p.hover = None;
        let pt = p.pad.as_ref().map(|g| g.point());
        if let Some(pt) = pt {
            self.pad_pointer_at(pt);
        }
        self.render(i);
        true
    }

    fn pad_move(&mut self, i: usize, id: u32, x: i32, y: i32) {
        let slop = self.pad_slop(i);
        let p = &mut self.panels[i];
        let unit = p.def.unit * p.k();
        let hwnd = p.hwnd;
        let n = p.keypad.touches.iter().filter(|t| t.phase == Phase::Pad).count().max(1);
        let Some(t) = p.keypad.touches.iter_mut().find(|t| t.id == id) else { return };
        let (dx, dy) = (x as f32 - t.last.0, y as f32 - t.last.1);
        t.last = (x as f32, y as f32);
        let Some(g) = p.pad.as_mut() else { return };
        let now = Instant::now();
        if dx != 0.0 || dy != 0.0 {
            g.travel += dx.hypot(dy);
            if g.travel > slop {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_TOUCH + id as usize);
                }
            }
            if n >= 2 && !g.button {
                // Прокрутка: каждый палец даёт свою долю общего сдвига. Содержимое едет за пальцами,
                // как на сенсорном экране; щелчок колеса — на 0,4 клетки движения.
                let k = 120.0 / (unit * 0.4).max(1.0);
                g.wheel.0 -= dx / n as f32 * k;
                g.wheel.1 += dy / n as f32 * k;
                // Ось выбирается по первому заметному движению: прокрутка не уезжает вбок.
                if g.axis.is_none() && g.wheel.0.abs() + g.wheel.1.abs() > 40.0 {
                    g.axis = Some(g.wheel.0.abs() > g.wheel.1.abs());
                }
                // Колесо крутит окно под курсором, поэтому курсор — на своё место, а не под пальцы.
                let (cx, cy) = g.point();
                input::cursor_to(cx, cy);
                if let Some(horizontal) = g.axis {
                    let acc = if horizontal { &mut g.wheel.0 } else { &mut g.wheel.1 };
                    let units = (*acc / 20.0).trunc() * 20.0;
                    *acc -= units;
                    input::wheel(units as i32, horizontal);
                }
            } else if g.fingers == 1 || g.button {
                // Курсор: медленно — точно, быстро — далеко.
                let dt = now.duration_since(g.last_move).as_secs_f32() * 1000.0;
                let v = if dt > 100.0 { 0.0 } else { dx.hypot(dy) / dt.max(4.0) };
                let gain = g.speed * (1.25 + 2.0 * v.min(2.5));
                g.pos = input::clamp_to_desktop(g.pos.0 + dx * gain, g.pos.1 + dy * gain);
            }
            g.last_move = now;
        }
        // Курсор — на своё место (и тогда, когда палец стоит: Windows могла его переставить).
        let pt = g.point();
        input::cursor_to(pt.0, pt.1);
        self.pad_pointer_at(pt);
    }

    /// Подержали палец на месте — левая кнопка мыши зажата до отпускания (перетаскивание, выделение).
    fn pad_hold(&mut self, i: usize, id: u32) {
        let slop = self.pad_slop(i);
        let p = &mut self.panels[i];
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + id as usize);
        }
        let Some(g) = p.pad.as_mut() else { return };
        if g.fingers == 1 && !g.button && g.travel <= slop {
            g.button = true;
            let (cx, cy) = g.point();
            input::cursor_to(cx, cy);
            input::mouse_down(input::Button::Left);
            self.render(i);
        }
    }

    fn pad_up(&mut self, i: usize, id: u32, canceled: bool) {
        let slop = self.pad_slop(i);
        let long_ms = self.settings.long_press_ms as u64;
        let p = &mut self.panels[i];
        unsafe {
            let _ = KillTimer(Some(p.hwnd), TIMER_TOUCH + id as usize);
        }
        p.keypad.touches.retain(|t| t.id != id);
        p.kinds.remove(&id);
        if p.keypad.touches.iter().any(|t| t.phase == Phase::Pad) {
            return;
        }
        let Some(g) = p.pad.take() else { return };
        // Курсор — туда, куда его довели, и снова настоящий (мышиный ввод его показывает); щелчок — там же.
        let (cx, cy) = g.point();
        // Сдвиг на точку и обратно: окно под курсором сразу ставит свою форму (иначе до движения — стрелка).
        input::mouse_move_to(cx - 1, cy);
        input::mouse_move_to(cx, cy);
        if let Some(pp) = self.pad_pointer.as_mut() {
            pp.hide();
        }
        self.pad_cursor = Some((cx, cy));
        unsafe { SetTimer(Some(self.main), TIMER_PAD, 120, None) };
        let mut clicked = g.button;
        if g.button {
            input::mouse_up(input::Button::Left);
        } else if !canceled {
            // Касание: почти без движения и недолго. Двумя пальцами — правый щелчок, тремя — средний.
            let limit = Duration::from_millis(if g.fingers == 1 { long_ms } else { long_ms * 2 });
            if g.travel <= slop * g.fingers as f32 && g.started.elapsed() < limit {
                input::click(match g.fingers {
                    1 => input::Button::Left,
                    2 => input::Button::Right,
                    _ => input::Button::Middle,
                });
                clicked = true;
            }
        }
        // Shift или Ctrl на одно нажатие действуют и на щелчок (Shift+щелчок — выделение до места).
        if clicked && self.mods.list.iter().any(|(_, s)| *s == ModState::Latched) {
            self.release_latched();
            self.refresh();
        } else {
            self.render(i);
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
        self.auto_shift();
        self.refresh();
    }

    fn exec(&mut self, from: usize, a: &Action) {
        match a {
            Action::Keys(vks) | Action::Hold(vks) => {
                // Автоматический Shift в системе не нажат (иначе он залипал бы и для мыши, и для своей
                // клавиатуры): он добавляется к этой клавише.
                let auto = self.mods.auto_on() && auto_shift_fits(vks);
                self.track_keys(vks);
                if auto {
                    let mut with_shift = vec![crate::keys::vk::VK_LSHIFT.0];
                    with_shift.extend_from_slice(vks);
                    input::combo(&with_shift);
                } else {
                    input::combo(vks);
                }
                self.release_latched();
            }
            Action::Text(s) => {
                self.autocap.typed(s);
                input::text(s);
                self.release_latched();
            }
            Action::Paste(s) => {
                self.autocap.typed(s);
                self.paste(s);
                self.release_latched();
            }
            Action::Sticky(vk) => self.sticky(*vk),
            Action::Toggle(vk) => self.toggle_mod(*vk),
            Action::Wait(_) | Action::Move => {}
            Action::Run(cmd) => {
                let _ = std::process::Command::new("cmd").arg("/C").raw_arg(cmd).creation_flags(CREATE_NO_WINDOW).spawn();
            }
            Action::PanelToggle(id) => match self.find(id) {
                Some(i) => self.set_visible(i, !self.shown_in_family(i)),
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
            Action::Language(lang) => self.switch_language(lang),
            Action::Menu => {
                // Касанием курсор не двигается (или уходит туда, где кончился свайп): меню — под кнопкой.
                self.menu_anchor = Some(self.anchor_rect(from));
                self.post_menu(Some(from), None);
            }
            Action::Press(vks) => vks.iter().for_each(|&vk| input::press(vk)),
            Action::Release(vks) => vks.iter().for_each(|&vk| input::release(vk)),
            Action::Set(name) => self.apply_set(name),
            Action::Edit => self.open_editor(Some(from), None, false),
            Action::Scale(to) => self.scale_action(from, to),
            Action::Quit => unsafe {
                let _ = PostMessageW(Some(self.main), WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            // Плавающие панели вкл/выкл — только Android: на Windows панели и так окна.
            Action::Floating | Action::Nothing => {}
        }
    }

    /// Включён ли Shift: с панели (на одно нажатие, фиксация, toggle) или на настоящей клавиатуре.
    fn shift_on(&self) -> bool {
        self.mods.shift_on() || unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0
    }

    /// Действие из слоя Shift: оно уже «со Shift» по смыслу, поэтому наш Shift на это время
    /// отпускается. Shift на одно нажатие этим нажатием израсходован, зафиксированный — возвращается.
    fn run_shift_layer(&mut self, from: usize, actions: &[Action]) {
        let auto = self.mods.auto_on();
        let ours = self.mods.suspend_shift();
        for &(vk, _) in &ours {
            if !auto {
                input::release(vk);
            }
        }
        self.run_actions(from, actions);
        let ops = self.mods.restore_shift(&ours);
        key_ops(&ops);
        self.refresh();
    }

    /// Просит активное окно сменить язык ввода: следующий, предыдущий или конкретный.
    fn switch_language(&self, lang: &Lang) {
        // Запрос — окну с фокусом ввода, как его шлёт сама Windows по Alt+Shift.
        let fg = winutil::input_window();
        if fg.is_invalid() {
            return;
        }
        let (wp, lp) = match lang {
            Lang::Next => (INPUTLANGCHANGE_FORWARD, HKL_NEXT),
            Lang::Prev => (INPUTLANGCHANGE_BACKWARD, HKL_PREV),
            Lang::Code(code) => {
                let mut list = [HKL::default(); 32];
                let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) }.max(0) as usize;
                match list[..n].iter().find(|&&h| keys::lang_name(h) == *code) {
                    Some(h) => (0, h.0 as isize),
                    None => {
                        self.tray.notify("Нет такого языка", &format!("Язык «{code}» не добавлен в Windows"), true);
                        return;
                    }
                }
            }
        };
        unsafe {
            let _ = PostMessageW(Some(fg), WM_INPUTLANGCHANGEREQUEST, WPARAM(wp), LPARAM(lp));
        }
    }

    /// Запомнить, что напечатает клавиша (для заглавной самой): знак — по раскладке, ⌫ — стереть знак,
    /// стрелки, сочетания с Ctrl/Alt и прочее — курсор неизвестно где.
    fn track_keys(&mut self, vks: &[u16]) {
        use crate::engine::Layout;
        use crate::keys::vk::{VK_BACK, VK_RETURN, VK_SPACE};
        let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
        let other = mods.iter().any(|&m| !keys::is_shift(m))
            || self.mods.list.iter().any(|(vk, _)| keys::is_modifier(*vk) && !keys::is_shift(*vk));
        let [vk] = rest.as_slice() else {
            self.autocap.reset();
            return;
        };
        if other {
            self.autocap.reset();
            return;
        }
        let shift = self.shift_on() || !mods.is_empty();
        match *vk {
            v if v == VK_BACK.0 => self.autocap.backspace(),
            v if v == VK_RETURN.0 => self.autocap.typed("\n"),
            v if v == VK_SPACE.0 => self.autocap.typed(" "),
            v if keys::is_char_key(v) && keys::name_label(v).is_none() => {
                let c = Layout::key(&self.labels, v, shift);
                self.autocap.typed(&c);
            }
            _ => self.autocap.reset(),
        }
    }

    /// Заглавная сама (настройка `auto_shift`): Shift на одно нажатие после «. », «? », «! » и Enter.
    fn auto_shift(&mut self) {
        let want = self.settings.auto_shift && self.autocap.wants();
        self.mods.auto_shift(want);
    }

    /// Касание — до следующей клавиши, быстрое второе касание — фиксация, ещё касание — выключить.
    fn sticky(&mut self, vk: u16) {
        let ops = self.mods.sticky(vk, now_ms(), self.settings.double_tap_ms);
        key_ops(&ops);
    }

    fn toggle_mod(&mut self, vk: u16) {
        let ops = self.mods.toggle(vk);
        key_ops(&ops);
    }

    fn release_latched(&mut self) {
        let ops = self.mods.release_latched();
        key_ops(&ops);
    }

    /// Перечитывает раскладку и Shift и перерисовывает все панели.
    fn refresh(&mut self) {
        let shift = self.mods.shift_on();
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
            TIMER_PAD => {
                unsafe {
                    let _ = KillTimer(Some(self.main), TIMER_PAD);
                }
                self.pad_settle();
            }
            _ => {}
        }
    }

    /// Раз в четверть секунды: сменилась ли раскладка, Shift, ушёл ли курсор с панели.
    fn poll(&mut self) {
        let shift = self.mods.shift_on();
        let labels = Labels::read(Some(&self.labels), self.pid, shift);
        let mut dirty = labels != self.labels;
        self.labels = labels;
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        for p in &mut self.panels {
            if p.hover.is_some() && p.keypad.touches.is_empty() {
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
        // Сменился язык — на экран клавиатура этой раскладки.
        self.sync_lang_panels();
        self.check_foreground();
        self.check_caret();
        self.restore_clipboard(false);
    }

    /// `paste:` — текст в буфер обмена и Ctrl+V: приходит целиком и сразу, даже на слабом компьютере.
    /// Прежний текст буфера возвращается чуть позже (программе нужно время, чтобы вставить).
    fn paste(&mut self, s: &str) {
        use crate::keys::vk::VK_LCONTROL;
        const VK_V: u16 = 0x56;
        // Вторая вставка подряд: вернуть потом нужно то, что было до первой, а не её текст.
        let old = match self.clip_restore.take() {
            Some((_, _, old)) => old,
            None => winutil::clipboard_text(),
        };
        if !winutil::set_clipboard_text(s) {
            // Буфер не дался — напечатать, как `text:`.
            self.clip_restore = None;
            input::text(s);
            return;
        }
        input::combo(&[VK_LCONTROL.0, VK_V]);
        self.clip_restore = Some((Instant::now() + Duration::from_millis(1500), s.to_string(), old));
    }

    /// Вернуть прежний текст буфера обмена после `paste:`, если в буфере всё ещё наш текст
    /// (скопировали что-то своё — не трогать). `now` — сразу (выход из программы).
    fn restore_clipboard(&mut self, now: bool) {
        let Some((due, ours, _)) = &self.clip_restore else { return };
        if !now && Instant::now() < *due {
            return;
        }
        let ours = ours.clone();
        let Some((_, _, old)) = self.clip_restore.take() else { return };
        if let Some(old) = old
            && winutil::clipboard_text().map(|t| t.replace("\r\n", "\n")) == Some(ours.replace("\r\n", "\n"))
        {
            winutil::set_clipboard_text(&old);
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

    /// Перечитывает настройки. Окна панелей не пересоздаются: изменённые панели просто
    /// перерисовываются на месте, новые появляются, удалённые закрываются. Так редактор
    /// показывает правки на настоящей панели без мигания.
    fn reload(&mut self, manual: bool) {
        self.fingerprint = config::fingerprint(&self.dir);
        let loaded = config::load(&self.dir);
        let mut errors = loaded.errors;
        let font_changed = loaded.settings.font != self.settings.font;
        let pen_changed = loaded.settings.pen_windows_gestures != self.settings.pen_windows_gestures;
        self.settings = loaded.settings;
        if font_changed {
            self.gfx.set_font(&self.settings.font);
        }
        PEN_GESTURES_OFF.store(!self.settings.pen_windows_gestures, Ordering::Relaxed);
        self.update_sound();
        if let Some(c) = self.caret.as_mut() {
            // Новые размер и цвета значка — при следующем показе.
            c.last = None;
        }

        // Панели, файлы которых исчезли или сломались (тогда оставляем как было, ошибка уже в списке).
        let broken: HashSet<String> = errors.iter().filter_map(|e| e.split_once(".toml:").map(|(id, _)| id.to_string())).collect();
        let ids: HashSet<&String> = loaded.panels.iter().map(|(id, _)| id).collect();
        let gone: Vec<usize> = (0..self.panels.len())
            .filter(|&i| !ids.contains(&self.panels[i].id) && !broken.contains(&self.panels[i].id))
            .rev()
            .collect();
        for i in gone {
            self.cancel_touches(i);
            let p = self.panels.remove(i);
            self.auto_shown.remove(&p.id);
            unsafe {
                let _ = DestroyWindow(p.hwnd);
            }
        }
        self.deferred.retain(|d| ids.contains(&d.panel));

        let mut new = Vec::new();
        for (id, def) in loaded.panels {
            self.names.insert(id.clone(), def.name.clone());
            match self.find(&id) {
                Some(i) if self.panels[i].def != def => {
                    self.cancel_touches(i);
                    self.panels[i].def = def;
                    self.panels[i].hover = None;
                }
                Some(_) => {}
                None => new.push((id, def)),
            }
        }
        // Картинки-значки могли смениться под теми же именами файлов.
        self.panels.iter().for_each(Panel::clear_images);
        if pen_changed && !self.settings.pen_windows_gestures {
            self.panels.iter().for_each(|p| quiet_pen(p.hwnd));
        }
        self.build_panels(new, &mut errors);
        self.render_all();
        self.report(&errors, manual);
    }

    // --- Наборы, масштаб, редактор, автопоказ ------------------------------------------------

    /// Показывает панели набора, остальные незакреплённые прячет.
    fn apply_set(&mut self, name: &str) {
        let Some(ids) = self.settings.sets.get(name).cloned() else {
            self.tray.notify("Нет такого набора", &format!("Набор «{name}» не найден в settings.toml"), true);
            return;
        };
        for i in 0..self.panels.len() {
            if self.panels[i].def.pinned {
                continue;
            }
            let want = ids.contains(&self.panels[i].id);
            if want != self.panels[i].visible {
                if want { self.show(i) } else { self.hide(i) }
            }
            self.auto_shown.remove(&self.panels[i].id);
        }
        self.save();
        self.render_all();
    }

    /// Запоминает открытые сейчас панели как новый набор в settings.toml.
    fn save_current_set(&mut self) {
        let ids: Vec<String> = self.panels.iter().filter(|p| p.visible && !p.def.pinned).map(|p| p.id.clone()).collect();
        let name = (1..).map(|n| format!("Набор {n}")).find(|n| !self.settings.sets.contains_key(n)).unwrap_or_default();
        match config::write_set(&self.dir, &name, &ids) {
            Ok(()) => {
                self.settings.sets.insert(name.clone(), ids);
                self.tray.notify("Набор сохранён", &format!("«{name}» — переименовать можно в редакторе"), false);
            }
            Err(e) => self.tray.notify("Набор не сохранён", &e, true),
        }
    }

    /// Масштаб панели: `factor` > 1 — крупнее; `None` — обычный размер.
    fn scale_panel(&mut self, i: usize, factor: Option<f32>) {
        let to = factor.map(|f| self.panels[i].scale * f).unwrap_or(1.0);
        self.scale_panel_to(i, to);
    }

    /// Действие `scale:`: шаг, одно значение или следующее значение из списка по кругу.
    fn scale_action(&mut self, i: usize, to: &ScaleTo) {
        let cur = self.panels[i].scale;
        let next = match to {
            ScaleTo::Step(f) => cur * f,
            ScaleTo::Values(v) => match v.iter().position(|x| (x - cur).abs() < 0.01) {
                Some(n) => v[(n + 1) % v.len()],
                None => v[0],
            },
        };
        self.scale_panel_to(i, next);
    }

    fn scale_panel_to(&mut self, i: usize, scale: f32) {
        let p = &mut self.panels[i];
        let (w, h) = p.size();
        p.scale = scale.clamp(0.3, 4.0);
        // Масштаб от центра, чтобы панель не «уезжала».
        let (nw, nh) = p.size();
        p.pos = (p.pos.0 + (w - nw) / 2, p.pos.1 + (h - nh) / 2);
        move_window(p);
        self.render(i);
        self.remember(i);
        self.save();
    }

    /// Запускает редактор отдельным процессом: в основной программе остаётся только лёгкая часть.
    fn open_editor(&self, panel: Option<usize>, key: Option<usize>, settings: bool) {
        let Ok(exe) = std::env::current_exe() else { return };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--edit").arg("--config").arg(&self.dir);
        if let Some(i) = panel {
            cmd.arg("--panel").arg(&self.panels[i].id);
        }
        if let Some(k) = key {
            cmd.arg("--key").arg(k.to_string());
        }
        if settings {
            cmd.arg("--settings");
        }
        if let Err(e) = cmd.spawn() {
            self.tray.notify("Редактор не запустился", &e.to_string(), true);
        }
    }

    fn toggle_autostart(&self) {
        let res = if autostart::enabled() {
            autostart::disable().map(|_| "Автозапуск выключен")
        } else {
            match std::env::current_exe() {
                Ok(exe) => autostart::enable(&exe, &self.dir).map(|_| "Программа будет запускаться при входе в Windows"),
                Err(e) => Err(e.to_string()),
            }
        };
        match res {
            Ok(msg) => self.tray.notify("Best keyboard", msg, false),
            Err(e) => self.tray.notify("Автозапуск не изменился", &e, true),
        }
    }

    /// Показывает панели, привязанные к активной программе, и прячет показанные так раньше.
    fn check_foreground(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        if fg == self.last_fg || fg.is_invalid() {
            return;
        }
        self.last_fg = fg;
        // Другое окно — что перед курсором, уже неизвестно: заглавная сама выключается.
        self.autocap.reset();
        self.auto_shift();
        let pid = winutil::pid_of_window(fg);
        // Свои окна (меню, редактор) и окна оболочки не считаются сменой программы.
        if pid == self.pid || winutil::is_shell_window(fg) || !self.panels.iter().any(|p| !p.def.apps.is_empty()) {
            return;
        }
        let exe = winutil::exe_of_pid(pid).unwrap_or_default();
        if exe.eq_ignore_ascii_case("best-keyboard.exe") || exe.eq_ignore_ascii_case("BestKeyboard.exe") {
            return;
        }
        let mut changed = false;
        for i in 0..self.panels.len() {
            let p = &self.panels[i];
            if p.def.apps.is_empty() {
                continue;
            }
            let id = p.id.clone();
            if p.def.matches_app(&exe) {
                if !self.shown_in_family(i) {
                    self.auto_shown.insert(id);
                    self.show(i);
                    changed = true;
                }
            } else {
                // Прячется та клавиатура группы, что сейчас на экране.
                for j in self.lang_family(i).unwrap_or_else(|| vec![i]) {
                    let jid = self.panels[j].id.clone();
                    if self.auto_shown.remove(&jid) && self.panels[j].visible {
                        self.hide(j);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.sync_lang_panels();
            self.save();
            self.render_all();
        }
    }

    // --- Значок у текстового курсора --------------------------------------------------------

    fn create_caret_icon(&self) -> Result<CaretIcon> {
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        unsafe {
            let hwnd = CreateWindowExW(ex, PANEL_CLASS, w!("Best keyboard: значок"), WS_POPUP, 0, 0, 1, 1, None, None, Some(self.hinst), None)?;
            if !self.settings.pen_windows_gestures {
                quiet_pen(hwnd);
            }
            Ok(CaretIcon {
                hwnd,
                surface: Surface::new(&self.gfx)?,
                visible: false,
                shown_at: Instant::now(),
                last: None,
                caret: RECT::default(),
            })
        }
    }

    /// Раз в четверть секунды: где текстовый курсор. Значок появляется рядом, когда курсор
    /// «прыгнул» (новое поле, щелчок в другом месте), и прячется по таймеру.
    fn check_caret(&mut self) {
        let target = self.settings.caret_icon_panel.clone();
        let target_shown = self.find(&target).is_some_and(|i| self.panels[i].visible);
        let enabled = self.settings.caret_icon;
        let timeout = self.settings.caret_icon_timeout;
        let fg = unsafe { GetForegroundWindow() };
        // Пока активны наши окна (меню), ничего не меняем.
        if winutil::pid_of_window(fg) == self.pid {
            return;
        }
        let found = if enabled { winutil::caret() } else { None };
        let Some(c) = self.caret.as_mut() else { return };
        let Some((hwnd, r)) = found else {
            c.last = None;
            return self.hide_caret_icon();
        };
        let anchor = POINT { x: r.right, y: r.bottom };
        let jumped = match c.last {
            Some((h, p)) => h != hwnd || (p.y - anchor.y).abs() > 30 || (p.x - anchor.x).abs() > 200,
            None => true,
        };
        c.last = Some((hwnd, anchor));
        c.caret = r;
        if target_shown {
            return self.hide_caret_icon();
        }
        if jumped {
            c.shown_at = Instant::now();
            self.show_caret_icon();
        } else if c.visible && timeout > 0.0 && c.shown_at.elapsed().as_secs_f32() > timeout {
            self.hide_caret_icon();
        } else if c.visible {
            // Курсор сдвинулся немного (печатают) — значок едет следом.
            self.show_caret_icon();
        }
    }

    fn show_caret_icon(&mut self) {
        let theme = self.settings.theme.clone();
        let Some(c) = self.caret.as_mut() else { return };
        let dpi = unsafe { GetDpiForWindow(c.hwnd) }.max(96) as f32 / 96.0;
        let size = (self.settings.caret_icon_size.clamp(16.0, 120.0) * dpi).round() as i32;
        // Справа снизу от курсора, но в пределах экрана.
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: c.caret.right, y: c.caret.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
        }
        let wa = mi.rcWork;
        let x = (c.caret.right + (4.0 * dpi) as i32).clamp(wa.left, wa.right - size);
        let mut y = c.caret.bottom + (2.0 * dpi) as i32;
        if y + size > wa.bottom {
            y = c.caret.top - size - (2.0 * dpi) as i32;
        }
        let s = size as f32;
        let painted = c.surface.paint(&self.gfx, size, size, |p| {
            let r = Box2 { l: 0.5, t: 0.5, r: s - 0.5, b: s - 0.5 };
            p.ellipse(r, theme.key_accent);
            let style = TextStyle { size: s * 0.5, bold: false, h: Align::Center, v: Align::Center, color: theme.text, max_w: s, max_h: s, icon: true };
            p.text("\u{E765}", r, &style);
        });
        if painted.is_err() {
            return;
        }
        unsafe {
            let _ = SetWindowPos(c.hwnd, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let _ = c.surface.present(c.hwnd, 235);
        if !c.visible {
            c.visible = true;
            unsafe {
                let _ = ShowWindow(c.hwnd, SW_SHOWNOACTIVATE);
            }
        }
    }

    fn hide_caret_icon(&mut self) {
        if let Some(c) = self.caret.as_mut().filter(|c| c.visible) {
            c.visible = false;
            unsafe {
                let _ = ShowWindow(c.hwnd, SW_HIDE);
            }
        }
    }

    /// Касание значка: показать выбранную панель (по желанию — под курсором).
    fn caret_tap(&mut self) {
        let caret = self.caret.as_ref().map(|c| c.caret).unwrap_or_default();
        self.hide_caret_icon();
        let id = self.settings.caret_icon_panel.clone();
        let Some(i) = self.find(&id) else { return self.unknown_panel(&id) };
        if self.settings.caret_panel_near {
            let (w, h) = self.panels[i].size();
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            unsafe {
                let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: caret.left, y: caret.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
            }
            let wa = mi.rcWork;
            let x = (caret.left - w / 2).clamp(wa.left, (wa.right - w).max(wa.left));
            // Под курсором, а если не помещается — над ним.
            let y = if caret.bottom + 12 + h <= wa.bottom { caret.bottom + 12 } else { (caret.top - 12 - h).max(wa.top) };
            self.panels[i].pos = (x, y);
            move_window(&self.panels[i]);
        }
        self.set_visible(i, true);
        self.render_all();
    }

    // --- Звук ---------------------------------------------------------------------------------

    /// Собирает звуки заново, только если их настройки поменялись.
    fn update_sound(&mut self) {
        let s = &self.settings;
        if !s.sound {
            self.sound = None;
            return;
        }
        let key: SoundKey = (s.sound_volume, s.sound_key.clone(), s.sound_delete.clone(), s.sound_system.clone());
        if self.sound.as_ref().is_some_and(|(_, k)| *k == key) {
            return;
        }
        // Старый проигрыватель останавливает звук, пока его буферы ещё живы.
        self.sound = None;
        let player = sound::Player::new(&self.dir, [&key.1, &key.2, &key.3], key.0);
        self.sound = Some((player, key));
    }

    /// Щелчок при касании кнопки — сразу, не дожидаясь отпускания.
    fn click_sound(&self, i: usize, x: i32, y: i32) {
        let Some((player, _)) = &self.sound else { return };
        let p = &self.panels[i];
        let Some(k) = p.key_at(x - p.pos.0, y - p.pos.1).filter(|&k| p.def.keys[k].touchpad.is_none()) else { return };
        let (tap, _) = p.def.keys[k].tap_for(self.shift_on(), &self.labels.lang);
        let kind = match tap.first() {
            Some(Action::Keys(v)) if v.len() == 1 && keys::is_delete(v[0]) => sound::Kind::Delete,
            Some(Action::Keys(v)) if v.len() == 1 && keys::is_char_key(v[0]) => sound::Kind::Key,
            Some(Action::Text(_) | Action::Paste(_)) => sound::Kind::Key,
            _ => sound::Kind::System,
        };
        player.play(kind);
    }

    /// Прилипание при перетаскивании: к краям рабочей области экрана и к соседним панелям.
    fn snapped(&self, i: usize, pos: (i32, i32)) -> (i32, i32) {
        if !self.settings.snap {
            return pos;
        }
        let p = &self.panels[i];
        let (w, h) = p.size();
        let dist = (12.0 * p.dpi as f32 / 96.0) as i32;
        let center = POINT { x: pos.0 + w / 2, y: pos.1 + h / 2 };
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetMonitorInfoW(MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST), &mut mi);
        }
        let wa = mi.rcWork;
        let mut xs = vec![wa.left, wa.right - w];
        let mut ys = vec![wa.top, wa.bottom - h];
        for (j, o) in self.panels.iter().enumerate() {
            if j == i || !o.visible {
                continue;
            }
            let (ow, oh) = o.size();
            let (l, t, r, b) = (o.pos.0, o.pos.1, o.pos.0 + ow, o.pos.1 + oh);
            // Вплотную снаружи и вровень по краю.
            xs.extend([l - w, r, l, r - w]);
            ys.extend([t - h, b, t, b - h]);
        }
        let near = |v: i32, list: &[i32]| list.iter().copied().filter(|c| (c - v).abs() <= dist).min_by_key(|c| (c - v).abs()).unwrap_or(v);
        (near(pos.0, &xs), near(pos.1, &ys))
    }

    // --- Меню и выход ------------------------------------------------------------------------

    /// Открыть меню после текущего сообщения (из обработчика касания его открывать нельзя).
    /// Экранный прямоугольник кнопки, которой коснулись последней на панели `i` (или всей панели).
    fn anchor_rect(&self, i: usize) -> RECT {
        let p = &self.panels[i];
        let (w, h) = p.size();
        let key = self.last_down.filter(|(pi, _)| *pi == i).and_then(|(_, k)| k).filter(|&k| k < p.def.keys.len());
        match key {
            Some(k) => {
                let r = p.key_rect(k);
                RECT {
                    left: p.pos.0 + r.l.floor() as i32,
                    top: p.pos.1 + r.t.floor() as i32,
                    right: p.pos.0 + r.r.ceil() as i32,
                    bottom: p.pos.1 + r.b.ceil() as i32,
                }
            }
            None => RECT { left: p.pos.0, top: p.pos.1, right: p.pos.0 + w, bottom: p.pos.1 + h },
        }
    }

    fn post_menu(&mut self, panel: Option<usize>, key: Option<usize>) {
        self.menu_ctx = panel.map(|i| (i, key));
        unsafe {
            let _ = PostMessageW(Some(self.main), WM_APP_MENU, WPARAM(0), LPARAM(0));
        }
    }

    fn menu_items(&mut self) -> Vec<MenuItem> {
        let cmd = |id: usize, text: &str| MenuItem::Cmd(id, text.to_string(), false);
        let mut items = Vec::new();
        if let Some((i, key)) = self.menu_ctx.filter(|(i, _)| *i < self.panels.len()) {
            let p = &self.panels[i];
            let edit = if key.is_some() { "Изменить эту кнопку…" } else { "Изменить панель…" };
            items.push(MenuItem::Title(format!("Панель «{}»", p.def.name)));
            items.push(cmd(CMD_EDIT_HERE, edit));
            items.push(cmd(CMD_BIGGER, "Крупнее"));
            items.push(cmd(CMD_SMALLER, "Мельче"));
            if (p.scale - 1.0).abs() > 0.01 {
                items.push(cmd(CMD_SCALE_RESET, &format!("Обычный размер (сейчас {:.0}%)", p.scale * 100.0)));
            }
            items.push(cmd(CMD_HIDE_HERE, "Спрятать панель"));
            items.push(MenuItem::Separator);
        }
        let panels = self.panels.iter().enumerate().map(|(i, p)| MenuItem::Cmd(CMD_PANEL + i, p.def.name.clone(), p.visible)).collect();
        items.push(MenuItem::Sub("Панели".into(), panels));
        let mut sets: Vec<MenuItem> =
            self.settings.sets.keys().enumerate().map(|(n, name)| MenuItem::Cmd(CMD_SET + n, name.clone(), false)).collect();
        if !sets.is_empty() {
            sets.push(MenuItem::Separator);
        }
        sets.push(cmd(CMD_SAVE_SET, "Запомнить открытые панели как набор"));
        items.push(MenuItem::Sub("Наборы".into(), sets));
        items.push(cmd(CMD_GROUP, "Показать / спрятать панели"));
        items.push(MenuItem::Separator);
        if let Some(v) = &self.update_available {
            items.push(cmd(CMD_UPDATE, &format!("Доступно обновление {v}…")));
        }
        items.push(cmd(CMD_EDITOR, "Редактор панелей…"));
        items.push(cmd(CMD_SETTINGS, "Настройки…"));
        items.push(MenuItem::Cmd(CMD_AUTOSTART, "Запускать вместе с Windows".into(), autostart::enabled()));
        items.push(cmd(CMD_FOLDER, "Открыть папку настроек"));
        items.push(cmd(CMD_RELOAD, "Перечитать настройки"));
        items.push(MenuItem::Separator);
        items.push(cmd(CMD_QUIT, "Выход"));
        items
    }

    fn menu_command(&mut self, cmd: usize) {
        let ctx = self.menu_ctx.take().filter(|(i, _)| *i < self.panels.len());
        match (cmd, ctx) {
            (CMD_EDIT_HERE, Some((i, key))) => self.open_editor(Some(i), key, false),
            (CMD_BIGGER, Some((i, _))) => self.scale_panel(i, Some(1.15)),
            (CMD_SMALLER, Some((i, _))) => self.scale_panel(i, Some(1.0 / 1.15)),
            (CMD_SCALE_RESET, Some((i, _))) => self.scale_panel(i, None),
            (CMD_HIDE_HERE, Some((i, _))) => self.set_visible(i, false),
            _ => {}
        }
        match cmd {
            CMD_EDITOR => self.open_editor(ctx.map(|(i, _)| i), None, false),
            CMD_SETTINGS => self.open_editor(None, None, true),
            CMD_AUTOSTART => self.toggle_autostart(),
            CMD_SAVE_SET => self.save_current_set(),
            CMD_UPDATE => self.open_editor(None, None, true),
            c if (CMD_SET..CMD_SET + self.settings.sets.len()).contains(&c) => {
                if let Some(name) = self.settings.sets.keys().nth(c - CMD_SET).cloned() {
                    self.apply_set(&name);
                }
            }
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
                self.set_visible(i, !self.shown_in_family(i));
                self.render_all();
            }
            _ => {}
        }
    }

    /// Сохраняет положение панелей и отпускает все клавиши. Можно звать несколько раз.
    fn shutdown(&mut self) {
        self.restore_clipboard(true);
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
        self.mods.list.clear();
        self.tray.remove();
    }
}

// --- Свой курсор тачпада -----------------------------------------------------------------------

/// Стрелка курсора в прозрачном окне поверх всего. Пока палец на тачпаде, Windows прячет
/// настоящий курсор, а если двигать его мышиным вводом — он мигает (на каждом кадре касания
/// Windows ставит свою стрелку, а окно под курсором — свою форму). Поэтому настоящий двигается
/// без показа, а виден этот; после отпускания пальца — снова настоящий.
struct PadPointer {
    hwnd: HWND,
    hot: (i32, i32),
    shown: bool,
}

impl PadPointer {
    fn create(hinst: HINSTANCE) -> Result<PadPointer> {
        unsafe {
            let icon = user_arrow()?;
            let mut ii = ICONINFO::default();
            GetIconInfo(icon, &mut ii)?;
            let mut bm = gdi::BITMAP::default();
            let color = !ii.hbmColor.is_invalid();
            let src = if color { ii.hbmColor } else { ii.hbmMask };
            gdi::GetObjectW(src.into(), size_of::<gdi::BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
            let (w, h) = (bm.bmWidth.max(1), if color { bm.bmHeight } else { bm.bmHeight / 2 }.max(1));
            let hot = (ii.xHotspot as i32, ii.yHotspot as i32);
            if color {
                let _ = gdi::DeleteObject(ii.hbmColor.into());
            }
            let _ = gdi::DeleteObject(ii.hbmMask.into());

            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let hwnd = CreateWindowExW(ex, PANEL_CLASS, w!("Best keyboard: курсор тачпада"), WS_POPUP, 0, 0, w, h, None, None, Some(hinst), None)?;

            // Стрелка рисуется на чёрном и на белом: по разнице — прозрачность (так выходят и
            // цветные курсоры с альфа-каналом, и старые чёрно-белые).
            let screen = gdi::GetDC(None);
            let draw = |white: bool| -> Option<(gdi::HDC, gdi::HBITMAP, gdi::HGDIOBJ, *mut u8)> {
                let dc = gdi::CreateCompatibleDC(Some(screen));
                let bmi = gdi::BITMAPINFO {
                    bmiHeader: gdi::BITMAPINFOHEADER {
                        biSize: size_of::<gdi::BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: gdi::BI_RGB.0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits: *mut c_void = std::ptr::null_mut();
                let dib = gdi::CreateDIBSection(Some(dc), &bmi, gdi::DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
                let old = gdi::SelectObject(dc, dib.into());
                std::ptr::write_bytes(bits as *mut u8, if white { 0xFF } else { 0 }, (w * h * 4) as usize);
                let _ = DrawIconEx(dc, 0, 0, icon, 0, 0, 0, None, DI_NORMAL);
                Some((dc, dib, old, bits as *mut u8))
            };
            let black = draw(false);
            let white = draw(true);
            if let (Some((bdc, _, _, bb)), Some((_, _, _, wb))) = (&black, &white) {
                let n = (w * h) as usize;
                let (bpx, wpx) = (std::slice::from_raw_parts_mut(*bb, n * 4), std::slice::from_raw_parts(*wb, n * 4));
                for px in 0..n {
                    let o = px * 4;
                    let diff = (0..3).map(|c| wpx[o + c] as i32 - bpx[o + c] as i32).sum::<i32>() / 3;
                    bpx[o + 3] = (255 - diff).clamp(0, 255) as u8;
                }
                let size = SIZE { cx: w, cy: h };
                let from = POINT::default();
                let blend = gdi::BLENDFUNCTION { BlendOp: gdi::AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: gdi::AC_SRC_ALPHA as u8 };
                let _ = UpdateLayeredWindow(hwnd, Some(screen), None, Some(&size), Some(*bdc), Some(&from), COLORREF(0), Some(&blend), ULW_ALPHA);
            }
            for (dc, dib, old, _) in [black, white].into_iter().flatten() {
                gdi::SelectObject(dc, old);
                let _ = gdi::DeleteObject(dib.into());
                let _ = gdi::DeleteDC(dc);
            }
            gdi::ReleaseDC(None, screen);
            let _ = DestroyCursor(HCURSOR(icon.0));
            Ok(PadPointer { hwnd, hot, shown: false })
        }
    }

    fn show_at(&mut self, (x, y): (i32, i32)) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x - self.hot.0, y - self.hot.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.shown = true;
    }

    fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
    }
}

/// Стрелка такой, какой её показывает Windows: файл схемы курсоров и «размер указателя»
/// (CursorBaseSize) с учётом масштаба экрана. Удалить — DestroyCursor.
unsafe fn user_arrow() -> Result<HICON> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
    let key = w!("Control Panel\\Cursors");
    let mut base = 0u32;
    let mut len = size_of::<u32>() as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("CursorBaseSize"), RRF_RT_REG_DWORD, None, Some(&mut base as *mut u32 as *mut c_void), Some(&mut len)) };
    let base = if ok.is_ok() && (16..=512).contains(&base) { base } else { 32 };
    let size = (base * unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } / 96) as i32;
    let mut buf = [0u16; 520];
    let mut len = (buf.len() * 2) as u32;
    let ok = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, w!("Arrow"), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut len))
    };
    if ok.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let path = String::from_utf16_lossy(&buf[..end]);
        if !path.trim().is_empty()
            && let Ok(h) = unsafe { LoadImageW(None, &HSTRING::from(path.trim()), IMAGE_CURSOR, size, size, LR_LOADFROMFILE) }
        {
            return Ok(HICON(h.0));
        }
    }
    // Стандартная стрелка Windows (OCR_NORMAL) нужного размера.
    let h = unsafe { LoadImageW(None, PCWSTR(32512usize as *const u16), IMAGE_CURSOR, size, size, LR_DEFAULTCOLOR)? };
    Ok(HICON(h.0))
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
    unsafe fn build(items: &[MenuItem]) -> Option<HMENU> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            for item in items {
                let _ = match item {
                    MenuItem::Separator => AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()),
                    MenuItem::Title(text) => AppendMenuW(menu, MF_STRING | MF_DISABLED, 0, &HSTRING::from(text.as_str())),
                    MenuItem::Cmd(id, text, checked) => {
                        let check = if *checked { MF_CHECKED } else { MF_UNCHECKED };
                        AppendMenuW(menu, MF_STRING | check, *id, &HSTRING::from(text.as_str()))
                    }
                    MenuItem::Sub(text, sub) => match build(sub) {
                        Some(h) => AppendMenuW(menu, MF_STRING | MF_POPUP, h.0 as usize, &HSTRING::from(text.as_str())),
                        None => Ok(()),
                    },
                };
            }
            Some(menu)
        }
    }
    unsafe {
        let Some(menu) = build(&items) else { return };
        let prev = GetForegroundWindow();
        let anchor = with_app(|app| app.menu_anchor.take()).flatten();
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Без этого меню не закрывается кликом мимо. После меню фокус возвращается окну, где печатали.
        let _ = SetForegroundWindow(main);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let cmd = match anchor {
            // Под кнопкой, левым краем по ней; не помещается снизу — над ней (кнопку меню не закрывает).
            Some(r) => {
                let params = TPMPARAMS { cbSize: size_of::<TPMPARAMS>() as u32, rcExclude: r };
                TrackPopupMenuEx(menu, (flags | TPM_LEFTALIGN | TPM_TOPALIGN | TPM_VERTICAL).0, r.left, r.bottom, main, Some(&params)).0
            }
            None => TrackPopupMenu(menu, flags, pt.x, pt.y, None, main, None).0,
        };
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
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    with_app(|app| app.menu_ctx = None);
                    show_menu(hwnd);
                }
                // Щелчок по сообщению об обновлении — «Настройки» редактора, там раздел «Обновления».
                NIN_BALLOONUSERCLICK => {
                    with_app(|app| {
                        if app.update_available.is_some() {
                            app.open_editor(None, None, true);
                        }
                    });
                }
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
        WM_APP_UPDATE => {
            with_app(|app| app.update_checked());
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

/// Миллисекунды от запуска программы — время для движка (двойное касание, быстрый набор).
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Нажать или отпустить клавиши-модификаторы по-настоящему (SendInput).
fn key_ops(ops: &[KeyOp]) {
    for op in ops {
        match *op {
            KeyOp::Press(vk) => input::press(vk),
            KeyOp::Release(vk) => input::release(vk),
        }
    }
}

/// Автоматический Shift добавляется только к одной клавише-букве без других модификаторов: Enter,
/// Backspace, стрелки и сочетания идут как есть (Shift+Enter в мессенджерах — не «отправить»).
fn auto_shift_fits(vks: &[u16]) -> bool {
    let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
    mods.is_empty() && matches!(rest.as_slice(), [v] if keys::is_char_key(*v) && keys::name_label(*v).is_none() && *v != keys::vk::VK_SPACE.0)
}
