//! Касания панели: нажатие, свайп, слайдер, круг, долгое нажатие и автоповтор, удержание (`hold:`),
//! перетаскивание панели. Координаты любые, но одни для точек касания и `Geo::key_rect`.

use crate::action::Action;
use crate::config::{PanelDef, Settings};
use crate::engine::draw::Rect;
use crate::gesture::{self, Circle, Dir};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Нажата, ещё не сдвинулась дальше порога.
    Pressed,
    /// Сдвинулась: при отпускании сработает свайп `dir`.
    Swiping,
    /// Слайдер: действие повторяется по ходу движения, отпускание ничего не добавляет.
    Sliding,
    /// Обвели круг: при отпускании сработает круговой жест (`true` — по часовой).
    Circled(bool),
    /// Долгое нажатие повторяет действие.
    Repeating,
    /// Кнопка уже сработала (долгое нажатие, быстрый набор), отпускание ничего не делает.
    LongDone,
    /// Перетаскивание панели.
    Dragging,
    /// Касание ведёт система (тачпад на Windows); движок его не трогает.
    Pad,
}

/// Одно касание пальцем, пером или кнопкой мыши.
#[derive(Clone, Debug)]
pub struct Touch {
    pub id: u32,
    pub finger: bool,
    pub key: Option<usize>,
    pub start: (f32, f32),
    pub last: (f32, f32),
    pub phase: Phase,
    pub dir: Option<Dir>,
    /// Клавиши, зажатые этой кнопкой (`hold:`).
    pub held: Vec<u16>,
    pub circle: Circle,
    /// Слайдер: ось (`true` — горизонталь) и точка, от которой отсчитывается следующий шаг.
    pub slide: Option<(bool, f32)>,
    /// Когда коснулись, мс.
    pub down_ms: u64,
}

impl Touch {
    pub fn new(id: u32, finger: bool, key: Option<usize>, x: f32, y: f32, phase: Phase, now_ms: u64) -> Touch {
        Touch {
            id,
            finger,
            key,
            start: (x, y),
            last: (x, y),
            phase,
            dir: None,
            held: Vec::new(),
            circle: Circle::default(),
            slide: None,
            down_ms: now_ms,
        }
    }
}

/// Что сделать системе после касания.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Выполнить действия кнопки; `shift_layer` — они из слоя Shift (наш Shift на это время отпускается).
    Run { actions: Vec<Action>, shift_layer: bool },
    /// Шаг слайдера: модификаторы на одно нажатие не сбрасываются до конца движения.
    Slide(Vec<Action>),
    /// Слайдер отпустили: теперь сбросить модификаторы на одно нажатие.
    SlideEnd,
    /// `hold:` — нажать и держать / отпустить.
    Press(Vec<u16>),
    Release(Vec<u16>),
    /// Через `ms` позвать `Keypad::timer(id)`; `CancelTimer` — не звать.
    Timer(u32, u32),
    CancelTimer(u32),
    /// Началось перетаскивание панели касанием `id`: запомнить, где панель стоит.
    DragStart(u32),
    /// Панель тащат: сдвиг от начала перетаскивания.
    Drag(u32, f32, f32),
    DragEnd(u32),
    /// Перерисовать панель.
    Redraw,
}

/// Второй палец на панели, пока первый держит кнопку.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondFinger {
    /// Перетаскивание панели вторым пальцем; кнопка под первым не срабатывает (Windows).
    Drag,
    /// Если первый палец держит кнопку дольше `ms` — перетаскивание за него; иначе это быстрый набор:
    /// кнопка первого срабатывает сразу, чтобы буквы шли в том порядке, в каком нажаты (плавающая панель Android).
    RollOrDrag(u64),
    /// Только быстрый набор (клавиатура внизу экрана Android: её не двигают).
    Roll,
}

/// Чем отличаются системы и режимы.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub second_finger: SecondFinger,
    /// Касание пустого места (и тачпада без своей обработки) тащит панель.
    pub drag_empty: bool,
    /// `long = "move"`: подержать и тащить.
    pub long_move: bool,
}

