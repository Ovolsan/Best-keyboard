//! Рисование: Direct2D и DirectWrite в многослойное окно с прозрачностью по пикселям.
//!
//! Кадр рисуется программно (без видеокарты) в растр в памяти и выводится через
//! UpdateLayeredWindow. Для окон размером с клавиатуру это быстро и почти не занимает памяти.

use crate::config::Color;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO, ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{BOOL, HSTRING, Result, w};
use windows_numerics::Vector2;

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

    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.l, top: self.t, right: self.r, bottom: self.b }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Start,
    Center,
    End,
}

fn color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

type FormatKey = (u32, bool, Align, Align, bool, bool);

/// Общие фабрики Direct2D/DirectWrite и кэш текстовых форматов.
pub struct Gfx {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    font: RefCell<HSTRING>,
    /// Шрифт значков: Segoe Fluent Icons (Windows 11) или Segoe MDL2 Assets (Windows 10).
    icon_font: HSTRING,
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
    /// Папка настроек: от неё считаются пути картинок-значков.
    base: RefCell<PathBuf>,
    wic: RefCell<Option<IWICImagingFactory>>,
}

impl Gfx {
    pub fn new(font: &str) -> Result<Gfx> {
        unsafe {
            let dwrite = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)?;
            let icon_font = HSTRING::from(if has_family(&dwrite, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" });
            Ok(Gfx {
                factory: D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                dwrite,
                font: RefCell::new(HSTRING::from(font)),
                icon_font,
                formats: RefCell::default(),
                base: RefCell::default(),
                wic: RefCell::default(),
            })
        }
    }

    pub fn set_base(&self, dir: &Path) {
        *self.base.borrow_mut() = dir.to_path_buf();
    }

    /// Декодер картинок Windows (создаётся при первой картинке).
    fn wic(&self) -> Option<IWICImagingFactory> {
        let mut w = self.wic.borrow_mut();
        if w.is_none() {
            *w = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok();
        }
        w.clone()
    }

    pub fn set_font(&self, font: &str) {
        *self.font.borrow_mut() = HSTRING::from(font);
        self.formats.borrow_mut().clear();
    }

    fn format(&self, size: f32, bold: bool, h: Align, v: Align, wrap: bool, icon: bool) -> Result<IDWriteTextFormat> {
        let key = ((size * 4.0).round() as u32, bold, h, v, wrap, icon);
        if let Some(f) = self.formats.borrow().get(&key) {
            return Ok(f.clone());
        }
        let weight = if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let f = unsafe {
            let family = if icon { self.icon_font.clone() } else { self.font.borrow().clone() };
            let f = self.dwrite.CreateTextFormat(
                &family,
                None::<&IDWriteFontCollection>,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size.max(1.0),
                w!("ru-ru"),
            )?;
            f.SetTextAlignment(match h {
                Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            f.SetParagraphAlignment(match v {
                Align::Start => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                Align::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                Align::End => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
            })?;
            f.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
            f
        };
        self.formats.borrow_mut().insert(key, f.clone());
        Ok(f)
    }

    /// Ширина и высота надписи при заданном формате.
    fn measure(&self, text: &[u16], format: &IDWriteTextFormat, max_w: f32) -> Option<(f32, f32)> {
        unsafe {
            let layout = self.dwrite.CreateTextLayout(text, format, max_w.max(1.0), 10_000.0).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m).ok()?;
            Some((m.widthIncludingTrailingWhitespace, m.height))
        }
    }
}

/// Как нарисовать надпись. Если она не влезает в `max_w`×`max_h`, шрифт уменьшается.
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

/// Есть ли в системе семейство шрифтов.
fn has_family(dwrite: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut fonts = None;
        if dwrite.GetSystemFontCollection(&mut fonts, false).is_err() {
            return false;
        }
        let Some(fonts) = fonts else { return false };
        let (mut index, mut exists) = (0u32, BOOL(0));
        fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}

/// Растр в памяти, в который рисует Direct2D, и вывод его в окно.
pub struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    size: (i32, i32),
    /// Пиксели растра (BGRA, сверху вниз) — для проверки в тестах.
    bits: *mut u8,
    rt: ID2D1DCRenderTarget,
    /// Загруженные картинки-значки (`None` — файл не открылся, повторно не пробуем).
    images: RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
}

impl Surface {
    pub fn new(gfx: &Gfx) -> Result<Surface> {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        unsafe {
            let rt = gfx.factory.CreateDCRenderTarget(&props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let dc = CreateCompatibleDC(None);
            Ok(Surface { dc, bitmap: HBITMAP::default(), old: HGDIOBJ::default(), size: (0, 0), bits: std::ptr::null_mut(), rt, images: RefCell::default() })
        }
    }

    fn resize(&mut self, w: i32, h: i32) -> Result<()> {
        if self.size == (w, h) && !self.bitmap.is_invalid() {
            return Ok(());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(self.dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let prev = SelectObject(self.dc, bmp.into());
            if self.bitmap.is_invalid() {
                self.old = prev;
            } else {
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = bmp;
            self.bits = bits.cast();
        }
        self.size = (w, h);
        Ok(())
    }

    pub fn clear_images(&self) {
        self.images.borrow_mut().clear();
    }

    /// Рисует кадр размером `w`×`h` пикселей.
    pub fn paint(&mut self, gfx: &Gfx, w: i32, h: i32, f: impl FnOnce(&Painter)) -> Result<()> {
        let (w, h) = (w.max(1), h.max(1));
        self.resize(w, h)?;
        unsafe {
            self.rt.BindDC(self.dc, &RECT { left: 0, top: 0, right: w, bottom: h })?;
            self.rt.BeginDraw();
            self.rt.Clear(Some(&color(Color::rgba(0))));
            let brush = self.rt.CreateSolidColorBrush(&color(Color::rgba(0xFFFFFFFF)), None)?;
            f(&Painter { rt: &self.rt, gfx, brush, images: &self.images });
            self.rt.EndDraw(None, None)
        }
    }

    /// Выводит нарисованный кадр в многослойное окно с общей прозрачностью `alpha`.
    pub fn present(&self, hwnd: HWND, alpha: u8) -> Result<()> {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE { cx: self.size.0, cy: self.size.1 };
        let src = POINT::default();
        unsafe {
            let screen = GetDC(None);
            let res = UpdateLayeredWindow(
                hwnd,
                Some(screen),
                None,
                Some(&size),
                Some(self.dc),
                Some(&src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
            res
        }
    }

    /// Превращает нарисованный кадр в значок (для трея).
    pub fn to_icon(&self) -> Result<HICON> {
        let (w, h) = self.size;
        let mask_bits = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
        unsafe {
            // Растр нельзя держать выбранным в DC, пока система делает из него значок.
            SelectObject(self.dc, self.old);
            let mask = CreateBitmap(w, h, 1, 1, Some(mask_bits.as_ptr().cast()));
            let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: self.bitmap };
            let icon = CreateIconIndirect(&info);
            let _ = DeleteObject(mask.into());
            SelectObject(self.dc, self.bitmap.into());
            icon
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.bitmap.is_invalid() {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bitmap.into());
            }
            let _ = DeleteDC(self.dc);
        }
    }
}

pub struct Painter<'a> {
    rt: &'a ID2D1DCRenderTarget,
    gfx: &'a Gfx,
    brush: ID2D1SolidColorBrush,
    images: &'a RefCell<HashMap<String, Option<ID2D1Bitmap>>>,
}

impl Painter<'_> {
    fn set(&self, c: Color) {
        unsafe { self.brush.SetColor(&color(c)) };
    }

    pub fn round_rect(&self, r: Rect, radius: f32, c: Color) {
        self.set(c);
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.rt.FillRoundedRectangle(&rr, &self.brush) };
    }

