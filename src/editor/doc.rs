//! Модель панели для редактора и запись её обратно в TOML.
//!
//! Файл правится через toml_edit: комментарии, порядок и незнакомые поля сохраняются,
//! меняются только поля, которые редактор знает.

use std::collections::BTreeMap;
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
    /// Значок в углу вместо подписи (для свайпов).
    pub icon: Option<String>,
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
    pub icon_size: Option<f32>,
    pub icon_offset: Option<[f32; 2]>,
    pub slide_step: Option<f32>,
    /// Тачпад со своей скоростью курсора.
    pub touchpad: Option<f32>,
    /// Слои Shift и раскладок: подпись, значок, нажатие и свайпы (остальные места не используются).
    /// Обычного общего слоя здесь нет — это поля самой кнопки.
    pub layers: Vec<(LayerSel, EdLayer)>,
}

/// Какой слой кнопки: общий или своей раскладки (язык заглавными, "RU"), обычный или с Shift.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LayerSel {
    pub lang: Option<String>,
    pub shift: bool,
}

impl LayerSel {
    pub fn is_base(&self) -> bool {
        self.lang.is_none() && !self.shift
    }

    /// Откуда берётся то, что в этом слое не задано, — от частного к общему (как в программе):
    /// раскладка+Shift → Shift → раскладка → обычный.
    pub fn fallbacks(&self) -> Vec<LayerSel> {
        let base = LayerSel::default();
        match (&self.lang, self.shift) {
            (Some(l), true) => vec![LayerSel { lang: None, shift: true }, LayerSel { lang: Some(l.clone()), shift: false }, base],
            (None, true) | (Some(_), false) => vec![base],
            (None, false) => Vec::new(),
        }
    }