/// Размеры панели в пикселях.
pub struct Geo<'a> {
    /// Ячейка — для порогов свайпа и круга.
    pub unit: f32,
    /// Ячейка по горизонтали и вертикали — для шага слайдера.
    pub unit_x: f32,
    pub unit_y: f32,
    /// Прямоугольник кнопки в тех же координатах, что и касания.
    pub key_rect: &'a dyn Fn(usize) -> Rect,
    /// Насколько можно промахнуться мимо кнопки, отпуская её.
    pub slack: f32,
    /// Не меньше этого порог свайпа и шаг следа круга (палец на мелких кнопках дрожит).
    pub min_threshold: f32,
    pub min_step: f32,
}

/// Всё, что нужно для разбора касания.
pub struct Env<'a> {
    pub settings: &'a Settings,
    pub def: &'a PanelDef,
    pub shift: bool,
    pub lang: &'a str,
    pub geo: Geo<'a>,
    pub rules: Rules,
    pub now_ms: u64,
    /// Клавиша уже нажата (её не нажимаем и не отпускаем за кого-то другого).
    pub is_held: &'a dyn Fn(u16) -> bool,
}

#[derive(Default)]
pub struct Keypad {
    pub touches: Vec<Touch>,
}

fn only_move(a: &[Action]) -> bool {
    matches!(a, [Action::Move])
}

impl Keypad {
    pub fn find(&self, id: u32) -> Option<&Touch> {
        self.touches.iter().find(|t| t.id == id)
    }

    pub fn is_dragging(&self) -> bool {
        self.touches.iter().any(|t| t.phase == Phase::Dragging)
    }

    /// Касание на кнопке `key` (None — пустое место) в точке `x`, `y`.
    pub fn down(&mut self, env: &Env, id: u32, finger: bool, x: f32, y: f32, key: Option<usize>) -> Vec<Effect> {
        let mut fx = Vec::new();
        if let Some(n) = self.touches.iter().position(|t| t.id == id) {
            let old = self.touches.remove(n);
            fx.extend(Self::released(&old));
        }
        let rules = env.rules;
        // Второй палец, пока первый на панели.
        if finger && let Some(first) = self.touches.iter().position(|t| t.finger && t.phase != Phase::Pad) {
            match rules.second_finger {
                SecondFinger::Drag => {
                    let f = &mut self.touches[first];
                    // Если панель уже тащат одним пальцем, второй палец просто ничего не делает.
                    let phase = if f.phase == Phase::Dragging {
                        Phase::LongDone
                    } else {
                        fx.push(Effect::CancelTimer(f.id));
                        if !f.held.is_empty() {
                            fx.push(Effect::Release(std::mem::take(&mut f.held)));
                        }
                        f.phase = Phase::LongDone;
                        fx.push(Effect::DragStart(id));
                        Phase::Dragging
                    };
                    self.touches.push(Touch::new(id, finger, None, x, y, phase, env.now_ms));
                    fx.push(Effect::Redraw);
                    return fx;
                }
                SecondFinger::RollOrDrag(ms) => {
                    if self.touches.iter().any(|t| t.phase == Phase::Dragging) {
                        return fx;
                    }
                    let f = &mut self.touches[first];
                    if f.phase == Phase::Pressed && f.held.is_empty() && env.now_ms.saturating_sub(f.down_ms) >= ms {
                        fx.push(Effect::CancelTimer(f.id));
                        f.phase = Phase::Dragging;
                        f.key = None;
                        f.start = f.last;
                        fx.push(Effect::DragStart(f.id));
                        fx.push(Effect::Redraw);
                        return fx;
                    }
                }
                SecondFinger::Roll => {}
            }
        }
        if key.is_none() {
            if rules.drag_empty {
                self.touches.push(Touch::new(id, finger, None, x, y, Phase::Dragging, env.now_ms));
                fx.push(Effect::DragStart(id));
                fx.push(Effect::Redraw);
            }
            return fx;
        }
        // Быстрый набор: прежняя кнопка, которую ещё не повели, срабатывает сразу.
        if rules.second_finger != SecondFinger::Drag {
            for t in &mut self.touches {
                if t.phase == Phase::Pressed && t.held.is_empty()
                    && let Some(k) = t.key
                {
                    fx.push(Effect::CancelTimer(t.id));
                    t.phase = Phase::LongDone;
                    let (tap, layer) = env.def.keys[k].tap_for(env.shift, env.lang);
                    if !tap.is_empty() {
                        fx.push(Effect::Run { actions: tap.to_vec(), shift_layer: layer });
                    }
                }
            }
        }
        let mut t = Touch::new(id, finger, key, x, y, Phase::Pressed, env.now_ms);
        let k = key.unwrap();
        let def = &env.def.keys[k];
        if let Some(vks) = def.holds() {
            t.held = vks.iter().copied().filter(|&vk| !(env.is_held)(vk)).collect();
            if !t.held.is_empty() {
                fx.push(Effect::Press(t.held.clone()));
            }
        } else if def.repeat || (!def.long.is_empty() && (rules.long_move || !only_move(&def.long))) {
            fx.push(Effect::Timer(id, env.settings.long_press_ms));
        }
        self.touches.push(t);
        fx.push(Effect::Redraw);
        fx
    }

