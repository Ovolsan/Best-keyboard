//! Визуальный редактор панелей и настроек — отдельное окно (egui), запускается той же
//! программой с ключом `--edit`. Правки сохраняются сами через долю секунды, а основная
//! программа сразу перерисовывает настоящую панель на экране.

mod doc;
mod platform;
#[cfg(windows)]
mod window;

use crate::config::{self, Color, Icon, Settings};
use crate::action::{self, Action, Lang};
use crate::{icons, import, keys};
use crate::update;
#[cfg(windows)]
use crate::{autostart, sound};
use doc::{Act, EdKey, EdPanel, LayerSel, PLACES, PanelDoc, Slot};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Key, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use toml_edit::DocumentMut;

thread_local! {
    /// Раскладка, в которой редактор показывает символы клавиш: выбранного языка слоя (общий слой — английская).
    static PREVIEW: Cell<isize> = const { Cell::new(0) };
    /// Раскладки (язык и её номер в системе) — для подсказки «что эта клавиша печатает в каждой раскладке».
    static LAYOUTS: std::cell::RefCell<Vec<(String, isize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Мелкий шаг сдвига: стрелки и перетаскивание с Alt.
const FINE_STEP: f32 = 0.05;
#[cfg(windows)]
const TITLE: &str = "Best keyboard — редактор";
const SAVE_DELAY: Duration = Duration::from_millis(350);
const UNDO_MERGE: Duration = Duration::from_millis(800);

pub struct Options {
    pub dir: PathBuf,
    pub panel: Option<String>,
    pub key: Option<usize>,
    pub settings: bool,
}

/// Окно редактора на Windows: отдельный процесс (`--edit`), один на папку настроек.
#[cfg(windows)]
pub fn run(opts: Options) -> Result<(), String> {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
    use windows::core::HSTRING;
    unsafe {
        // Один редактор на папку настроек: второй запуск просто выводит первый на передний план.
        let name = HSTRING::from(format!("Local\\BestKeyboard.Editor.{}", config::dir_key(&opts.dir)));
        let _guard = CreateMutexW(None, false, &name).map_err(|e| e.to_string())?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(None, &HSTRING::from(TITLE)) {
                let _ = ShowWindow(h, SW_RESTORE);
                let _ = SetForegroundWindow(h);
            }
            return Ok(());
        }
        let win = window::load(&opts.dir);
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title(TITLE)
                .with_inner_size(win.size)
                .with_min_inner_size([820.0, 520.0])
                .with_maximized(win.maximized)
                .with_fullscreen(win.fullscreen)
                // Свой значок (иначе у окна значок egui): тот же, что у exe, 128×128 RGBA.
                .with_icon(std::sync::Arc::new(egui::IconData {
                    rgba: include_bytes!("../../assets/icon_128.rgba").to_vec(),
                    width: 128,
                    height: 128,
                })),
            ..Default::default()
        };
        eframe::run_native(
            TITLE,
            options,
            Box::new(move |cc| Ok(Box::new(create(&cc.egui_ctx, opts)))),
        )
        .map_err(|e| e.to_string())
    }
}

/// Шрифт значков из APK: его передаёт `crate::android` до открытия окна.
#[cfg(target_os = "android")]
pub fn android_icon_font() -> &'static std::sync::Mutex<Option<Vec<u8>>> {
    &platform::ICON_FONT
}

/// Текст буфера обмена Android (его передаёт Java, когда окно получает фокус).
#[cfg(target_os = "android")]
pub fn android_clipboard() -> &'static std::sync::Mutex<Option<String>> {
    &platform::CLIPBOARD
}

/// Приложения Android с ярлыком (для «Показывать с программами»): их передаёт Java при запуске.
#[cfg(target_os = "android")]
pub fn android_apps() -> &'static std::sync::Mutex<Vec<(String, String)>> {
    &platform::APPS
}

/// Включена ли клавиатура в Android (её передаёт Java, когда окно показывается).
#[cfg(target_os = "android")]
pub fn android_ime_status() -> &'static std::sync::atomic::AtomicU8 {
    &platform::IME_STATUS
}

/// Как позвать метод окна редактора на Java (ставит `crate::android` при запуске).
#[cfg(target_os = "android")]
pub fn android_call() -> &'static std::sync::OnceLock<platform::JavaCall> {
    &platform::CALL
}

/// Как позвать метод окна на Java со строкой и ответом-строкой (ставит `crate::android` при запуске).
#[cfg(target_os = "android")]
pub fn android_java_call() -> &'static std::sync::OnceLock<platform::JavaStrCall> {
    &platform::JAVA
}

/// Метод окна редактора на Java `имя(String) → String`: сеть и браузер для проверки обновлений.
/// `None` — окна нет (клавиатура, тесты) или Java не ответила.
#[cfg(not(windows))]
pub fn android_java(name: &std::ffi::CStr, arg: &str) -> Option<String> {
    platform::android_java(name, arg)
}

/// Редактор для окна eframe (на Windows — из `run`, на Android — из NativeActivity).
pub fn create(ctx: &egui::Context, opts: Options) -> Editor {
    let glyphs = setup_fonts(ctx);
    square_style(ctx);
    Editor::new(opts, glyphs)
}

/// Шрифты системы: текст, символы и шрифт значков. Возвращает список значков.
fn setup_fonts(ctx: &egui::Context) -> Vec<char> {
    let files = platform::fonts();
    let mut defs = FontDefinitions::default();
    let mut add = |name: &str, bytes: Option<Vec<u8>>, family: FontFamily, first: bool| -> Option<Vec<u8>> {
        let bytes = bytes?;
        defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes.clone())));
        let list = defs.families.entry(family).or_default();
        if first { list.insert(0, name.into()) } else { list.push(name.into()) }
        Some(bytes)
    };
    add("text", files.text, FontFamily::Proportional, true);
    for (n, bytes) in files.symbols.into_iter().enumerate() {
        add(&format!("symbols{n}"), Some(bytes), FontFamily::Proportional, false);
    }
    let icons = add("icons", files.icons, FontFamily::Name("icons".into()), true);
    // Значки нужны и в подписях кнопок на холсте.
    if icons.is_some() {
        defs.families.entry(FontFamily::Proportional).or_default().push("icons".into());
    }
    ctx.set_fonts(defs);
    let mut glyphs = Vec::new();
    if let Some(bytes) = icons
        && let Ok(face) = ttf_parser::Face::parse(&bytes, 0)
    {
        glyphs = (0xE700..=0xF8FFu32).filter_map(char::from_u32).filter(|&c| face.glyph_index(c).is_some()).collect();
    }
    glyphs
}

/// Интерфейс без скруглений: окна, меню, кнопки, поля, ползунки.
fn square_style(ctx: &egui::Context) {
    ctx.all_styles_mut(|s| {
        let v = &mut s.visuals;
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = CornerRadius::ZERO;
        }
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
    });
}

/// Шаги действия без пустых строк и подпись — для сравнения.
fn filled(a: &Act) -> (Vec<&str>, Option<&str>) {
    (a.steps.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect(), a.label.as_deref().filter(|l| !l.is_empty()))
}

fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

fn color32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied((c.r * 255.0) as u8, (c.g * 255.0) as u8, (c.b * 255.0) as u8, (c.a * 255.0) as u8)
}

fn hex(c: Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 { format!("#{r:02X}{g:02X}{b:02X}") } else { format!("#{r:02X}{g:02X}{b:02X}{a:02X}") }
}

// --- Состояние редактора ----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Panels,
    Settings,
    Sets,
}

#[derive(Clone, PartialEq)]
enum IconTarget {
    /// Значок кнопки в слое; при нескольких выделенных — у всех.
    Key(LayerSel),
    /// Значок свайпа в углу.
    Slot(LayerSel, Slot),
}

enum Drag {
    /// Сдвиг считается от точки захвата и округляется до шага сетки: кнопки не «прыгают».
    Move { grab: Vec2, from: Vec<(usize, [f32; 2])> },
    Resize { i: usize },
    /// Рамка выделения по пустому месту; `base` — что было выделено до неё (с Ctrl/Shift).
    Select { start: Pos2, base: Vec<usize> },
}

pub struct Editor {
    dir: PathBuf,
    tab: Tab,
    panel_list: Vec<(String, String)>,
    doc: Option<PanelDoc>,
    /// Выделенные кнопки; последняя — основная (её свойства показываются при одной кнопке).
    selected: Vec<usize>,
    slot: Slot,
    grid: f32,
    drag: Option<Drag>,
    /// Масштаб и сдвиг холста (двумя пальцами, колесом мыши, Ctrl+колесом).
    zoom: f32,
    pan: Vec2,
    // Отмена: тексты файла до изменений.
    undo: Vec<String>,
    redo: Vec<String>,
    last_push: Instant,
    last_panel: Option<EdPanel>,
    last_text: String,
    dirty_at: Option<Instant>,
    status: String,
    error: Option<String>,
    warnings: Vec<String>,
    recording: Option<usize>,
    /// Ждём клавишу для выбранного места действия (после нажатия на него).
    capture: bool,
    /// Шаги действий, которые вписывали в поля: когда из полей уйдут, один знак в шаге станет `typed_step`.
    typed: Vec<TypedStep>,
    icon_picker: bool,
    /// Куда ставить значок, выбранный в окне значков.
    icon_target: IconTarget,
    /// Правка слоя Shift кнопки вместо обычного.
    shift_layer: bool,
    /// Правка слоя своей раскладки (язык "RU") вместо общего.
    layer_lang: Option<String>,
    /// Раскладки системы: язык и её номер (на Windows — HKL).
    layouts: Vec<(String, isize)>,
    /// Загруженные картинки-значки для холста.
    /// Картинки-значки: текстура и перекрашивается ли она в цвет подписи (одноцветный SVG).
    textures: HashMap<String, Option<(egui::TextureHandle, bool)>>,
    icon_filter: String,
    glyphs: Vec<char>,
    apps: Vec<(String, String)>,
    new_app: String,
    confirm_delete: bool,
    /// «+ Новая панель»: окно с её названием (Some — открыто): что набрано и название по умолчанию.
    new_panel: Option<(String, String)>,
    /// Имя файла открытой панели в поле «Файл» (переименование — кнопкой).
    file_name: String,
    settings: SettingsDoc,
    #[cfg_attr(not(windows), allow(dead_code))]
    autostart: Option<bool>,
}

impl Editor {
    fn new(opts: Options, glyphs: Vec<char>) -> Editor {
        let _ = config::ensure_defaults(&opts.dir);
        let mut ed = Editor {
            settings: SettingsDoc::load(&opts.dir),
            dir: opts.dir,
            tab: if opts.settings { Tab::Settings } else { Tab::Panels },
            panel_list: Vec::new(),
            doc: None,
            selected: Vec::new(),
            slot: Slot::Tap,
            grid: 0.25,
            drag: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            undo: Vec::new(),
            redo: Vec::new(),
            last_push: Instant::now(),
            last_panel: None,
            last_text: String::new(),
            dirty_at: None,
            status: String::new(),
            error: None,
            warnings: Vec::new(),
            recording: None,
            capture: false,
            typed: Vec::new(),
            icon_picker: false,
            icon_target: IconTarget::Key(LayerSel::default()),
            shift_layer: false,
            layer_lang: None,
            layouts: platform::layouts(),
            textures: HashMap::new(),
            icon_filter: String::new(),
            glyphs,
            apps: Vec::new(),
            new_app: String::new(),
            confirm_delete: false,
            new_panel: None,
            file_name: String::new(),
            autostart: None,
        };
        LAYOUTS.with_borrow_mut(|l| *l = ed.layouts.clone());
        ed.refresh_list();
        let first = opts.panel.or_else(|| ed.panel_list.first().map(|(id, _)| id.clone()));
        if let Some(id) = first {
            ed.open(&id);
            ed.selected = opts.key.filter(|&k| ed.doc.as_ref().is_some_and(|d| k < d.panel.keys.len())).into_iter().collect();
        }
        ed
    }

    fn panels_dir(&self) -> PathBuf {
        self.dir.join("panels")
    }

    fn refresh_list(&mut self) {
        let mut list: Vec<(String, String)> = std::fs::read_dir(self.panels_dir())
            .map(|rd| {
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("toml")))
                    .filter_map(|p| {
                        let id = p.file_stem()?.to_string_lossy().into_owned();
                        let name = PanelDoc::load(&id, p.clone()).map(|d| d.panel.name).unwrap_or_else(|_| id.clone());
                        Some((id, name))
                    })
                    .collect()
            })
            .unwrap_or_default();
        list.sort_by_key(|(_, name)| name.to_lowercase());
        self.panel_list = list;
    }

    fn open(&mut self, id: &str) {
        self.flush();
        self.file_name = id.to_string();
        let path = self.panels_dir().join(format!("{id}.toml"));
        match PanelDoc::load(id, path) {
            Ok(mut d) => {
                self.last_text = d.render();
                self.last_panel = Some(d.panel.clone());
                self.doc = Some(d);
                self.error = None;
                self.status = String::new();
            }
            Err(e) => {
                self.doc = None;
                self.error = Some(format!("{id}.toml: {e}"));
            }
        }
        self.selected.clear();
        self.slot = Slot::Tap;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
        self.undo.clear();
        self.redo.clear();
        self.recording = None;
        self.capture = false;
        self.typed.clear();
        self.dirty_at = None;
    }

    /// Новая панель с одной кнопкой и названием `name`; сразу видна на экране. Имя файла (id для
    /// `panel:`) — из названия, если такого файла ещё нет, иначе panel-N.
    fn create_panel(&mut self, name: &str) {
        let dir = self.panels_dir();
        let free = |id: &str| {
            !id.is_empty() && !dir.join(format!("{id}.toml")).exists() && !dir.join(format!("{id}.toml.deleted")).exists()
        };
        let from_name = config::panel_id_from(name);
        let id = if free(&from_name) {
            from_name
        } else {
            (1..).map(|n| format!("panel-{n}")).find(|id| free(id)).unwrap_or_default()
        };
        let name = if name.is_empty() { id.clone() } else { name.to_string() };
        let text = format!(
            "name = {}\nunit = 44\nvisible = true\nplace = \"center\"\n\n[[key]]\nat = [0, 0]\ntap = \"enter\"\n",
            import::quote(&name)
        );
        match std::fs::write(self.panels_dir().join(format!("{id}.toml")), text) {
            Ok(()) => {
                self.refresh_list();
                self.open(&id);
                self.status = "Панель создана и показана на экране".into();
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Переименовывает файл открытой панели в то, что набрано в поле «Файл»; ссылки на неё
    /// в других панелях и настройках чинятся.
    fn rename_panel(&mut self) {
        let Some(old) = self.doc.as_ref().map(|d| d.id.clone()) else { return };
        let new = config::panel_id_from(&self.file_name);
        if new == old {
            self.file_name = old;
            return;
        }
        self.flush();
        self.settings.flush();
        match config::rename_panel(&self.dir, &old, &new) {
            Ok(()) => {
                self.refresh_list();
                self.open(&new);
                self.status = format!("Файл переименован: panels/{new}.toml");
            }
            Err(e) => {
                // Сам файл мог уже переименоваться — открыть тот, что есть.
                self.refresh_list();
                if self.panels_dir().join(format!("{new}.toml")).exists() {
                    self.open(&new);
                }
                self.error = Some(e);
            }
        }
    }

    /// Клавиатура для раскладки `lang`: копия этой панели такой, как она работает в этой раскладке,
    /// но без слоёв раскладок. Привязывается к этой панели.
    fn create_lang_panel(&mut self, lang: &str) {
        let dir = self.panels_dir();
        let Some(d) = self.doc.as_mut() else { return };
        let text = d.render();
        let suffix = lang.to_lowercase();
        let new_id = (1..)
            .map(|n| if n == 1 { format!("{} {suffix}", d.id) } else { format!("{} {suffix}-{n}", d.id) })
            .find(|id| !dir.join(format!("{id}.toml")).exists())
            .unwrap_or_default();
        let path = dir.join(format!("{new_id}.toml"));
        let mut copy = match PanelDoc::parse(&new_id, path.clone(), &text) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let name = format!("{} {lang}", d.panel.name);
        copy.panel.name = name.clone();
        copy.panel.lang = Some(lang.to_string());
        copy.panel.lang_panels.clear();
        copy.panel.apps.clear();
        copy.panel.visible = false;
        for k in &mut copy.panel.keys {
            *k = k.flattened_for(lang);
        }
        let out = copy.render();
        if let Err(e) = config::parse_panel(&new_id, &out).map(|_| ()).and_then(|_| std::fs::write(&path, &out).map_err(|e| e.to_string())) {
            self.error = Some(format!("Не создана: {e}"));
            return;
        }
        d.panel.lang_panels.insert(lang.to_string(), new_id);
        self.refresh_list();
        self.status = format!("Создана «{name}» — нажмите «Открыть» и правьте её как обычную панель");
    }

    fn import(&mut self) {
        let Some(path) = platform::open_file_dialog("Импорт раскладки", "Раскладки TabletFriend и Comfort Keys", "*.yaml;*.yml;*.txt") else { return };
        match import::from_file(&path) {
            Ok(imp) => {
                let id = (1..)
                    .map(|n| if n == 1 { imp.id.clone() } else { format!("{}-{n}", imp.id) })
                    .find(|id| !self.panels_dir().join(format!("{id}.toml")).exists())
                    .unwrap_or_default();
                let text = imp.text.replace("\nplace =", "\nvisible = true\nplace =");
                if let Err(e) = config::parse_panel(&id, &text) {
                    self.error = Some(format!("Импорт не удался: {e}"));
                    return;
                }
                match std::fs::write(self.panels_dir().join(format!("{id}.toml")), text) {
                    Ok(()) => {
                        self.refresh_list();
                        self.open(&id);
                        self.warnings = imp.warnings;
                        self.status = format!("Импортировано из {}", path.display());
                    }
                    Err(e) => self.error = Some(e.to_string()),
                }
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Удаление — переименование в `.toml.deleted`: файл можно вернуть, программа его не читает.
    fn delete_panel(&mut self) {
        let Some(d) = self.doc.take() else { return };
        let to = d.path.with_extension("toml.deleted");
        match std::fs::rename(&d.path, &to) {
            Ok(()) => {
                self.status = format!("Панель удалена (файл сохранён как {})", to.display());
                self.dirty_at = None;
                self.refresh_list();
                if let Some(id) = self.panel_list.first().map(|(id, _)| id.clone()) {
                    self.open(&id);
                }
            }
            Err(e) => {
                self.error = Some(e.to_string());
                self.doc = Some(d);
            }
        }
    }

    /// Отслеживает изменения модели: снимок для отмены и отложенное сохранение.
    fn track(&mut self) {
        let Some(d) = self.doc.as_mut() else { return };
        if self.last_panel.as_ref() == Some(&d.panel) {
            return;
        }
        if self.last_push.elapsed() > UNDO_MERGE {
            self.undo.push(self.last_text.clone());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.last_push = Instant::now();
        }
        self.redo.clear();
        self.last_text = d.render();
        self.last_panel = Some(d.panel.clone());
        self.dirty_at = Some(Instant::now());
    }

    fn restore(&mut self, text: String) {
        let Some(d) = self.doc.as_ref() else { return };
        let (id, path) = (d.id.clone(), d.path.clone());
        if let Ok(mut nd) = PanelDoc::parse(&id, path, &text) {
            self.last_text = nd.render();
            self.last_panel = Some(nd.panel.clone());
            self.selected.retain(|&i| i < nd.panel.keys.len());
            self.doc = Some(nd);
            self.dirty_at = Some(Instant::now());
            self.last_push = Instant::now() - UNDO_MERGE * 2;
        }
    }

    fn undo(&mut self) {
        if let Some(t) = self.undo.pop() {
            self.redo.push(self.last_text.clone());
            self.restore(t);
        }
    }

    fn redo(&mut self) {
        if let Some(t) = self.redo.pop() {
            self.undo.push(self.last_text.clone());
            self.restore(t);
        }
    }

    /// Записывает файл, если он проверку прошёл. Иначе файл на диске остаётся прежним.
    fn flush(&mut self) {
        if self.dirty_at.take().is_none() {
            return;
        }
        let Some(d) = self.doc.as_ref() else { return };
        match config::parse_panel(&d.id, &self.last_text) {
            Ok(_) => match std::fs::write(&d.path, &self.last_text) {
                Ok(()) => {
                    self.error = None;
                    self.status = "Сохранено — панель на экране обновлена".into();
                }
                Err(e) => self.error = Some(format!("Не сохранилось: {e}")),
            },
            Err(e) => self.error = Some(format!("Не сохранено, исправьте: {e}")),
        }
        if let Some((_, name)) = self.panel_list.iter_mut().find(|(id, _)| *id == d.id) {
            name.clone_from(&d.panel.name);
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.flush();
        self.settings.flush();
    }
}

impl Editor {
    /// Открыть панель на вкладке «Панели» (Android: «Изменить эту панель…» при уже открытом редакторе).
    pub fn open_panel(&mut self, id: &str) {
        self.tab = Tab::Panels;
        self.open(id);
    }

    /// Вкладка «Настройки» (Android: «Настройки…» из меню клавиатуры при уже открытом редакторе).
    pub fn open_settings(&mut self) {
        self.tab = Tab::Settings;
    }

    /// Из поля шага ушли: если в нём один знак — пусть кнопка и показывает, и печатает именно его.
    fn finish_typed(&mut self) {
        for t in std::mem::take(&mut self.typed) {
            let Some(k) = self.doc.as_mut().and_then(|d| d.panel.keys.get_mut(t.key)) else { continue };
            if let Some(step) = k.layer_slot_mut(&t.sel, t.slot).steps.get_mut(t.step)
                && let Some(new) = single_char_step(step, t.lang.as_deref())
                && new != *step
            {
                *step = new;
            }
            k.prune_layers();
        }
    }

    /// Редактор ждёт клавишу для места действия: на Android для неё нужна клавиатура на экране.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn capturing(&self) -> bool {
        self.capture
    }

    /// Кнопка «Назад» (Android): закрыть то, что открыто поверх, — меню, вопрос, окно значков,
    /// запись сочетания. `false` — закрывать нечего, пора выйти из редактора.
    pub fn back(&mut self, ctx: &egui::Context) -> bool {
        if egui::Popup::is_any_open(ctx) {
            egui::Popup::close_all(ctx);
        } else if self.confirm_delete {
            self.confirm_delete = false;
        } else if self.new_panel.is_some() {
            self.new_panel = None;
        } else if self.settings.confirm_reset {
            self.settings.confirm_reset = false;
        } else if self.icon_picker {
            self.icon_picker = false;
        } else if self.recording.is_some() {
            self.recording = None;
        } else if self.capture {
            self.capture = false;
        } else {
            // Выход: правки последних долей секунды ещё не записаны — записать сейчас.
            if self.dirty_at.is_some() {
                self.flush();
            }
            if self.settings.dirty_at.is_some() {
                self.settings.flush();
            }
            return false;
        }
        ctx.request_repaint();
        true
    }
}

impl eframe::App for Editor {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        window::track(&ctx, &self.dir);
        PREVIEW.set(self.preview_layout());
        // Ожидание клавиши для места действия кончается любым касанием или щелчком (кроме самого места
        // действия: оно включает ожидание снова), сменой вкладки и снятием выделения.
        if self.capture && (self.tab != Tab::Panels || self.selected.is_empty() || ctx.input(|i| i.pointer.any_pressed())) {
            self.capture = false;
        }
        // Пока ждём клавишу, Tab не переводит фокус (иначе он уйдёт в поле, и клавиша туда же).
        if self.capture {
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        }
        if !self.typed.is_empty() && !ctx.text_edit_focused() {
            self.finish_typed();
        }
        self.shortcuts(&ctx);
        self.settings.updates.tick(&ctx, &self.dir, self.settings.values.check_updates);

        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Panels, RichText::new("Панели").size(16.0));
                ui.selectable_value(&mut self.tab, Tab::Settings, RichText::new("Настройки").size(16.0));
                ui.selectable_value(&mut self.tab, Tab::Sets, RichText::new("Наборы и автозапуск").size(16.0));
                if let Some(v) = &self.settings.updates.notice
                    && self.tab != Tab::Settings
                    && ui
                        .button(RichText::new(format!("Доступна версия {v}")).color(Color32::from_rgb(110, 200, 120)))
                        .on_hover_text("«Настройки» → «Обновления»")
                        .clicked()
                {
                    self.tab = Tab::Settings;
                    self.settings.updates.reveal = true;
                }
                ui.separator();
                if let Some(e) = &self.error {
                    ui.colored_label(Color32::from_rgb(255, 120, 100), e);
                } else if let Some(e) = &self.settings.error {
                    ui.colored_label(Color32::from_rgb(255, 120, 100), e);
                } else {
                    ui.weak(&self.status);
                }
            });
        });

        match self.tab {
            Tab::Panels => self.panels_tab(ui),
            Tab::Settings => self.settings.ui(ui, &self.panel_list, &self.dir),
            Tab::Sets => self.sets_tab(ui),
        }
        if self.icon_picker {
            self.icon_window(&ctx);
        }

        self.track();
        self.settings.track();
        if self.dirty_at.is_some_and(|t| t.elapsed() >= SAVE_DELAY) {
            self.flush();
        }
        if self.settings.dirty_at.is_some_and(|t| t.elapsed() >= SAVE_DELAY) {
            self.settings.flush();
        }
        if self.dirty_at.is_some() || self.settings.dirty_at.is_some() {
            ctx.request_repaint_after(SAVE_DELAY);
        }
    }
}

