//! Что редактор берёт у системы: шрифты, раскладки для подсказок, буфер обмена, окно выбора файла,
//! список запущенных программ. На Windows — сама Windows, на Android — то, что есть там.

/// Файлы шрифтов для интерфейса редактора; `None` — нет (берутся встроенные шрифты egui).
#[derive(Default)]
pub struct Fonts {
    pub text: Option<Vec<u8>>,
    pub symbols: Vec<Vec<u8>>,
    pub icons: Option<Vec<u8>>,
}

#[cfg(windows)]
mod imp {
    use super::Fonts;
    use crate::keys;
    use std::path::PathBuf;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};

    /// Шрифты Windows: Segoe UI, символы и эмодзи, шрифт значков.
    pub fn fonts() -> Fonts {
        let dir = PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
        let read = |f: &str| std::fs::read(dir.join(f)).ok();
        Fonts {
            text: read("segoeui.ttf"),
            symbols: ["seguisym.ttf", "seguiemj.ttf"].iter().filter_map(|f| read(f)).collect(),
            icons: read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")),
        }
    }

    /// Раскладки Windows: язык ("RU") и HKL, по одной на язык.
    pub fn layouts() -> Vec<(String, isize)> {
        let mut list = [HKL::default(); 32];
        let n = unsafe { GetKeyboardLayoutList(Some(&mut list)) }.max(0) as usize;
        let mut out: Vec<(String, isize)> = Vec::new();
        for h in &list[..n] {
            let name = keys::lang_name(*h);
            if !out.iter().any(|(l, _)| *l == name) {
                out.push((name, h.0 as isize));
            }
        }
        out
    }

    /// Символ клавиши в раскладке `layout` (как на панели: без Shift — строчная).
    pub fn layout_char(layout: isize, vk: u16, shift: bool) -> String {
        let labels = keys::Labels { hkl: HKL(layout as *mut _), shift, caps: false, lang: String::new() };
        labels.key(vk)
    }

    pub fn clipboard_text() -> Option<String> {
        crate::winutil::clipboard_text()
    }

    /// Кнопки «Вставить» у полей не нужны: в полях работает Ctrl+V.
    pub const PASTE_BUTTONS: bool = false;

    /// Программы для списка «Показывать с программами»: что показать и что записать.
    pub fn running_apps() -> Vec<(String, String)> {
        crate::winutil::running_apps().into_iter().map(|e| (e.clone(), e)).collect()
    }

    pub const APP_HINT: &str = "krita.exe";
    pub const APPS_LABEL: &str = "Запущенные ▾";

    /// Стандартное окно Windows «Открыть файл»: заголовок, название фильтра и маски (`*.png;*.jpg`).
    pub fn open_file_dialog(title: &str, filter_name: &str, filter: &str) -> Option<PathBuf> {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
        use windows::core::{HSTRING, PCWSTR, w};
        let (title, name, spec) = (HSTRING::from(title), HSTRING::from(filter_name), HSTRING::from(filter));
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let filters = [
                COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PCWSTR(spec.as_ptr()) },
                COMDLG_FILTERSPEC { pszName: w!("Все файлы"), pszSpec: w!("*.*") },
            ];
            dlg.SetFileTypes(&filters).ok()?;
            let _ = dlg.SetTitle(&title);
            dlg.Show(None).ok()?;
            let item = dlg.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = name.to_string().ok();
            CoTaskMemFree(Some(name.0 as *const _));
            path.map(PathBuf::from)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Fonts;
    use crate::keys;
    use std::ffi::CStr;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Mutex, OnceLock};

    /// Шрифт значков и буфер обмена приходят от Android (см. `crate::android`).
    pub static ICON_FONT: Mutex<Option<Vec<u8>>> = Mutex::new(None);
    pub static CLIPBOARD: Mutex<Option<String>> = Mutex::new(None);
    /// Клавиатура в системе: 0 — не включена, 1 — включена, 2 — включена и выбрана.
    pub static IME_STATUS: AtomicU8 = AtomicU8::new(0);
    /// Вызов метода `имя(boolean)` у окна редактора на Java (ставит `crate::android`).
    pub static CALL: OnceLock<JavaCall> = OnceLock::new();
    pub type JavaCall = Box<dyn Fn(&CStr) + Send + Sync>;
    /// Вызов метода `имя(String) → String` у окна редактора на Java: сеть, браузер (ставит `crate::android`).
    pub static JAVA: OnceLock<JavaStrCall> = OnceLock::new();
    pub type JavaStrCall = Box<dyn Fn(&CStr, &str) -> Option<String> + Send + Sync>;

    pub fn ime_status() -> u8 {
        IME_STATUS.load(Ordering::Relaxed)
    }

    /// Попросить Java: открыть настройки клавиатур, выбрать клавиатуру, взять папку…
    pub fn android_call(name: &CStr) {
        if let Some(f) = CALL.get() {
            f(name);
        }
    }

    pub fn android_java(name: &CStr, arg: &str) -> Option<String> {
        JAVA.get().and_then(|f| f(name, arg))
    }

    /// Текст — встроенные шрифты egui (с кириллицей); символы вроде ⌫ ⇧ ↵ — из шрифтов Android.
    pub fn fonts() -> Fonts {
        let sys = |f: &str| std::fs::read(format!("/system/fonts/{f}")).ok();
        Fonts {
            text: None,
            symbols: ["NotoSansSymbols-Regular-Subsetted.ttf", "NotoSansSymbols-Regular-Subsetted2.ttf", "DroidSansFallback.ttf"]
                .iter()
                .filter_map(|f| sys(f))
                .collect(),
            icons: ICON_FONT.lock().ok().and_then(|f| f.clone()),
        }
    }

    /// На Android раскладка — сама клавиатура: её языки (EN, RU, UK).
    pub fn layouts() -> Vec<(String, isize)> {
        keys::LANGS.iter().enumerate().map(|(i, l)| (l.to_string(), i as isize + 1)).collect()
    }

    pub fn layout_char(layout: isize, vk: u16, shift: bool) -> String {
        let lang = keys::LANGS.get((layout - 1).max(0) as usize).copied().unwrap_or("EN");
        keys::char_for(vk, lang, shift, false).unwrap_or_else(|| format!("#{vk}"))
    }

    /// Текст буфера обмена Android: свежий — у окна на Java, иначе — тот, что был, когда окно получило фокус.
    pub fn clipboard_text() -> Option<String> {
        // Java отвечает и на пустой буфер (пустой строкой); нет ответа — старая сборка оболочки.
        if let Some(t) = android_java(c"clipboardText", "") {
            return (!t.is_empty()).then_some(t);
        }
        CLIPBOARD.lock().ok().and_then(|c| c.clone())
    }

    /// У полей egui на телефоне нет меню «Вставить» — рядом с полями действий кнопки «Вставить».
    pub const PASTE_BUTTONS: bool = true;

    /// Приложения Android с ярлыком: «название — пакет» → пакет (их передаёт Java при запуске).
    pub static APPS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    pub fn running_apps() -> Vec<(String, String)> {
        APPS.lock().map(|a| a.clone()).unwrap_or_default()
    }

    pub const APP_HINT: &str = "org.telegram.messenger";
    pub const APPS_LABEL: &str = "Приложения ▾";

    /// Окна выбора файла на Android нет (картинки значков кладутся в папку icons).
    pub fn open_file_dialog(_title: &str, _filter_name: &str, _filter: &str) -> Option<PathBuf> {
        None
    }
}

pub use imp::*;

/// Есть ли на этой системе окно выбора файла.
pub const HAS_FILE_DIALOG: bool = cfg!(windows);