    pub fn moved(&mut self, env: &Env, id: u32, x: f32, y: f32) -> Vec<Effect> {
        let mut fx = Vec::new();
        let s = env.settings;
        let Some(t) = self.touches.iter_mut().find(|t| t.id == id) else { return fx };
        t.last = (x, y);
        let (dx, dy) = (x - t.start.0, y - t.start.1);
        if t.phase == Phase::Dragging {
            fx.push(Effect::Drag(id, dx, dy));
            return fx;
        }
        let Some(k) = t.key else { return fx };
        let def = &env.def.keys[k];
        let (shift, lang) = (env.shift, env.lang);
        let distance = env.def.swipe_distance.unwrap_or(s.swipe_distance);
        // Палец толще пера, поэтому для него порог свайпа свой (в той же пропорции).
        let threshold = (env.geo.unit * if t.finger { distance * s.swipe_distance_touch / s.swipe_distance.max(0.01) } else { distance })
            .max(env.geo.min_threshold);
        let mut changed = false;
        if matches!(t.phase, Phase::Pressed | Phase::Swiping | Phase::Circled(_)) {
            if def.holds().is_some() {
                return fx;
            }
            if s.circles {
                t.circle.update(x, y, (env.geo.unit * 0.08).max(env.geo.min_step));
            }
            let far = dx.hypot(dy) >= threshold;
            if far {
                // Сдвиг отменяет долгое нажатие.
                fx.push(Effect::CancelTimer(id));
            }
            let circled = s.circles.then(|| t.circle.done(s.circle_degrees)).flatten().filter(|&cw| def.circle(cw).is_some());
            // Слайдер — только если вести почти по его оси и в эту сторону нет своего свайпа.
            let exact = gesture::exact(dx, dy);
            let horizontal = matches!(exact, Dir::E | Dir::W);
            let along = horizontal || matches!(exact, Dir::N | Dir::S);
            let slides = along
                && def.swipe_for(exact, shift, lang).is_none()
                && def.slider.as_ref().is_some_and(|sl| if horizontal { sl.horizontal() } else { sl.vertical() });
            let (phase, dir) = match t.phase {
                // Обведённый круг уже не отменяется: можно спокойно довести линию.
                Phase::Circled(cw) => (Phase::Circled(cw), None),
                _ if circled.is_some() => (Phase::Circled(circled == Some(true)), None),
                _ if far && slides => {
                    let start = if horizontal { t.start.0 } else { t.start.1 };
                    t.slide = Some((horizontal, start));
                    (Phase::Sliding, None)
                }
                _ if far && def.has_swipes_for(shift, lang) => (Phase::Swiping, gesture::pick(dx, dy, |d| def.swipe_for(d, shift, lang).is_some())),
                _ => (Phase::Pressed, None),
            };
            if phase != t.phase || dir != t.dir {
                t.phase = phase;
                t.dir = dir;
                changed = true;
            }
        }
        if t.phase == Phase::Sliding
            && let Some(sl) = &def.slider
            && let Some((horizontal, mut anchor)) = t.slide
        {
            let pos = if horizontal { x } else { y };
            let step = sl.step.unwrap_or(s.slide_step) * if horizontal { env.geo.unit_x } else { env.geo.unit_y };
            let (back, fwd) = if horizontal { (&sl.left, &sl.right) } else { (&sl.up, &sl.down) };
            let mut n = 0;
            while pos - anchor >= step && n < 100 {
                anchor += step;
                fx.push(Effect::Slide(fwd.clone()));
                n += 1;
            }
            while anchor - pos >= step && n < 100 {
                anchor -= step;
                fx.push(Effect::Slide(back.clone()));
                n += 1;
            }
            t.slide = Some((horizontal, anchor));
            changed |= n > 0;
        }
        if changed {
            fx.push(Effect::Redraw);
        }
        fx
    }