// --- Вкладка «Панели» --------------------------------------------------------------------------

impl Editor {
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.tab != Tab::Panels || self.recording.is_some() || self.capture {
            return;
        }
        let typing = ctx.text_edit_focused();
        let (undo, redo, del, dup, all, arrows, coarse) = ctx.input(|i| {
            let cmd = i.modifiers.command;
            // В русской раскладке «логическая» клавиша — «я», поэтому смотрим и на физическую.
            let key_pressed = |k: Key| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key, physical_key, pressed: true, .. } if *key == k || *physical_key == Some(k))
                })
            };
            let arrows = [
                (Key::ArrowLeft, -1.0, 0.0),
                (Key::ArrowRight, 1.0, 0.0),
                (Key::ArrowUp, 0.0, -1.0),
                (Key::ArrowDown, 0.0, 1.0),
            ]
            .iter()
            .filter(|(k, _, _)| key_pressed(*k))
            .map(|(_, x, y)| (*x, *y))
            .fold((0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
            (
                cmd && key_pressed(Key::Z) && !i.modifiers.shift,
                cmd && (key_pressed(Key::Y) || (key_pressed(Key::Z) && i.modifiers.shift)),
                key_pressed(Key::Delete),
                cmd && key_pressed(Key::D),
                cmd && key_pressed(Key::A),
                arrows,
                i.modifiers.shift,
            )
        });
        if typing {
            return;
        }
        // Ctrl+C / X / V на холсте — кнопки целиком, в том числе между панелями.
        let clip = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Copy => Some((false, None)),
                egui::Event::Cut => Some((true, None)),
                egui::Event::Paste(t) => Some((false, Some(t.clone()))),
                _ => None,
            })
        });
        match clip {
            Some((cut, None)) if !self.selected.is_empty() => {
                self.copy_selected(ctx);
                if cut {
                    self.delete_selected();
                }
            }
            Some((_, Some(text))) => self.paste_keys(&text),
            _ => {}
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if all && let Some(d) = self.doc.as_ref() {
            self.selected = (0..d.panel.keys.len()).collect();
        }
        if del {
            self.delete_selected();
        } else if dup {
            self.duplicate_selected();
        } else if arrows != (0.0, 0.0)
            && let Some(d) = self.doc.as_mut()
        {
            // Группа сдвигается целиком и не заходит за левый и верхний край.
            let keys: Vec<&EdKey> = self.selected.iter().filter_map(|&i| d.panel.keys.get(i)).collect();
            let min_x = keys.iter().map(|k| k.at[0]).fold(f32::MAX, f32::min);
            let min_y = keys.iter().map(|k| k.at[1]).fold(f32::MAX, f32::min);
            // Стрелки — мелкий шаг, Shift+стрелки — шаг сетки.
            let step = if coarse { self.grid } else { FINE_STEP };
            let dx = (arrows.0 * step).max(-min_x);
            let dy = (arrows.1 * step).max(-min_y);
            for &i in &self.selected {
                if let Some(k) = d.panel.keys.get_mut(i) {
                    k.at = [k.at[0] + dx, k.at[1] + dy];
                }
            }
        }
    }

    /// Выделенные кнопки — в буфер обмена (текстом TOML, его можно вставить и в файл панели).
    fn copy_selected(&mut self, ctx: &egui::Context) {
        let Some(d) = self.doc.as_mut() else { return };
        let text = d.copy_keys(&self.selected);
        ctx.copy_text(text);
        self.status = format!("Скопировано кнопок: {} — Ctrl+V вставит в любую панель", self.selected.len());
    }

    fn paste_keys(&mut self, text: &str) {
        let Some(d) = self.doc.as_mut() else { return };
        match d.paste_keys(text) {
            Ok(added) => {
                self.status = format!("Вставлено кнопок: {}", added.len());
                self.selected = added;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn delete_selected(&mut self) {
        let Some(d) = self.doc.as_mut() else { return };
        let mut sel = std::mem::take(&mut self.selected);
        sel.sort_unstable();
        sel.dedup();
        let len = d.panel.keys.len();
        for i in sel.into_iter().rev().filter(|&i| i < len) {
            d.remove_key(i);
            self.typed.clear();
        }
    }

    fn duplicate_selected(&mut self) {
        let Some(d) = self.doc.as_mut() else { return };
        let sel: Vec<usize> = self.selected.iter().copied().filter(|&i| i < d.panel.keys.len()).collect();
        self.selected = sel.into_iter().map(|i| d.duplicate_key(i)).collect();
    }

    /// Новая кнопка (`proto` — её размер и вид) в первом свободном месте — слева направо, сверху вниз.
    fn add_key_free(&mut self, proto: EdKey) {
        let Some(d) = self.doc.as_mut() else { return };
        let [w, h] = proto.size;
        let busy = |x: f32, y: f32| {
            d.panel.keys.iter().any(|k| x < k.at[0] + k.size[0] - 0.01 && x + w - 0.01 > k.at[0] && y < k.at[1] + k.size[1] - 0.01 && y + h - 0.01 > k.at[1])
        };
        let width = d.panel.keys.iter().map(|k| k.at[0] + k.size[0]).fold(4.0f32, f32::max).ceil();
        let last_x = (width - w).max(0.0) as i32;
        let spot = (0..200).flat_map(|y| (0..=last_x).map(move |x| (x as f32, y as f32))).find(|&(x, y)| !busy(x, y)).unwrap_or((0.0, 0.0));
        let i = d.add_key(EdKey { at: [spot.0, spot.1], ..proto });
        self.selected = vec![i];
        self.slot = Slot::Tap;
    }

    fn panels_tab(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("panel_bar").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let current = self.doc.as_ref().map(|d| d.panel.name.clone()).unwrap_or_else(|| "—".into());
                let mut pick = None;
                egui::ComboBox::from_id_salt("panel").width(220.0).selected_text(current).show_ui(ui, |ui| {
                    for (id, name) in &self.panel_list {
                        let on = self.doc.as_ref().is_some_and(|d| &d.id == id);
                        if ui.selectable_label(on, format!("{name}  ({id})")).clicked() {
                            pick = Some(id.clone());
                        }
                    }
                });
                if let Some(id) = pick {
                    self.open(&id);
                }
                if ui.button("Вставить кнопки").on_hover_text("Ctrl+V: кнопки, скопированные в этой или другой панели").clicked() {
                    match platform::clipboard_text() {
                        Some(text) => self.paste_keys(&text),
                        None => self.error = Some("В буфере обмена нет текста".into()),
                    }
                }
                if ui.button("+ Кнопка").on_hover_text("Добавить кнопку на свободное место (или двойной щелчок по пустому месту холста)").clicked() {
                    self.add_key_free(EdKey::default());
                }
                if ui.button("+ Тачпад").on_hover_text("Поле, которое водит курсор мыши. Размер — уголком на холсте, как у кнопки").clicked() {
                    self.add_key_free(EdKey { size: [4.0, 3.0], touchpad: Some(1.0), ..EdKey::default() });
                }
                if ui.button("+ Новая панель").clicked() {
                    let n = (1..).find(|n| !self.panel_list.iter().any(|(_, name)| *name == format!("Новая панель {n}"))).unwrap_or(1);
                    self.new_panel = Some((String::new(), format!("Новая панель {n}")));
                }
                if ui.button("Импорт…").on_hover_text("Раскладка TabletFriend (.yaml) или клавиатура Comfort Keys (.txt)").clicked() {
                    self.import();
                }
                if self.doc.is_some() && ui.button("Удалить панель").clicked() {
                    self.confirm_delete = true;
                }
                ui.separator();
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("↶ Отменить")).on_hover_text("Ctrl+Z").clicked() {
                    self.undo();
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("↷ Вернуть")).on_hover_text("Ctrl+Y").clicked() {
                    self.redo();
                }
                ui.separator();
                let zoom_text = format!("Масштаб {:.0}%", self.zoom * 100.0);
                if ui.button(zoom_text).on_hover_text("Сбросить масштаб и сдвиг холста. Двумя пальцами или колесом — сдвиг, щипок или Ctrl+колесо — масштаб").clicked() {
                    self.zoom = 1.0;
                    self.pan = Vec2::ZERO;
                }
                ui.label("Шаг сетки:");
                egui::ComboBox::from_id_salt("grid").width(70.0).selected_text(format!("{}", self.grid)).show_ui(ui, |ui| {
                    for g in [1.0, 0.5, 0.25, 0.05] {
                        ui.selectable_value(&mut self.grid, g, format!("{g}"));
                    }
                });
            });
            if !self.warnings.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(Color32::from_rgb(240, 200, 90), format!("При импорте пропущено: {}", self.warnings.join("; ")));
                    if ui.small_button("✕").clicked() {
                        self.warnings.clear();
                    }
                });
            }
        });

        if let Some((name, default)) = self.new_panel.as_mut() {
            let mut create = false;
            let mut close = false;
            let modal = egui::Modal::new(egui::Id::unique("new_panel")).show(ui.ctx(), |ui| {
                ui.heading("Новая панель");
                ui.label("Название — его видно в меню и в списке панелей. Поменять можно и потом, в свойствах панели.");
                let edit = ui.add(egui::TextEdit::singleline(name).hint_text(default.as_str()).desired_width(320.0));
                if ui.memory(|m| m.focused().is_none()) && !edit.lost_focus() {
                    edit.request_focus();
                }
                if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    create = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Создать").clicked() {
                        create = true;
                    }
                    if ui.button("Отмена").clicked() {
                        close = true;
                    }
                });
            });
            if create {
                let (name, default) = self.new_panel.take().unwrap_or_default();
                let name = name.trim();
                self.create_panel(if name.is_empty() { &default } else { name });
            } else if close || modal.should_close() {
                self.new_panel = None;
            }
        }

        if self.confirm_delete {
            let name = self.doc.as_ref().map(|d| d.panel.name.clone()).unwrap_or_default();
            let modal = egui::Modal::new(egui::Id::unique("confirm_delete")).show(ui.ctx(), |ui| {
                ui.heading("Удалить панель?");
                ui.label(format!("«{name}» исчезнет с экрана. Файл останется в папке panels с расширением .deleted."));
                ui.horizontal(|ui| {
                    if ui.button("Удалить").clicked() {
                        self.delete_panel();
                        self.confirm_delete = false;
                    }
                    if ui.button("Отмена").clicked() {
                        self.confirm_delete = false;
                    }
                });
            });
            if modal.should_close() {
                self.confirm_delete = false;
            }
        }

        if self.doc.is_none() {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.label("Панель не выбрана. Создайте новую или импортируйте раскладку.");
            });
            return;
        }

        // Узкое окно (телефон): свойства — под холстом, а не колонкой справа.
        let narrow = ui.available_width() < 700.0;
        if narrow {
            let h = ui.available_height();
            egui::Panel::bottom("props_narrow").resizable(true).default_size(h * 0.55).min_size(h * 0.2).show(ui, |ui| self.props_panel(ui));
        } else {
            egui::Panel::right("props").default_size(400.0).min_size(330.0).show(ui, |ui| self.props_panel(ui));
        }

        egui::CentralPanel::default().show(ui, |ui| {
            if narrow {
                ui.weak("Тащите кнопку — переставить, уголок — размер, двойное касание по пустому месту — новая кнопка.");
            } else {
                ui.weak("Тащите кнопку — переставить, уголок — размер. Новая кнопка — «+ Кнопка» или двойной щелчок по пустому месту. Несколько кнопок — Ctrl/Shift+щелчок или рамка по пустому месту, Ctrl+A — все. Del — удалить, Ctrl+D — копия. Сдвиг: стрелки — на 0,05, Shift+стрелки — на шаг сетки, перетаскивание с Alt — без сетки.");
            }
            self.canvas(ui);
        });
    }

    /// Свойства: панели (ничего не выбрано), кнопки или нескольких кнопок.
    fn props_panel(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| match self.selected.len() {
            0 => self.panel_props(ui),
            1 => self.key_props(ui),
            _ => self.multi_props(ui),
        });
    }

    /// Слой, который сейчас правится и показывается на холсте.
    fn layer_sel(&self) -> LayerSel {
        LayerSel { lang: self.layer_lang.clone(), shift: self.shift_layer }
    }

    /// Раскладка для символов клавиш: выбранного языка, для общего слоя — английская (или первая).
    fn preview_layout(&self) -> isize {
        // Клавиатура для раскладки показывает символы своего языка.
        let own = self.doc.as_ref().and_then(|d| d.panel.lang.as_deref());
        let want = self.layer_lang.as_deref().or(own).unwrap_or("EN");
        self.layouts.iter().find(|(l, _)| l == want).or(self.layouts.first()).map(|(_, h)| *h).unwrap_or(0)
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let theme = self.settings.values.theme.clone();
        let sel = self.layer_sel();
        let grid = self.grid;
        let Some(d) = self.doc.as_mut() else { return };
        // Копия для рисования и попадания: сами кнопки меняются ниже, по ходу перетаскивания.
        let keys = &d.panel.keys.clone();
        let cols = keys.iter().map(|k| k.at[0] + k.size[0]).fold(4.0f32, f32::max) + 1.0;
        let rows = keys.iter().map(|k| k.at[1] + k.size[1]).fold(2.0f32, f32::max) + 1.0;
        let avail = ui.available_size();
        let fit = (avail.x / cols).min(avail.y / rows).clamp(14.0, 90.0);
        let (rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());

        // Двумя пальцами: сдвиг и масштаб; колесо — прокрутка, Ctrl+колесо — масштаб.
        let (pinch, scroll, zoom_delta) = ui.input(|i| (i.multi_touch(), i.smooth_scroll_delta(), i.zoom_delta()));
        if resp.hovered() || pinch.is_some() {
            let (dz, dpan) = match pinch {
                Some(m) => (m.zoom_delta, m.translation_delta),
                None => (zoom_delta, if zoom_delta == 1.0 { scroll } else { Vec2::ZERO }),
            };
            let new_zoom = (self.zoom * dz).clamp(0.3, 6.0);
            if new_zoom != self.zoom {
                // Точка под пальцами или курсором остаётся на месте.
                let anchor = pinch.map(|m| m.center_pos).or(resp.hover_pos()).unwrap_or(rect.center());
                let origin = rect.min + Vec2::splat(8.0) + self.pan;
                let k = new_zoom / self.zoom;
                self.pan += (anchor - origin) * (1.0 - k);
                self.zoom = new_zoom;
            }
            self.pan += dpan;
        }
        if pinch.is_some() {
            // Пока на холсте два пальца, кнопки не двигаются и рамка не тянется.
            self.drag = None;
        }
        let cell = fit * self.zoom;
        let origin = rect.min + Vec2::splat(8.0) + self.pan;
        let painter = ui.painter_at(rect);
        let to_screen = |x: f32, y: f32| origin + Vec2::new(x * cell, y * cell);
        let key_rect = |k: &EdKey| Rect::from_min_max(to_screen(k.at[0], k.at[1]), to_screen(k.at[0] + k.size[0], k.at[1] + k.size[1])).shrink(1.5);
        let handle = |r: Rect| Rect::from_center_size(r.right_bottom(), Vec2::splat(12.0));

        // Сетка и фон панели.
        let used = Rect::from_min_max(origin, to_screen(cols - 1.0, rows - 1.0));
        painter.rect_filled(used.expand(4.0), CornerRadius::ZERO, color32(theme.background));
        let dot = Color32::from_white_alpha(30);
        let mut gy = 0.0;
        while gy <= rows {
            let mut gx = 0.0;
            while gx <= cols {
                painter.circle_filled(to_screen(gx, gy), 1.0, dot);
                gx += grid.max(0.25);
            }
            gy += grid.max(0.25);
        }

        for (i, k) in keys.iter().enumerate() {
            let r = key_rect(k);
            let fill = if k.accent { theme.key_accent } else { theme.key };
            let radius = (theme.radius * cell).clamp(0.0, 255.0) as u8;
            if k.round {
                painter.circle_filled(r.center(), r.width().min(r.height()) / 2.0, color32(fill));
            } else {
                painter.rect_filled(r, CornerRadius::same(radius), color32(fill));
            }
            let text = color32(theme.text);
            // Холст показывает кнопку так, как она будет выглядеть в выбранном слое (Shift, раскладка).
            let (label, icon, tap) = k.face(&sel);
            let (label, icon) = (label.cloned(), icon.cloned());
            let main = label.clone().unwrap_or_else(|| tap.map(|(a, from)| act_text(a, held_shift(&sel, &from))).unwrap_or_default());
            if k.touchpad.is_some() && main.is_empty() && icon.is_none() {
                // На экране тачпад пустой; здесь подписан, чтобы его было видно.
                painter.text(r.center(), Align2::CENTER_CENTER, "тачпад", FontId::proportional(cell * 0.3), color32(theme.hint));
            }
            if let Some(icon) = icon.as_deref() {
                let side = r.width().min(r.height());
                let size = k.icon_size.map(|s| s * side).unwrap_or(cell * 0.42);
                let off = k.icon_offset.unwrap_or_default();
                let center = r.center() + Vec2::new(off[0] * r.width(), off[1] * r.height());
                draw_icon_egui(&painter, &mut self.textures, ui.ctx(), &self.dir, icon, center, size, text);
                if label.is_some() {
                    painter.text(r.center_bottom() - Vec2::new(0.0, 3.0), Align2::CENTER_BOTTOM, &main, FontId::proportional(cell * 0.2), text);
                }
            } else {
                painter.text(r.center(), Align2::CENTER_CENTER, &main, FontId::proportional((cell * 0.34).min(r.height() * 0.5)), text);
            }
            let hint = color32(theme.hint);
            for slot in [Slot::N, Slot::NE, Slot::E, Slot::SE, Slot::S, Slot::SW, Slot::W, Slot::NW] {
                if k.touchpad.is_some() {
                    break;
                }
                let Some((a, from)) = k.effective(&sel, slot) else { continue };
                let (anchor, pos) = slot_anchor(slot, r.shrink(3.0));
                if let Some(icon) = a.icon.as_deref() {
                    let size = cell * 0.24;
                    let center = pos + Vec2::new(-anchor.x().to_sign() * size / 2.0, -anchor.y().to_sign() * size / 2.0);
                    draw_icon_egui(&painter, &mut self.textures, ui.ctx(), &self.dir, icon, center, size, hint);
                    continue;
                }
                painter.text(pos, anchor, act_text(a, held_shift(&sel, &from)), FontId::proportional(cell * 0.2), hint);
            }
            if self.selected.contains(&i) {
                let gold = Color32::from_rgb(255, 200, 60);
                painter.rect_stroke(r.expand(2.0), CornerRadius::ZERO, Stroke::new(2.0, gold), StrokeKind::Outside);
                if self.selected.len() == 1 {
                    painter.rect_filled(handle(r), CornerRadius::ZERO, gold);
                }
            }
        }

        let cell_of = |p: Pos2| (p - origin) / cell;
        // С зажатым Alt кнопки двигаются мелким шагом, без прилипания к сетке.
        let step = if ui.input(|i| i.modifiers.alt) { FINE_STEP } else { grid };
        let snap = |v: f32| (v / step).round() * step;
        let hit = |p: Pos2| keys.iter().enumerate().rev().find(|(_, k)| key_rect(k).contains(p)).map(|(i, _)| i);
        // Ctrl или Shift — добавить к выделению или убрать из него.
        let add = ui.input(|i| i.modifiers.ctrl || i.modifiers.shift);

        if resp.drag_started()
            && pinch.is_none()
            && let Some(p) = resp.interact_pointer_pos()
        {
            let single = match self.selected.as_slice() {
                [i] if *i < keys.len() => Some(*i),
                _ => None,
            };
            self.drag = match (single, hit(p)) {
                (Some(i), _) if handle(key_rect(&keys[i])).contains(p) => Some(Drag::Resize { i }),
                (_, Some(i)) => {
                    if !self.selected.contains(&i) {
                        if !add {
                            self.selected.clear();
                        }
                        self.selected.push(i);
                    }
                    let from = self.selected.iter().filter(|&&j| j < keys.len()).map(|&j| (j, keys[j].at)).collect();
                    Some(Drag::Move { grab: cell_of(p), from })
                }
                (_, None) => Some(Drag::Select { start: p, base: if add { self.selected.clone() } else { Vec::new() } }),
            };
        }
        if resp.dragged()
            && let (Some(p), Some(drag)) = (resp.interact_pointer_pos(), &self.drag)
        {
            let c = cell_of(p);
            match drag {
                Drag::Move { grab, from } => {
                    let min_x = from.iter().map(|(_, at)| at[0]).fold(f32::MAX, f32::min);
                    let min_y = from.iter().map(|(_, at)| at[1]).fold(f32::MAX, f32::min);
                    let dx = snap(c.x - grab.x).max(-min_x);
                    let dy = snap(c.y - grab.y).max(-min_y);
                    for &(i, at) in from {
                        d.panel.keys[i].at = [at[0] + dx, at[1] + dy];
                    }
                }
                Drag::Resize { i } => {
                    let k = &mut d.panel.keys[*i];
                    k.size = [snap(c.x - k.at[0]).max(grid.max(0.25)), snap(c.y - k.at[1]).max(grid.max(0.25))];
                }
                Drag::Select { start, base } => {
                    let band = Rect::from_two_pos(*start, p);
                    let mut sel = base.clone();
                    sel.extend((0..keys.len()).filter(|i| !base.contains(i) && key_rect(&keys[*i]).intersects(band)));
                    self.selected = sel;
                    painter.rect_filled(band, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(255, 200, 60, 30));
                    painter.rect_stroke(band, CornerRadius::ZERO, Stroke::new(1.0, Color32::from_rgb(255, 200, 60)), StrokeKind::Inside);
                }
            }
        }
        if resp.drag_stopped() {
            self.drag = None;
        }
        if resp.double_clicked()
            && let Some(p) = resp.interact_pointer_pos()
            && hit(p).is_none()
        {
            let c = cell_of(p);
            let key = EdKey { at: [(c.x - 0.5).max(0.0).floor(), (c.y - 0.5).max(0.0).floor()], ..EdKey::default() };
            self.selected = vec![d.add_key(key)];
            self.slot = Slot::Tap;
        } else if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            match (hit(p), add) {
                (Some(i), true) => {
                    if let Some(n) = self.selected.iter().position(|&j| j == i) {
                        self.selected.remove(n);
                    } else {
                        self.selected.push(i);
                    }
                }
                (Some(i), false) => self.selected = vec![i],
                (None, true) => {}
                (None, false) => self.selected.clear(),
            }
            ui.memory_mut(|m| m.stop_text_input());
        }
    }

    fn panel_props(&mut self, ui: &mut egui::Ui) {
        let layouts: Vec<String> = self.layouts.iter().map(|(l, _)| l.clone()).collect();
        let list = self.panel_list.clone();
        let mut create_for: Option<String> = None;
        let mut open_id: Option<String> = None;
        let mut rename = false;
        let Some(d) = self.doc.as_mut() else { return };
        let this_id = d.id.clone();
        let p = &mut d.panel;
        ui.heading("Панель");
        ui.weak("Выберите кнопку на холсте, чтобы настроить её.");
        ui.add_space(6.0);
        egui::Grid::new("panel_grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Название");
            ui.text_edit_singleline(&mut p.name);
            ui.end_row();
            ui.label("Файл").on_hover_text(
                "Имя файла в папке panels — его пишут в действиях panel:, show:, switch:. При переименовании ссылки на панель в других панелях и настройках исправляются.",
            );
            ui.horizontal(|ui| {
                let edit = ui.add(egui::TextEdit::singleline(&mut self.file_name).desired_width(140.0));
                ui.label(".toml");
                let changed = config::panel_id_from(&self.file_name) != this_id;
                let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if changed && (ui.button("Переименовать").clicked() || enter) {
                    rename = true;
                }
            });
            ui.end_row();
            ui.label("Размер клетки");
            ui.add(egui::DragValue::new(&mut p.unit).range(12.0..=200.0).speed(0.5).suffix(" т."));
            ui.end_row();
            ui.label("Зазор между кнопками");
            ui.add(egui::DragValue::new(&mut p.gap).range(0.0..=30.0).speed(0.2));
            ui.end_row();
            ui.label("Поля");
            ui.add(egui::DragValue::new(&mut p.padding).range(0.0..=40.0).speed(0.2));
            ui.end_row();
            ui.label("Непрозрачность");
            ui.add(egui::Slider::new(&mut p.opacity, 0.1..=1.0));
            ui.end_row();
            ui.label("Место при первом показе");
            let current = PLACES.iter().find(|(k, _)| *k == p.place).map(|(_, v)| *v).unwrap_or("по центру");
            egui::ComboBox::from_id_salt("place").selected_text(current).show_ui(ui, |ui| {
                for (k, v) in PLACES {
                    ui.selectable_value(&mut p.place, k.to_string(), v);
                }
            });
            ui.end_row();
        });
        ui.checkbox(&mut p.background, "Фон под кнопками");
        ui.checkbox(&mut p.pinned, "Закреплена: не прятать кнопкой «показать/спрятать панели»");
        ui.checkbox(&mut p.visible, "Показывать при первом запуске");
        let mut own = p.swipe_distance.is_some();
        ui.horizontal(|ui| {
            ui.checkbox(&mut own, "Своя чувствительность свайпа");
            if own {
                let v = p.swipe_distance.get_or_insert(0.4);
                ui.add(egui::Slider::new(v, 0.1..=1.5).text("клетки"));
            }
        });
        if !own {
            p.swipe_distance = None;
        }

        ui.add_space(10.0);
        ui.heading("Клавиатуры для раскладок");
        if let Some(l) = &p.lang {
            ui.weak(format!(
                "Это клавиатура для раскладки {l}: показывается вместо основной, пока включён {l}. Символы на холсте — как в {l}."
            ));
        } else {
            ui.weak("Включили язык — на месте этой панели появляется его клавиатура: свои кнопки, сколько нужно, ничего из других раскладок. «Эта же» — эта панель во всех раскладках.");
        }
        for l in layouts.iter().filter(|_| p.lang.is_none()) {
            ui.horizontal(|ui| {
                ui.label(format!("{l}:"));
                let cur = p.lang_panels.get(l).cloned();
                let shown = match &cur {
                    Some(id) => list.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()).unwrap_or_else(|| id.clone()),
                    None => "эта же панель".to_string(),
                };
                egui::ComboBox::from_id_salt(("lang_panel", l.as_str())).width(200.0).selected_text(shown).show_ui(ui, |ui| {
                    if ui.selectable_label(cur.is_none(), "эта же панель").clicked() {
                        p.lang_panels.remove(l);
                    }
                    for (id, name) in list.iter().filter(|(id, _)| *id != this_id) {
                        if ui.selectable_label(cur.as_ref() == Some(id), name).clicked() {
                            p.lang_panels.insert(l.clone(), id.clone());
                        }
                    }
                });
                match cur {
                    None => {
                        let hover = format!("Копия этой панели такой, как она работает в {l}, но без слоёв раскладок — правьте её как обычную панель");
                        if ui.button(format!("Создать для {l}")).on_hover_text(hover).clicked() {
                            create_for = Some(l.clone());
                        }
                    }
                    Some(id) => {
                        if ui.button("Открыть").clicked() {
                            open_id = Some(id);
                        }
                    }
                }
            });
        }
        if rename {
            self.rename_panel();
            return;
        }
        if let Some(l) = create_for {
            self.create_lang_panel(&l);
        }
        if let Some(id) = open_id {
            self.open(&id);
            return;
        }
        let Some(d) = self.doc.as_mut() else { return };
        let p = &mut d.panel;

        ui.add_space(10.0);
        ui.heading("Показывать с программами");
        ui.weak("Панель сама появится, когда активна одна из программ, и спрячется, когда вы перейдёте в другую. Можно писать с *: *photoshop*. Windows — имя exe, Android — пакет приложения (нужна стрелка тачпада); в одном списке можно держать оба.");
        let mut remove = None;
        for (i, app) in p.apps.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(app);
                if ui.small_button("✕").clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            p.apps.remove(i);
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_app).hint_text(platform::APP_HINT).desired_width(150.0));
            if ui.button("Добавить").clicked() && !self.new_app.trim().is_empty() {
                p.apps.push(self.new_app.trim().to_lowercase());
                self.new_app.clear();
            }
            let resp = egui::ComboBox::from_id_salt("running").selected_text(platform::APPS_LABEL).show_ui(ui, |ui| {
                for (shown, value) in &self.apps {
                    if ui.selectable_label(false, shown).clicked() && !p.apps.contains(value) {
                        p.apps.push(value.clone());
                    }
                }
            });
            if resp.response.clicked() {
                self.apps = platform::running_apps();
            }
        });
    }

    fn key_props(&mut self, ui: &mut egui::Ui) {
        let Some(&i) = self.selected.first() else { return };
        let grid = self.grid;
        let Some(d) = self.doc.as_mut() else { return };
        let panel_lang = d.panel.lang.clone();
        if i >= d.panel.keys.len() {
            self.selected.clear();
            return;
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("← Панель").clicked() {
                action = Some("back");
            }
            ui.heading(format!("Кнопка №{}", i + 1));
            if ui.button("Копия").on_hover_text("Ctrl+D").clicked() {
                action = Some("dup");
            }
            if ui.button("Копировать").on_hover_text("Ctrl+C — потом Ctrl+V в этой или другой панели").clicked() {
                action = Some("copy");
            }
            if ui.button("Удалить").on_hover_text("Del").clicked() {
                action = Some("del");
            }
        });
        match action {
            Some("back") => {
                self.selected.clear();
                return;
            }
            Some("dup") => {
                self.selected = vec![d.duplicate_key(i)];
                return;
            }
            Some("copy") => {
                let ctx = ui.ctx().clone();
                return self.copy_selected(&ctx);
            }
            Some("del") => {
                d.remove_key(i);
                self.typed.clear();
                self.selected.clear();
                return;
            }
            _ => {}
        }
        let k = &mut d.panel.keys[i];
        // Раскладки: установленные в Windows и те, для которых у кнопки уже есть слой (•).
        let mut langs: Vec<String> = self.layouts.iter().map(|(l, _)| l.clone()).collect();
        for (s, _) in &k.layers {
            if let Some(l) = &s.lang
                && !langs.contains(l)
            {
                langs.push(l.clone());
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("Слой:");
            let shift_mark = if k.layers.iter().any(|(s, _)| s.shift) { "С Shift •" } else { "С Shift" };
            ui.selectable_value(&mut self.shift_layer, false, "Обычный");
            ui.selectable_value(&mut self.shift_layer, true, shift_mark);
            ui.separator();
            ui.label("Раскладка:");
            ui.selectable_value(&mut self.layer_lang, None, "любая").on_hover_text("Общий слой — для всех раскладок");
            for l in &langs {
                let own = k.layers.iter().any(|(s, _)| s.lang.as_ref() == Some(l));
                let text = if own { format!("{l} •") } else { l.clone() };
                ui.selectable_value(&mut self.layer_lang, Some(l.clone()), text)
                    .on_hover_text(format!("Что кнопка показывает и делает только в раскладке {l} (• — уже задано)"));
            }
        });
        let sel = LayerSel { lang: self.layer_lang.clone(), shift: self.shift_layer };
        if !sel.is_base() {
            ui.weak(match (&sel.lang, sel.shift) {
                (None, _) => "Что кнопка показывает и делает, пока включён Shift. Пустое нажатие — как в обычном слое, с нажатым Shift; пустой свайп с Shift ничего не делает.".to_string(),
                (Some(l), false) => format!("Только в раскладке {l}. Пустое — как в общем слое."),
                (Some(l), true) => format!("В раскладке {l} с Shift. Пустое нажатие — из общего слоя Shift, затем из слоя {l}, затем из обычного; пустой свайп — только из общего слоя Shift."),
            });
            if !(self.slot == Slot::Tap || self.slot.is_swipe()) {
                self.slot = Slot::Tap;
            }
        }
        let mut pick_icon = false;
        egui::Grid::new("key_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Подпись");
            let hint = if sel.is_base() { "из действия" } else { "своя подпись" };
            let mut label = k.layer_label(&sel).cloned().unwrap_or_default();
            let before = label.clone();
            ui.add(egui::TextEdit::singleline(&mut label).hint_text(hint).desired_width(180.0));
            if label != before {
                *k.layer_label_mut(&sel) = (!label.is_empty()).then_some(label);
            }
            ui.end_row();
            ui.label("Значок");
            ui.horizontal(|ui| {
                let icon = k.layer_icon(&sel).cloned();
                if ui.button(icon_button_text(icon.as_deref())).clicked() {
                    pick_icon = true;
                }
                if icon.is_some() && ui.small_button("✕").on_hover_text("Убрать значок").clicked() {
                    *k.layer_icon_mut(&sel) = None;
                }
            });
            ui.end_row();
            if k.icon.is_some() || k.layers.iter().any(|(_, l)| l.icon.is_some()) {
                ui.label("Размер значка");
                ui.horizontal(|ui| {
                    let mut own = k.icon_size.is_some();
                    ui.checkbox(&mut own, "свой");
                    if own {
                        ui.add(egui::Slider::new(k.icon_size.get_or_insert(0.5), 0.1..=1.5).text("кнопки"));
                    } else {
                        k.icon_size = None;
                    }
                });
                ui.end_row();
                ui.label("Сдвиг значка");
                ui.horizontal(|ui| {
                    let off = k.icon_offset.get_or_insert([0.0, 0.0]);
                    ui.add(egui::DragValue::new(&mut off[0]).range(-0.5..=0.5).speed(0.005).fixed_decimals(2).prefix("→ "));
                    ui.add(egui::DragValue::new(&mut off[1]).range(-0.5..=0.5).speed(0.005).fixed_decimals(2).prefix("↓ "));
                    if ui.small_button("0").on_hover_text("По центру").clicked() {
                        *off = [0.0, 0.0];
                    }
                    if *off == [0.0, 0.0] {
                        k.icon_offset = None;
                    }
                });
                ui.end_row();
            }
            if !sel.is_base() {
                return;
            }
            ui.label("Место (столбец, строка)");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut k.at[0]).range(0.0..=100.0).speed(0.01).fixed_decimals(2));
                ui.add(egui::DragValue::new(&mut k.at[1]).range(0.0..=100.0).speed(0.01).fixed_decimals(2));
            });
            ui.end_row();
            ui.label("Размер");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut k.size[0]).range(0.1..=40.0).speed(grid * 0.2));
                ui.add(egui::DragValue::new(&mut k.size[1]).range(0.1..=40.0).speed(grid * 0.2));
            });
            ui.end_row();
            ui.label("Вид");
            ui.horizontal(|ui| {
                ui.checkbox(&mut k.accent, "другой цвет");
                ui.checkbox(&mut k.round, "круглая");
            });
            ui.end_row();
            ui.label("Тачпад");
            let mut on = k.touchpad.is_some();
            ui.checkbox(&mut on, "водит курсор мыши");
            ui.end_row();
            if on {
                ui.label("Скорость курсора");
                ui.add(egui::Slider::new(k.touchpad.get_or_insert(1.0), 0.3..=4.0));
                ui.end_row();
            } else {
                k.touchpad = None;
            }
            ui.label("Шрифт");
            ui.horizontal(|ui| {
                let mut own = k.font.is_some();
                ui.checkbox(&mut own, "свой размер");
                if own {
                    ui.add(egui::Slider::new(k.font.get_or_insert(0.4), 0.1..=1.2));
                } else {
                    k.font = None;
                }
            });
            ui.end_row();
        });
        k.prune_layers();
        if pick_icon {
            self.icon_target = IconTarget::Key(sel.clone());
            self.icon_picker = true;
        }
        if k.touchpad.is_some() {
            ui.add_space(8.0);
            ui.heading("Тачпад");
            ui.label(
                "Пальцем или пером:\n• вести — курсор мыши (медленно — точно, быстро — далеко);\n• коснуться — щелчок, дважды — двойной щелчок;\n\
                 • подержать и вести — перетаскивание (левая кнопка зажата, тачпад подсвечен);\n• двумя пальцами вести — прокрутка;\n\
                 • коснуться двумя — правый щелчок, тремя — средний.\nShift или Ctrl с панели действуют и на щелчок. Мышью за тачпад панель перетаскивается.",
            );
            ui.weak("Размер — уголком на холсте или полями «Размер». Вся панель — «Крупнее» / «Мельче» в её меню.");
            return;
        }
        if sel.is_base() {
            ui.checkbox(&mut k.repeat, "Повторять, пока кнопку держат (вместо долгого нажатия)");
        }

        ui.add_space(8.0);
        ui.heading(if sel.is_base() { "Действия".to_string() } else { format!("Действия: {}", sel.title()) });
        ui.weak("Центр — нажатие, по краям — свайпы в эту сторону.");
        let grid3 = [[Slot::NW, Slot::N, Slot::NE], [Slot::W, Slot::Tap, Slot::E], [Slot::SW, Slot::S, Slot::SE]];
        // Нажали на место действия — следующая клавиша клавиатуры станет его действием (`capture`).
        let mut picked = false;
        egui::Grid::new("slots").spacing([4.0, 4.0]).show(ui, |ui| {
            for row in grid3 {
                for slot in row {
                    // Клетка слоя показывает только своё: пустая — пусто (что сработает по умолчанию, не показывается).
                    picked |= slot_button(ui, k.layer_slot(&sel, slot), None, slot, &mut self.slot, Vec2::new(108.0, 34.0));
                }
                ui.end_row();
            }
        });
        // Язык, в котором набранная буква остаётся клавишей: слой раскладки или клавиатура раскладки.
        let typed_lang = sel.lang.clone().or_else(|| panel_lang.clone());
        if !sel.is_base() {
            if picked {
                begin_capture(ui, &mut self.capture, &mut self.recording);
            }
            ui.separator();
            let slot = self.slot;
            ui.strong(format!("{} ({})", slot.title(), sel.title()));
            let mut want_icon = false;
            let mut edited = None;
            scoped(ui, ("act", i, sel.lang.clone(), sel.shift, slot as usize), |ui| {
                action_editor(ui, k.layer_slot_mut(&sel, slot), slot.is_swipe(), &mut self.recording, &mut self.capture, typed_lang.as_deref(), &mut edited, &mut want_icon)
            });
            if let Some(step) = edited {
                remember_typed(&mut self.typed, TypedStep { key: i, sel: sel.clone(), slot, step, lang: typed_lang.clone() });
            }
            k.prune_layers();
            if want_icon {
                self.icon_target = IconTarget::Slot(sel, slot);
                self.icon_picker = true;
            }
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for slot in [Slot::Long, Slot::Cw, Slot::Ccw] {
                picked |= slot_button(ui, k.slot(slot), None, slot, &mut self.slot, Vec2::new(108.0, 28.0));
            }
        });
        ui.horizontal_wrapped(|ui| {
            for slot in [Slot::SlideLeft, Slot::SlideRight, Slot::SlideUp, Slot::SlideDown] {
                picked |= slot_button(ui, k.slot(slot), None, slot, &mut self.slot, Vec2::new(80.0, 28.0));
            }
        });
        if k.has_slider() {
            ui.horizontal(|ui| {
                let mut own = k.slide_step.is_some();
                ui.checkbox(&mut own, "Свой шаг слайдера");
                if own {
                    ui.add(egui::Slider::new(k.slide_step.get_or_insert(0.25), 0.05..=1.0).text("клетки"));
                } else {
                    k.slide_step = None;
                }
            });
        }

        ui.add_space(6.0);
        ui.separator();
        let slot = self.slot;
        ui.strong(slot.title());
        match slot {
            Slot::Cw => {
                ui.weak("Пусто — у буквы или цифры это она же с Shift (заглавная).");
            }
            Slot::Long if k.repeat => {
                ui.colored_label(Color32::from_rgb(240, 200, 90), "Включён повтор при удержании — долгое нажатие не сработает.");
            }
            _ => {}
        }
        if picked {
            begin_capture(ui, &mut self.capture, &mut self.recording);
        }
        let mut want_icon = false;
        let mut edited = None;
        scoped(ui, ("act", i, slot as usize), |ui| {
            action_editor(ui, k.slot_mut(slot), slot.is_swipe(), &mut self.recording, &mut self.capture, typed_lang.as_deref(), &mut edited, &mut want_icon)
        });
        if let Some(step) = edited {
            remember_typed(&mut self.typed, TypedStep { key: i, sel: LayerSel::default(), slot, step, lang: typed_lang.clone() });
        }
        if want_icon {
            self.icon_target = IconTarget::Slot(LayerSel::default(), slot);
            self.icon_picker = true;
        }
    }

    /// Свойства сразу нескольких кнопок. Показываются значения первой; изменённое поле
    /// переносится на все выделенные, остальные поля у каждой кнопки остаются своими.
    fn multi_props(&mut self, ui: &mut egui::Ui) {
        let grid = self.grid;
        let Some(d) = self.doc.as_mut() else { return };
        self.selected.retain(|&i| i < d.panel.keys.len());
        if self.selected.is_empty() {
            return;
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("← Панель").on_hover_text("Снять выделение").clicked() {
                action = Some("back");
            }
            ui.heading(format!("Выбрано кнопок: {}", self.selected.len()));
            if ui.button("Копии").on_hover_text("Ctrl+D").clicked() {
                action = Some("dup");
            }
            if ui.button("Копировать").on_hover_text("Ctrl+C — потом Ctrl+V в этой или другой панели").clicked() {
                action = Some("copy");
            }
            if ui.button("Удалить").on_hover_text("Del").clicked() {
                action = Some("del");
            }
        });
        match action {
            Some("back") => return self.selected.clear(),
            Some("dup") => return self.duplicate_selected(),
            Some("copy") => {
                let ctx = ui.ctx().clone();
                return self.copy_selected(&ctx);
            }
            Some("del") => return self.delete_selected(),
            _ => {}
        }
        ui.weak("Меняется сразу у всех выделенных. Ctrl/Shift+щелчок — добавить или убрать кнопку.");
        let keys: Vec<EdKey> = self.selected.iter().map(|&i| d.panel.keys[i].clone()).collect();
        let differs = |f: &dyn Fn(&EdKey) -> String| keys.iter().any(|k| f(k) != f(&keys[0]));
        let mark = |ui: &mut egui::Ui, mixed: bool| {
            if mixed {
                ui.weak("(разное)");
            }
        };
        let orig = keys[0].clone();
        let mut proto = orig.clone();

        ui.add_space(6.0);
        // Место группы — левый верхний угол её рамки; изменение сдвигает все кнопки вместе.
        let min_x = keys.iter().map(|k| k.at[0]).fold(f32::MAX, f32::min);
        let min_y = keys.iter().map(|k| k.at[1]).fold(f32::MAX, f32::min);
        let (mut gx, mut gy) = (min_x, min_y);
        egui::Grid::new("multi_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Место группы");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut gx).range(0.0..=100.0).speed(0.01).fixed_decimals(2));
                ui.add(egui::DragValue::new(&mut gy).range(0.0..=100.0).speed(0.01).fixed_decimals(2));
            });
            ui.end_row();
            ui.label("Размер");
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut proto.size[0]).range(0.1..=40.0).speed(grid * 0.2));
                ui.add(egui::DragValue::new(&mut proto.size[1]).range(0.1..=40.0).speed(grid * 0.2));
                mark(ui, differs(&|k| format!("{:?}", k.size)));
            });
            ui.end_row();
            ui.label("Вид");
            ui.horizontal(|ui| {
                ui.checkbox(&mut proto.accent, "другой цвет");
                ui.checkbox(&mut proto.round, "круглая");
                mark(ui, differs(&|k| format!("{}{}", k.accent, k.round)));
            });
            ui.end_row();
            ui.label("Шрифт");
            ui.horizontal(|ui| {
                let mut own = proto.font.is_some();
                ui.checkbox(&mut own, "свой размер");
                if own {
                    ui.add(egui::Slider::new(proto.font.get_or_insert(0.4), 0.1..=1.2));
                } else {
                    proto.font = None;
                }
                mark(ui, differs(&|k| format!("{:?}", k.font)));
            });
            ui.end_row();
            ui.label("Значок");
            ui.horizontal(|ui| {
                if ui.button("задать всем…").clicked() {
                    self.icon_target = IconTarget::Key(LayerSel::default());
                    self.icon_picker = true;
                }
                if ui.button("убрать").clicked() {
                    proto.icon = Some(String::new());
                }
            });
            ui.end_row();
        });
        ui.checkbox(&mut proto.repeat, "Повторять, пока кнопку держат");
        if (gx, gy) != (min_x, min_y) {
            let (dx, dy) = (gx - min_x, gy - min_y);
            for &i in &self.selected {
                let k = &mut d.panel.keys[i];
                k.at = [k.at[0] + dx, k.at[1] + dy];
            }
        }

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.label("Выровнять:");
            let min_x = keys.iter().map(|k| k.at[0]).fold(f32::MAX, f32::min);
            let min_y = keys.iter().map(|k| k.at[1]).fold(f32::MAX, f32::min);
            let max_r = keys.iter().map(|k| k.at[0] + k.size[0]).fold(0.0, f32::max);
            let max_b = keys.iter().map(|k| k.at[1] + k.size[1]).fold(0.0, f32::max);
            let pressed = ["по левому краю", "по правому", "по верху", "по низу"].map(|t| ui.button(t).clicked());
            if let Some(side) = pressed.iter().position(|&p| p) {
                for &i in &self.selected {
                    let k = &mut d.panel.keys[i];
                    match side {
                        0 => k.at[0] = min_x,
                        1 => k.at[0] = max_r - k.size[0],
                        2 => k.at[1] = min_y,
                        _ => k.at[1] = max_b - k.size[1],
                    }
                }
            }
        });

        ui.add_space(8.0);
        ui.heading("Действия для всех");
        ui.weak("Показаны действия первой выделенной кнопки. Изменённое место (например, свайп вверх) запишется во все.");
        let grid3 = [[Slot::NW, Slot::N, Slot::NE], [Slot::W, Slot::Tap, Slot::E], [Slot::SW, Slot::S, Slot::SE]];
        let mut picked = false;
        egui::Grid::new("multi_slots").spacing([4.0, 4.0]).show(ui, |ui| {
            for row in grid3 {
                for slot in row {
                    picked |= slot_button(ui, proto.slot(slot), None, slot, &mut self.slot, Vec2::new(108.0, 34.0));
                }
                ui.end_row();
            }
        });
        ui.horizontal_wrapped(|ui| {
            for slot in [Slot::Long, Slot::Cw, Slot::Ccw, Slot::SlideLeft, Slot::SlideRight, Slot::SlideUp, Slot::SlideDown] {
                picked |= slot_button(ui, proto.slot(slot), None, slot, &mut self.slot, Vec2::new(80.0, 28.0));
            }
        });
        ui.separator();
        let slot = self.slot;
        ui.strong(slot.title());
        if differs(&|k| format!("{:?}", k.slot(slot))) {
            ui.weak("У выделенных кнопок здесь разные действия.");
        }
        if picked {
            begin_capture(ui, &mut self.capture, &mut self.recording);
        }
        let mut want_icon = false;
        let typed_lang = d.panel.lang.clone();
        // Несколько кнопок сразу: вписанный знак остаётся как вписан (его можно поправить у каждой кнопки).
        scoped(ui, ("multi", slot as usize), |ui| {
            action_editor(ui, proto.slot_mut(slot), slot.is_swipe(), &mut self.recording, &mut self.capture, typed_lang.as_deref(), &mut None, &mut want_icon)
        });
        if want_icon {
            self.icon_target = IconTarget::Slot(LayerSel::default(), slot);
            self.icon_picker = true;
        }
        // Пустая строка-заготовка в редакторе действия — не изменение: иначе стёрлись бы чужие действия.
        if filled(proto.slot(slot)) == filled(orig.slot(slot)) {
            *proto.slot_mut(slot) = orig.slot(slot).clone();
        }

        // Перенос изменённых полей на все выделенные кнопки.
        if proto == orig {
            return;
        }
        for &i in &self.selected {
            let k = &mut d.panel.keys[i];
            if proto.size != orig.size {
                k.size = proto.size;
            }
            if proto.accent != orig.accent {
                k.accent = proto.accent;
            }
            if proto.round != orig.round {
                k.round = proto.round;
            }
            if proto.font != orig.font {
                k.font = proto.font;
            }
            if proto.repeat != orig.repeat {
                k.repeat = proto.repeat;
            }
            if proto.icon != orig.icon {
                k.icon = proto.icon.clone().filter(|s| !s.is_empty());
            }
            for s in Slot::ALL {
                if proto.slot(s) != orig.slot(s) {
                    *k.slot_mut(s) = proto.slot(s).clone();
                }
            }
        }
    }

    fn icon_window(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut chosen: Option<String> = None;
        let names: HashMap<u32, &str> = ICON_NAMES
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter_map(|(c, n)| Some((u32::from_str_radix(c, 16).ok()?, n)))
            .collect();
        let title = match &self.icon_target {
            IconTarget::Key(l) if l.is_base() => "Значок кнопки".to_string(),
            IconTarget::Key(l) => format!("Значок кнопки ({})", l.title()),
            IconTarget::Slot(l, slot) if l.is_base() => format!("Значок: {}", slot.title()),
            IconTarget::Slot(l, slot) => format!("Значок: {} ({})", slot.title(), l.title()),
        };
        egui::Window::new(title).id(egui::Id::unique("icon_window")).open(&mut open).default_width(560.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Поиск:");
                ui.add(egui::TextEdit::singleline(&mut self.icon_filter).hint_text("копировать, copy, стрелка, E8C8").desired_width(260.0));
                if platform::HAS_FILE_DIALOG
                    && ui.button("Своя картинка…").on_hover_text("SVG, PNG, JPG, ICO, BMP — файл скопируется в папку icons настроек. Одноцветный SVG-значок окрашивается цветом подписи").clicked()
                    && let Some(path) = platform::open_file_dialog("Своя картинка для значка", "Картинки", "*.svg;*.png;*.jpg;*.jpeg;*.ico;*.bmp;*.gif")
                {
                    match import_icon_file(&self.dir, &path) {
                        Ok(rel) => chosen = Some(rel),
                        Err(e) => self.error = Some(format!("Картинка не добавлена: {e}")),
                    }
                }
            });
            // Уже добавленные свои картинки.
            let mine: Vec<String> = std::fs::read_dir(self.dir.join("icons"))
                .map(|rd| rd.filter_map(|e| e.ok()).map(|e| format!("icons/{}", e.file_name().to_string_lossy())).collect())
                .unwrap_or_default();
            if !mine.is_empty() {
                ui.label("Свои картинки:");
                ui.horizontal_wrapped(|ui| {
                    for rel in &mine {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                        if ui.is_rect_visible(rect) {
                            let fill = if resp.hovered() { Color32::from_gray(70) } else { Color32::from_gray(45) };
                            ui.painter().rect_filled(rect, CornerRadius::ZERO, fill);
                            draw_icon_egui(ui.painter(), &mut self.textures, ctx, &self.dir, rel, rect.center(), 30.0, Color32::WHITE);
                        }
                        if resp.on_hover_text(rel).clicked() {
                            chosen = Some(rel.clone());
                        }
                    }
                });
            }
            let query = self.icon_filter.clone();
            if query.trim().is_empty() {
                ui.label("Часто нужные:");
                ui.horizontal_wrapped(|ui| {
                    for (code, name) in POPULAR_ICONS {
                        let c = char::from_u32(*code).unwrap_or(' ');
                        if ui.button(RichText::new(c.to_string()).family(icon_family()).size(22.0)).on_hover_text(*name).clicked() {
                            chosen = Some(format!("{code:04X}"));
                        }
                    }
                });
            }
            ui.separator();
            let list: Vec<char> = self
                .glyphs
                .iter()
                .copied()
                .filter(|c| {
                    let code = *c as u32;
                    let ru = POPULAR_ICONS.iter().find(|(p, _)| *p == code).map(|(_, n)| *n).unwrap_or("");
                    icon_matches(&query, code, names.get(&code).copied().unwrap_or(""))
                        || (!ru.is_empty() && ru.to_lowercase().contains(&query.trim().to_lowercase()))
                })
                .collect();
            ui.weak(format!("Найдено: {}", list.len()));
            let per_row = 12;
            let rows = list.len().div_ceil(per_row);
            egui::ScrollArea::vertical().max_height(380.0).show_rows(ui, 36.0, rows, |ui, range| {
                for r in range {
                    ui.horizontal(|ui| {
                        for c in list.iter().skip(r * per_row).take(per_row) {
                            let code = *c as u32;
                            let b = egui::Button::new(RichText::new(c.to_string()).family(icon_family()).size(22.0)).min_size(Vec2::splat(36.0));
                            let hint = format!("{code:04X} {}", names.get(&code).copied().unwrap_or(""));
                            if ui.add(b).on_hover_text(hint).clicked() {
                                chosen = Some(format!("{code:04X}"));
                            }
                        }
                    });
                }
            });
            if self.glyphs.is_empty() {
                ui.weak("Шрифт значков Windows не найден.");
            }
        });
        if let Some(icon) = chosen {
            if let Some(d) = self.doc.as_mut() {
                for &i in &self.selected {
                    let Some(k) = d.panel.keys.get_mut(i) else { continue };
                    match &self.icon_target {
                        IconTarget::Key(l) => *k.layer_icon_mut(l) = Some(icon.clone()),
                        IconTarget::Slot(l, slot) => k.layer_slot_mut(l, *slot).icon = Some(icon.clone()),
                    }
                }
            }
            open = false;
        }
        self.icon_picker = open;
    }

    /// Автозапуск вместе с Windows (на Android клавиатура и так всегда под рукой).
    #[cfg(windows)]
    fn autostart_ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("Автозапуск");
        let on = *self.autostart.get_or_insert_with(autostart::enabled);
        let mut want = on;
        ui.checkbox(&mut want, "Запускать Best keyboard при входе в Windows (через планировщик задач, без запроса UAC)");
        if want != on {
            let res = if want {
                std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| autostart::enable(&exe, &self.dir))
            } else {
                autostart::disable()
            };
            match res {
                Ok(()) => self.autostart = Some(want),
                Err(e) => self.error = Some(format!("Автозапуск: {e}")),
            }
        }
        ui.add_space(12.0);
    }

    fn sets_tab(&mut self, ui: &mut egui::Ui) {
        egui::CentralPanel::default().show(ui, |ui| {
            #[cfg(windows)]
            self.autostart_ui(ui);
            ui.heading("Наборы панелей");
            ui.weak("Набор показывает отмеченные панели и прячет остальные (кроме закреплённых). Включается из меню «Наборы» или кнопкой с действием set:Имя.");
            ui.add_space(6.0);
            self.settings.sets_ui(ui, &self.panel_list);
        });
    }
}

