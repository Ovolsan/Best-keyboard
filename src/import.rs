//! Перенос раскладок из TabletFriend (`*.yaml`) и Comfort Keys (`Keyboards\*.txt`) в панели.

use crate::action;
use std::path::Path;

pub struct Imported {
    /// Предлагаемый id панели (имя файла без расширения).
    pub id: String,
    pub text: String,
    pub warnings: Vec<String>,
}

pub fn from_file(path: &Path) -> Result<Imported, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = decode(&bytes);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "import".into());
    let name = stem.trim_start_matches('.').to_string();
    match path.extension().and_then(|e| e.to_str()).map(str::to_lowercase).as_deref() {
        Some("yaml" | "yml") => Ok(tabletfriend(&name, &text)),
        Some("txt") => comfort_keys(&name, &text),
        _ => Err("Поддерживаются раскладки TabletFriend (.yaml) и клавиатуры Comfort Keys (.txt)".into()),
    }
}

/// UTF-8 (с BOM или без) или, если не вышло, кодировка Windows-1251 (файлы Comfort Keys).
fn decode(bytes: &[u8]) -> String {
    let b = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| cp1251(c)).collect(),
    }
}

fn cp1251(c: u8) -> char {
    match c {
        0..=0x7F => c as char,
        0xC0..=0xFF => char::from_u32(0x410 + (c - 0xC0) as u32).unwrap_or('?'),
        0xA8 => 'Ё',
        0xB8 => 'ё',
        _ => '?',
    }
}

pub fn file_id(name: &str) -> String {
    let id: String = name
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c.to_lowercase().next().unwrap_or(c) } else { '-' })
        .collect();
    let id = id.trim_matches('-').to_string();
    if id.is_empty() { "panel".into() } else { id }
}

/// Строка TOML в кавычках.
pub fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn num(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r.fract() == 0.0 { format!("{}", r as i64) } else { format!("{r}") }
}

// --- TabletFriend ------------------------------------------------------------------------------

#[derive(Default)]
struct TfButton {
    name: String,
    props: Vec<(String, String)>,
    actions: Vec<String>,
}

impl TfButton {
    fn get(&self, key: &str) -> Option<&str> {
        self.props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
}

/// Убирает комментарий `# …` (вне кавычек) и кавычки вокруг значения.
fn tf_clean(line: &str) -> String {
    let mut in_quotes = false;
    let mut out = String::new();
    for c in line.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => break,
            _ => {}
        }
        out.push(c);
    }
    out.trim_end().to_string()
}

fn tf_unquote(v: &str) -> String {
    let v = v.trim();
    let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
    v.to_string()
}