    /// Палец подняли (`canceled` — система отменила касание: ничего не срабатывает).
    pub fn up(&mut self, env: &Env, id: u32, canceled: bool) -> Vec<Effect> {
        let Some(n) = self.touches.iter().position(|t| t.id == id) else { return Vec::new() };
        let t = self.touches.remove(n);
        let mut fx = Self::released(&t);
        let (shift, lang) = (env.shift, env.lang);
        let mut todo: Vec<Action> = Vec::new();
        let mut layer = false;
        if !canceled && let Some(k) = t.key {
            let def = &env.def.keys[k];
            match t.phase {
                Phase::Pressed if def.holds().is_none() => {
                    // Без свайпов кнопка ведёт себя как обычная: отпустил за её пределами — отмена.
                    let inside = (env.geo.key_rect)(k).inset(-env.geo.slack).contains(t.last.0, t.last.1);
                    if inside || def.has_swipes_for(shift, lang) {
                        let (tap, from_layer) = def.tap_for(shift, lang);
                        (todo, layer) = (tap.to_vec(), from_layer);
                    }
                }
                Phase::Swiping => {
                    (todo, layer) = match t.dir.and_then(|d| def.swipe_for(d, shift, lang)) {
                        Some((s, from_layer)) => (s.actions.clone(), from_layer),
                        None => {
                            let (tap, from_layer) = def.tap_for(shift, lang);
                            (tap.to_vec(), from_layer)
                        }
                    };
                }
                Phase::Circled(cw) => todo = def.circle(cw).unwrap_or_default(),
                _ => {}
            }
        }
        if t.phase == Phase::Sliding {
            fx.push(Effect::SlideEnd);
        }
        if t.phase == Phase::Dragging {
            fx.push(Effect::DragEnd(id));
        }
        if !todo.is_empty() {
            fx.push(Effect::Run { actions: todo, shift_layer: layer });
        }
        fx.push(Effect::Redraw);
        fx
    }

    /// Отмена касания (касание ушло к системе): ничего не срабатывает, удержанное отпускается.
    pub fn cancel(&mut self, id: u32) -> Vec<Effect> {
        let Some(n) = self.touches.iter().position(|t| t.id == id) else { return Vec::new() };
        let t = self.touches.remove(n);
        let mut fx = Self::released(&t);
        fx.push(Effect::Redraw);
        fx
    }

    pub fn cancel_all(&mut self) -> Vec<Effect> {
        let ids: Vec<u32> = self.touches.iter().filter(|t| t.phase != Phase::Pad).map(|t| t.id).collect();
        ids.into_iter().flat_map(|id| self.cancel(id)).collect()
    }

    /// Таймер и удержание этого касания больше не нужны.
    fn released(t: &Touch) -> Vec<Effect> {
        let mut fx = vec![Effect::CancelTimer(t.id)];
        if !t.held.is_empty() {
            fx.push(Effect::Release(t.held.clone()));
        }
        fx
    }

