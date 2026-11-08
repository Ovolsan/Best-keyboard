//! Модель панели для редактора и запись её обратно в TOML.
//!
//! Файл правится через toml_edit: комментарии, порядок и незнакомые поля сохраняются,
//! меняются только поля, которые редактор знает.

use std::path::PathBuf;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value};

/// Место действия на кнопке.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Tap,
    Long,
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
    Cw,
    Ccw,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
}

pub const SLOTS: usize = 16;

impl Slot {
    pub const ALL: [Slot; SLOTS] = [
        Slot::Tap,
        Slot::Long,
        Slot::N,
        Slot::NE,
        Slot::E,
        Slot::SE,
        Slot::S,
        Slot::SW,
        Slot::W,
        Slot::NW,
        Slot::Cw,
        Slot::Ccw,
        Slot::SlideLeft,
        Slot::SlideRight,
        Slot::SlideUp,
        Slot::SlideDown,
    ];

    /// Имя поля в файле (для слайдера — внутри `slider = { … }`).
    pub fn key(self) -> &'static str {
        match self {
            Slot::Tap => "tap",
            Slot::Long => "long",
            Slot::N => "n",
            Slot::NE => "ne",
            Slot::E => "e",
            Slot::SE => "se",
            Slot::S => "s",
            Slot::SW => "sw",
            Slot::W => "w",
            Slot::NW => "nw",
            Slot::Cw => "cw",
            Slot::Ccw => "ccw",
            Slot::SlideLeft => "left",
            Slot::SlideRight => "right",
            Slot::SlideUp => "up",
            Slot::SlideDown => "down",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Slot::Tap => "Нажатие",
            Slot::Long => "Долгое нажатие",
            Slot::N => "Свайп вверх",
            Slot::NE => "Свайп вверх-вправо",
            Slot::E => "Свайп вправо",
            Slot::SE => "Свайп вниз-вправо",
            Slot::S => "Свайп вниз",
            Slot::SW => "Свайп вниз-влево",
            Slot::W => "Свайп влево",
            Slot::NW => "Свайп вверх-влево",
            Slot::Cw => "Круг по часовой",
            Slot::Ccw => "Круг против часовой",
            Slot::SlideLeft => "Слайдер: влево",
            Slot::SlideRight => "Слайдер: вправо",
            Slot::SlideUp => "Слайдер: вверх",
            Slot::SlideDown => "Слайдер: вниз",
        }
    }

    pub fn is_swipe(self) -> bool {
        matches!(self, Slot::N | Slot::NE | Slot::E | Slot::SE | Slot::S | Slot::SW | Slot::W | Slot::NW)
    }

    pub fn is_slider(self) -> bool {
        matches!(self, Slot::SlideLeft | Slot::SlideRight | Slot::SlideUp | Slot::SlideDown)
    }
}

/// Действие в редакторе: шаги цепочки строками и необязательная своя подпись.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Act {
    pub steps: Vec<String>,
    pub label: Option<String>,
}