/// Кнопка места действия в сетке 3×3: подпись — само действие.
/// `inherited` — для слоёв Shift и раскладок: что сработает на этом месте, если своё не задано.
fn remember_typed(list: &mut Vec<TypedStep>, t: TypedStep) {
    if !list.iter().any(|o| o.key == t.key && o.sel == t.sel && o.slot == t.slot && o.step == t.step) {
        list.push(t);
    }
}

/// Где вписывают шаг действия: кнопка, слой, место действия, номер шага и язык (см. `typed_step`).
struct TypedStep {
    key: usize,
    sel: LayerSel,
    slot: Slot,
    step: usize,
    lang: Option<String>,
}

/// Кнопка места действия; `true` — на неё нажали.
fn slot_button(ui: &mut egui::Ui, a: &Act, inherited: Option<String>, slot: Slot, current: &mut Slot, size: Vec2) -> bool {
    let arrow = match slot {
        Slot::Tap => "●",
        Slot::Long => "⏱",
        Slot::Cw => "↻",
        Slot::Ccw => "↺",
        Slot::SlideLeft => "◂",
        Slot::SlideRight => "▸",
        Slot::SlideUp => "▴",
        Slot::SlideDown => "▾",
        _ => "",
    };
    let inherited = inherited.filter(|_| a.is_empty());
    let body = match &inherited {
        Some(i) => i.clone(),
        None if a.is_empty() => "—".to_string(),
        None => a.label.clone().unwrap_or_else(|| short(&a.steps)),
    };
    let text = if arrow.is_empty() { body } else { format!("{arrow} {body}") };
    let mut rich = RichText::new(text);
    if a.is_empty() {
        rich = rich.weak();
    }
    if inherited.is_some() {
        rich = rich.italics();
    }
    let hover = match inherited {
        Some(_) => format!("{}: своего действия в этом слое нет — сработает это, из другого слоя", slot.title()),
        None => slot.title().to_string(),
    };
    let b = egui::Button::new(rich).selected(*current == slot).min_size(size);
    let clicked = ui.add(b).on_hover_text(format!("{hover}\nНажмите и затем клавишу на клавиатуре — она станет действием")).clicked();
    if clicked {
        *current = slot;
    }
    clicked
}