    /// Название для заголовков: «RU, с Shift».
    pub fn title(&self) -> String {
        match (&self.lang, self.shift) {
            (Some(l), true) => format!("{l}, с Shift"),
            (Some(l), false) => l.clone(),
            (None, true) => "с Shift".into(),
            (None, false) => "обычный".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdLayer {
    pub label: Option<String>,
    pub icon: Option<String>,
    pub slots: [Act; SLOTS],
}

impl EdLayer {
    pub fn is_empty(&self) -> bool {
        self.label.as_deref().unwrap_or("").is_empty() && self.icon.as_deref().unwrap_or("").is_empty() && self.slots.iter().all(Act::is_empty)
    }
}

static NO_ACT: Act = Act { steps: Vec::new(), label: None, icon: None };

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
            icon_size: None,
            icon_offset: None,
            slide_step: None,
            touchpad: None,
            layers: Vec::new(),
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

    pub fn layer(&self, sel: &LayerSel) -> Option<&EdLayer> {
        self.layers.iter().find(|(s, _)| s == sel).map(|(_, l)| l)
    }

    /// Слой для правки; нет — создаётся (пустые потом убирает `prune_layers`). Не для обычного слоя.
    fn layer_mut(&mut self, sel: &LayerSel) -> &mut EdLayer {
        let i = match self.layers.iter().position(|(s, _)| s == sel) {
            Some(i) => i,
            None => {
                self.layers.push((sel.clone(), EdLayer::default()));
                self.layers.len() - 1
            }
        };
        &mut self.layers[i].1
    }

    pub fn prune_layers(&mut self) {
        self.layers.retain(|(_, l)| !l.is_empty());
    }

    /// Место действия в слое (пустое, если слоя нет).
    pub fn layer_slot(&self, sel: &LayerSel, s: Slot) -> &Act {
        if sel.is_base() {
            return self.slot(s);
        }
        self.layer(sel).map(|l| &l.slots[s as usize]).unwrap_or(&NO_ACT)
    }

    pub fn layer_slot_mut(&mut self, sel: &LayerSel, s: Slot) -> &mut Act {
        if sel.is_base() {
            return self.slot_mut(s);
        }
        &mut self.layer_mut(sel).slots[s as usize]
    }

    pub fn layer_label(&self, sel: &LayerSel) -> Option<&String> {
        if sel.is_base() { self.label.as_ref() } else { self.layer(sel).and_then(|l| l.label.as_ref()) }
    }

    pub fn layer_label_mut(&mut self, sel: &LayerSel) -> &mut Option<String> {
        if sel.is_base() { &mut self.label } else { &mut self.layer_mut(sel).label }
    }

    pub fn layer_icon(&self, sel: &LayerSel) -> Option<&String> {
        if sel.is_base() { self.icon.as_ref() } else { self.layer(sel).and_then(|l| l.icon.as_ref()) }
    }

    pub fn layer_icon_mut(&mut self, sel: &LayerSel) -> &mut Option<String> {
        if sel.is_base() { &mut self.icon } else { &mut self.layer_mut(sel).icon }
    }

    /// Что сработает на месте `s` в слое `sel`, если там пусто, и из какого слоя оно возьмётся.
    /// Свайп в слое Shift берётся только из слоёв Shift (как в программе: `KeyDef::swipe_for`).
    pub fn inherited(&self, sel: &LayerSel, s: Slot) -> Option<(&Act, LayerSel)> {
        sel.fallbacks().into_iter().filter(|f| !(s.is_swipe() && sel.shift && !f.shift)).find_map(|f| {
            let a = self.layer_slot(&f, s);
            (!a.is_empty()).then_some((a, f))
        })
    }

    /// Что действует на месте `s` в слое `sel`: своё или унаследованное.
    pub fn effective(&self, sel: &LayerSel, s: Slot) -> Option<(&Act, LayerSel)> {
        let own = self.layer_slot(sel, s);
        if !own.is_empty() { Some((own, sel.clone())) } else { self.inherited(sel, s) }
    }

    /// Вид кнопки в слое: из самого частного слоя, где задана подпись, значок или нажатие (как в программе).
    /// Возвращает подпись, значок и нажатие (с его слоем) для автоподписи.
    pub fn face(&self, sel: &LayerSel) -> (Option<&String>, Option<&String>, Option<(&Act, LayerSel)>) {
        let mut chain = vec![sel.clone()];
        chain.extend(sel.fallbacks());
        for f in &chain {
            let (label, icon, tap) = (self.layer_label(f), self.layer_icon(f), self.layer_slot(f, Slot::Tap));
            let tap = (!tap.is_empty()).then(|| (tap, f.clone()));
            if label.is_some() || icon.is_some() || tap.is_some() || f.is_base() {
                return (label, icon, tap.or_else(|| self.effective(f, Slot::Tap)));
            }
        }
        (None, None, None)
    }

    /// Кнопка такой, как она работает в раскладке `lang`, но без слоёв раскладок — для
    /// отдельной клавиатуры этого языка. Слой Shift остаётся (своё из «раскладка+Shift» поверх общего).
    pub fn flattened_for(&self, lang: &str) -> EdKey {
        let own = LayerSel { lang: Some(lang.to_string()), shift: false };
        let own_shift = LayerSel { lang: Some(lang.to_string()), shift: true };
        let shift = LayerSel { lang: None, shift: true };
        let mut k = self.clone();
        k.layers.clear();
        for s in LAYER_SLOTS {
            if let Some((a, _)) = self.effective(&own, s) {
                *k.slot_mut(s) = a.clone();
            }
        }
        if let Some(l) = self.layer(&own) {
            if l.label.is_some() {
                k.label = l.label.clone();
            }
            if l.icon.is_some() {
                k.icon = l.icon.clone();
            }
        }
        let mut sh = self.layer(&shift).cloned().unwrap_or_default();
        if let Some(l) = self.layer(&own_shift) {
            for s in LAYER_SLOTS {
                if !l.slots[s as usize].is_empty() {
                    sh.slots[s as usize] = l.slots[s as usize].clone();
                }
            }
            if l.label.is_some() {
                sh.label = l.label.clone();
            }
            if l.icon.is_some() {
                sh.icon = l.icon.clone();
            }
        }
        if !sh.is_empty() {
            k.layers.push((shift, sh));
        }
        k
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
    /// Своя панель для раскладки: язык заглавными → id панели.
    pub lang_panels: BTreeMap<String, String>,
    /// Эта панель — клавиатура для раскладки (язык заглавными).
    pub lang: Option<String>,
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
            icon: t.get("icon").and_then(Value::as_str).map(str::to_string),
        },
        other => Act { steps: steps_of(other), ..Act::default() },
    }
}

fn act_of_item(item: Option<&Item>) -> Act {
    match item {
        Some(Item::Value(v)) => act_of_value(v),
        Some(Item::Table(t)) => Act {
            steps: t.get("do").and_then(Item::as_value).map(steps_of).unwrap_or_default(),
            label: s(t.get("label")),
            icon: s(t.get("icon")),
        },
        _ => Act::default(),
    }
}

/// Слой из таблицы (обычной или встроенной): подпись, значок, нажатие и свайпы.
fn layer_of_item(item: &Item) -> EdLayer {
    let Some(t) = item.as_table_like() else { return EdLayer::default() };
    let mut l = EdLayer { label: s(t.get("label")), icon: s(t.get("icon")), ..EdLayer::default() };
    for slot in LAYER_SLOTS {
        l.slots[slot as usize] = act_of_item(t.get(slot.key()));
    }
    l
}

/// Места, которые бывают в слоях: нажатие и восемь свайпов.
pub const LAYER_SLOTS: [Slot; 9] = [Slot::Tap, Slot::N, Slot::NE, Slot::E, Slot::SE, Slot::S, Slot::SW, Slot::W, Slot::NW];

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
        icon_size: t.get("icon_size").map(|i| f(Some(i), 0.5)),
        icon_offset: t.get("icon_offset").map(|i| pair(Some(i), [0.0, 0.0])),
        touchpad: b(t.get("touchpad"), false).then(|| t.get("touchpad_speed").map(|i| f(Some(i), 1.0)).unwrap_or(1.0)),
        ..EdKey::default()
    };
    if let Some(sh) = t.get("shift") {
        k.layers.push((LayerSel { lang: None, shift: true }, layer_of_item(sh)));
    }
    if let Some(langs) = t.get("lang").and_then(Item::as_table_like) {
        for (code, item) in langs.iter() {
            let lang = Some(code.trim().to_uppercase());
            k.layers.push((LayerSel { lang: lang.clone(), shift: false }, layer_of_item(item)));
            if let Some(sh) = item.as_table_like().and_then(|t| t.get("shift")) {
                k.layers.push((LayerSel { lang, shift: true }, layer_of_item(sh)));
            }
        }
    }
    k.prune_layers();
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
            lang_panels: doc
                .get("lang_panels")
                .and_then(Item::as_table_like)
                .map(|t| t.iter().filter_map(|(l, v)| Some((l.trim().to_uppercase(), v.as_str()?.to_string()))).collect())
                .unwrap_or_default(),
            lang: s(doc.get("lang")).map(|l| l.trim().to_uppercase()),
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

    /// Кнопки как текст TOML (блоки `[[key]]`) — для буфера обмена.
    pub fn copy_keys(&mut self, idx: &[usize]) -> String {
        self.render();
        let mut out = DocumentMut::new();
        let mut arr = ArrayOfTables::new();
        let tables = self.keys_mut();
        for &i in idx {
            if let Some(t) = tables.get(i) {
                arr.push(t.clone());
            }
        }
        out["key"] = Item::ArrayOfTables(arr);
        format!("# Best keyboard: кнопки\n{out}")
    }

    /// Вставляет кнопки из текста TOML. Если они легли бы точно на те же места, что
    /// уже занятые кнопки (вставка в ту же панель), сдвигаются на полклетки. Возвращает номера новых.
    pub fn paste_keys(&mut self, text: &str) -> Result<Vec<usize>, String> {
        let src: DocumentMut = text.parse().map_err(|_| "в буфере обмена не кнопки".to_string())?;
        let Some(arr) = src.get("key").and_then(Item::as_array_of_tables) else {
            return Err("в буфере обмена не кнопки".into());
        };
        let mut keys: Vec<(Table, EdKey)> = arr.iter().map(|t| (t.clone(), key_of_table(t))).collect();
        if keys.is_empty() {
            return Err("в буфере обмена нет кнопок".into());
        }
        let busy = |keys: &[(Table, EdKey)], panel: &EdPanel| {
            keys.iter().any(|(_, k)| panel.keys.iter().any(|e| (e.at[0] - k.at[0]).abs() < 0.01 && (e.at[1] - k.at[1]).abs() < 0.01))
        };
        for _ in 0..40 {
            if !busy(&keys, &self.panel) {
                break;
            }
            for (_, k) in &mut keys {
                k.at = [k.at[0] + 0.5, k.at[1] + 0.5];
            }
        }
        let mut added = Vec::new();
        for (table, key) in keys {
            self.keys_mut().push(table);
            self.panel.keys.push(key);
            added.push(self.panel.keys.len() - 1);
        }
        Ok(added)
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
        set_str(d, "lang", p.lang.as_deref().map(str::to_lowercase).as_deref(), None);
        if p.lang_panels.is_empty() {
            d.remove("lang_panels");
        } else {
            let mut t = InlineTable::new();
            for (l, id) in &p.lang_panels {
                t.insert(l.to_lowercase(), Value::from(id.as_str()));
            }
            d["lang_panels"] = Item::Value(Value::InlineTable(t));
        }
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
    let label = a.label.as_deref().filter(|l| !l.is_empty());
    let icon = a.icon.as_deref().filter(|l| !l.is_empty());
    if label.is_none() && icon.is_none() {
        return Some(steps_value);
    }
    let mut t = InlineTable::new();
    t.insert("do", steps_value);
    if let Some(label) = label {
        t.insert("label", Value::from(label));
    }
    if let Some(icon) = icon {
        t.insert("icon", Value::from(icon));
    }
    Some(Value::InlineTable(t))
}

