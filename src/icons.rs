//! Картинки значков: SVG рисует resvg (на всех системах), PNG на Android — tiny-skia.
//! На Windows растровые картинки читает WIC (`winutil::load_rgba`).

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

/// PNG в пиксели RGBA (на Windows вместо этого — WIC со всеми форматами).
#[cfg(not(windows))]
pub fn load_rgba(path: &std::path::Path) -> Option<Rgba> {
    use resvg::tiny_skia;
    let pixmap = tiny_skia::Pixmap::load_png(path).ok()?;
    let (w, h) = (pixmap.width(), pixmap.height());
    Some((w, h, pixmap.take_demultiplied()))
}

#[cfg(windows)]
pub use crate::winutil::load_rgba;