/// После нажатия на место действия следующая клавиша клавиатуры записывается в него (без щелчка по полю).
/// Клавиши этого кадра не в счёт: место могли «нажать» Enter или пробелом.
fn begin_capture(ui: &egui::Ui, capture: &mut bool, recording: &mut Option<usize>) {
    *capture = true;
    *recording = None;
    ui.memory_mut(|m| m.stop_text_input());
    ui.ctx().input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))));
}

/// Часть окна с постоянным id. Строки, которые то появляются, то исчезают выше (подсказки, «Нажмите
/// клавишу…»), иначе сдвигают автоматические id всего, что ниже, — и щелчок, начатый в одном кадре,
/// egui отдаёт в следующем другому виджету (тому, что получил прежний id).
fn scoped<R>(ui: &mut egui::Ui, salt: impl egui::AsIdSalt, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = ui.scope_id().with(salt);
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), add).inner
}

/// Редактор цепочки шагов одного действия.
/// `capture` — нажали на место действия: следующая клавиша клавиатуры записывается сюда без щелчка по полю.
/// `lang` — язык слоя кнопки или клавиатуры раскладки: в нём набранная буква этого языка остаётся клавишей.
/// `edited` — номер шага, который сейчас вписывают в поле (после ухода из поля один знак в нём станет
/// `typed_step`: это делает `Editor::finish_typed`, ведь поля к тому времени может уже не быть на экране).
#[allow(clippy::too_many_arguments)]
fn action_editor(
    ui: &mut egui::Ui,
    a: &mut Act,
    labeled: bool,
    recording: &mut Option<usize>,
    capture: &mut bool,
    lang: Option<&str>,
    edited: &mut Option<usize>,
    want_icon: &mut bool,
) {
    if a.steps.is_empty() {
        a.steps.push(String::new());
    }
    // Запись сочетания: следующая нажатая комбинация попадает в шаг.
    if let Some(n) = *recording {
        let combo = ui.ctx().input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers, .. } => {
                    let key = physical_key.unwrap_or(*key);
                    if key == Key::Escape && !modifiers.any() {
                        return Some(None);
                    }
                    key_name(key).map(|name| Some(combo_text(modifiers, name)))
                }
                // Ctrl+C / X / V egui присылает не нажатием клавиши, а командой буфера обмена.
                egui::Event::Copy => Some(Some("ctrl+c".into())),
                egui::Event::Cut => Some(Some("ctrl+x".into())),
                egui::Event::Paste(_) | egui::Event::PasteImage(_) => Some(Some("ctrl+v".into())),
                _ => None,
            })
        });
        match combo {
            Some(Some(c)) => {
                if let Some(s) = a.steps.get_mut(n) {
                    *s = c;
                }
                *recording = None;
            }
            Some(None) => *recording = None,
            None => {}
        }
    }
    // Нажали на место действия: первая же клавиша становится его действием. Знак — такой, как набран
    // (в любой раскладке), служебная клавиша и сочетание — по имени. Поле в фокусе — набор идёт в поле.
    // Записали клавишу — дальше набор идёт в само поле (курсор в конце): можно допечатать.
    let mut focus_first = false;
    if *capture {
        if ui.ctx().text_edit_focused() || recording.is_some() {
            *capture = false;
        } else {
            match ui.ctx().input(|i| captured_step(&i.events, lang)) {
                Some(Some(step)) => {
                    // В цепочке заменяется первый шаг, остальные остаются.
                    a.steps[0] = step;
                    *capture = false;
                    focus_first = true;
                }
                Some(None) => *capture = false,
                None => {}
            }
        }
    }
    if *capture {
        ui.colored_label(Color32::from_rgb(240, 200, 90), "Нажмите клавишу — она станет этим действием (Esc — отмена)");
    }
    let mut remove = None;
    let mut insert = None;
    for (n, step) in a.steps.iter_mut().enumerate() {
        // Строки шагов, подсказки и кнопки ниже — со своими постоянными id (см. `scoped`).
        scoped(ui, ("step", n), |ui| {
            ui.horizontal(|ui| {
                let rec = *recording == Some(n);
                let id = ui.make_persistent_id(("step_edit", n));
                // Вставили многострочный текст в поле клавиши: однострочное поле съело бы переносы строк —
                // шаг сразу становится текстом с переносами.
                if !text_step(step)
                    && ui.memory(|m| m.has_focus(id))
                    && let Some(t) = ui.input_mut(|i| {
                        let at = i.events.iter().position(|e| matches!(e, egui::Event::Paste(t) if t.trim_end_matches(['\n', '\r']).contains('\n')))?;
                        match i.events.remove(at) {
                            egui::Event::Paste(t) => Some(t),
                            _ => None,
                        }
                    })
                {
                    *step = pasted_step(&t.replace("\r\n", "\n"), lang);
                }
                // Текст (`text:`, `paste:`) — в многострочном поле: переносы строк остаются (Enter — новая строка).
                let edit = if text_step(step) {
                    egui::TextEdit::multiline(step).desired_rows(1).desired_width(320.0)
                } else {
                    egui::TextEdit::singleline(step).desired_width(190.0).hint_text("ctrl+c, text:привет, panel:numpad")
                };
                let resp = ui.add_enabled(!rec, edit.id(id));
                if focus_first && n == 0 {
                    let mut state = egui::TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
                    let end = egui::text::CCursor::new(step.chars().count());
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                    state.store(ui.ctx(), resp.id);
                    resp.request_focus();
                }
                // Вписали один знак — он и показывается, и печатается (как набран), см. `typed_step`.
                // Меняется, когда из поля ушли: пока его набирают, «t» — ещё не «text:…».
                if resp.changed() && resp.has_focus() {
                    *edited = Some(n);
                }
                let trimmed = step.trim();
                if !trimmed.is_empty() {
                    match action::parse(trimmed) {
                        Ok(_) => ui.colored_label(Color32::from_rgb(110, 200, 120), "✔"),
                        Err(e) => ui.colored_label(Color32::from_rgb(255, 120, 100), "⚠").on_hover_text(e),
                    };
                }
                let rec_text = if rec { "Нажмите сочетание…" } else { "⏺" };
                if ui.selectable_label(rec, rec_text).on_hover_text("Записать сочетание клавиш (Esc — отмена)").clicked() {
                    *recording = if rec { None } else { Some(n) };
                    *capture = false;
                    ui.memory_mut(|m| m.stop_text_input());
                }
                // На телефоне у полей egui нет меню «Вставить»: кнопка берёт текст из буфера обмена Android.
                if platform::PASTE_BUTTONS
                    && ui.small_button("Вставить").on_hover_text("Вставить из буфера обмена: один знак — он сам, иначе действие или текст").clicked()
                    && let Some(t) = platform::clipboard_text().filter(|t| !t.is_empty())
                {
                    *step = pasted_step(&t, lang);
                }
                if ui.small_button("+").on_hover_text("Вставить пустой шаг перед этим").clicked() {
                    insert = Some(n);
                }
                if ui.small_button("✕").on_hover_text("Убрать шаг").clicked() {
                    remove = Some(n);
                }
            });
        });
    }
    if let Some(n) = insert {
        a.steps.insert(n, String::new());
        *recording = None;
        if let Some(e) = edited.as_mut().filter(|e| **e >= n) {
            *e += 1;
        }
    }
    if let Some(n) = remove {
        a.steps.remove(n);
        *recording = None;
    }
    // Клавиша печатает разное в разных раскладках (Shift+2: «@» и «"», «,» и «б») — показать и
    // предложить текст. И для нажатия, и для свайпов: что выбрали, то и печатается в любой раскладке.
    let mut make_text = None;
    scoped(ui, "to_text", |ui| { for (n, step) in a.steps.iter().enumerate() {
        let (_, variants) = layout_variants(step);
        // Буквы и так должны следовать раскладке; подсказка — для знаков (и знаков с буквами: «,» и «б»).
        if variants.iter().all(|(_, c)| c.chars().all(char::is_alphabetic)) {
            continue;
        }
        let mut distinct: Vec<&String> = variants.iter().map(|(_, c)| c).collect();
        distinct.sort();
        distinct.dedup();
        if distinct.len() < 2 {
            continue;
        }
        ui.horizontal_wrapped(|ui| {
            let list: Vec<String> = variants.iter().map(|(l, c)| format!("{l} «{c}»")).collect();
            ui.weak(format!("«{}» — это клавиша, символ зависит от раскладки: {}.", step.trim(), list.join(", ")));
            for c in &distinct {
                if ui.small_button(format!("Всегда «{c}»")).on_hover_text(format!("Заменить на text:{c} — этот символ в любой раскладке")).clicked() {
                    make_text = Some((n, (*c).clone()));
                }
            }
        });
    }
    });
    if let Some((n, c)) = make_text {
        a.steps[n] = format!("text:{c}");
    }
    // Обратно: знак-текст, у которого есть своя клавиша, можно снова сделать зависящим от раскладки.
    let mut make_key = None;
    scoped(ui, "to_key", |ui| { for (n, step) in a.steps.iter().enumerate() {
        let Some(key) = key_step_for_text(step) else { continue };
        let (_, variants) = layout_variants(&key);
        let list: Vec<String> = variants.iter().map(|(l, c)| format!("{l} «{c}»")).collect();
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!("«{}» печатается одинаково в любой раскладке.", step.trim().trim_start_matches("text:")));
            let hover = if list.is_empty() { format!("Клавиша «{key}»") } else { format!("Клавиша «{key}»: {}", list.join(", ")) };
            if ui.small_button("Зависит от раскладки").on_hover_text(hover).clicked() {
                make_key = Some((n, key.clone()));
            }
        });
    }
    });
    if let Some((n, k)) = make_key {
        a.steps[n] = k;
    }
    scoped(ui, "add", |ui| ui.horizontal(|ui| {
        if ui.button("+ шаг").on_hover_text("Цепочка: шаги выполняются по очереди").clicked() {
            a.steps.push(String::new());
        }
        ui.menu_button("Шаблоны ▾", |ui| {
            for (text, hint) in TEMPLATES {
                if ui.button(*hint).clicked() {
                    match a.steps.iter_mut().rev().find(|s| s.trim().is_empty()) {
                        Some(s) => *s = text.to_string(),
                        None => a.steps.push(text.to_string()),
                    }
                    ui.close();
                }
            }
        });
        // Окно знаков закрывается только щелчком снаружи: иначе щелчок по полю «Любой» сразу его закрывал
        // (у меню egui по умолчанию закрывает любой щелчок, и внутри тоже). Выбранный знак закрывает сам.
        let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let (picked_button, picked) = egui::containers::menu::MenuButton::new("Символ ▾").config(config).ui(ui, symbol_picker);
        if let Some(c) = picked.and_then(|p| p.inner) {
            // Один шаг — знак его заменяет; в цепочке — встаёт в пустой шаг или добавляется в конец.
            let step = symbol_step(&c);
            if a.steps.len() <= 1 {
                a.steps = vec![step];
            } else if let Some(s) = a.steps.iter_mut().rev().find(|s| s.trim().is_empty()) {
                *s = step;
            } else {
                a.steps.push(step);
            }
        }
        picked_button.on_hover_text("Вставить знак из таблицы — он напечатается одинаково в любой раскладке");
    }));
    if labeled {
        scoped(ui, "label", |ui| ui.horizontal(|ui| {
            ui.label("Подпись в углу:");
            let mut label = a.label.clone().unwrap_or_default();
            ui.add(egui::TextEdit::singleline(&mut label).hint_text("из действия").desired_width(120.0));
            if platform::PASTE_BUTTONS
                && ui.small_button("Вставить").on_hover_text("Вставить из буфера обмена").clicked()
                && let Some(t) = platform::clipboard_text()
            {
                label.push_str(t.trim_end_matches(['\n', '\r']));
            }
            a.label = (!label.is_empty()).then_some(label);
        }));
        scoped(ui, "icon", |ui| ui.horizontal(|ui| {
            ui.label("Значок в углу:");
            if ui.button(icon_button_text(a.icon.as_deref())).clicked() {
                *want_icon = true;
            }
            if a.icon.is_some() && ui.small_button("✕").on_hover_text("Убрать значок").clicked() {
                a.icon = None;
            }
        }));
    }
    // Пустое поле для ввода — только на экране: в модели пустое действие остаётся пустым,
    // иначе простой просмотр кнопки считался бы правкой.
    if a.steps.len() == 1 && a.steps[0].is_empty() {
        a.steps.clear();
    }
    ui.add_space(4.0);
    ui.collapsing("Что можно написать", |ui| {
        ui.label("ctrl+c, shift+f5, enter, a — клавиши и сочетания (буква и цифра зависят от раскладки)\nб, ю, «,», «.», «;» — один вписанный знак печатается как есть, в любой раскладке (кнопка «Зависит от раскладки» делает его клавишей)\ntext:вс  — напечатать текст как есть, в любой раскладке\npaste:длинный текст — вставить через буфер обмена (Ctrl+V) сразу целиком: надёжнее text: для длинного текста на слабом компьютере; прежний текст буфера потом возвращается\n@, №, ~ — один знак не с клавиш: тоже текст\nmod:shift — на одно нажатие (двойное — фиксация)\ntoggle:ctrl — держать до повторного касания\nhold:space — держать, пока кнопку держат\npress:shift / release:shift — нажать и отпустить в цепочке\nwait:200 — пауза, мс\nrun:calc.exe — запустить команду\npanel:id, show:id, hide:id, switch:id — панели\nset:Имя — набор панелей\nlang — следующий язык, lang:prev — предыдущий, lang:ru / lang:en — конкретный\nscale:1.5 — масштаб панели, scale:1,1.5,2 — по кругу, scale:+ / scale:- — крупнее / мельче\npanels, menu, move, hide, edit — служебные\n\nНажмите на место действия (центр, свайп…) и затем клавишу на клавиатуре — она запишется сюда.");
    });
}