    /// Долгое нажатие: повтор, своё действие или перетаскивание панели.
    pub fn timer(&mut self, env: &Env, id: u32) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(t) = self.touches.iter_mut().find(|t| t.id == id) else { return fx };
        let Some(k) = t.key else { return fx };
        let def = &env.def.keys[k];
        match t.phase {
            Phase::Pressed if def.repeat => {
                t.phase = Phase::Repeating;
                fx.push(Effect::Timer(id, env.settings.repeat_interval_ms.max(10)));
                fx.push(Effect::Run { actions: def.tap.clone(), shift_layer: false });
            }
            Phase::Repeating => {
                fx.push(Effect::Timer(id, env.settings.repeat_interval_ms.max(10)));
                fx.push(Effect::Run { actions: def.tap.clone(), shift_layer: false });
            }
            Phase::Pressed if only_move(&def.long) => {
                if env.rules.long_move {
                    t.phase = Phase::Dragging;
                    t.key = None;
                    t.start = t.last;
                    fx.push(Effect::DragStart(id));
                }
            }
            Phase::Pressed => {
                t.phase = Phase::LongDone;
                if !def.long.is_empty() {
                    fx.push(Effect::Run { actions: def.long.clone(), shift_layer: false });
                }
            }
            _ => {}
        }
        fx.push(Effect::Redraw);
        fx
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;

    fn panel(text: &str) -> PanelDef {
        config::parse_panel("t", text).unwrap()
    }

