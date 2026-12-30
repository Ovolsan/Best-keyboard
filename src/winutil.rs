//! Мелочи Windows, нужные и панелям, и редактору: какая программа владеет окном.

use std::collections::BTreeSet;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

/// Имя exe процесса: `krita.exe`.
pub fn exe_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(str::to_string)
    }
}

/// Окно, куда сейчас идёт ввод с клавиатуры: фокус переднего окна. У программ со встроенным
/// браузером (Tauri, WebView2, Electron) это дочернее окно другого потока и даже процесса: язык
/// переключается у него, а у главного окна раскладка остаётся прежней. Нет фокуса — переднее окно.
pub fn input_window() -> HWND {
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo};
    unsafe {
        let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(0, &mut gti).is_ok() && !gti.hwndFocus.is_invalid() {
            return gti.hwndFocus;
        }
        GetForegroundWindow()
    }
}

pub fn pid_of_window(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn class_of_window(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Окна самой оболочки Windows: панель задач, рабочий стол, меню «Пуск».
/// Когда фокус уходит в них, панели «по программе» не прячутся.
pub fn is_shell_window(hwnd: HWND) -> bool {
    matches!(
        class_of_window(hwnd).as_str(),
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "XamlExplorerHostIslandWindow"
            | "Windows.UI.Core.CoreWindow"
            | "ForegroundStaging"
            | "MultitaskingViewFrame"
            | "TaskListThumbnailWnd"
            | "#32768"
    )
}

/// Текстовый курсор активного окна: окно, в котором он стоит, и его прямоугольник на экране.
/// Сначала системный курсор (классические программы), потом курсор через специальные
/// возможности (MSAA) — так его видно в браузерах, Office и многих новых программах.
pub fn caret() -> Option<(HWND, windows::Win32::Foundation::RECT)> {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
    use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, OBJID_CARET};
    use windows::core::Interface;
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        let mut gti = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let _ = GetGUIThreadInfo(tid, &mut gti);
        let rc = gti.rcCaret;
        if !gti.hwndCaret.is_invalid() && rc.bottom > rc.top {
            let mut a = POINT { x: rc.left, y: rc.top };
            let mut b = POINT { x: rc.right.max(rc.left + 1), y: rc.bottom };
            let _ = ClientToScreen(gti.hwndCaret, &mut a);
            let _ = ClientToScreen(gti.hwndCaret, &mut b);
            return Some((gti.hwndCaret, RECT { left: a.x, top: a.y, right: b.x, bottom: b.y }));
        }
        let target = if gti.hwndFocus.is_invalid() { fg } else { gti.hwndFocus };
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(target, OBJID_CARET.0 as u32, &IAccessible::IID, &mut raw).ok()?;
        if raw.is_null() {
            return None;
        }
        let acc = IAccessible::from_raw(raw);
        let (mut l, mut t, mut w, mut h) = (0, 0, 0, 0);
        acc.accLocation(&mut l, &mut t, &mut w, &mut h, &VARIANT::from(0i32)).ok()?;
        (h > 0 && (l, t) != (0, 0)).then_some((target, RECT { left: l, top: t, right: l + w.max(1), bottom: t + h }))
    }
}

/// Текст из буфера обмена Windows.
pub fn clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let mem = HGLOBAL(h.0);
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let len = (0..).take_while(|&i| *p.add(i) != 0).count();
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let _ = GlobalUnlock(mem);
            Some(s)
        });
        let _ = CloseClipboard();
        text
    }
}

/// Положить текст в буфер обмена (для `paste:`). `false` — буфер занят другой программой.
pub fn set_clipboard_text(s: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // Переносы строк в буфере Windows — \r\n (иначе часть программ вставит всё одной строкой).
    let s = s.replace("\r\n", "\n").replace('\n', "\r\n");
    let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        // Буфер может быть ненадолго занят (менеджер буфера, другая программа) — несколько попыток.
        let mut open = false;
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                open = true;
                break;
            }
            windows::Win32::System::Threading::Sleep(10);
        }
        if !open {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).is_err() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// Кадр картинки из файла. Файл читается в память целиком, чтобы не держать его открытым:
/// картинку-значок можно заменить или удалить, пока программа работает. В ICO несколько размеров —
/// берётся наименьший не меньше `want` пикселей (иначе самый большой), а не первый (часто 16×16).
/// Возвращает и буфер с файлом — он должен жить, пока используется кадр.
pub fn wic_frame(
    wic: &windows::Win32::Graphics::Imaging::IWICImagingFactory,
    path: &std::path::Path,
    want: u32,
) -> Option<(windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    let bytes = std::fs::read(path).ok()?;
    unsafe {
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(&bytes).ok()?;
        let decoder = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        let count = decoder.GetFrameCount().unwrap_or(1).clamp(1, 64);
        let mut best: Option<(IWICBitmapFrameDecode, u32)> = None;
        for i in 0..count {
            let Ok(frame) = decoder.GetFrame(i) else { continue };
            let (mut w, mut h) = (0u32, 0u32);
            if frame.GetSize(&mut w, &mut h).is_err() {
                continue;
            }
            let side = w.max(h);
            let better = match &best {
                None => true,
                Some((_, b)) if *b >= want => side >= want && side < *b,
                Some((_, b)) => side > *b,
            };
            if better {
                best = Some((frame, side));
            }
        }
        best.map(|(f, _)| (f, bytes))
    }
}

/// Декодирует картинку (самый крупный кадр) в нужный формат пикселей; буфер с файлом — как у `wic_frame`.
pub fn wic_decode(
    wic: &windows::Win32::Graphics::Imaging::IWICImagingFactory,
    path: &std::path::Path,
    format: &windows::core::GUID,
) -> Option<(windows::Win32::Graphics::Imaging::IWICFormatConverter, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    let (frame, bytes) = wic_frame(wic, path, u32::MAX)?;
    unsafe {
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        Some((conv, bytes))
    }
}

/// Картинка из файла в пикселях RGBA (ширина, высота, байты) — декодером Windows (WIC).
pub fn load_rgba(path: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let (conv, _bytes) = wic_decode(&wic, path, &GUID_WICPixelFormat32bppRGBA)?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut buf = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut buf).ok()?;
        Some((w, h, buf))
    }
}

pub use crate::icons::{Rgba, is_svg, svg_rgba};

/// Программы, у которых сейчас есть видимые окна с заголовком.
pub fn running_apps() -> Vec<String> {
    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        unsafe {
            let set = &mut *(lp.0 as *mut BTreeSet<u32>);
            if IsWindowVisible(hwnd).as_bool() && GetWindowTextLengthW(hwnd) > 0 {
                set.insert(pid_of_window(hwnd));
            }
        }
        BOOL(1)
    }
    let mut pids: BTreeSet<u32> = BTreeSet::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut pids as *mut _ as isize));
    }
    let own = std::process::id();
    let names: BTreeSet<String> = pids.into_iter().filter(|&p| p != own).filter_map(exe_of_pid).map(|s| s.to_lowercase()).collect();
    names.into_iter().collect()
}