pub fn tabletfriend(name: &str, src: &str) -> Imported {
    let mut warnings = Vec::new();
    let mut top: Vec<(String, String)> = Vec::new();
    let mut buttons: Vec<TfButton> = Vec::new();
    let mut in_buttons = false;
    let mut list_key: Option<String> = None;
    for raw in src.lines() {
        let line = tf_clean(raw);
        if line.trim().is_empty() {
            continue;
        }
        // TabletFriend отступает табуляцией, но в образцах встречаются и пробелы: таб = 4 пробела.
        let width: usize = line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { 4 } else { 1 }).sum();
        let level = (width + 2) / 4;
        let body = line.trim();
        if level == 0 {
            in_buttons = body.trim_end_matches(':') == "buttons" && body.ends_with(':');
            if let Some((k, v)) = body.split_once(':')
                && !in_buttons
            {
                top.push((k.trim().to_string(), tf_unquote(v)));
            }
            continue;
        }
        if !in_buttons {
            continue;
        }
        if level == 1 && body.ends_with(':') && !body.starts_with('-') {
            buttons.push(TfButton { name: body.trim_end_matches(':').to_string(), ..Default::default() });
            list_key = None;
            continue;
        }
        let Some(b) = buttons.last_mut() else { continue };
        if let Some(item) = body.strip_prefix('-') {
            if list_key.as_deref() == Some("actions") {
                b.actions.push(tf_unquote(item));
            }
            continue;
        }
        if let Some((k, v)) = body.split_once(':') {
            let (k, v) = (k.trim().to_string(), tf_unquote(v));
            if v.is_empty() {
                list_key = Some(k);
            } else {
                list_key = None;
                if k == "action" {
                    b.actions = vec![v];
                } else {
                    b.props.push((k, v));
                }
            }
        }
    }

    let get_top = |k: &str| top.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let width = get_top("layout_width").and_then(|v| v.parse::<usize>().ok()).unwrap_or(2).max(1);

    // Что попадёт на панель: всё, кроме элементов «только в закреплённом режиме» и кнопок закрепления.
    struct Item {
        w: usize,
        h: usize,
        button: Option<usize>,
    }
    let mut items = Vec::new();
    for (bi, b) in buttons.iter().enumerate() {
        let vis = b.get("visibility").unwrap_or("always");
        if vis.starts_with("docked") {
            continue;
        }
        if b.actions.iter().any(|a| a.starts_with("dock") || a.starts_with("undock")) {
            continue;
        }
        let (w, h) = b
            .get("size")
            .and_then(|s| s.split_once(','))
            .and_then(|(w, h)| Some((w.trim().parse::<usize>().ok()?, h.trim().parse::<usize>().ok()?)))
            .unwrap_or((1, 1));
        let spacer = b.get("spacer") == Some("true");
        items.push(Item { w: w.clamp(1, width), h: h.max(1), button: (!spacer).then_some(bi) });
    }

    // Кнопки выкладываются слева направо, сверху вниз в первое свободное место сетки.
    let mut grid: Vec<Vec<bool>> = Vec::new();
    let mut placed: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for it in &items {
        let mut row = 0;
        let (col, row) = 'search: loop {
            for col in 0..=width - it.w {
                let free = (row..row + it.h).all(|r| (col..col + it.w).all(|c| !grid.get(r).is_some_and(|line| line[c])));
                if free {
                    break 'search (col, row);
                }
            }
            row += 1;
        };
        for r in row..row + it.h {
            while grid.len() <= r {
                grid.push(vec![false; width]);
            }
            grid[r][col..col + it.w].fill(true);
        }
        if let Some(bi) = it.button {
            placed.push((bi, col, row, it.w, it.h));
        }
    }

    // Кнопки TabletFriend обычно 2×2: делим на общий делитель, чтобы ячейки были крупнее.
    let g = placed.iter().flat_map(|&(_, c, r, w, h)| [c, r, w, h]).filter(|&v| v > 0).fold(0, gcd).max(1);
    let mut out = String::new();
    out.push_str(&format!("# Перенесено из TabletFriend: {name}.yaml\n"));
    out.push_str(&format!("name = {}\n", quote(name)));
    out.push_str(&format!("unit = {}\n", 24 * g));
    out.push_str("place = \"right\"\n");
    if let Some(app) = get_top("app") {
        out.push_str(&format!("apps = [{}]\n", quote(app)));
    }
    for (bi, c, r, w, h) in placed {
        let b = &buttons[bi];
        let mut steps = Vec::new();
        let mut repeat = false;
        for a in &b.actions {
            match tf_action(a) {
                Ok((s, rep)) => {
                    steps.push(s);
                    repeat |= rep;
                }
                Err(e) => warnings.push(format!("{}: {e}", b.name)),
            }
        }
        out.push_str("\n[[key]]\n");
        out.push_str(&format!("at = [{}, {}]\n", num(c as f32 / g as f32), num(r as f32 / g as f32)));
        if w != g || h != g {
            out.push_str(&format!("size = [{}, {}]\n", num(w as f32 / g as f32), num(h as f32 / g as f32)));
        }
        let (icon, icon_label) = b.get("icon").map(tf_icon).unwrap_or((None, None));
        let label = b.get("text").map(|t| t.replace("\\n", "\n")).or(icon_label);
        if let Some(l) = label {
            out.push_str(&format!("label = {}\n", quote(&l)));
        } else if icon.is_none()
            && let Some(i) = b.get("icon")
        {
            out.push_str(&format!("label = {}\n", quote(i)));
        }
        if let Some(i) = icon {
            out.push_str(&format!("icon = \"{i}\"\n"));
        }
        match steps.len() {
            0 => {}
            1 => out.push_str(&format!("tap = {}\n", quote(&steps[0]))),
            _ => out.push_str(&format!("tap = [{}]\n", steps.iter().map(|s| quote(s)).collect::<Vec<_>>().join(", "))),
        }
        if repeat {
            out.push_str("repeat = true\n");
        }
        match b.get("style").unwrap_or("") {
            "accent" => out.push_str("style = \"accent\"\n"),
            "circular" => out.push_str("shape = \"round\"\n"),
            "circular_accent" => out.push_str("shape = \"round\"\nstyle = \"accent\"\n"),
            _ => {}
        }
    }
    Imported { id: file_id(name), text: out, warnings }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Действие TabletFriend → наше. Второе значение — нужен ли автоповтор.