/// Сочетание по модификаторам и имени клавиши: `ctrl+shift+f5`.
fn combo_text(m: &egui::Modifiers, name: &str) -> String {
    let mut parts = Vec::new();
    if m.ctrl || m.mac_cmd {
        parts.push("ctrl");
    }
    if m.shift {
        parts.push("shift");
    }
    if m.alt {
        parts.push("alt");
    }
    parts.push(name);
    parts.join("+")
}

/// Клавиша, нажатая после выбора места действия: `Some(Some(шаг))` — записать, `Some(None)` — Esc,
/// `None` — клавиши ещё не было. Знаки берутся из текста (их символ — тот, что набран в своей
/// раскладке), служебные клавиши и сочетания с Ctrl/Alt — по имени.
fn captured_step(events: &[egui::Event], lang: Option<&str>) -> Option<Option<String>> {
    for e in events {
        match e {
            egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers, .. } => {
                let key = physical_key.unwrap_or(*key);
                if key == Key::Escape && !modifiers.any() {
                    return Some(None);
                }
                let Some(name) = key_name(key) else { continue };
                if modifiers.ctrl || modifiers.alt || modifiers.mac_cmd {
                    return Some(Some(combo_text(modifiers, name)));
                }
                // Служебная клавиша (Enter, F5, стрелка, пробел…): текста у неё нет.
                if name.chars().count() > 1 {
                    return Some(Some(combo_text(modifiers, name)));
                }
            }
            egui::Event::Text(t) if !t.is_empty() => {
                return Some(Some(pasted_step(t, lang)));
            }
            egui::Event::Copy => return Some(Some("ctrl+c".into())),
            egui::Event::Cut => return Some(Some("ctrl+x".into())),
            egui::Event::Paste(_) | egui::Event::PasteImage(_) => return Some(Some("ctrl+v".into())),
            _ => {}
        }
    }
    None
}

/// Шаг для одного набранного знака — чтобы кнопка показывала и печатала именно его:
/// латинская буква и цифра — клавиша (как буквы клавиатуры: следуют раскладке, работают с Ctrl),
/// буква языка `lang` на своей клавише — тоже клавиша, пробел — `space`, остальное (знаки, буквы
/// других раскладок: «б» на клавише «,») — текст, одинаковый в любой раскладке.
fn typed_step(c: char, lang: Option<&str>) -> String {
    if c == ' ' {
        return "space".into();
    }
    if c.is_ascii_alphanumeric() {
        return if c.is_ascii_uppercase() { format!("shift+{}", c.to_ascii_lowercase()) } else { c.to_string() };
    }
    let s = c.to_string();
    if let Some(l) = lang
        && let Ok(Action::Keys(vks)) = action::parse(&s)
        && let [vk] = vks[..]
    {
        if keys::char_for(vk, l, false, false).as_deref() == Some(s.as_str()) {
            return s.to_lowercase();
        }
        if keys::char_for(vk, l, true, false).as_deref() == Some(s.as_str()) {
            return format!("shift+{}", s.to_lowercase());
        }
    }
    symbol_step(&s)
}

/// Поле шага, в котором оказался один знак, — шаг для него (`typed_step`); иначе `None`.
fn single_char_step(step: &str, lang: Option<&str>) -> Option<String> {
    if step == " " {
        return Some("space".into());
    }
    let mut chars = step.trim().chars();
    let c = chars.next()?;
    chars.next().is_none().then(|| typed_step(c, lang))
}

/// Шаг из вставленного текста: один знак — как набранный, готовое действие — как есть, иначе — текст.
/// Шаг-текст (`text:`, `paste:` или уже с переносами строк): его поле многострочное.
fn text_step(step: &str) -> bool {
    let head: String = step.trim_start().chars().take(6).collect::<String>().to_lowercase();
    step.contains('\n') || head.starts_with("text:") || head.starts_with("paste:")
}

fn pasted_step(t: &str, lang: Option<&str>) -> String {
    let t = t.trim_end_matches(['\n', '\r']);
    if t.chars().count() == 1 {
        return single_char_step(t, lang).unwrap_or_else(|| typed_step(' ', lang));
    }
    if !t.contains('\n') && !t.trim().is_empty() && action::parse(t).is_ok() {
        return t.to_string();
    }
    format!("text:{t}")
}

/// Знак-текст (`text:б`, `б`), у которого есть своя клавиша: шаг-клавиша для него (символ по раскладке).
fn key_step_for_text(step: &str) -> Option<String> {
    let Ok(Action::Text(t)) = action::parse(step) else { return None };
    let mut chars = t.chars();
    let c = chars.next()?;
    if chars.next().is_some() || c.is_whitespace() {
        return None;
    }
    let s = c.to_lowercase().to_string();
    match action::parse(&s) {
        // Заглавная — та же клавиша с Shift.
        Ok(Action::Keys(vks)) if vks.len() == 1 && !keys::is_modifier(vks[0]) => {
            Some(if c.is_uppercase() { format!("shift+{s}") } else { s })
        }
        _ => None,
    }
}

