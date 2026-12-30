//! Android: редактор панелей — тот же, что на Windows, в NativeActivity (`EditorNative.java`).
//!
//! Своё поле ввода NativeActivity не принимает текст от клавиатуры Android, поэтому рядом в Java
//! лежит невидимый «мост»: набранный текст он отдаёт сюда (`nativeText`), а ⌫ и Enter приходят
//! обычными событиями клавиш. Когда egui ждёт ввода (поле в фокусе), Java показывает клавиатуру.

use crate::editor;
use eframe::egui::{self, Event};
use jni_sys::{JNIEnv, jclass, jobject, jstring, jvalue};
use std::ffi::{CStr, c_void};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use winit::platform::android::activity::AndroidApp;

/// Текст от клавиатуры, ещё не отданный egui.
static PENDING: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Вставка от клавиатуры (Ctrl+V, «Вставить»): текст буфера обмена Android, ещё не отданный egui.
static PENDING_PASTE: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Чтобы попросить перерисовку из потока Java.
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// Какую панель открыть (из Intent: «Изменить эту панель…»).
static START_PANEL: Mutex<Option<String>> = Mutex::new(None);
/// Сколько пикселей сверху и снизу заняты строкой состояния, нижней панелью и клавиатурой.
static INSETS: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));
/// Открыть вкладку «Настройки» (из меню клавиатуры «Настройки…»).
static START_SETTINGS: AtomicBool = AtomicBool::new(false);
/// Файлы настроек заменили целиком (взяли из папки, вернули стандартные) — перечитать редактор.
static RELOAD: AtomicBool = AtomicBool::new(false);
/// Папка настроек от Java: «Apps data/Best keyboard», если дали доступ к файлам, иначе папка приложения.
static CONFIG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn repaint() {
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeStartSettings(_env: *mut JNIEnv, _cls: jclass) {
    START_SETTINGS.store(true, Ordering::Relaxed);
    repaint();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeReload(_env: *mut JNIEnv, _cls: jclass) {
    RELOAD.store(true, Ordering::Relaxed);
    repaint();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeConfigDir(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    *CONFIG_DIR.lock().unwrap() = unsafe { java_string(env, s) }.map(PathBuf::from);
}

/// Приложения с ярлыком: строка на приложение — название, табуляция, пакет.
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeApps(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    let text = unsafe { java_string(env, s) }.unwrap_or_default();
    let mut apps: Vec<(String, String)> = text
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(name, pkg)| (format!("{name} — {pkg}"), pkg.to_lowercase()))
        .collect();
    apps.sort_by_key(|(shown, _)| shown.to_lowercase());
    *editor::android_apps().lock().unwrap() = apps;
}

/// 0 — клавиатура не включена в Android, 1 — включена, 2 — включена и выбрана; бит 4 — стрелка
/// тачпада, бит 8 — настройки в «Apps data».
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeImeStatus(_env: *mut JNIEnv, _cls: jclass, status: jni_sys::jint) {
    editor::android_ime_status().store(status as u8, Ordering::Relaxed);
    repaint();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeInsets(_env: *mut JNIEnv, _cls: jclass, top: jni_sys::jint, bottom: jni_sys::jint) {
    *INSETS.lock().unwrap() = (top as f32, bottom as f32);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeText(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    if let Some(text) = unsafe { java_string(env, s) } {
        PENDING.lock().unwrap().push(text);
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }
}

/// Вставка: у egui-winit на Android свой пустой буфер обмена, текст даёт Java (`TextBridge`).
#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativePaste(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    // UTF-16 целиком: в буфере бывают эмодзи.
    if let Some(text) = unsafe { java_string16(env, s) } {
        PENDING_PASTE.lock().unwrap().push(text);
        repaint();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeStartPanel(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    *START_PANEL.lock().unwrap() = unsafe { java_string(env, s) };
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_ru_ovoli_bestkeyboard_EditorNative_nativeClipboard(env: *mut JNIEnv, _cls: jclass, s: jstring) {
    *editor::android_clipboard().lock().unwrap() = unsafe { java_string(env, s) };
}

unsafe fn java_string(env: *mut JNIEnv, s: jstring) -> Option<String> {
    if s.is_null() {
        return None;
    }
    unsafe {
        let f = (**env).v1_2;
        let chars = (f.GetStringUTFChars)(env, s, std::ptr::null_mut());
        if chars.is_null() {
            return None;
        }
        // Модифицированный UTF-8 Java совпадает с обычным для всего, кроме \0 и символов вне BMP.
        let out = CStr::from_ptr(chars).to_string_lossy().into_owned();
        (f.ReleaseStringUTFChars)(env, s, chars);
        Some(out)
    }
}

/// Вызвать у нашей активности метод `name(boolean)` (показать клавиатуру и т.п.).
fn call_activity(app: &AndroidApp, name: &CStr, arg: bool) {
    unsafe {
        let vm = app.vm_as_ptr() as *mut jni_sys::JavaVM;
        let activity = app.activity_as_ptr() as jobject;
        let mut env: *mut JNIEnv = std::ptr::null_mut();
        let attach = (**vm).v1_2.AttachCurrentThread;
        if attach(vm, &mut env as *mut *mut JNIEnv as *mut *mut c_void, std::ptr::null_mut()) != 0 {
            return;
        }
        let f = (**env).v1_2;
        let cls = (f.GetObjectClass)(env, activity);
        let id = (f.GetMethodID)(env, cls, name.as_ptr(), c"(Z)V".as_ptr());
        if id.is_null() {
            (f.ExceptionClear)(env);
        } else {
            let a = jvalue { z: arg };
            (f.CallVoidMethodA)(env, activity, id, &a);
        }
        (f.DeleteLocalRef)(env, cls);
    }
}

/// Вызвать у нашей активности метод `name(String) → String` из любого потока (проверка обновлений
/// идёт в своём): поток, которого Java ещё не знает, подключается на время вызова.
fn call_activity_str(app: &AndroidApp, name: &CStr, arg: &str) -> Option<String> {
    let arg = std::ffi::CString::new(arg).ok()?;
    unsafe {
        let vm = app.vm_as_ptr() as *mut jni_sys::JavaVM;
        let activity = app.activity_as_ptr() as jobject;
        let inv = (**vm).v1_2;
        let mut env: *mut JNIEnv = std::ptr::null_mut();
        let penv = &mut env as *mut *mut JNIEnv as *mut *mut c_void;
        let attached = match (inv.GetEnv)(vm, penv, jni_sys::JNI_VERSION_1_6) {
            jni_sys::JNI_OK => false,
            jni_sys::JNI_EDETACHED => {
                if (inv.AttachCurrentThread)(vm, penv, std::ptr::null_mut()) != 0 {
                    return None;
                }
                true
            }
            _ => return None,
        };
        let f = (**env).v1_2;
        let cls = (f.GetObjectClass)(env, activity);
        let id = (f.GetMethodID)(env, cls, name.as_ptr(), c"(Ljava/lang/String;)Ljava/lang/String;".as_ptr());
        let mut out = None;
        if id.is_null() {
            (f.ExceptionClear)(env);
        } else {
            let s = (f.NewStringUTF)(env, arg.as_ptr());
            let a = jvalue { l: s };
            let r = (f.CallObjectMethodA)(env, activity, id, &a);
            if (f.ExceptionCheck)(env) {
                (f.ExceptionClear)(env);
            } else {
                out = java_string16(env, r);
            }
            if !r.is_null() {
                (f.DeleteLocalRef)(env, r);
            }
            (f.DeleteLocalRef)(env, s);
        }
        (f.DeleteLocalRef)(env, cls);
        // Поток, подключённый к Java, должен отключиться до выхода — иначе Android падает.
        if attached {
            (inv.DetachCurrentThread)(vm);
        }
        out
    }
}

/// Строка Java целиком, с эмодзи (UTF-16; `java_string` — модифицированный UTF-8 — их портит).
unsafe fn java_string16(env: *mut JNIEnv, s: jstring) -> Option<String> {
    if s.is_null() {
        return None;
    }
    unsafe {
        let f = (**env).v1_2;
        let len = (f.GetStringLength)(env, s).max(0) as usize;
        let chars = (f.GetStringChars)(env, s, std::ptr::null_mut());
        if chars.is_null() {
            return None;
        }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(chars, len));
        (f.ReleaseStringChars)(env, s, chars);
        Some(out)
    }
}

/// Редактор и связь с Android вокруг него: ввод текста, показ клавиатуры, кнопка «Назад», буфер обмена.
struct Shell {
    inner: editor::Editor,
    app: AndroidApp,
    keyboard: bool,
    dir: PathBuf,
    /// Поле, в котором последним набирали текст (куда вставлять кнопкой «Вставить»).
    text_focus: Option<egui::Id>,
    /// Поле было в фокусе в прошлом кадре: кнопка «Вставить» видна и в кадре нажатия на неё
    /// (поле в этом кадре уже теряет фокус).
    text_focus_was: bool,
    /// Текст для вставки в следующем кадре (поле сначала снова получает фокус).
    paste: Option<String>,
}

impl Shell {
    /// Текст буфера обмена Android (пустой — `None`).
    fn clipboard(&self) -> Option<String> {
        call_activity_str(&self.app, c"clipboardText", "").filter(|t| !t.is_empty())
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let pending: Vec<String> = std::mem::take(&mut *PENDING.lock().unwrap());
        if !pending.is_empty() {
            ctx.input_mut(|i| i.events.extend(pending.into_iter().map(Event::Text)));
        }
        // Вставка кнопкой «Вставить»: вернуть фокус полю и отдать ему текст как обычную вставку.
        if let Some(text) = self.paste.take()
            && let Some(id) = self.text_focus
        {
            ctx.memory_mut(|m| m.request_focus(id));
            ctx.input_mut(|i| i.events.push(Event::Paste(text)));
        }
        // Вставка от клавиатуры: как Ctrl+V на Windows (в поле — текст, на холсте — кнопки).
        let pasted: Vec<String> = std::mem::take(&mut *PENDING_PASTE.lock().unwrap());
        if !pasted.is_empty() {
            ctx.input_mut(|i| i.events.extend(pasted.into_iter().map(Event::Paste)));
        }
        // «Назад» winit помечает обработанным, и Android сам окно не закроет: закрываем то, что
        // открыто поверх редактора, а если нечего — выходим. Самой кнопки egui видеть не нужно.
        let back = ctx.input_mut(|i| {
            let pressed = i.events.iter().any(|e| matches!(e, Event::Key { key: egui::Key::BrowserBack, pressed: true, repeat: false, .. }));
            i.events.retain(|e| !matches!(e, Event::Key { key: egui::Key::BrowserBack, .. }));
            pressed
        });
        if back && !self.inner.back(&ctx) {
            call_activity(&self.app, c"exit", false);
        }
        // Редактор уже был открыт, а клавиатура просит другую панель или настройки (onNewIntent).
        if let Some(id) = START_PANEL.lock().unwrap().take() {
            self.inner.open_panel(&id);
        }
        if START_SETTINGS.swap(false, Ordering::Relaxed) {
            self.inner.open_settings();
        }
        // Настройки взяли из папки или вернули стандартные — всё перечитать, на вкладке «Настройки».
        if RELOAD.swap(false, Ordering::Relaxed) {
            // Папка могла переехать в «Apps data».
            if let Some(dir) = CONFIG_DIR.lock().unwrap().clone() {
                self.dir = dir;
            }
            let opts = editor::Options { dir: self.dir.clone(), panel: None, key: None, settings: true };
            self.inner = editor::create(&ctx, opts);
        }
        // Окно Android — во весь экран: редактор рисуется между строкой состояния и нижней панелью.
        let (top, bottom) = *INSETS.lock().unwrap();
        let ppp = ctx.pixels_per_point();
        let mut rect = ui.max_rect();
        rect.min.y += top / ppp;
        rect.max.y -= bottom / ppp;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| self.inner.ui(ui, frame));
        // Скопированное в редакторе (текст поля, кнопки панели) — в буфер обмена Android.
        let copied: Vec<String> = ctx.output(|o| {
            o.commands
                .iter()
                .filter_map(|c| match c {
                    egui::OutputCommand::CopyText(t) => Some(t.clone()),
                    _ => None,
                })
                .collect()
        });
        if let Some(t) = copied.last() {
            call_activity_str(&self.app, c"setClipboard", t);
        }
        let typing = ctx.text_edit_focused();
        if typing {
            self.text_focus = ctx.memory(|m| m.focused());
        }
        // У полей egui нет меню «Вставить» по долгому нажатию — кнопка над редактором, пока поле в фокусе.
        if (typing || self.text_focus_was) && self.text_focus.is_some() {
            let pos = egui::pos2(rect.max.x - 8.0, rect.min.y + 6.0);
            egui::Area::new(egui::Id::unique("android_paste"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_TOP)
                .fixed_pos(pos)
                .show(&ctx, |ui| {
                    let b = egui::Button::new(egui::RichText::new("Вставить").size(16.0)).min_size(egui::vec2(96.0, 34.0));
                    if ui.add(b).on_hover_text("Вставить текст из буфера обмена Android в поле").clicked() {
                        match self.clipboard() {
                            Some(t) => self.paste = Some(t),
                            // Буфер пуст — просто вернуть фокус полю.
                            None => self.paste = Some(String::new()),
                        }
                        ctx.request_repaint();
                    }
                });
        }
        self.text_focus_was = typing;
        // Клавиатура нужна и пока поле вот-вот снова получит фокус (вставка), и пока редактор ждёт
        // клавишу для места действия (нажали на место действия — следующая клавиша станет действием).
        // Пока палец на экране, клавиатуру не прятать: касание отменяет ожидание клавиши, а отпускание
        // на поле или месте действия снова её просит — без этого она бы мигала.
        let held = self.keyboard && ctx.input(|i| i.pointer.any_down());
        let want = ctx.egui_wants_keyboard_input() || self.paste.is_some() || self.inner.capturing() || held;
        if want != self.keyboard {
            self.keyboard = want;
            call_activity(&self.app, c"showKeyboard", want);
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.inner.save(storage);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.inner.on_exit(gl);
    }
}

/// Шрифт значков из APK (его кладёт туда сборка: Segoe Fluent Icons с компьютера).
fn icon_font(app: &AndroidApp) -> Option<Vec<u8>> {
    let mut asset = app.asset_manager().open(c"fonts/icons.ttf")?;
    let mut bytes = Vec::new();
    asset.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    let dir = CONFIG_DIR.lock().unwrap().clone().unwrap_or_else(|| {
        app.external_data_path().or_else(|| app.internal_data_path()).unwrap_or_default().join("config")
    });
    *editor::android_icon_font().lock().unwrap() = icon_font(&app);
    let panel = START_PANEL.lock().unwrap().take();
    let settings = START_SETTINGS.swap(false, Ordering::Relaxed);
    // Кнопки раздела «Клавиатура Android» в настройках редактора зовут методы окна на Java.
    let caller = app.clone();
    let _ = editor::android_call().set(Box::new(move |name: &CStr| call_activity(&caller, name, false)));
    // Проверка обновлений: запрос к GitHub и браузер — тоже у окна на Java.
    let java = app.clone();
    let _ = editor::android_java_call().set(Box::new(move |name: &CStr, arg: &str| call_activity_str(&java, name, arg)));
    let options = eframe::NativeOptions { android_app: Some(app.clone()), ..Default::default() };
    let _ = eframe::run_native(
        "Best keyboard",
        options,
        Box::new(move |cc| {
            let _ = CTX.set(cc.egui_ctx.clone());
            let opts = editor::Options { dir: dir.clone(), panel, key: None, settings };
            Ok(Box::new(Shell {
                inner: editor::create(&cc.egui_ctx, opts),
                app,
                keyboard: false,
                dir,
                text_focus: None,
                text_focus_was: false,
                paste: None,
            }))
        }),
    );
}