    fn rect_of(def: &PanelDef) -> impl Fn(usize) -> Rect + '_ {
        // Ячейка 100 пикселей, без зазоров.
        |i| {
            let k = &def.keys[i];
            Rect { l: k.x * 100.0, t: k.y * 100.0, r: (k.x + k.w) * 100.0, b: (k.y + k.h) * 100.0 }
        }
    }

    fn run(fx: &[Effect]) -> Vec<Vec<Action>> {
        fx.iter().filter_map(|e| if let Effect::Run { actions, .. } = e { Some(actions.clone()) } else { None }).collect()
    }

    const RULES: Rules = Rules { second_finger: SecondFinger::Drag, drag_empty: true, long_move: true };

    fn with<R>(def: &PanelDef, rules: Rules, now: u64, f: impl FnOnce(&Env) -> R) -> R {
        let s = Settings::default();
        let rect = rect_of(def);
        let env = Env {
            settings: &s,
            def,
            shift: false,
            lang: "EN",
            geo: Geo { unit: 100.0, unit_x: 100.0, unit_y: 100.0, key_rect: &rect, slack: 3.0, min_threshold: 0.0, min_step: 2.0 },
            rules,
            now_ms: now,
            is_held: &|_| false,
        };
        f(&env)
    }

    #[test]
    fn tap_swipe_and_cancel_outside() {
        let def = panel("[[key]]\nat = [0, 0]\ntap = \"a\"\nn = \"ctrl+a\"\n\n[[key]]\nat = [1, 0]\ntap = \"b\"\n");
        let mut kp = Keypad::default();
        with(&def, RULES, 0, |e| kp.down(e, 1, true, 50.0, 50.0, Some(0)));
        let fx = with(&def, RULES, 0, |e| kp.up(e, 1, false));
        assert_eq!(run(&fx), vec![vec![Action::Keys(vec![b'A' as u16])]]);
        // Свайп вверх дальше порога (0.5 клетки пальцем).
        with(&def, RULES, 0, |e| kp.down(e, 2, true, 50.0, 80.0, Some(0)));
        with(&def, RULES, 0, |e| kp.moved(e, 2, 50.0, 10.0));
        let fx = with(&def, RULES, 0, |e| kp.up(e, 2, false));
        assert_eq!(run(&fx).len(), 1);
        assert!(matches!(run(&fx)[0].as_slice(), [Action::Keys(v)] if v.len() == 2));
        // Кнопка без свайпов: отпустили далеко за её пределами — не сработала.
        with(&def, RULES, 0, |e| kp.down(e, 3, true, 150.0, 50.0, Some(1)));
        with(&def, RULES, 0, |e| kp.moved(e, 3, 160.0, 400.0));
        assert!(run(&with(&def, RULES, 0, |e| kp.up(e, 3, false))).is_empty());
    }

    #[test]
    fn repeat_and_long() {
        let def = panel("[[key]]\nat = [0, 0]\ntap = \"backspace\"\nrepeat = true\n\n[[key]]\nat = [1, 0]\ntap = \"a\"\nlong = \"ctrl+a\"\n");
        let mut kp = Keypad::default();
        let fx = with(&def, RULES, 0, |e| kp.down(e, 1, true, 50.0, 50.0, Some(0)));
        assert!(fx.contains(&Effect::Timer(1, Settings::default().long_press_ms)));
        assert_eq!(run(&with(&def, RULES, 0, |e| kp.timer(e, 1))).len(), 1);
        assert_eq!(run(&with(&def, RULES, 0, |e| kp.timer(e, 1))).len(), 1);
        assert!(run(&with(&def, RULES, 0, |e| kp.up(e, 1, false))).is_empty(), "после повтора отпускание ничего не добавляет");
        with(&def, RULES, 0, |e| kp.down(e, 2, true, 150.0, 50.0, Some(1)));
        assert_eq!(run(&with(&def, RULES, 0, |e| kp.timer(e, 2))).len(), 1);
        assert!(run(&with(&def, RULES, 0, |e| kp.up(e, 2, false))).is_empty());
    }

    #[test]
    fn slider_steps() {
        let def = panel("[[key]]\nat = [0, 0]\nsize = [5, 1]\ntap = \"space\"\nslider = { left = \"left\", right = \"right\" }\n");
        let mut kp = Keypad::default();
        with(&def, RULES, 0, |e| kp.down(e, 1, true, 250.0, 50.0, Some(0)));
        let fx = with(&def, RULES, 0, |e| kp.moved(e, 1, 360.0, 52.0));
        // Порог 50 пикселей, дальше шаги по 25: 110 → 4 шага вправо.
        assert_eq!(fx.iter().filter(|e| matches!(e, Effect::Slide(_))).count(), 4);
        let fx = with(&def, RULES, 0, |e| kp.up(e, 1, false));
        assert!(fx.contains(&Effect::SlideEnd));
        assert!(run(&fx).is_empty());
    }

    #[test]
    fn second_finger_rules() {
        let def = panel("[[key]]\nat = [0, 0]\ntap = \"a\"\n\n[[key]]\nat = [1, 0]\ntap = \"b\"\n");
        // Windows: второй палец тащит панель, кнопка под первым не срабатывает.
        let mut kp = Keypad::default();
        with(&def, RULES, 0, |e| kp.down(e, 1, true, 50.0, 50.0, Some(0)));
        let fx = with(&def, RULES, 0, |e| kp.down(e, 2, true, 150.0, 50.0, Some(1)));
        assert!(fx.contains(&Effect::DragStart(2)));
        assert!(run(&with(&def, RULES, 0, |e| kp.up(e, 1, false))).is_empty());
        // Android: быстрый набор — первая буква сразу, вторая при отпускании.
        let roll = Rules { second_finger: SecondFinger::RollOrDrag(250), drag_empty: true, long_move: true };
        let mut kp = Keypad::default();
        with(&def, roll, 0, |e| kp.down(e, 1, true, 50.0, 50.0, Some(0)));
        let fx = with(&def, roll, 100, |e| kp.down(e, 2, true, 150.0, 50.0, Some(1)));
        assert_eq!(run(&fx), vec![vec![Action::Keys(vec![b'A' as u16])]]);
        assert!(run(&with(&def, roll, 120, |e| kp.up(e, 1, false))).is_empty());
        assert_eq!(run(&with(&def, roll, 130, |e| kp.up(e, 2, false))).len(), 1);
        // Держит дольше 250 мс — второй палец превращает касание в перетаскивание.
        let mut kp = Keypad::default();
        with(&def, roll, 0, |e| kp.down(e, 1, true, 50.0, 50.0, Some(0)));
        let fx = with(&def, roll, 400, |e| kp.down(e, 2, true, 150.0, 50.0, Some(1)));
        assert!(fx.contains(&Effect::DragStart(1)));
        let fx = with(&def, roll, 410, |e| kp.moved(e, 1, 80.0, 70.0));
        assert!(fx.contains(&Effect::Drag(1, 30.0, 20.0)));
    }
}