impl Act {
    pub fn is_empty(&self) -> bool {
        self.steps.iter().all(|s| s.trim().is_empty())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdKey {
    pub at: [f32; 2],
    pub size: [f32; 2],
    pub label: Option<String>,
    pub slots: [Act; SLOTS],
    pub repeat: bool,
    pub accent: bool,
    pub round: bool,
    pub font: Option<f32>,
    pub icon: Option<String>,
    pub slide_step: Option<f32>,
}

impl Default for EdKey {
    fn default() -> EdKey {
        EdKey {
            at: [0.0, 0.0],
            size: [1.0, 1.0],
            label: None,
            slots: Default::default(),
            repeat: false,
            accent: false,
            round: false,
            font: None,
            icon: None,
            slide_step: None,
        }
    }
}

impl EdKey {
    pub fn slot(&self, s: Slot) -> &Act {
        &self.slots[s as usize]
    }

    pub fn slot_mut(&mut self, s: Slot) -> &mut Act {
        &mut self.slots[s as usize]
    }

    pub fn has_slider(&self) -> bool {
        Slot::ALL.iter().any(|s| s.is_slider() && !self.slot(*s).is_empty())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EdPanel {
    pub name: String,
    pub unit: f32,
    pub gap: f32,
    pub padding: f32,
    pub opacity: f32,
    pub background: bool,
    pub pinned: bool,
    pub visible: bool,
    pub place: String,
    pub swipe_distance: Option<f32>,
    pub apps: Vec<String>,
    pub keys: Vec<EdKey>,
}

pub const PLACES: [(&str, &str); 9] = [
    ("center", "по центру"),
    ("top", "сверху"),
    ("bottom", "снизу"),
    ("left", "слева"),
    ("right", "справа"),
    ("top-left", "сверху слева"),
    ("top-right", "сверху справа"),
    ("bottom-left", "снизу слева"),
    ("bottom-right", "снизу справа"),
];

/// Открытый файл панели: документ TOML и его разобранная модель.
pub struct PanelDoc {
    pub id: String,
    pub path: PathBuf,
    pub doc: DocumentMut,
    pub panel: EdPanel,
}

// --- Чтение -----------------------------------------------------------------------------------

fn f(item: Option<&Item>, default: f32) -> f32 {
    item.and_then(|i| i.as_float().map(|v| v as f32).or_else(|| i.as_integer().map(|v| v as f32))).unwrap_or(default)
}

fn fv(v: Option<&Value>) -> Option<f32> {
    v.and_then(|v| v.as_float().map(|x| x as f32).or_else(|| v.as_integer().map(|x| x as f32)))
}

fn b(item: Option<&Item>, default: bool) -> bool {
    item.and_then(Item::as_bool).unwrap_or(default)
}

fn s(item: Option<&Item>) -> Option<String> {
    item.and_then(Item::as_str).map(str::to_string)
}

fn pair(item: Option<&Item>, default: [f32; 2]) -> [f32; 2] {
    match item.and_then(Item::as_array) {
        Some(a) => [fv(a.get(0)).unwrap_or(default[0]), fv(a.get(1)).unwrap_or(default[1])],
        None => default,
    }
}

fn steps_of(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.value().clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

fn act_of_value(v: &Value) -> Act {
    match v {
        Value::InlineTable(t) => Act {
            steps: t.get("do").map(steps_of).unwrap_or_default(),
            label: t.get("label").and_then(Value::as_str).map(str::to_string),
        },
        other => Act { steps: steps_of(other), label: None },
    }
}

fn act_of_item(item: Option<&Item>) -> Act {
    match item {
        Some(Item::Value(v)) => act_of_value(v),
        Some(Item::Table(t)) => Act {
            steps: t.get("do").and_then(Item::as_value).map(steps_of).unwrap_or_default(),
            label: s(t.get("label")),
        },
        _ => Act::default(),
    }
}

fn key_of_table(t: &Table) -> EdKey {
    let mut k = EdKey {
        at: pair(t.get("at"), [0.0, 0.0]),
        size: pair(t.get("size"), [1.0, 1.0]),
        label: s(t.get("label")),
        repeat: b(t.get("repeat"), false),
        accent: s(t.get("style")).as_deref() == Some("accent"),
        round: s(t.get("shape")).as_deref() == Some("round"),
        font: t.get("font").map(|i| f(Some(i), 0.4)),
        icon: s(t.get("icon")),
        ..EdKey::default()
    };
    for slot in Slot::ALL.into_iter().filter(|s| !s.is_slider()) {
        *k.slot_mut(slot) = act_of_item(t.get(slot.key()));
    }
    if let Some(slider) = t.get("slider").and_then(Item::as_inline_table) {
        for slot in Slot::ALL.into_iter().filter(|s| s.is_slider()) {
            if let Some(v) = slider.get(slot.key()) {
                *k.slot_mut(slot) = act_of_value(v);
            }
        }
        k.slide_step = fv(slider.get("step"));
    }
    k
}

impl PanelDoc {
    pub fn parse(id: &str, path: PathBuf, text: &str) -> Result<PanelDoc, String> {
        let doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
        let keys = doc.get("key").and_then(Item::as_array_of_tables).map(|a| a.iter().map(key_of_table).collect()).unwrap_or_default();
        let panel = EdPanel {
            name: s(doc.get("name")).unwrap_or_else(|| id.to_string()),
            unit: f(doc.get("unit"), 34.0),
            gap: f(doc.get("gap"), 3.0),
            padding: f(doc.get("padding"), 4.0),
            opacity: f(doc.get("opacity"), 1.0),
            background: b(doc.get("background"), true),
            pinned: b(doc.get("pinned"), false),
            visible: b(doc.get("visible"), false),
            place: s(doc.get("place")).unwrap_or_else(|| "center".into()),
            swipe_distance: doc.get("swipe_distance").map(|i| f(Some(i), 0.4)),
            apps: doc
                .get("apps")
                .and_then(Item::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            keys,
        };
        Ok(PanelDoc { id: id.to_string(), path, doc, panel })
    }

    pub fn load(id: &str, path: PathBuf) -> Result<PanelDoc, String> {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        PanelDoc::parse(id, path, &text)
    }

    fn keys_mut(&mut self) -> &mut ArrayOfTables {
        if !self.doc.get("key").is_some_and(Item::is_array_of_tables) {
            self.doc["key"] = Item::ArrayOfTables(ArrayOfTables::new());
        }
        self.doc["key"].as_array_of_tables_mut().expect("key — массив таблиц")
    }

    // --- Изменения структуры: сразу и в модели, и в документе, чтобы номера совпадали ----------

    pub fn add_key(&mut self, key: EdKey) -> usize {
        self.keys_mut().push(Table::new());
        self.panel.keys.push(key);
        self.panel.keys.len() - 1
    }

    pub fn duplicate_key(&mut self, i: usize) -> usize {
        let table = self.keys_mut().get(i).cloned().unwrap_or_default();
        self.keys_mut().push(table);
        let mut key = self.panel.keys[i].clone();
        key.at[0] += 0.5;
        key.at[1] += 0.5;
        self.panel.keys.push(key);
        self.panel.keys.len() - 1
    }

    pub fn remove_key(&mut self, i: usize) {
        self.keys_mut().remove(i);
        self.panel.keys.remove(i);
    }

    // --- Запись -----------------------------------------------------------------------------

    /// Переносит модель в документ и возвращает текст файла.
    pub fn render(&mut self) -> String {
        let p = self.panel.clone();
        let d = &mut self.doc;
        set_str(d, "name", Some(&p.name), None);
        set_num(d, "unit", Some(p.unit), Some(34.0));
        set_num(d, "gap", Some(p.gap), Some(3.0));
        set_num(d, "padding", Some(p.padding), Some(4.0));
        set_num(d, "opacity", Some(p.opacity), Some(1.0));
        set_bool(d, "background", p.background, true);
        set_bool(d, "pinned", p.pinned, false);
        set_bool(d, "visible", p.visible, false);
        set_str(d, "place", Some(&p.place), Some("center"));
        set_num(d, "swipe_distance", p.swipe_distance, None);
        if p.apps.is_empty() {
            d.remove("apps");
        } else {
            d["apps"] = toml_edit::value(p.apps.iter().map(String::as_str).collect::<Array>());
        }
        let tables = self.keys_mut();
        for (i, k) in p.keys.iter().enumerate() {
            if let Some(t) = tables.get_mut(i) {
                write_key(t, k);
            }
        }
        self.doc.to_string()
    }
}

fn num_value(v: f32) -> Value {
    let r = ((v as f64) * 100.0).round() / 100.0;
    if r.fract() == 0.0 { Value::from(r as i64) } else { Value::from(r) }
}

fn pair_value(v: [f32; 2]) -> Value {
    let mut a = Array::new();
    a.push(num_value(v[0]));
    a.push(num_value(v[1]));
    Value::Array(a)
}

/// Записать поле; значение по умолчанию не добавляется, если поля в файле не было.
fn set_num(t: &mut Table, key: &str, v: Option<f32>, default: Option<f32>) {
    match v {
        None => {
            t.remove(key);
        }
        Some(v) if default.is_some_and(|d| (d - v).abs() < 1e-4) && !t.contains_key(key) => {}
        Some(v) => t[key] = Item::Value(num_value(v)),
    }
}

fn set_bool(t: &mut Table, key: &str, v: bool, default: bool) {
    if v == default && !t.contains_key(key) {
        return;
    }
    t[key] = toml_edit::value(v);
}

fn set_str(t: &mut Table, key: &str, v: Option<&str>, default: Option<&str>) {
    match v {
        None | Some("") => {
            t.remove(key);
        }
        Some(v) if default == Some(v) && !t.contains_key(key) => {}
        Some(v) => t[key] = toml_edit::value(v),
    }
}

fn act_value(a: &Act) -> Option<Value> {
    let steps: Vec<&str> = a.steps.iter().map(String::as_str).filter(|s| !s.trim().is_empty()).collect();
    if steps.is_empty() {
        return None;
    }
    let steps_value = if steps.len() == 1 { Value::from(steps[0]) } else { Value::Array(steps.into_iter().collect()) };
    match a.label.as_deref().filter(|l| !l.is_empty()) {
        Some(label) => {
            let mut t = InlineTable::new();
            t.insert("do", steps_value);
            t.insert("label", Value::from(label));
            Some(Value::InlineTable(t))
        }
        None => Some(steps_value),
    }
}

fn write_key(t: &mut Table, k: &EdKey) {
    t["at"] = Item::Value(pair_value(k.at));
    if k.size == [1.0, 1.0] {
        t.remove("size");
    } else {
        t["size"] = Item::Value(pair_value(k.size));
    }
    set_str(t, "label", k.label.as_deref(), None);
    set_str(t, "icon", k.icon.as_deref(), None);
    for slot in Slot::ALL.into_iter().filter(|s| !s.is_slider()) {
        match act_value(k.slot(slot)) {
            Some(v) => t[slot.key()] = Item::Value(v),
            None => {
                t.remove(slot.key());
            }
        }
    }
    let mut slider = InlineTable::new();
    for slot in Slot::ALL.into_iter().filter(|s| s.is_slider()) {
        if let Some(v) = act_value(k.slot(slot)) {
            slider.insert(slot.key(), v);
        }
    }
    if slider.is_empty() {
        t.remove("slider");
    } else {
        if let Some(step) = k.slide_step {
            slider.insert("step", num_value(step));
        }
        t["slider"] = Item::Value(Value::InlineTable(slider));
    }
    if k.repeat {
        t["repeat"] = toml_edit::value(true);
    } else {
        t.remove("repeat");
    }
    set_str(t, "style", k.accent.then_some("accent"), None);
    set_str(t, "shape", k.round.then_some("round"), None);
    match k.font {
        Some(v) => t["font"] = Item::Value(num_value(v)),
        None => {
            t.remove("font");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"# Моя панель — комментарий сохраняется
name = "Тест"
unit = 40
custom = "незнакомое поле"

# первая кнопка
[[key]]
at = [0, 0]
tap = "ctrl+c"
n = { do = "ctrl+a", label = "Всё" }
slider = { left = "left", step = 0.2 }
extra = 1

[[key]]
at = [1, 0]
size = [2, 1]
tap = ["text:вс", "space"]
"#;

    #[test]
    fn round_trip_keeps_comments_and_unknown_fields() {
        let mut d = PanelDoc::parse("t", PathBuf::new(), SRC).unwrap();
        assert_eq!(d.panel.keys.len(), 2);
        assert_eq!(d.panel.keys[0].slot(Slot::N).label.as_deref(), Some("Всё"));
        assert_eq!(d.panel.keys[0].slot(Slot::SlideLeft).steps, vec!["left"]);
        assert_eq!(d.panel.keys[1].slot(Slot::Tap).steps.len(), 2);
        let same = d.render();
        assert!(same.contains("# первая кнопка") && same.contains("custom") && same.contains("extra = 1"));
        crate::config::parse_panel("t", &same.replace("custom = \"незнакомое поле\"\n", "").replace("extra = 1\n", "")).unwrap();

        d.panel.keys[0].at = [0.5, 0.25];
        d.panel.keys[0].slot_mut(Slot::N).label = None;
        d.panel.keys[0].slot_mut(Slot::E).steps = vec!["ctrl+right".into()];
        d.remove_key(1);
        let i = d.add_key(EdKey { at: [3.0, 0.0], ..EdKey::default() });
        d.panel.keys[i].slot_mut(Slot::Tap).steps = vec!["enter".into()];
        let text = d.render();
        assert!(text.contains("at = [0.5, 0.25]"), "{text}");
        assert!(text.contains("n = \"ctrl+a\""), "{text}");
        assert!(text.contains("e = \"ctrl+right\""), "{text}");
        assert!(!text.contains("вс"), "{text}");
        assert!(text.contains("tap = \"enter\""), "{text}");
        let again = PanelDoc::parse("t", PathBuf::new(), &text).unwrap();
        assert_eq!(again.panel.keys, d.panel.keys);
    }
}