fn tf_action(a: &str) -> Result<(String, bool), String> {
    let a = a.trim();
    let (head, rest) = a.split_once(' ').map(|(h, r)| (h.to_lowercase(), r.trim())).unwrap_or((a.to_lowercase(), ""));
    let s = match head.as_str() {
        "toggle" => format!("toggle:{rest}"),
        "type" => format!("text:{rest}"),
        "hold" => format!("press:{rest}"),
        "release" => format!("release:{rest}"),
        "wait" => format!("wait:{rest}"),
        "cmd" => format!("run:{rest}"),
        "layout" => format!("switch:{}", file_id(rest)),
        "hide" => "hide".into(),
        "repeat" => return tf_action(rest).map(|(s, _)| (s, true)),
        _ => a.to_string(),
    };
    action::parse(&s).map(|_| (s, false)).map_err(|e| format!("действие «{a}» не перенесено: {e}"))
}

/// Значок Material Design из TabletFriend → значок Windows или подпись.
fn tf_icon(name: &str) -> (Option<&'static str>, Option<String>) {
    let icon = match name {
        "content_copy" => "E8C8",
        "content_paste" => "E77F",
        "content_cut" => "E8C6",
        "delete" | "delete-empty-outline" | "delete_outline" => "E74D",
        "undo" => "E7A7",
        "redo" => "E7A6",
        "content_save" | "save" => "E74E",
        "calculator" => "E8EF",
        "chevron_left" => "E76B",
        "chevron_right" => "E76C",
        "card_text" | "select_all" => "E8B3",
        "pencil" | "pencil_box" => "E70F",
        "magnify" | "search" => "E721",
        "zoom_in" | "magnify_plus" => "E8A3",
        "zoom_out" | "magnify_minus" => "E71F",
        "keyboard" => "E765",
        "apple_keyboard_shift" => return (None, Some("⇧".into())),
        "apple_keyboard_control" => return (None, Some("Ctrl".into())),
        "subdirectory_arrow_left" => return (None, Some("⏎".into())),
        "keyboard_space" => return (None, Some("␣".into())),
        _ => return (None, None),
    };
    (Some(icon), None)
}

// --- Comfort Keys ------------------------------------------------------------------------------

pub fn comfort_keys(name: &str, src: &str) -> Result<Imported, String> {
    struct K {
        vk: u32,
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    }
    let mut keys = Vec::new();
    for line in src.lines() {
        let Some((vk, rest)) = line.split_once('=') else { continue };
        let Ok(vk) = vk.trim().parse::<u32>() else { continue };
        let mut parts = rest.split(';');
        let p1 = parts.next().and_then(|p| p.split_once(','));
        let p2 = parts.next().and_then(|p| p.split_once(','));
        let (Some((x1, y1)), Some((x2, y2))) = (p1, p2) else { continue };
        let n = |s: &str| s.trim().parse::<f32>().ok();
        if let (Some(x1), Some(y1), Some(x2), Some(y2)) = (n(x1), n(y1), n(x2), n(y2)) {
            keys.push(K { vk, x1, y1, x2, y2 });
        }
    }
    if keys.is_empty() {
        return Err("в файле не найдено ни одной клавиши Comfort Keys".into());
    }
    // Размер ячейки — самая частая высота клавиши.
    let mut heights: Vec<i32> = keys.iter().map(|k| (k.y2 - k.y1).round() as i32).collect();
    heights.sort();
    let unit = heights
        .chunk_by(|a, b| a == b)
        .max_by_key(|c| c.len())
        .map(|c| c[0] as f32)
        .unwrap_or(29.0)
        .max(1.0);
    let (minx, miny) = keys.iter().fold((f32::MAX, f32::MAX), |(x, y), k| (x.min(k.x1), y.min(k.y1)));
    let r = |v: f32| (v / unit / 0.05).round() * 0.05;
    keys.sort_by(|a, b| (a.y1, a.x1).partial_cmp(&(b.y1, b.x1)).unwrap_or(std::cmp::Ordering::Equal));

    let mut out = String::new();
    out.push_str(&format!("# Перенесено из Comfort Keys: {name}\n"));
    out.push_str("# Буквы нажимаются как физические клавиши, подписи меняются вместе с раскладкой.\n");
    out.push_str(&format!("name = {}\n", quote(name)));
    out.push_str("unit = 34\nplace = \"bottom\"\n");
    for k in &keys {
        let (w, h) = (r(k.x2 - k.x1).max(0.1), r(k.y2 - k.y1).max(0.1));
        out.push_str("\n[[key]]\n");
        out.push_str(&format!("at = [{}, {}]\n", num(r(k.x1 - minx)), num(r(k.y1 - miny))));
        if (w - 1.0).abs() > 0.01 || (h - 1.0).abs() > 0.01 {
            out.push_str(&format!("size = [{}, {}]\n", num(w), num(h)));
        }
        out.push_str(&format!("tap = {}\n", quote(&ck_action(k.vk))));
        if matches!(k.vk, 8 | 37..=40) {
            out.push_str("repeat = true\n");
        }
    }
    Ok(Imported { id: file_id(name), text: out, warnings: Vec::new() })
}