/// Таблица частых знаков для действий: печатаются как текст, одинаково в любой раскладке.
const SYMBOLS: &[(&str, &str)] = &[
    ("Знаки", "@#№$€₽₴£¥¢%‰&*§¶©®™°±×÷≈≠≤≥∞√∑∆πµ¹²³½¼¾"),
    ("Кавычки и тире", "«»„“”‘’‚‹›—–‑…·•¡¿"),
    ("Скобки и прочее", "~`^|\\/_{}[]<>()!?:;'\""),
    ("Стрелки", "←→↑↓↔↕⇐⇒⇑⇓⇔↩↪↺↻"),
    ("Буквы", "ёЁїЇєЄіІґҐўЎßæœøåéèêçñüöä"),
    ("Значки", "✓✔✗✘★☆♥♦♣♠♪☺☹☐☑☒⌘⌥⇧⌫⏎"),
];

/// Окошко выбора знака: таблица, любой знак или код U+…, таблица символов Windows.
fn symbol_picker(ui: &mut egui::Ui) -> Option<String> {
    let mut chosen = None;
    ui.set_max_width(420.0);
    for (title, chars) in SYMBOLS {
        ui.weak(*title);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(3.0);
            for c in chars.chars() {
                let b = egui::Button::new(RichText::new(c.to_string()).size(17.0)).min_size(Vec2::new(28.0, 28.0));
                if ui.add(b).on_hover_text(format!("U+{:04X}", c as u32)).clicked() {
                    chosen = Some(c.to_string());
                }
            }
        });
    }
    ui.separator();
    let id = egui::Id::unique("symbol_picker_any");
    let mut any: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Любой:");
        ui.add(egui::TextEdit::singleline(&mut any).hint_text("знак или код U+2014").desired_width(130.0));
        // На телефоне меню «Вставить» у поля нет: знак из буфера обмена — этой кнопкой.
        if platform::PASTE_BUTTONS
            && ui.small_button("Из буфера").on_hover_text("Взять знак из буфера обмена Android").clicked()
            && let Some(t) = platform::clipboard_text()
        {
            any = t.trim_end_matches(['\n', '\r']).to_string();
        }
        let parsed = parse_symbol(&any);
        let text = format!("Вставить {}", parsed.as_deref().unwrap_or(""));
        if ui.add_enabled(parsed.is_some(), egui::Button::new(text)).clicked() {
            chosen = parsed;
        }
    });
    ui.data_mut(|d| d.insert_temp(id, any));
    if cfg!(windows) && ui.button("Таблица символов Windows…").on_hover_text("Найдите знак, нажмите «Копировать» и вставьте его (Ctrl+V) в поле «Любой»").clicked() {
        let _ = std::process::Command::new("charmap.exe").spawn();
    }
    if chosen.is_some() {
        ui.close();
    }
    chosen
}

/// Знак из поля «Любой»: сам знак (или несколько) либо код `U+2014` / `0x2014`.
fn parse_symbol(s: &str) -> Option<String> {
    let t = s.trim();
    let hex = t.strip_prefix("U+").or_else(|| t.strip_prefix("u+")).or_else(|| t.strip_prefix("0x"));
    if let Some(h) = hex {
        return u32::from_str_radix(h, 16).ok().and_then(char::from_u32).map(String::from);
    }
    (!t.is_empty()).then(|| t.to_string())
}

/// Шаг действия для знака: просто знак, если он и так текст («@»), иначе `text:` (у «[» или «1»
/// есть своя клавиша, и без `text:` знак зависел бы от раскладки).
fn symbol_step(c: &str) -> String {
    match action::parse(c) {
        Ok(Action::Text(t)) if t == c => c.to_string(),
        _ => format!("text:{c}"),
    }
}

const TEMPLATES: &[(&str, &str)] = &[
    ("text:", "Напечатать текст"),
    ("paste:", "Вставить текст сразу (через буфер обмена)"),
    ("mod:shift", "Модификатор на одно нажатие"),
    ("toggle:ctrl", "Держать до повторного касания"),
    ("hold:space", "Держать, пока кнопку держат"),
    ("panel:", "Показать или спрятать панель"),
    ("switch:", "Заменить панель другой"),
    ("set:", "Включить набор панелей"),
    ("run:", "Запустить программу или команду"),
    ("wait:200", "Пауза"),
    ("lang", "Следующий язык"),
    ("lang:prev", "Предыдущий язык"),
    ("lang:en", "Конкретный язык (en, ru, uk…)"),
    ("panels", "Спрятать / вернуть панели"),
    ("floating", "Плавающие панели вкл/выкл (Android)"),
    ("menu", "Меню программы"),
    ("move", "Перетаскивать панель (для долгого)"),
    ("edit", "Открыть редактор этой панели"),
    ("scale:1,1.5,2", "Масштаб панели: 100% → 150% → 200%"),
    ("scale:+", "Панель крупнее"),
    ("scale:-", "Панель мельче"),
];

const POPULAR_ICONS: &[(u32, &str)] = &[
    (0xE8C8, "Копировать"),
    (0xE77F, "Вставить"),
    (0xE8C6, "Вырезать"),
    (0xE8B3, "Выделить всё"),
    (0xE7A7, "Отменить"),
    (0xE7A6, "Повторить"),
    (0xE74E, "Сохранить"),
    (0xE74D, "Удалить"),
    (0xE721, "Поиск"),
    (0xE8A3, "Увеличить"),
    (0xE71F, "Уменьшить"),
    (0xE70F, "Карандаш"),
    (0xE771, "Кисть"),
    (0xE75C, "Ластик"),
    (0xE7AD, "Повернуть"),
    (0xE7A8, "Обрезать"),
    (0xE8DD, "Жирный"),
    (0xE8DB, "Курсив"),
    (0xE8DC, "Подчёркнутый"),
    (0xE710, "Добавить"),
    (0xE738, "Убрать"),
    (0xE8FB, "Готово"),
    (0xE711, "Отмена"),
    (0xE72B, "Назад"),
    (0xE72A, "Вперёд"),
    (0xE70E, "Вверх"),
    (0xE70D, "Вниз"),
    (0xE72C, "Обновить"),
    (0xE768, "Играть"),
    (0xE769, "Пауза"),
    (0xE892, "Предыдущий"),
    (0xE893, "Следующий"),
    (0xE767, "Громкость"),
    (0xE74F, "Без звука"),
    (0xE765, "Клавиатура"),
    (0xE713, "Настройки"),
    (0xE80F, "Домой"),
    (0xE715, "Почта"),
    (0xE71B, "Ссылка"),
    (0xE8B7, "Папка"),
    (0xE8EF, "Калькулятор"),
    (0xE722, "Камера"),
    (0xE749, "Печать"),
    (0xE718, "Закрепить"),
    (0xE72E, "Замок"),
];

/// Короткая подпись действия для холста и кнопок — как на настоящей панели (буквы латиницей).
/// Шаг, каким он сработал бы с нажатым Shift: действия слоя Shift выполняются с отпущенным Shift,
/// поэтому к сочетаниям клавиш он дописывается явно (текст и команды остаются как есть).
fn with_shift(step: &str) -> String {
    let t = step.trim();
    match action::parse(t) {
        Ok(Action::Keys(vks)) if !t.to_lowercase().starts_with("vk:") && !vks.iter().any(|&v| matches!(v, 0x10 | 0xA0 | 0xA1)) => {
            format!("shift+{t}")
        }
        _ => step.to_string(),
    }
}

/// Унаследованное слоем Shift из слоя без Shift выполняется с нажатым Shift.
fn held_shift(sel: &LayerSel, from: &LayerSel) -> bool {
    sel.shift && !from.shift
}

/// Подпись действия для холста и кнопок мест; `held` — сработает с нажатым Shift.
fn act_text(a: &Act, held: bool) -> String {
    if let Some(l) = a.label.as_ref().filter(|l| !l.is_empty()) {
        return l.clone();
    }
    if held {
        short(&a.steps.iter().map(|s| with_shift(s)).collect::<Vec<_>>())
    } else {
        short(&a.steps)
    }
}

/// Символ клавиши в раскладке предпросмотра (с Shift или без); `None` — служебная клавиша или раскладки нет.
fn preview_char(vk: u16, shift: bool) -> Option<String> {
    let h = PREVIEW.get();
    if h == 0 || !keys::is_char_key(vk) || keys::name_label(vk).is_some() {
        return None;
    }
    // Как на панели: без Shift — строчная, с Shift — заглавная или знак.
    Some(platform::layout_char(h, vk, shift))
}

/// Что шаг-клавиша (или Shift+клавиша) печатает в каждой раскладке Windows и есть ли в нём Shift;
/// пусто — не такой шаг.
fn layout_variants(step: &str) -> (bool, Vec<(String, String)>) {
    let Ok(Action::Keys(vks)) = action::parse(step) else { return (false, Vec::new()) };
    let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
    let [vk] = rest.as_slice() else { return (false, Vec::new()) };
    if !mods.iter().all(|&m| keys::is_shift(m)) || !keys::is_char_key(*vk) || keys::name_label(*vk).is_some() {
        return (false, Vec::new());
    }
    let shift = !mods.is_empty();
    let variants = LAYOUTS.with_borrow(|layouts| {
        layouts
            .iter()
            .map(|(lang, h)| (lang.clone(), platform::layout_char(*h, *vk, shift)))
            .collect()
    });
    (shift, variants)
}

fn short(steps: &[String]) -> String {
    let Some(first) = steps.iter().map(|s| s.trim()).find(|s| !s.is_empty()) else { return String::new() };
    let s = pretty(first);
    let more = if steps.iter().filter(|s| !s.trim().is_empty()).count() > 1 { " …" } else { "" };
    let s: String = s.chars().take(14).collect();
    format!("{s}{more}")
}

fn pretty(step: &str) -> String {
    let one = |vk: u16| {
        let l = keys::latin_label(vk);
        if l == "Space" { "␣".to_string() } else { l }
    };
    let combo = |vks: &[u16]| -> String {
        if let [vk] = vks {
            return preview_char(*vk, false).unwrap_or_else(|| one(*vk));
        }
        let (mods, rest): (Vec<u16>, Vec<u16>) = vks.iter().partition(|&&k| keys::is_modifier(k));
        // Shift+2 — это «@» (в раскладке предпросмотра).
        if mods.iter().all(|&m| keys::is_shift(m))
            && let [vk] = rest.as_slice()
            && let Some(c) = preview_char(*vk, true)
        {
            return c;
        }
        let prefix: String = mods.iter().map(|&m| keys::short_modifier(m)).collect();
        format!("{prefix}{}", rest.iter().map(|&k| one(k)).collect::<Vec<_>>().join("+"))
    };
    match action::parse(step) {
        Ok(Action::Keys(v) | Action::Hold(v) | Action::Press(v) | Action::Release(v)) => combo(&v),
        Ok(Action::Sticky(vk) | Action::Toggle(vk)) => one(vk),
        // Один знак — как на панели, без кавычек; слово — в кавычках, чтобы было видно, что это текст.
        Ok(Action::Text(t)) if t.trim().chars().count() == 1 => t.trim().to_string(),
        Ok(Action::Text(t)) => format!("«{}»", t.trim()),
        Ok(Action::Paste(t)) => format!("вставить «{}»", t.trim()),
        Ok(Action::Language(Lang::Next)) => "Язык▸".into(),
        Ok(Action::Language(Lang::Prev)) => "◂Язык".into(),
        Ok(Action::Language(Lang::Code(c))) => c,
        Ok(Action::TogglePanels) => "⌨".into(),
        Ok(Action::Menu) => "☰".into(),
        Ok(Action::Move) => "✥".into(),
        Ok(Action::HideSelf) => "✕".into(),
        Ok(Action::Edit) => "✎".into(),
        Ok(Action::Scale(_)) => "🔍".into(),
        Ok(Action::Quit) => "⏻".into(),
        Ok(Action::Floating) => "⧉".into(),
        Ok(Action::Nothing) => "нет".into(),
        Ok(Action::Wait(ms)) => format!("⏱{ms}"),
        Ok(Action::Run(c)) => format!("▶ {c}"),
        Ok(Action::PanelToggle(id) | Action::PanelShow(id) | Action::PanelHide(id) | Action::Switch(id) | Action::Set(id)) => id,
        Err(_) => step.to_string(),
    }
}

/// Где на кнопке подпись свайпа.
fn slot_anchor(slot: Slot, r: Rect) -> (Align2, Pos2) {
    match slot {
        Slot::N => (Align2::CENTER_TOP, r.center_top()),
        Slot::NE => (Align2::RIGHT_TOP, r.right_top()),
        Slot::E => (Align2::RIGHT_CENTER, r.right_center()),
        Slot::SE => (Align2::RIGHT_BOTTOM, r.right_bottom()),
        Slot::S => (Align2::CENTER_BOTTOM, r.center_bottom()),
        Slot::SW => (Align2::LEFT_BOTTOM, r.left_bottom()),
        Slot::W => (Align2::LEFT_CENTER, r.left_center()),
        _ => (Align2::LEFT_TOP, r.left_top()),
    }
}

/// Клавиша egui → имя в настройках.
fn key_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::ArrowDown => "down",
        Key::ArrowLeft => "left",
        Key::ArrowRight => "right",
        Key::ArrowUp => "up",
        Key::Escape => "esc",
        Key::Tab => "tab",
        Key::Backspace => "backspace",
        Key::Enter => "enter",
        Key::Space => "space",
        Key::Insert => "insert",
        Key::Delete => "delete",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pgup",
        Key::PageDown => "pgdn",
        Key::Comma => ",",
        Key::Minus => "-",
        Key::Period => ".",
        Key::Equals | Key::Plus => "=",
        Key::Semicolon => ";",
        Key::Backslash => "\\",
        Key::Slash => "/",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Backtick => "`",
        Key::Quote => "'",
        Key::MediaPlayPause => "play",
        Key::MediaTrackNext => "next",
        Key::MediaTrackPrevious => "prev",
        Key::AudioVolumeMute => "mute",
        Key::AudioVolumeDown => "voldown",
        Key::AudioVolumeUp => "volup",
        k => {
            let name = k.name();
            let ok = (name.len() == 1 && name.chars().all(|c| c.is_ascii_alphanumeric()))
                || (name.starts_with('F') && name[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
            if !ok {
                return None;
            }
            return Some(match name {
                "F1" => "f1",
                "F2" => "f2",
                "F3" => "f3",
                "F4" => "f4",
                "F5" => "f5",
                "F6" => "f6",
                "F7" => "f7",
                "F8" => "f8",
                "F9" => "f9",
                "F10" => "f10",
                "F11" => "f11",
                "F12" => "f12",
                "F13" => "f13",
                "F14" => "f14",
                "F15" => "f15",
                "F16" => "f16",
                "F17" => "f17",
                "F18" => "f18",
                "F19" => "f19",
                "F20" => "f20",
                "F21" => "f21",
                "F22" => "f22",
                "F23" => "f23",
                "F24" => "f24",
                // Буквы и цифры: в файле — строчными.
                n => LOWER.iter().find(|(u, _)| *u == n).map(|(_, l)| *l).unwrap_or("?"),
            });
        }
    })
}

const LOWER: &[(&str, &str)] = &[
    ("A", "a"), ("B", "b"), ("C", "c"), ("D", "d"), ("E", "e"), ("F", "f"), ("G", "g"), ("H", "h"), ("I", "i"),
    ("J", "j"), ("K", "k"), ("L", "l"), ("M", "m"), ("N", "n"), ("O", "o"), ("P", "p"), ("Q", "q"), ("R", "r"),
    ("S", "s"), ("T", "t"), ("U", "u"), ("V", "v"), ("W", "w"), ("X", "x"), ("Y", "y"), ("Z", "z"), ("0", "0"),
    ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8"), ("9", "9"),
];

/// Копирует картинку в папку `icons` настроек и возвращает путь для поля `icon` (`icons/имя.png`).
fn import_icon_file(dir: &Path, src: &Path) -> Result<String, String> {
    let icons = dir.join("icons");
    std::fs::create_dir_all(&icons).map_err(|e| e.to_string())?;
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("нет имени файла")?;
    // Уже лежит в icons — просто ссылаемся на него.
    if src.parent().is_some_and(|p| p.canonicalize().ok() == icons.canonicalize().ok()) {
        return Ok(format!("icons/{name}"));
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) => (s.to_string(), format!(".{e}")),
        None => (name.clone(), String::new()),
    };
    let bytes = std::fs::read(src).map_err(|e| e.to_string())?;
    for n in 1.. {
        let file = if n == 1 { name.clone() } else { format!("{stem}-{n}{ext}") };
        let dst = icons.join(&file);
        match std::fs::read(&dst) {
            Ok(existing) if existing == bytes => return Ok(format!("icons/{file}")),
            Ok(_) => continue,
            Err(_) => {
                std::fs::write(&dst, &bytes).map_err(|e| e.to_string())?;
                return Ok(format!("icons/{file}"));
            }
        }
    }
    unreachable!()
}

/// Подпись кнопки выбора значка: сам значок, имя картинки или «выбрать…».
fn icon_button_text(icon: Option<&str>) -> RichText {
    match icon.and_then(config::parse_icon) {
        Some(Icon::Glyph(c)) => RichText::new(c.to_string()).family(icon_family()).size(20.0),
        Some(Icon::Image(p)) => RichText::new(format!("🖼 {}", p.rsplit(['/', '\\']).next().unwrap_or(&p))),
        None => RichText::new("выбрать…"),
    }
}

/// Значок на холсте: символ шрифта значков или картинка (из папки настроек), по центру `center`.
#[allow(clippy::too_many_arguments)]
fn draw_icon_egui(
    painter: &egui::Painter,
    textures: &mut HashMap<String, Option<(egui::TextureHandle, bool)>>,
    ctx: &egui::Context,
    dir: &Path,
    icon: &str,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    match config::parse_icon(icon) {
        Some(Icon::Glyph(c)) => {
            painter.text(center, Align2::CENTER_CENTER, c, FontId::new(size.max(1.0), icon_family()), color);
        }
        Some(Icon::Image(path)) => {
            let tex = textures
                .entry(path.clone())
                .or_insert_with(|| {
                    // Одноцветный SVG — белым, а цвет даёт оттенок при рисовании (как у значков шрифта).
                    let ((w, h, px), tinted) = if icons::is_svg(&path) {
                        icons::svg_rgba(&dir.join(&path), 256.0, 256.0, Some([255, 255, 255]))?
                    } else {
                        (icons::load_rgba(&dir.join(&path))?, false)
                    };
                    let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                    // С mip-уровнями: крупная картинка на маленькой кнопке сжимается без «лесенки».
                    let opts = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
                    Some((ctx.load_texture(path.clone(), img, opts), tinted))
                })
                .clone();
            let Some((tex, tinted)) = tex else {
                painter.text(center, Align2::CENTER_CENTER, "?", FontId::proportional(size.max(1.0)), color);
                return;
            };
            let [w, h] = tex.size();
            let k = size / w.max(h).max(1) as f32;
            let rect = Rect::from_center_size(center, Vec2::new(w as f32 * k, h as f32 * k));
            painter.image(tex.id(), rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), if tinted { color } else { Color32::WHITE });
        }
        None => {}
    }
}

/// Названия значков Segoe Fluent Icons (код и английское имя) — для поиска.
const ICON_NAMES: &str = include_str!("icon_names.txt");