    pub fn stroke_round_rect(&self, r: Rect, radius: f32, c: Color, width: f32) {
        self.set(c);
        let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
        unsafe { self.rt.DrawRoundedRectangle(&rr, &self.brush, width, None::<&ID2D1StrokeStyle>) };
    }

    /// Картинка из файла (путь от папки настроек), вписанная в прямоугольник с сохранением пропорций.
    /// SVG рисуется под нужный размер; одноцветный серый SVG-значок — цветом `tint`, как значки шрифта.
    pub fn image(&self, path: &str, r: Rect, tint: Color) {
        // Картинка готовится ровно под размер на экране: иначе Direct2D сжимает её билинейно,
        // и крупный PNG на маленькой кнопке выходит «лесенкой», как в низком разрешении.
        let (bw, bh) = (r.w().round().max(1.0) as u32, r.h().round().max(1.0) as u32);
        let svg = crate::winutil::is_svg(path);
        let rgb = [tint.r, tint.g, tint.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        let key = if svg { format!("{path}|{bw}x{bh}|{rgb:?}") } else { format!("{path}|{bw}x{bh}") };
        let bmp = {
            let mut cache = self.images.borrow_mut();
            cache.entry(key).or_insert_with(|| if svg { self.load_svg(path, bw, bh, rgb) } else { self.load_image(path, bw, bh) }).clone()
        };
        let Some(bmp) = bmp else { return };
        unsafe {
            let s = bmp.GetSize();
            if s.width <= 0.0 || s.height <= 0.0 {
                return;
            }
            let k = (r.w() / s.width).min(r.h() / s.height);
            // Уже нужного размера — один к одному и по целым пикселям, без размытия.
            let k = if (k - 1.0).abs() < 0.05 { 1.0 } else { k };
            let (w, h) = (s.width * k, s.height * k);
            let (l, t) = ((r.l + (r.w() - w) / 2.0).round(), (r.t + (r.h() - h) / 2.0).round());
            let dest = D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h };
            self.rt.DrawBitmap(&bmp, Some(&dest), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }

    fn load_svg(&self, path: &str, bw: u32, bh: u32, tint: [u8; 3]) -> Option<ID2D1Bitmap> {
        let full = self.gfx.base.borrow().join(path);
        let ((w, h, mut px), _) = crate::winutil::svg_rgba(&full, bw as f32, bh as f32, Some(tint))?;
        // Direct2D ждёт BGRA с премультипликацией.
        for p in px.as_chunks_mut::<4>().0 {
            let a = p[3] as u32;
            let (r, g, b) = (p[0] as u32 * a / 255, p[1] as u32 * a / 255, p[2] as u32 * a / 255);
            p[0] = b as u8;
            p[1] = g as u8;
            p[2] = r as u8;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &props).ok() }
    }

    /// Картинка (PNG, JPG, ICO…), уменьшенная качественным фильтром Windows под `bw`×`bh` пикселей.
    fn load_image(&self, path: &str, bw: u32, bh: u32) -> Option<ID2D1Bitmap> {
        let full = self.gfx.base.borrow().join(path);
        let wic = self.gfx.wic()?;
        let (frame, _bytes) = crate::winutil::wic_frame(&wic, &full, bw.max(bh))?;
        unsafe {
            let (mut sw, mut sh) = (0u32, 0u32);
            frame.GetSize(&mut sw, &mut sh).ok()?;
            if sw == 0 || sh == 0 {
                return None;
            }
            // Сначала премультипликация — иначе по краям прозрачных мест при сжатии появится кайма.
            let pre = wic.CreateFormatConverter().ok()?;
            pre.Initialize(&frame, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
            let k = (bw as f32 / sw as f32).min(bh as f32 / sh as f32);
            let (tw, th) = (((sw as f32 * k).round() as u32).max(1), ((sh as f32 * k).round() as u32).max(1));
            if (tw, th) == (sw, sh) {
                return self.rt.CreateBitmapFromWicBitmap(&pre, None).ok();
            }
            let scaler = wic.CreateBitmapScaler().ok()?;
            let mode = if tw < sw { WICBitmapInterpolationModeFant } else { WICBitmapInterpolationModeHighQualityCubic };
            scaler.Initialize(&pre, tw, th, mode).ok()?;
            self.rt.CreateBitmapFromWicBitmap(&scaler, None).ok()
        }
    }

    pub fn ellipse(&self, r: Rect, c: Color) {
        self.set(c);
        let e = D2D1_ELLIPSE {
            point: Vector2 { X: (r.l + r.r) / 2.0, Y: (r.t + r.b) / 2.0 },
            radiusX: r.w() / 2.0,
            radiusY: r.h() / 2.0,
        };
        unsafe { self.rt.FillEllipse(&e, &self.brush) };
    }

    pub fn text(&self, s: &str, r: Rect, t: &TextStyle) {
        if s.is_empty() || t.size < 1.0 {
            return;
        }
        let wrap = s.contains(' ') || s.contains('\n');
        let wide: Vec<u16> = s.encode_utf16().collect();
        let Ok(mut format) = self.gfx.format(t.size, t.bold, t.h, t.v, wrap, t.icon) else { return };
        if let Some((w, h)) = self.gfx.measure(&wide, &format, t.max_w) {
            let k = (t.max_w / w).min(t.max_h / h);
            if k < 1.0 {
                let Ok(f) = self.gfx.format(t.size * k * 0.97, t.bold, t.h, t.v, wrap, t.icon) else { return };
                format = f;
            }
        }
        self.set(t.color);
        unsafe {
            self.rt.DrawText(
                &wide,
                &format,
                &r.d2d(),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    /// Пиксель BGRA растра поверхности.
    fn pixel(s: &Surface, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * s.size.0 + x) * 4) as usize;
        unsafe { [*s.bits.add(i), *s.bits.add(i + 1), *s.bits.add(i + 2), *s.bits.add(i + 3)] }
    }

    #[test]
    fn image_icon_is_drawn() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        // Картинка 2×2, вся красная (BMP пишем руками: 24 бита, строки снизу вверх).
        let dir = std::env::temp_dir().join(format!("bk-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut bmp = vec![b'B', b'M'];
        let pixels: Vec<u8> = [0u8, 0, 255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0].to_vec();
        let size = 54 + pixels.len() as u32;
        bmp.extend(size.to_le_bytes());
        bmp.extend([0u8; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend(2i32.to_le_bytes());
        bmp.extend(2i32.to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(24u16.to_le_bytes());
        bmp.extend([0u8; 24]);
        bmp.extend(&pixels);
        std::fs::write(dir.join("red.bmp"), &bmp).unwrap();

        let gfx = Gfx::new("Segoe UI").unwrap();
        gfx.set_base(&dir);
        let mut s = Surface::new(&gfx).unwrap();
        let white = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        let green = Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 };
        let full = Rect { l: 0.0, t: 0.0, r: 20.0, b: 20.0 };
        s.paint(&gfx, 20, 20, |p| p.image("red.bmp", full, white)).unwrap();
        let [b, g, r, a] = pixel(&s, 10, 10);
        assert!(r > 200 && g < 40 && b < 40 && a > 200, "пиксель {:?}", [b, g, r, a]);
        // SVG: чёрный квадрат-значок рисуется цветом текста, цветной — своими цветами.
        let square = |fill: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect width="24" height="24" fill="{fill}"/></svg>"#);
        std::fs::write(dir.join("black.svg"), square("black")).unwrap();
        std::fs::write(dir.join("blue.svg"), square("#2050ff")).unwrap();
        s.paint(&gfx, 20, 20, |p| p.image("black.svg", full, green)).unwrap();
        let [b, g, r, a] = pixel(&s, 10, 10);
        assert!(g > 200 && r < 40 && b < 40 && a > 200, "пиксель {:?}", [b, g, r, a]);
        s.paint(&gfx, 20, 20, |p| p.image("blue.svg", full, green)).unwrap();
        let [b, g, r, _] = pixel(&s, 10, 10);
        assert!(b > 200 && g < 120 && r < 60, "пиксель {:?}", [b, g, r]);
        let ((w, h, _), tinted) = crate::winutil::svg_rgba(&dir.join("black.svg"), 64.0, 32.0, Some([255, 255, 255])).unwrap();
        assert_eq!((w, h, tinted), (32, 32, true));
        // Нет файла — ничего не рисуется и не падает.
        s.paint(&gfx, 20, 20, |p| p.image("нет.png", full, white)).unwrap();
        assert_eq!(pixel(&s, 10, 10)[3], 0);
        assert_eq!(crate::winutil::load_rgba(&dir.join("red.bmp")).map(|(w, h, _)| (w, h)), Some((2, 2)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}