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

/// Картинка в пикселях RGBA: ширина, высота, байты.
pub type Rgba = (u32, u32, Vec<u8>);

/// Картинка — векторная (SVG): её рисует resvg, а не WIC.
pub fn is_svg(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".svg")
}

/// SVG из файла в пикселях RGBA (без премультипликации), вписанный в max_w×max_h с сохранением пропорций.
/// Одноцветный серый или чёрный рисунок (обычный значок из набора) перекрашивается в `tint` —
/// как значки из шрифта; второе значение — перекрашен ли он.
pub fn svg_rgba(path: &std::path::Path, max_w: f32, max_h: f32, tint: Option<[u8; 3]>) -> Option<(Rgba, bool)> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).ok()?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let k = (max_w / size.width()).min(max_h / size.height());
    if !(k.is_finite() && k > 0.0) {
        return None;
    }
    let (w, h) = ((size.width() * k).round().max(1.0) as u32, (size.height() * k).round().max(1.0) as u32);
    if w > 4096 || h > 4096 {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pixmap.as_mut());
    let mut px = pixmap.take_demultiplied();
    let tinted = match tint {
        Some(t) if is_gray_mono(&px) => {
            for p in px.as_chunks_mut::<4>().0 {
                p[..3].copy_from_slice(&t);
            }
            true
        }
        _ => false,
    };
    Some(((w, h, px), tinted))
}

/// Все заметные пиксели одного серого (или чёрного, белого) цвета — значок без своих цветов.
fn is_gray_mono(px: &[u8]) -> bool {
    let mut first: Option<[u8; 3]> = None;
    for p in px.as_chunks::<4>().0.iter().filter(|p| p[3] > 48) {
        let c = [p[0], p[1], p[2]];
        let (hi, lo) = (c.iter().max().copied().unwrap_or(0), c.iter().min().copied().unwrap_or(0));
        if hi - lo > 24 {
            return false;
        }
        match first {
            None => first = Some(c),
            Some(f) if c.iter().zip(f).any(|(a, b)| a.abs_diff(b) > 40) => return false,
            _ => {}
        }
    }
    first.is_some()
}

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