fn ck_action(vk: u32) -> String {
    let s = match vk {
        8 => "backspace",
        9 => "tab",
        13 => "enter",
        20 => "caps",
        27 => "esc",
        32 => "space",
        33 => "pgup",
        34 => "pgdn",
        35 => "end",
        36 => "home",
        37 => "left",
        38 => "up",
        39 => "right",
        40 => "down",
        45 => "insert",
        46 => "delete",
        91 => "mod:win",
        93 => "apps",
        160 | 16 => "mod:shift",
        161 => "mod:rshift",
        162 | 17 => "mod:ctrl",
        163 => "mod:rctrl",
        164 | 18 => "mod:alt",
        165 => "mod:ralt",
        186 => ";",
        187 => "=",
        188 => ",",
        189 => "-",
        190 => ".",
        191 => "/",
        192 => "`",
        219 => "[",
        220 => "\\",
        221 => "]",
        222 => "'",
        112..=135 => return format!("f{}", vk - 111),
        96..=105 => return format!("num{}", vk - 96),
        48..=57 | 65..=90 => return char::from_u32(vk).unwrap_or('?').to_ascii_lowercase().to_string(),
        _ => return format!("vk:{vk}"),
    };
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    const TF: &str = "# комментарий\nlayout_width: 4\nbutton_size: 14\n\nbuttons:\n\tcopy:\n\t\taction: ctrl+c\n\t\tsize: 2,2\n\t\ticon: content_copy\n\t\ttext: copy\n\tdocked_spacer:\n\t\tspacer: true\n\t\tvisibility: docked\n\t\tsize: 4,1\n    type:\n\t\tactions:\n\t\t- type вс\n\t\t- space\n\t\tsize: 2,2\n\tleft:\n\t\taction: repeat left\n\t\tsize: 2,2\n\tdock:\n\t\taction: dock left\n\t\tsize: 2,2\n\tshift:\n\t\taction: toggle shift\n\t\tsize: 4,2\n";

    #[test]
    fn tabletfriend_layout() {
        let imp = tabletfriend("База", TF);
        assert!(imp.warnings.is_empty(), "{:?}", imp.warnings);
        let def = config::parse_panel(&imp.id, &imp.text).unwrap_or_else(|e| panic!("{e}\n{}", imp.text));
        assert_eq!(def.keys.len(), 4, "{}", imp.text);
        // 2×2 → ячейка 1×1, ширина 4 → 2 кнопки в ряд.
        assert_eq!((def.keys[1].x, def.keys[1].y), (1.0, 0.0));
        assert_eq!((def.keys[2].x, def.keys[2].y), (0.0, 1.0));
        assert!(def.keys[2].repeat);
        assert_eq!(def.keys[3].w, 2.0);
        assert_eq!(def.keys[1].tap.len(), 2);
        assert_eq!(def.keys[0].icon, Some(config::Icon::Glyph('\u{E8C8}')));
        assert_eq!(imp.id, "база");
    }

    #[test]
    fn comfort_keys_layout() {
        let src = "Height=137\n8=432,20;466,49;picb1:1\n65=62,49;91,77;x\n32=121,106;273,136;x\n";
        let imp = comfort_keys(".Narrow О", src).unwrap();
        let def = config::parse_panel("t", &imp.text).unwrap_or_else(|e| panic!("{e}\n{}", imp.text));
        assert_eq!(def.keys.len(), 3);
        assert!(def.keys[0].repeat);
    }

    /// Настоящие файлы с диска: `BK_IMPORT_DIRS="папка1;папка2" cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn real_files() {
        let dirs = std::env::var("BK_IMPORT_DIRS").unwrap_or_default();
        let mut failed = Vec::new();
        for dir in dirs.split(';').filter(|d| !d.is_empty()) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                if !["yaml", "yml", "txt"].contains(&ext.as_str()) {
                    continue;
                }
                match from_file(&path).and_then(|imp| config::parse_panel(&imp.id, &imp.text).map(|d| (imp, d))) {
                    Ok((imp, def)) => println!("{}: {} кнопок, пропущено {}", path.display(), def.keys.len(), imp.warnings.len()),
                    Err(e) => failed.push(format!("{}: {e}", path.display())),
                }
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }

    #[test]
    fn wildcard_apps() {
        assert!(config::wildcard("krita*", "krita.exe"));
        assert!(config::wildcard("*shop*", "photoshop.exe"));
        assert!(!config::wildcard("krita.exe", "kritax.exe"));
        assert!(config::wildcard("*", "a"));
    }
}