fn layer_value(l: &EdLayer) -> InlineTable {
    let mut t = InlineTable::new();
    if let Some(v) = l.label.as_deref().filter(|v| !v.is_empty()) {
        t.insert("label", Value::from(v));
    }
    if let Some(v) = l.icon.as_deref().filter(|v| !v.is_empty()) {
        t.insert("icon", Value::from(v));
    }
    for slot in LAYER_SLOTS {
        if let Some(v) = act_value(&l.slots[slot as usize]) {
            t.insert(slot.key(), v);
        }
    }
    t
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
    match k.touchpad {
        Some(speed) => {
            t["touchpad"] = toml_edit::value(true);
            set_num(t, "touchpad_speed", Some(speed), Some(1.0));
        }
        None => {
            t.remove("touchpad");
            t.remove("touchpad_speed");
        }
    }
    match k.icon_size {
        Some(v) => t["icon_size"] = Item::Value(num_value(v)),
        None => {
            t.remove("icon_size");
        }
    }
    match k.icon_offset.filter(|o| *o != [0.0, 0.0]) {
        Some(o) => t["icon_offset"] = Item::Value(pair_value(o)),
        None => {
            t.remove("icon_offset");
        }
    }
    let shift = k.layer(&LayerSel { lang: None, shift: true }).map(layer_value).unwrap_or_default();
    if shift.is_empty() {
        t.remove("shift");
    } else {
        t["shift"] = Item::Value(Value::InlineTable(shift));
    }
    // Слои раскладок: lang.ru = { …, shift = { … } }.
    let mut codes: Vec<&String> = k.layers.iter().filter_map(|(s, _)| s.lang.as_ref()).collect();
    codes.sort();
    codes.dedup();
    let mut langs = Table::new();
    langs.set_dotted(true);
    for code in codes {
        let base = LayerSel { lang: Some(code.clone()), shift: false };
        let mut v = k.layer(&base).map(layer_value).unwrap_or_default();
        let sh = k.layer(&LayerSel { shift: true, ..base }).map(layer_value).unwrap_or_default();
        if !sh.is_empty() {
            v.insert("shift", Value::InlineTable(sh));
        }
        if !v.is_empty() {
            langs.insert(&code.to_lowercase(), Item::Value(Value::InlineTable(v)));
        }
    }
    if langs.is_empty() {
        t.remove("lang");
    } else {
        t["lang"] = Item::Table(langs);
    }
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

    #[test]
    fn shift_layer_icons_and_copy_paste() {
        let mut d = PanelDoc::parse("t", PathBuf::new(), SRC).unwrap();
        let k = &mut d.panel.keys[0];
        let shift = LayerSel { lang: None, shift: true };
        *k.layer_label_mut(&shift) = Some("ВСЁ".into());
        k.layer_slot_mut(&shift, Slot::Tap).steps = vec!["ctrl+shift+c".into()];
        let ru = LayerSel { lang: Some("RU".into()), shift: false };
        k.layer_slot_mut(&ru, Slot::NW).steps = vec!["text:ё".into()];
        k.layer_slot_mut(&LayerSel { shift: true, ..ru.clone() }, Slot::NW).steps = vec!["text:Ё".into()];
        // Пустой слой (только заглянули) в файл не попадает.
        let _ = k.layer_label_mut(&LayerSel { lang: Some("UK".into()), shift: false });
        k.prune_layers();
        k.slot_mut(Slot::S).steps = vec!["ctrl+c".into()];
        k.slot_mut(Slot::S).icon = Some("E8C8".into());
        k.icon = Some("icons/кот.png".into());
        k.icon_size = Some(0.7);
        k.icon_offset = Some([0.1, -0.2]);
        let text = d.render();
        let def = crate::config::parse_panel("t", &text.replace("custom = \"незнакомое поле\"\n", "").replace("extra = 1\n", ""))
            .unwrap_or_else(|e| panic!("{e}\n{text}"));
        let key = &def.keys[0];
        assert_eq!(key.shift.as_ref().unwrap().label.as_deref(), Some("ВСЁ"));
        assert!(text.contains("lang.ru = { nw = \"text:ё\", shift = { nw = \"text:Ё\" } }"), "{text}");
        assert_eq!(key.langs.len(), 1);
        let nw = key.swipe_for(crate::gesture::Dir::NW, true, "RU").unwrap();
        assert_eq!((nw.0.actions.clone(), nw.1), (vec![crate::action::Action::Text("Ё".into())], true));
        assert_eq!(key.icon, Some(crate::config::Icon::Image("icons/кот.png".into())));
        assert_eq!(key.icon_offset, [0.1, -0.2]);
        assert!(key.swipe(crate::gesture::Dir::S).unwrap().icon.is_some());
        let again = PanelDoc::parse("t", PathBuf::new(), &text).unwrap();
        assert_eq!(again.panel.keys[0], d.panel.keys[0]);

        // Копия первой кнопки в ту же панель ложится со сдвигом и с теми же действиями.
        let clip = d.copy_keys(&[0]);
        let added = d.paste_keys(&clip).unwrap();
        assert_eq!(added, vec![2]);
        assert_eq!(d.panel.keys[2].at, [0.5, 0.5]);
        assert_eq!(d.panel.keys[2].layer_label(&LayerSel { lang: None, shift: true }).map(String::as_str), Some("ВСЁ"));
        // Наследование: в RU с Shift на нажатии — общий слой Shift, на свайпе вверх — обычный.
        let k = &d.panel.keys[2];
        let ru_shift = LayerSel { lang: Some("RU".into()), shift: true };
        assert_eq!(k.inherited(&ru_shift, Slot::Tap).map(|(a, l)| (a.steps.clone(), l.shift)), Some((vec!["ctrl+shift+c".into()], true)));
        // Свайп с Shift из обычного слоя не берётся.
        assert!(k.inherited(&ru_shift, Slot::N).is_none());
        assert_eq!(k.face(&ru_shift).0.map(String::as_str), Some("ВСЁ"));
        assert!(d.paste_keys("просто текст").is_err());
    }

    #[test]
    fn touchpad_round_trip() {
        let mut d = PanelDoc::parse("t", PathBuf::from("t.toml"), "[[key]]\nat = [0, 0]\ntap = \"a\"\n").unwrap();
        let i = d.add_key(EdKey { at: [1.0, 0.0], size: [4.0, 3.0], touchpad: Some(2.0), ..EdKey::default() });
        let text = d.render();
        assert!(text.contains("touchpad = true") && text.contains("touchpad_speed = 2"), "{text}");
        let back = PanelDoc::parse("t", PathBuf::from("t.toml"), &text).unwrap();
        assert_eq!(back.panel.keys[i].touchpad, Some(2.0));
        let def = crate::config::parse_panel("t", &text).unwrap();
        assert_eq!(def.keys[1].touchpad, Some(2.0));
    }

    #[test]
    fn keyboard_for_language() {
        let text = "[[key]]\nat = [0, 0]\ntap = \"j\"\nsw = \"shift+[\"\nse = \"shift+]\"\nlang.ru = { nw = \"text:ё\", shift = { nw = \"text:Ё\" } }\n";
        let mut d = PanelDoc::parse("mini", PathBuf::from("mini.toml"), text).unwrap();
        // Копия для RU: то, что работает в RU, без слоёв раскладок.
        let k = d.panel.keys[0].flattened_for("RU");
        assert_eq!(k.slot(Slot::NW).steps, vec!["text:ё".to_string()]);
        assert_eq!(k.slot(Slot::SW).steps, vec!["shift+[".to_string()]);
        assert!(k.layers.iter().all(|(s, _)| s.lang.is_none()));
        let sh = LayerSel { lang: None, shift: true };
        assert_eq!(k.layer_slot(&sh, Slot::NW).steps, vec!["text:Ё".to_string()]);
        // Привязка клавиатур к раскладкам пишется в файл и читается обратно.
        d.panel.lang_panels.insert("RU".into(), "mini ru".into());
        let out = d.render();
        assert!(out.contains("lang_panels = { ru = \"mini ru\" }"), "{out}");
        let def = crate::config::parse_panel("mini", &out).unwrap();
        assert_eq!(def.panel_for_lang("RU"), Some("mini ru"));
        let back = PanelDoc::parse("mini", PathBuf::from("mini.toml"), &out).unwrap();
        assert_eq!(back.panel.lang_panels.get("RU").map(String::as_str), Some("mini ru"));
    }
}
