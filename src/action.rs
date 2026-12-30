//! Действия кнопок и их разбор из строк настроек.
//!
//! Примеры строк: `ctrl+c`, `text:вс `, `mod:shift`, `toggle:ctrl`, `hold:space`,
//! `paste:длинный текст`, `press:shift`, `release:shift`, `wait:200`, `run:calc.exe`, `panel:numpad`, `switch:numpad`,
//! `set:Работа`, `panels`, `lang`, `lang:prev`, `lang:ru`, `scale:1.5`, `scale:1,1.5,2`, `menu`, `move`, `edit`, `none`.

use crate::keys;

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Сочетание клавиш: все, кроме последней, зажимаются по порядку, последняя нажимается.
    Keys(Vec<u16>),
    /// Набрать текст как есть, в любой раскладке.
    Text(String),
    /// Вставить текст через буфер обмена (Ctrl+V) — сразу целиком; прежний текст буфера потом
    /// возвращается. На Android — то же, что `text:`.
    Paste(String),
    /// Модификатор на одно нажатие: касание — до следующей клавиши, двойное касание — фиксация.
    Sticky(u16),
    /// Держать клавишу нажатой до повторного касания.
    Toggle(u16),
    /// Держать клавиши, пока кнопка нажата.
    Hold(Vec<u16>),
    /// Нажать клавиши и не отпускать (в цепочке; отпустить — `release:`).
    Press(Vec<u16>),
    Release(Vec<u16>),
    Wait(u32),
    /// Выполнить командную строку.
    Run(String),
    PanelToggle(String),
    PanelShow(String),
    PanelHide(String),
    /// Заменить эту панель другой на том же месте.
    Switch(String),
    HideSelf,
    /// Показать набор панелей из настроек, остальные незакреплённые спрятать.
    Set(String),
    /// Открыть редактор этой панели.
    Edit,
    /// Масштаб этой панели.
    Scale(ScaleTo),
    /// Показать или спрятать все незакреплённые панели.
    TogglePanels,
    /// Язык ввода в активном окне: следующий, предыдущий или конкретный.
    Language(Lang),
    Menu,
    /// Перетаскивать панель (для долгого нажатия).
    Move,
    Quit,
    /// Плавающие панели вкл/выкл (Android: панели поверх экрана или одна внизу во всю ширину).
    Floating,
    /// Ничего не делать (`none`): в слое Shift или раскладки убирает то, что иначе взялось бы из обычного слоя.
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScaleTo {
    /// Умножить на множитель (`scale:+` / `scale:-`).
    Step(f32),
    /// Одно значение — поставить его; несколько — переключать по кругу.
    Values(Vec<f32>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lang {
    Next,
    Prev,
    /// Двухбуквенный код языка: "RU", "EN", "UK".
    Code(String),
}

pub fn parse(s: &str) -> Result<Action, String> {
    let t = s.trim_start();
    let (head, arg) = match t.split_once(':') {
        Some((h, a)) => (h.trim().to_lowercase(), Some(a)),
        None => (t.trim().to_lowercase(), None),
    };
    let need = |a: Option<&str>| -> Result<String, String> {
        match a.map(str::trim) {
            Some(v) if !v.is_empty() => Ok(v.to_string()),
            _ => Err(format!("«{s}»: после «{head}:» нужно значение")),
        }
    };
    let action = match (head.as_str(), arg) {
        ("text", Some(a)) => Action::Text(a.to_string()),
        ("paste", Some(a)) if !a.is_empty() => Action::Paste(a.to_string()),
        ("paste", _) => return Err(format!("«{s}»: после «paste:» нужен текст")),
        ("mod", a) => Action::Sticky(one_key(&need(a)?)?),
        ("toggle", a) => Action::Toggle(one_key(&need(a)?)?),
        ("hold", a) => Action::Hold(combo(&need(a)?)?),
        ("press", a) => Action::Press(combo(&need(a)?)?),
        ("release", a) => Action::Release(combo(&need(a)?)?),
        ("set", a) => Action::Set(need(a)?),
        ("edit", None) => Action::Edit,
        ("scale", a) => Action::Scale(parse_scale(&need(a)?).ok_or_else(|| format!("«{s}»: масштаб — например scale:1.5, scale:1,1.5,2, scale:120%, scale:+ или scale:-"))?),
        ("wait", a) => Action::Wait(need(a)?.parse().map_err(|_| format!("«{s}»: пауза задаётся в миллисекундах"))?),
        ("run", a) => Action::Run(need(a)?),
        ("panel", a) => Action::PanelToggle(need(a)?),
        ("show", a) => Action::PanelShow(need(a)?),
        ("hide", Some(a)) => Action::PanelHide(need(Some(a))?),
        ("switch", a) => Action::Switch(need(a)?),
        ("vk", Some(_)) => Action::Keys(combo(t)?),
        ("hide", None) => Action::HideSelf,
        ("panels", None) => Action::TogglePanels,
        ("lang", None) => Action::Language(Lang::Next),
        ("lang", a) => Action::Language(match need(a)?.to_lowercase().as_str() {
            "next" | "+" => Lang::Next,
            "prev" | "previous" | "-" => Lang::Prev,
            code => Lang::Code(code.to_uppercase()),
        }),
        ("menu", None) => Action::Menu,
        ("move", None) => Action::Move,
        ("quit", None) => Action::Quit,
        ("floating", None) => Action::Floating,
        ("none", None) => Action::Nothing,
        (_, None) => match combo(t) {
            Ok(vks) => Action::Keys(vks),
            // Один знак, которого нет на клавишах («@», «№», «~»), печатается как текст — в любой раскладке.
            Err(_) if t.trim().chars().count() == 1 => Action::Text(t.trim().to_string()),
            Err(e) => return Err(e),
        },
        (h, Some(_)) => return Err(format!("«{s}»: неизвестное действие «{h}:»")),
    };
    Ok(action)
}

/// `+`, `-`, `1.5`, `120%`, `1, 1.5, 2`.
fn parse_scale(a: &str) -> Option<ScaleTo> {
    match a.trim() {
        "+" => return Some(ScaleTo::Step(1.15)),
        "-" => return Some(ScaleTo::Step(1.0 / 1.15)),
        _ => {}
    }
    let values: Option<Vec<f32>> = a
        .split([',', ';'])
        .map(|v| {
            let v = v.trim();
            let n = match v.strip_suffix('%') {
                Some(p) => p.trim().replace(',', ".").parse::<f32>().ok()? / 100.0,
                None => v.parse::<f32>().ok()?,
            };
            (0.3..=4.0).contains(&n).then_some(n)
        })
        .collect();
    values.filter(|v| !v.is_empty()).map(ScaleTo::Values)
}

fn one_key(name: &str) -> Result<u16, String> {
    keys::parse(name).ok_or_else(|| format!("неизвестная клавиша «{name}»"))
}

/// `ctrl+shift+a` → коды клавиш. Знак плюс на цифровом блоке пишется `num+`.
fn combo(s: &str) -> Result<Vec<u16>, String> {
    let mut parts: Vec<String> = Vec::new();
    for p in s.split('+') {
        match parts.last_mut() {
            Some(last) if p.is_empty() => last.push('+'),
            _ => parts.push(p.to_string()),
        }
    }
    if parts.iter().any(|p| p.trim().is_empty()) {
        return Err(format!("«{s}»: пустая клавиша в сочетании"));
    }
    parts.iter().map(|p| one_key(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::vk::*;

    #[test]
    fn combos() {
        assert_eq!(parse("ctrl+c"), Ok(Action::Keys(vec![VK_LCONTROL.0, b'C' as u16])));
        assert_eq!(parse("ctrl+num+"), Ok(Action::Keys(vec![VK_LCONTROL.0, VK_ADD.0])));
        assert_eq!(parse("Enter"), Ok(Action::Keys(vec![VK_RETURN.0])));
        // Знак не с клавиши — текст; знак с клавиши и русская буква — клавиша (зависят от раскладки).
        assert_eq!(parse("@"), Ok(Action::Text("@".into())));
        assert_eq!(parse("№"), Ok(Action::Text("№".into())));
        assert_eq!(parse("["), Ok(Action::Keys(vec![VK_OEM_4.0])));
        assert_eq!(parse("ё"), Ok(Action::Keys(vec![VK_OEM_3.0])));
        assert!(parse("ctrl+@").is_err() && parse("неизвестно").is_err());
        assert_eq!(parse("vk:233"), Ok(Action::Keys(vec![233])));
        assert!(parse("ctrl+").is_err());
    }

    #[test]
    fn text_keeps_spaces() {
        assert_eq!(parse("text:вс "), Ok(Action::Text("вс ".into())));
        assert_eq!(parse("text: a:b"), Ok(Action::Text(" a:b".into())));
    }

    #[test]
    fn commands() {
        assert_eq!(parse("mod:shift"), Ok(Action::Sticky(VK_LSHIFT.0)));
        assert_eq!(parse("toggle:ctrl"), Ok(Action::Toggle(VK_LCONTROL.0)));
        assert_eq!(parse("hold:space"), Ok(Action::Hold(vec![VK_SPACE.0])));
        assert_eq!(parse("wait:150"), Ok(Action::Wait(150)));
        assert_eq!(parse("panel:numpad"), Ok(Action::PanelToggle("numpad".into())));
        assert_eq!(parse("hide"), Ok(Action::HideSelf));
        assert_eq!(parse("hide:base"), Ok(Action::PanelHide("base".into())));
        assert_eq!(parse("panels"), Ok(Action::TogglePanels));
        assert_eq!(parse("floating"), Ok(Action::Floating));
        assert_eq!(parse("none"), Ok(Action::Nothing));
        assert_eq!(parse("paste:Добрий день, a:b"), Ok(Action::Paste("Добрий день, a:b".into())));
        assert!(parse("paste:").is_err());
        assert_eq!(parse("lang"), Ok(Action::Language(Lang::Next)));
        assert_eq!(parse("lang:prev"), Ok(Action::Language(Lang::Prev)));
        assert_eq!(parse("scale:+"), Ok(Action::Scale(ScaleTo::Step(1.15))));
        assert_eq!(parse("scale:1, 1.5,200%"), Ok(Action::Scale(ScaleTo::Values(vec![1.0, 1.5, 2.0]))));
        assert!(parse("scale:9").is_err());
        assert_eq!(parse("lang:ru"), Ok(Action::Language(Lang::Code("RU".into()))));
        assert!(parse("panel:").is_err());
        assert!(parse("blah:1").is_err());
    }
}