/// Русские слова для поиска значков → части английских названий.
const RU_ICON_WORDS: &[(&str, &str)] = &[
    ("копир", "copy"), ("встав", "paste"), ("выреза", "cut"), ("выдел", "select"), ("отмен", "undo|cancel"),
    ("повтор", "redo|repeat"), ("сохран", "save"), ("удал", "delete"), ("корзин", "delete|recycle"), ("поиск", "search|find"),
    ("найти", "find|search"), ("увелич", "zoomin|zoom"), ("уменьш", "zoomout"), ("масштаб", "zoom"), ("каранд", "pencil|edit"),
    ("ручк", "pen|edit"), ("перо", "pen|ink"), ("кист", "brush|paint"), ("ласт", "erase"), ("рисов", "draw|paint|ink"),
    ("поворот", "rotate"), ("поверн", "rotate"), ("обрез", "crop"), ("отраз", "flip"), ("жирн", "bold"), ("курсив", "italic"),
    ("подчер", "underline"), ("шрифт", "font"), ("текст", "font|text"), ("список", "list|bullet"), ("выравн", "align"),
    ("плюс", "add"), ("добав", "add"), ("минус", "remove"), ("убра", "remove"), ("готов", "accept|checkmark|completed"),
    ("галоч", "checkmark|accept"), ("крест", "cancel|clear|close"), ("закры", "close|chromeclose"), ("назад", "back"),
    ("вперед", "forward"), ("вперёд", "forward"), ("вверх", "up"), ("вниз", "down"), ("влево", "left"), ("вправо", "right"),
    ("стрел", "arrow|chevron|caret"), ("обнов", "refresh|sync"), ("играть", "play"), ("воспроиз", "play"), ("пауз", "pause"),
    ("стоп", "stop"), ("следующ", "next"), ("предыдущ", "previous"), ("громк", "volume"), ("звук", "volume|speaker|audio"),
    ("тиш", "mute"), ("музык", "music|audio"), ("видео", "video"), ("камер", "camera"), ("фото", "photo|picture|camera"),
    ("картин", "picture|photo|image"), ("клавиат", "keyboard"), ("мыш", "mouse"), ("настрой", "setting"), ("шестер", "setting"),
    ("дом", "home"), ("почт", "mail"), ("письм", "mail"), ("ссылк", "link"), ("папк", "folder"), ("файл", "document|page|file"),
    ("документ", "document"), ("калькул", "calculator"), ("печат", "print"), ("принтер", "print"), ("закреп", "pin"),
    ("замок", "lock"), ("заблок", "lock|blocked"), ("ключ", "permission|key"), ("календ", "calendar"), ("час", "clock|time"),
    ("время", "clock|time"), ("будильн", "alarm"), ("человек", "contact|people|person"), ("пользоват", "contact|person"),
    ("сердц", "heart"), ("звезд", "favorite|star"), ("избран", "favorite"), ("флаг", "flag"), ("язык", "language|globe|keyboard"),
    ("глобус", "globe|world"), ("мир", "globe|world"), ("облак", "cloud"), ("загруз", "download|upload"), ("скача", "download"),
    ("свет", "brightness|light"), ("ярк", "brightness"), ("солн", "sunny|brightness"), ("лун", "moon|quiet"), ("инфо", "info"),
    ("вопрос", "help|unknown"), ("справк", "help"), ("предупр", "warning"), ("ошибк", "error"), ("сообщ", "message|chat"),
    ("чат", "chat|message"), ("микроф", "microphone"), ("наушн", "headphone"), ("динам", "speaker|volume"), ("телефон", "phone"),
    ("сеть", "network|wifi"), ("батар", "battery"), ("питан", "power"), ("выключ", "power|shutdown"), ("экран", "screen|display|monitor"),
    ("монитор", "display|monitor|tv"), ("окн", "window"), ("меню", "menu|more"), ("карт", "map"), ("место", "location|pin|map"),
    ("магаз", "shop|store"), ("корзинка", "shopping"), ("подарок", "gift"), ("игр", "game"), ("лампоч", "lightbulb"),
    ("молни", "lightning|flash"), ("вспыш", "flash"), ("линейк", "ruler"), ("сетк", "grid|tiles"), ("слои", "layer|stack"),
    ("слой", "layer"), ("цвет", "color"), ("палитр", "color|palette"), ("пипетк", "eyedropper|color"), ("заливк", "fill|bucket"),
    ("форм", "shape"), ("квадрат", "square|checkbox"), ("круг", "circle|radio"), ("рамк", "frame|border"), ("таблиц", "table|grid"),
    ("код", "code"), ("терминал", "commandprompt|console"), ("консол", "commandprompt"), ("смайл", "emoji"), ("лайк", "like"),
    ("отправ", "send"), ("поделит", "share"), ("скрепк", "attach"), ("вложен", "attach"), ("скриншот", "screenshot|camera"),
    ("перемест", "move|drag"), ("тащ", "drag"), ("развер", "fullscreen|maximize"), ("сверн", "minimize"), ("полный экран", "fullscreen"),
];

/// Подходит ли значок под запрос: код, английское название или русское слово.
fn icon_matches(query: &str, code: u32, name: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    if format!("{code:04x}").contains(&q) || name.contains(&q) {
        return true;
    }
    RU_ICON_WORDS
        .iter()
        .filter(|(ru, _)| ru.starts_with(&q) || q.starts_with(ru))
        .any(|(_, en)| en.split('|').any(|e| name.contains(e)))
}
// --- Настройки ---------------------------------------------------------------------------------

/// settings.toml: значения для виджетов и сам документ, чтобы сохранять комментарии.
struct SettingsDoc {
    path: PathBuf,
    doc: DocumentMut,
    values: Settings,
    last: Option<String>,
    dirty_at: Option<Instant>,
    error: Option<String>,
    sets: Vec<(String, Vec<String>)>,
    new_set: String,
    /// Когда файл менялся в последний раз (записан нами или прочитан): поменяли снаружи — перечитать.
    mtime: Option<std::time::SystemTime>,
    /// Языки Android строкой «EN, RU» — как их набирают.
    #[cfg(not(windows))]
    langs_text: String,
    /// Поле «Попробуйте здесь» (Android).
    try_text: String,
    /// Спросить, прежде чем вернуть стандартные панели (Android).
    confirm_reset: bool,
    /// Проигрыватель для кнопки ▶ (держится, пока звучит).
    #[cfg(windows)]
    preview: Option<sound::Player>,
    /// Раздел «Обновления».
    updates: UpdatesUi,
    /// Открытый раздел и строка поиска.
    view: SettingsView,
}

/// Разделы вкладки «Настройки».
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SetSection {
    #[cfg(not(windows))]
    Android,
    Gestures,
    Input,
    Caret,
    Sound,
    Look,
    Colors,
    Updates,
}

impl Default for SetSection {
    /// Первый раздел: на Android — включение клавиатуры, на Windows — жесты.
    fn default() -> Self {
        Self::ALL[0]
    }
}

impl SetSection {
    #[cfg(windows)]
    const ALL: [SetSection; 7] = [Self::Gestures, Self::Input, Self::Caret, Self::Sound, Self::Look, Self::Colors, Self::Updates];
    #[cfg(not(windows))]
    const ALL: [SetSection; 8] =
        [Self::Android, Self::Gestures, Self::Input, Self::Caret, Self::Sound, Self::Look, Self::Colors, Self::Updates];

    fn title(self) -> &'static str {
        match self {
            #[cfg(not(windows))]
            Self::Android => "Клавиатура Android",
            Self::Gestures => "Жесты",
            Self::Input => "Ввод и панели",
            Self::Caret => "Значок у курсора",
            Self::Sound => "Звук",
            Self::Look => "Вид",
            Self::Colors => "Цвета",
            Self::Updates => "Обновления",
        }
    }
}

#[derive(Default)]
struct SettingsView {
    section: SetSection,
    search: String,
}

/// Для поиска: без регистра, «ё» как «е».
fn norm(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

/// Строки раздела настроек: подпись слева, поле справа. При поиске строка показывается, если запрос
/// есть в подписи, в `extra` (текст галочки и т.п.) или в названии раздела; заголовок раздела —
/// перед первой показанной строкой.
struct Rows<'q> {
    q: &'q str,
    title: &'static str,
    all: bool,
    headed: bool,
}

impl<'q> Rows<'q> {
    /// Ширина подписей: на телефоне уже, чтобы полю хватило места (подпись переносится).
    const LABEL_WIDTH: f32 = if cfg!(windows) { 290.0 } else { 150.0 };

    fn new(q: &'q str, title: &'static str) -> Self {
        Rows { q, title, all: q.is_empty() || norm(title).contains(q), headed: false }
    }

    fn head(&mut self, ui: &mut egui::Ui) {
        if !self.headed {
            if !self.q.is_empty() {
                ui.add_space(12.0);
            }
            ui.heading(self.title);
            ui.add_space(4.0);
            self.headed = true;
        }
    }

    fn row(&mut self, ui: &mut egui::Ui, label: &str, extra: &str, add: impl FnOnce(&mut egui::Ui)) {
        if !self.all && !norm(label).contains(self.q) && !norm(extra).contains(self.q) {
            return;
        }
        self.head(ui);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(Self::LABEL_WIDTH, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(Self::LABEL_WIDTH);
                ui.add(egui::Label::new(label).wrap());
            });
            add(ui);
        });
        ui.add_space(2.0);
    }

    fn shown(&self) -> bool {
        self.headed
    }
}

/// Раздел «Обновления»: идущая проверка и её итог.
#[derive(Default)]
struct UpdatesUi {
    /// Проверку при открытии редактора уже решали.
    started: bool,
    checking: Option<std::sync::mpsc::Receiver<Result<update::Release, String>>>,
    result: Option<Result<update::Release, String>>,
    /// Новая версия, о которой напомнить (не пропущена): кнопка вверху окна.
    notice: Option<String>,
    /// Прокрутить «Настройки» к разделу (нажали кнопку вверху).
    reveal: bool,
    /// Нажали «Скачать» — показать, что делать дальше.
    downloaded: bool,
    skipped: bool,
}

impl UpdatesUi {
    /// Каждый кадр. При открытии редактора: на Android — проверка раз в сутки (если не выключена),
    /// на Windows её делает сама программа (трей), а здесь — только подробности, если она нашла
    /// новую версию. Потом — забрать ответ фоновой проверки.
    fn tick(&mut self, ctx: &egui::Context, dir: &Path, auto: bool) {
        if !self.started {
            self.started = true;
            let st = update::UpdateState::load(dir);
            let known = update::newer(&st.latest, update::VERSION) && st.skip != st.latest;
            if known || (cfg!(not(windows)) && auto && st.due()) {
                self.start(ctx);
            }
        }
        if let Some(r) = self.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.notice = None;
            if let Ok(rel) = &r {
                let st = update::UpdateState::found(dir, rel);
                if rel.is_newer() && st.skip != rel.tag {
                    self.notice = Some(update::label(&rel.tag));
                }
            }
            self.result = Some(r);
            self.checking = None;
        }
    }

    /// Спросить GitHub в фоне; итог заберёт следующая отрисовка.
    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::latest());
            ctx.request_repaint();
        });
        self.checking = Some(rx);
        self.result = None;
        self.downloaded = false;
        self.skipped = false;
    }
}

fn mtime(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl SettingsDoc {
    fn load(dir: &Path) -> SettingsDoc {
        let path = dir.join("settings.toml");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let (doc, values, error) = match (text.parse::<DocumentMut>(), toml::from_str::<Settings>(&text)) {
            (Ok(doc), Ok(values)) => (doc, values, None),
            (Ok(doc), Err(e)) => (doc, Settings::default(), Some(format!("settings.toml: {e}"))),
            (Err(e), _) => (DocumentMut::new(), Settings::default(), Some(format!("settings.toml: {e}"))),
        };
        let sets = values.sets.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        #[cfg(not(windows))]
        let langs_text = values.android.langs.join(", ");
        let mut s = SettingsDoc {
            mtime: mtime(&path),
            path,
            doc,
            values,
            last: None,
            dirty_at: None,
            error,
            sets,
            new_set: String::new(),
            #[cfg(not(windows))]
            langs_text,
            try_text: String::new(),
            confirm_reset: false,
            #[cfg(windows)]
            preview: None,
            updates: UpdatesUi::default(),
            view: SettingsView::default(),
        };
        s.last = Some(s.render());
        s
    }

    fn render(&mut self) -> String {
        let v = &self.values;
        let d = &mut self.doc;
        d["font"] = toml_edit::value(v.font.as_str());
        d["bold"] = toml_edit::value(v.bold);
        let nums: [(&str, f64); 7] = [
            ("swipe_distance", v.swipe_distance as f64),
            ("swipe_distance_touch", v.swipe_distance_touch as f64),
            ("long_press_ms", v.long_press_ms as f64),
            ("repeat_interval_ms", v.repeat_interval_ms as f64),
            ("double_tap_ms", v.double_tap_ms as f64),
            ("slide_step", v.slide_step as f64),
            ("circle_degrees", v.circle_degrees as f64),
        ];
        for (k, n) in nums {
            let r = (n * 100.0).round() / 100.0;
            d[k] = if r.fract() == 0.0 { toml_edit::value(r as i64) } else { toml_edit::value(r) };
        }
        d["circles"] = toml_edit::value(v.circles);
        d["auto_shift"] = toml_edit::value(v.auto_shift);
        d["snap"] = toml_edit::value(v.snap);
        d["pen_windows_gestures"] = toml_edit::value(v.pen_windows_gestures);
        d["check_updates"] = toml_edit::value(v.check_updates);
        d["sound"] = toml_edit::value(v.sound);
        d["sound_volume"] = toml_edit::value(v.sound_volume as i64);
        for (k, s) in [("sound_key", &v.sound_key), ("sound_delete", &v.sound_delete), ("sound_system", &v.sound_system)] {
            if s.is_empty() {
                d.remove(k);
            } else {
                d[k] = toml_edit::value(s.as_str());
            }
        }
        d["caret_icon"] = toml_edit::value(v.caret_icon);
        d["caret_icon_timeout"] = toml_edit::value(((v.caret_icon_timeout as f64) * 10.0).round() / 10.0);
        d["caret_icon_panel"] = toml_edit::value(v.caret_icon_panel.as_str());
        d["caret_panel_near"] = toml_edit::value(v.caret_panel_near);
        d["caret_icon_size"] = toml_edit::value(v.caret_icon_size.round() as i64);
        if !d.contains_key("theme") {
            d["theme"] = toml_edit::table();
        }
        let t = &v.theme;
        let colors = [
            ("background", t.background),
            ("key", t.key),
            ("key_accent", t.key_accent),
            ("key_hover", t.key_hover),
            ("key_pressed", t.key_pressed),
            ("key_latched", t.key_latched),
            ("key_locked", t.key_locked),
            ("text", t.text),
            ("text_pressed", t.text_pressed),
            ("hint", t.hint),
            ("hint_active", t.hint_active),
            ("border", t.border),
        ];
        for (k, c) in colors {
            d["theme"][k] = toml_edit::value(hex(color32(c)));
        }
        d["theme"]["radius"] = toml_edit::value(((t.radius as f64) * 100.0).round() / 100.0);
        // [android] — на Android всегда, на Windows — только если раздел уже есть в файле.
        if cfg!(not(windows)) || d.contains_key("android") {
            if !d.contains_key("android") {
                d["android"] = toml_edit::table();
            }
            let a = &v.android;
            d["android"]["langs"] = toml_edit::value(a.langs.iter().map(String::as_str).collect::<toml_edit::Array>());
            d["android"]["height"] = toml_edit::value(a.height as i64);
            d["android"]["floating"] = toml_edit::value(a.floating);
            d["android"]["vibrate"] = toml_edit::value(a.vibrate);
            d["android"]["numpad_auto"] = toml_edit::value(a.numpad_auto);
            d["android"]["start_panel"] = toml_edit::value(a.start_panel.as_str());
            d["android"]["keyboard_on_focus"] = toml_edit::value(a.keyboard_on_focus);
        }
        // Наборы: таблица целиком из списка в редакторе.
        let mut sets = toml_edit::Table::new();
        for (name, ids) in &self.sets {
            if !name.trim().is_empty() {
                sets[name.trim()] = toml_edit::value(ids.iter().map(String::as_str).collect::<toml_edit::Array>());
            }
        }
        if sets.is_empty() {
            d.remove("sets");
        } else {
            d["sets"] = toml_edit::Item::Table(sets);
        }
        d.to_string()
    }

    fn track(&mut self) {
        // Файл поменяли снаружи (клавиатура — плавающий режим, копирование настроек), а своих
        // несохранённых правок нет: перечитать, иначе следующее сохранение затрёт чужое.
        if self.dirty_at.is_none() && mtime(&self.path) != self.mtime {
            let dir = self.path.parent().map(Path::to_path_buf).unwrap_or_default();
            let try_text = std::mem::take(&mut self.try_text);
            let updates = std::mem::take(&mut self.updates);
            let view = std::mem::take(&mut self.view);
            *self = SettingsDoc::load(&dir);
            self.try_text = try_text;
            self.updates = updates;
            self.view = view;
            return;
        }
        let text = self.render();
        if self.last.as_ref() != Some(&text) {
            self.last = Some(text);
            self.dirty_at = Some(Instant::now());
        }
    }

    fn flush(&mut self) {
        if self.dirty_at.take().is_none() {
            return;
        }
        let Some(text) = self.last.clone() else { return };
        match toml::from_str::<Settings>(&text) {
            Ok(_) => match std::fs::write(&self.path, &text) {
                Ok(()) => {
                    self.error = None;
                    self.mtime = mtime(&self.path);
                }
                Err(e) => self.error = Some(format!("settings.toml: {e}")),
            },
            Err(e) => self.error = Some(format!("settings.toml не сохранён: {e}")),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, panels: &[(String, String)], dir: &Path) {
        // Пришли по кнопке «Доступна версия…» — сразу раздел «Обновления».
        if self.updates.reveal {
            self.view.section = SetSection::Updates;
            self.view.search.clear();
        }
        egui::Panel::top("settings_sections").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.view.search).hint_text("🔍 Поиск по настройкам").desired_width(200.0));
                if !self.view.search.is_empty() && ui.small_button("✕").on_hover_text("Очистить поиск").clicked() {
                    self.view.search.clear();
                }
                ui.separator();
                let searching = !self.view.search.trim().is_empty();
                for sec in SetSection::ALL {
                    let on = !searching && self.view.section == sec;
                    if ui.selectable_label(on, sec.title()).clicked() {
                        self.view.section = sec;
                        self.view.search.clear();
                    }
                }
            });
            ui.add_space(4.0);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let q = norm(self.view.search.trim());
                let mut found = false;
                for sec in SetSection::ALL {
                    if q.is_empty() && sec != self.view.section {
                        continue;
                    }
                    found |= self.section_ui(ui, sec, &q, panels, dir);
                }
                if !q.is_empty() && !found {
                    ui.weak("Ничего не нашлось.");
                }
            });
        });
    }

    /// Один раздел настроек. При поиске (`q` не пустой) — только подходящие строки (или весь раздел,
    /// если подходит его название); возвращает, показано ли что-нибудь.
    fn section_ui(&mut self, ui: &mut egui::Ui, sec: SetSection, q: &str, panels: &[(String, String)], dir: &Path) -> bool {
        // Разделы целиком (не строками): ищутся по словам.
        let whole = |words: &[&str]| q.is_empty() || std::iter::once(sec.title()).chain(words.iter().copied()).any(|w| norm(w).contains(q));
        match sec {
            #[cfg(not(windows))]
            SetSection::Android => {
                if !whole(&[
                    "языки", "раскладки", "высота", "плавающие", "вибрация", "поле ввода", "открывать клавиатуру", "числа",
                    "numpad", "первая панель", "папка настроек", "apps data", "стрелка тачпада", "специальные возможности",
                    "взять настройки", "стандартные панели", "включить", "выбрать",
                ]) {
                    return false;
                }
                if !q.is_empty() {
                    ui.add_space(12.0);
                }
                self.android_ui(ui, panels, dir);
                true
            }
            SetSection::Updates => {
                if !whole(&["версия", "проверить", "проверять при запуске", "github", "скачать", "выпуск", "пропустить"]) {
                    return false;
                }
                if !q.is_empty() {
                    ui.add_space(12.0);
                }
                self.updates_ui(ui, dir);
                true
            }
            SetSection::Gestures => {
                let v = &mut self.values;
                let mut r = Rows::new(q, sec.title());
                r.row(ui, "Свайп пером или мышью: провести на", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.swipe_distance, 0.1..=1.5).text("клетки"));
                });
                r.row(ui, "Свайп пальцем: провести на", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.swipe_distance_touch, 0.1..=1.5).text("клетки"));
                });
                r.row(ui, "Долгое нажатие через", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.long_press_ms, 150..=1500).suffix(" мс"));
                });
                r.row(ui, "Автоповтор: пауза между повторами", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.repeat_interval_ms, 10..=300).suffix(" мс"));
                });
                r.row(ui, "Двойное касание Shift/Ctrl (фиксация)", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.double_tap_ms, 150..=800).suffix(" мс"));
                });
                r.row(ui, "Шаг слайдера", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.slide_step, 0.05..=1.0).text("клетки"));
                });
                r.row(ui, "Круговые жесты", "включены", |ui| {
                    ui.checkbox(&mut v.circles, "включены");
                });
                r.row(ui, "Круг засчитывается от", "градусов", |ui| {
                    ui.add(egui::Slider::new(&mut v.circle_degrees, 180.0..=540.0).suffix("°"));
                });
                r.shown()
            }
            SetSection::Input => {
                let v = &mut self.values;
                let mut r = Rows::new(q, sec.title());
                r.row(ui, "Заглавная сама", "Shift на новой строке и после «. », «? », «! »", |ui| {
                    ui.checkbox(&mut v.auto_shift, "Shift на новой строке и после «. », «? », «! »");
                });
                #[cfg(windows)]
                {
                    r.row(ui, "Перетаскивание панелей", "прилипать к краям экрана и других панелей", |ui| {
                        ui.checkbox(&mut v.snap, "прилипать к краям экрана и других панелей");
                    });
                    r.row(ui, "Жесты пера Windows на панелях", "оставить (зажатие = правый клик, флики)", |ui| {
                        ui.checkbox(&mut v.pen_windows_gestures, "оставить (зажатие = правый клик, флики)");
                    });
                }
                r.shown()
            }
            SetSection::Caret => {
                let v = &mut self.values;
                let mut r = Rows::new(q, sec.title());
                if q.is_empty() {
                    r.head(ui);
                    ui.weak("Когда курсор встаёт в поле ввода, рядом появляется значок клавиатуры; касание открывает выбранную панель.");
                    ui.add_space(4.0);
                }
                r.row(ui, "Значок у курсора", "показывать", |ui| {
                    ui.checkbox(&mut v.caret_icon, "показывать");
                });
                r.row(ui, "Открывает панель", "", |ui| {
                    let name = panels.iter().find(|(id, _)| *id == v.caret_icon_panel).map(|(_, n)| n.clone()).unwrap_or_else(|| v.caret_icon_panel.clone());
                    egui::ComboBox::from_id_salt("caret_panel").selected_text(name).show_ui(ui, |ui| {
                        for (id, n) in panels {
                            ui.selectable_value(&mut v.caret_icon_panel, id.clone(), n);
                        }
                    });
                });
                r.row(ui, "Прятать значок через", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.caret_icon_timeout, 0.0..=30.0).step_by(0.5).suffix(" с")).on_hover_text("0 — не прятать");
                });
                r.row(ui, "Размер значка", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.caret_icon_size, 16.0..=96.0).suffix(" т."));
                });
                r.row(ui, "Панель у курсора", "ставить под курсором", |ui| {
                    ui.checkbox(&mut v.caret_panel_near, "ставить под курсором");
                });
                r.shown()
            }
            SetSection::Sound => {
                let v = &mut self.values;
                let mut r = Rows::new(q, sec.title());
                r.row(ui, "Звук нажатий", "щёлкать при касании кнопок", |ui| {
                    ui.checkbox(&mut v.sound, "щёлкать при касании кнопок");
                });
                r.row(ui, "Громкость", "звука", |ui| {
                    ui.add(egui::Slider::new(&mut v.sound_volume, 0..=100).suffix("%"));
                });
                #[cfg(windows)]
                {
                    let mut play = None;
                    for (kind, file) in sound::Kind::ALL.into_iter().zip([&mut v.sound_key, &mut v.sound_delete, &mut v.sound_system]) {
                        r.row(ui, kind.title(), "звук wav файл", |ui| {
                            ui.add(egui::TextEdit::singleline(file).hint_text("встроенный щелчок").desired_width(170.0))
                                .on_hover_text("Пусто — встроенный щелчок, none — без звука, или WAV-файл");
                            if ui.button("Обзор…").clicked()
                                && let Some(path) = platform::open_file_dialog("Звук нажатия", "Звуки WAV", "*.wav")
                            {
                                *file = path.display().to_string();
                            }
                            if ui.button("▶").on_hover_text("Послушать").clicked() {
                                play = Some(kind);
                            }
                        });
                    }
                    if let Some(kind) = play {
                        // Прежний проигрыватель останавливается раньше, чем создаётся новый.
                        drop(self.preview.take());
                        let p = sound::Player::new(dir, [&v.sound_key, &v.sound_delete, &v.sound_system], v.sound_volume);
                        p.play(kind);
                        self.preview = Some(p);
                    }
                }
                r.shown()
            }
            SetSection::Look => {
                let v = &mut self.values;
                let mut r = Rows::new(q, sec.title());
                r.row(ui, "Шрифт подписей", "жирный", |ui| {
                    ui.text_edit_singleline(&mut v.font);
                    egui::ComboBox::from_id_salt("fonts").selected_text("▾").width(30.0).show_ui(ui, |ui| {
                        for f in ["Segoe UI", "Comfortaa", "Arial", "Calibri", "Consolas", "Verdana", "Tahoma"] {
                            ui.selectable_value(&mut v.font, f.to_string(), f);
                        }
                    });
                    ui.checkbox(&mut v.bold, "жирный");
                });
                r.row(ui, "Скругление кнопок", "", |ui| {
                    ui.add(egui::Slider::new(&mut v.theme.radius, 0.0..=0.5));
                });
                if r.shown() && q.is_empty() {
                    ui.weak("Изменения применяются сразу ко всем панелям.");
                }
                r.shown()
            }
            SetSection::Colors => {
                let t = &mut self.values.theme;
                let mut r = Rows::new(q, sec.title());
                let colors: [(&str, &mut Color); 12] = [
                    ("Фон панели", &mut t.background),
                    ("Кнопка", &mut t.key),
                    ("Кнопка другого цвета", &mut t.key_accent),
                    ("Под пером (наведение)", &mut t.key_hover),
                    ("Нажатая", &mut t.key_pressed),
                    ("Модификатор на одно нажатие", &mut t.key_latched),
                    ("Зафиксированный модификатор", &mut t.key_locked),
                    ("Текст", &mut t.text),
                    ("Текст нажатой", &mut t.text_pressed),
                    ("Подписи свайпов", &mut t.hint),
                    ("Выбранный свайп", &mut t.hint_active),
                    ("Рамка при перетаскивании", &mut t.border),
                ];
                for (name, c) in colors {
                    r.row(ui, name, "цвет", |ui| {
                        let mut c32 = color32(*c);
                        if ui.color_edit_button_srgba(&mut c32).changed() {
                            *c = Color::parse(&hex(c32)).unwrap_or(*c);
                        }
                    });
                }
                if r.shown() && q.is_empty() {
                    ui.weak("Изменения применяются сразу ко всем панелям.");
                }
                r.shown()
            }
        }
    }

    /// «Обновления»: версия, проверка по кнопке и при запуске, найденный выпуск — скачать архив
    /// (APK на Android) в браузере, открыть страницу или пропустить версию (как в HTML Note: сама
    /// программа ничего не ставит).
    fn updates_ui(&mut self, ui: &mut egui::Ui, dir: &Path) {
        let u = &mut self.updates;
        let mine = update::label(update::VERSION);
        let heading = ui.heading("Обновления");
        if std::mem::take(&mut u.reveal) {
            heading.scroll_to_me(Some(egui::Align::Min));
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Версия {mine}"));
            let busy = u.checking.is_some();
            let text = if busy { "Проверяю…" } else { "Проверить обновления" };
            if ui.add_enabled(!busy, egui::Button::new(text)).on_hover_text("Спросить GitHub о последнем выпуске").clicked() {
                u.start(ui.ctx());
            }
            let (auto, hint) = if cfg!(windows) {
                ("проверять при запуске (раз в сутки)", "Найдётся новая версия — сообщение у значка в трее и пункт в его меню")
            } else {
                ("проверять при открытии (раз в сутки)", "Когда открываете это окно; найдётся новая версия — кнопка вверху")
            };
            ui.checkbox(&mut self.values.check_updates, auto).on_hover_text(hint);
        });
        match &u.result {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(Color32::from_rgb(255, 120, 100), format!("Не удалось проверить: {e}"));
            }
            Some(Ok(r)) if !r.is_newer() => {
                ui.colored_label(Color32::from_rgb(110, 200, 120), format!("У вас последняя версия: {mine}."));
            }
            Some(Ok(r)) => {
                ui.label(RichText::new(format!("Доступна версия {} — у вас {mine}.", update::label(&r.tag))).strong());
                if !r.notes.is_empty() {
                    ui.weak(&r.notes);
                }
                ui.horizontal_wrapped(|ui| {
                    let what = if cfg!(windows) { "Скачать архив" } else { "Скачать APK" };
                    if let Some(file) = &r.download
                        && ui.button(what).on_hover_text("Откроется в браузере").clicked()
                    {
                        update::open(file);
                        u.downloaded = true;
                    }
                    if ui.button("Страница выпуска").on_hover_text("Что нового — на GitHub").clicked() {
                        update::open(&r.page);
                    }
                    if !u.skipped && ui.button("Пропустить эту версию").on_hover_text("Не напоминать о ней").clicked() {
                        let mut st = update::UpdateState::load(dir);
                        st.skip = r.tag.clone();
                        st.save(dir);
                        u.skipped = true;
                        u.notice = None;
                    }
                });
                if u.skipped {
                    ui.weak("Об этой версии больше не напомню. Проверить вручную можно здесь же.");
                }
                #[cfg(not(windows))]
                if u.downloaded {
                    ui.weak(
                        "Когда APK скачается, откройте его (уведомление браузера или «Загрузки») и установите поверх \
                         этой версии — панели и настройки останутся. Android может попросить разрешить браузеру \
                         установку приложений.",
                    );
                }
                #[cfg(windows)]
                if u.downloaded {
                    ui.weak(
                        "Когда архив скачается: закройте Best keyboard (значок в трее → «Выход»), скопируйте из архива \
                         только BestKeyboard.exe на место старого и запустите его. Папку config из архива не копируйте: \
                         в ней примеры, они заменят ваши настройки.",
                    );
                    if ui.button("Открыть папку программы").clicked()
                        && let Some(folder) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))
                    {
                        let _ = std::process::Command::new("explorer.exe").arg(folder).spawn();
                    }
                }
            }
        }
        ui.add_space(12.0);
    }

    /// Android: то, чего нет у Windows-версии, — включить клавиатуру в системе, языки, высота,
    /// плавающие панели, вибрация, папка настроек.
    #[cfg(not(windows))]
    fn android_ui(&mut self, ui: &mut egui::Ui, panels: &[(String, String)], dir: &Path) {
        ui.heading("Клавиатура Android");
        let status = platform::ime_status();
        ui.label(match status & 3 {
            2 => "✔ Best keyboard включена и выбрана.",
            1 => "Best keyboard включена — осталось выбрать её.",
            _ => "Best keyboard ещё не включена в Android.",
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Включить в настройках Android…").clicked() {
                platform::android_call(c"openImeSettings");
            }
            if ui.button("Выбрать Best keyboard…").clicked() {
                platform::android_call(c"pickIme");
            }
        });
        ui.label(if status & 4 != 0 {
            "✔ Стрелка тачпада включена."
        } else {
            "Стрелка тачпада выключена: тачпад на панелях двигает стрелку и нажимает за вас, если включить «Best keyboard: стрелка тачпада» в специальных возможностях Android."
        });
        if status & 4 == 0 && ui.button("Включить стрелку тачпада…").clicked() {
            platform::android_call(c"openAccessibility");
        }
        ui.add(egui::TextEdit::singleline(&mut self.try_text).hint_text("Попробуйте здесь").desired_width(f32::INFINITY));
        ui.add_space(8.0);
        let v = &mut self.values.android;
        egui::Grid::new("android").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Языки по порядку");
            let r = ui.add(egui::TextEdit::singleline(&mut self.langs_text).hint_text("EN, RU, UK").desired_width(200.0));
            if r.changed() {
                v.langs = self.langs_text.split([',', ';', ' ']).map(|l| l.trim().to_uppercase()).filter(|l| !l.is_empty()).collect();
            }
            r.on_hover_text(format!("Через запятую; есть {}. Переключаются свайпом по пробелу и кнопкой lang", keys::LANGS.join(", ")));
            ui.end_row();
            ui.label("Высота клавиатуры внизу");
            ui.add(egui::Slider::new(&mut v.height, 50..=200).suffix("%"));
            ui.end_row();
            ui.label("Панели");
            ui.checkbox(&mut v.floating, "плавающие: двигать по экрану, несколько сразу");
            ui.end_row();
            ui.label("Вибрация");
            ui.checkbox(&mut v.vibrate, "при касании");
            ui.end_row();
            ui.label("Поле ввода");
            ui.checkbox(&mut v.keyboard_on_focus, "открывать клавиатуру при касании (панели поверх экрана)");
            ui.end_row();
            ui.label("Поля для чисел");
            ui.checkbox(&mut v.numpad_auto, "показывать панель «numpad»");
            ui.end_row();
            ui.label("Первая панель");
            let caret = &self.values.caret_icon_panel;
            let name_of = |id: &str| panels.iter().find(|(p, _)| p == id).map(|(_, n)| n.clone()).unwrap_or_else(|| id.to_string());
            let auto = format!("как у значка ({})", name_of(caret));
            let shown = if v.start_panel.is_empty() { auto.clone() } else { name_of(&v.start_panel) };
            egui::ComboBox::from_id_salt("start_panel").selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut v.start_panel, String::new(), auto);
                for (id, n) in panels {
                    ui.selectable_value(&mut v.start_panel, id.clone(), n);
                }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        ui.label("Папка настроек:");
        ui.weak(dir.display().to_string());
        if status & 8 == 0 {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Это папка приложения: на новых Android её не открыть ни в файловом менеджере, ни с компьютера. Дайте доступ к файлам — настройки переедут в «Apps data/Best keyboard».",
            );
            if ui.button("Хранить настройки в «Apps data»…").clicked() {
                platform::android_call(c"sharedStorage");
            }
        }
        ui.weak("Сюда можно положить settings.toml и папку panels с компьютера (по USB) — те же файлы, что у Windows-версии; значки — в icons, шрифты — в fonts.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Взять настройки из папки…").clicked() {
                platform::android_call(c"importFolder");
            }
            if ui.button("Вернуть стандартные панели…").clicked() {
                self.confirm_reset = true;
            }
        });
        if self.confirm_reset {
            let modal = egui::Modal::new(egui::Id::unique("confirm_reset")).show(ui.ctx(), |ui| {
                ui.heading("Вернуть стандартные панели?");
                ui.label("settings.toml и панели с теми же именами, что у стандартных, заменятся стандартными. Свои панели с другими именами останутся.");
                ui.horizontal(|ui| {
                    if ui.button("Вернуть").clicked() {
                        platform::android_call(c"resetDefaults");
                        self.confirm_reset = false;
                    }
                    if ui.button("Отмена").clicked() {
                        self.confirm_reset = false;
                    }
                });
            });
            if modal.should_close() {
                self.confirm_reset = false;
            }
        }
        ui.add_space(12.0);
    }

    fn sets_ui(&mut self, ui: &mut egui::Ui, panels: &[(String, String)]) {
        let mut remove = None;
        for (n, (name, ids)) in self.sets.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label("Название:");
                    ui.text_edit_singleline(name);
                    if ui.small_button("Удалить набор").clicked() {
                        remove = Some(n);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (id, pname) in panels {
                        let mut on = ids.contains(id);
                        if ui.checkbox(&mut on, pname).changed() {
                            if on {
                                ids.push(id.clone());
                            } else {
                                ids.retain(|x| x != id);
                            }
                        }
                    }
                });
            });
        }
        if let Some(n) = remove {
            self.sets.remove(n);
        }
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.new_set).hint_text("Работа").desired_width(160.0));
            if ui.button("+ Новый набор").clicked() && !self.new_set.trim().is_empty() {
                self.sets.push((self.new_set.trim().to_string(), Vec::new()));
                self.new_set.clear();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_become_text() {
        assert_eq!(symbol_step("@"), "@");
        assert_eq!(symbol_step("—"), "—");
        assert_eq!(symbol_step("["), "text:[");
        assert_eq!(symbol_step("1"), "text:1");
        assert_eq!(symbol_step(":"), "text::");
        assert_eq!(action::parse("text::"), Ok(Action::Text(":".into())));
        assert_eq!(parse_symbol("U+2014").as_deref(), Some("—"));
        assert_eq!(parse_symbol(" ё "), Some("ё".into()));
        assert_eq!(parse_symbol("U+zz"), None);
        // Каждый знак таблицы превращается в действие-текст с этим самым знаком.
        for c in SYMBOLS.iter().flat_map(|(_, s)| s.chars()) {
            let step = symbol_step(&c.to_string());
            assert_eq!(action::parse(&step), Ok(Action::Text(c.to_string())), "{c}");
        }
    }

    #[test]
    fn typed_char_is_what_the_key_shows_and_types() {
        // Латинская буква и цифра — клавиша (следует раскладке, работает с Ctrl).
        assert_eq!(typed_step('a', None), "a");
        assert_eq!(typed_step('A', None), "shift+a");
        assert_eq!(typed_step('7', None), "7");
        assert_eq!(typed_step(' ', None), "space");
        // Знак и буква другой раскладки — сами по себе, в любой раскладке («б» на клавише «,»).
        assert_eq!(typed_step('б', None), "text:б");
        assert_eq!(typed_step(',', None), "text:,");
        assert_eq!(typed_step('.', None), "text:.");
        assert_eq!(typed_step('<', None), "<");
        assert_eq!(typed_step('@', None), "@");
        // В слое или клавиатуре своей раскладки буква этого языка остаётся клавишей (Shift — заглавная).
        assert_eq!(typed_step('б', Some("RU")), "б");
        assert_eq!(typed_step('Й', Some("RU")), "shift+й");
        assert_eq!(typed_step(',', Some("RU")), "text:,");
        assert_eq!(typed_step('б', Some("EN")), "text:б");
        for c in ['б', ',', '.', ';', 'ж', '<', 'ё'] {
            let step = typed_step(c, None);
            assert_eq!(action::parse(&step), Ok(Action::Text(c.to_string())), "{c}");
        }
    }

    #[test]
    fn single_char_fields_and_paste() {
        assert_eq!(single_char_step("б", None).as_deref(), Some("text:б"));
        assert_eq!(single_char_step(" б ", None).as_deref(), Some("text:б"));
        assert_eq!(single_char_step(" ", None).as_deref(), Some("space"));
        assert_eq!(single_char_step("ctrl+c", None), None);
        assert_eq!(single_char_step("", None), None);
        assert_eq!(pasted_step("б\n", None), "text:б");
        assert_eq!(pasted_step("ctrl+shift+z", None), "ctrl+shift+z");
        assert_eq!(pasted_step("привет мир", None), "text:привет мир");
        assert_eq!(pasted_step("½", None), "½");
        // Обратно: знак-текст со своей клавишей можно снова сделать клавишей.
        assert_eq!(key_step_for_text("text:б").as_deref(), Some("б"));
        assert_eq!(key_step_for_text("text:,").as_deref(), Some(","));
        assert_eq!(key_step_for_text("@"), None);
        assert_eq!(key_step_for_text("text:ab"), None);
        assert_eq!(key_step_for_text("a"), None);
    }

    #[test]
    fn captured_key_becomes_action() {
        let key = |key: Key, modifiers: egui::Modifiers| egui::Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers };
        let none = egui::Modifiers::NONE;
        // Буква приходит и клавишей, и текстом — берётся текст (символ своей раскладки).
        let typed = [key(Key::Comma, none), egui::Event::Text("б".into())];
        assert_eq!(captured_step(&typed, None), Some(Some("text:б".into())));
        let typed = [key(Key::A, none), egui::Event::Text("a".into())];
        assert_eq!(captured_step(&typed, None), Some(Some("a".into())));
        assert_eq!(captured_step(&[key(Key::Enter, none)], None), Some(Some("enter".into())));
        assert_eq!(captured_step(&[key(Key::F5, egui::Modifiers::SHIFT)], None), Some(Some("shift+f5".into())));
        assert_eq!(captured_step(&[key(Key::C, egui::Modifiers::CTRL)], None), Some(Some("ctrl+c".into())));
        assert_eq!(captured_step(&[key(Key::Space, none), egui::Event::Text(" ".into())], None), Some(Some("space".into())));
        assert_eq!(captured_step(&[key(Key::Escape, none)], None), Some(None));
        assert_eq!(captured_step(&[key(Key::A, none)], None), None);
        assert_eq!(captured_step(&[], None), None);
    }

    #[test]
    fn shift_added_to_key_combos_only() {
        assert_eq!(with_shift("a"), "shift+a");
        assert_eq!(with_shift("ctrl+left"), "shift+ctrl+left");
        assert_eq!(with_shift("shift+tab"), "shift+tab");
        assert_eq!(with_shift("text:привет"), "text:привет");
        assert_eq!(with_shift("panel:numpad"), "panel:numpad");
        assert!(action::parse(&with_shift("ctrl+a")).is_ok());
    }
}
