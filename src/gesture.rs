//! Направления свайпов по клавише (как в Unexpected Keyboard: 8 направлений вокруг центра).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    N,
    NE,
    E,
    SE,
    S,
    SW,
    W,
    NW,
}

impl Dir {
    pub const ALL: [Dir; 8] = [Dir::N, Dir::NE, Dir::E, Dir::SE, Dir::S, Dir::SW, Dir::W, Dir::NW];

    /// Место подписи на клавише: столбец и строка от -1 до 1.
    pub fn grid(self) -> (i32, i32) {
        match self {
            Dir::N => (0, -1),
            Dir::NE => (1, -1),
            Dir::E => (1, 0),
            Dir::SE => (1, 1),
            Dir::S => (0, 1),
            Dir::SW => (-1, 1),
            Dir::W => (-1, 0),
            Dir::NW => (-1, -1),
        }
    }

    pub fn key(self) -> &'static str {
        ["n", "ne", "e", "se", "s", "sw", "w", "nw"][self as usize]
    }

    /// Сектор против часовой стрелки от востока: 0 = E, 1 = NE, 2 = N, …
    fn from_sector(i: i32) -> Dir {
        [Dir::E, Dir::NE, Dir::N, Dir::NW, Dir::W, Dir::SW, Dir::S, Dir::SE][i.rem_euclid(8) as usize]
    }
}

/// Точное направление движения — один из восьми секторов по 45°.
pub fn exact(dx: f32, dy: f32) -> Dir {
    let angle = (-dy).atan2(dx).to_degrees();
    Dir::from_sector((angle / 45.0).round() as i32)
}

/// Выбирает направление свайпа по смещению (экранные координаты, y вниз).
/// Если в точном направлении ничего нет, берётся ближайшее соседнее.
pub fn pick(dx: f32, dy: f32, has: impl Fn(Dir) -> bool) -> Option<Dir> {
    let angle = (-dy).atan2(dx).to_degrees();
    let sector = (angle / 45.0).round() as i32;
    let exact = Dir::from_sector(sector);
    if has(exact) {
        return Some(exact);
    }
    let off = angle - sector as f32 * 45.0;
    let (first, second) = if off >= 0.0 { (sector + 1, sector - 1) } else { (sector - 1, sector + 1) };
    [first, second].into_iter().map(Dir::from_sector).find(|&d| has(d))
}

/// Круговой жест: сколько повернуло направление движения с начала касания.
/// Считается по самому следу, поэтому круг можно рисовать где угодно, а не вокруг точки нажатия.
#[derive(Clone, Copy, Debug, Default)]
pub struct Circle {
    /// Накопленный поворот в радианах: больше нуля — по часовой стрелке (ось y вниз).
    pub turned: f32,
    anchor: Option<(f32, f32)>,
    heading: Option<f32>,
}

impl Circle {
    /// Добавляет точку следа. Отрезки короче `step` пропускаются, чтобы не ловить дрожание руки.
    pub fn update(&mut self, x: f32, y: f32, step: f32) {
        let Some((ax, ay)) = self.anchor else {
            self.anchor = Some((x, y));
            return;
        };
        let (dx, dy) = (x - ax, y - ay);
        if dx.hypot(dy) < step {
            return;
        }
        let heading = dy.atan2(dx);
        if let Some(prev) = self.heading {
            let d = wrap(heading - prev);
            // Резкий разворот (свайп туда-обратно) — не круг.
            if d.abs() < 135f32.to_radians() {
                self.turned += d;
            }
        }
        self.heading = Some(heading);
        self.anchor = Some((x, y));
    }

    /// `Some(true)` — круг по часовой, `Some(false)` — против, если повернули хотя бы на `degrees`.
    pub fn done(&self, degrees: f32) -> Option<bool> {
        (self.turned.abs() >= degrees.to_radians()).then_some(self.turned > 0.0)
    }
}

/// Угол в пределах (-π, π].
fn wrap(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = a.rem_euclid(TAU);
    if a > PI { a - TAU } else { a }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Круг радиусом `r`, начинающийся в (0, 0): центр сдвинут вправо.
    fn draw_circle(clockwise: bool, turns: f32) -> Circle {
        let mut c = Circle::default();
        let (r, n) = (30.0f32, 72);
        let total = (n as f32 * turns) as i32;
        for i in 0..=total {
            let a = std::f32::consts::TAU * i as f32 / n as f32 * if clockwise { 1.0 } else { -1.0 };
            let (x, y) = (r - r * a.cos(), -r * a.sin());
            c.update(x, y, 3.0);
        }
        c
    }

    #[test]
    fn circles() {
        // Старт в левой точке круга, движение вверх и вправо — по часовой стрелке на экране.
        assert_eq!(draw_circle(true, 1.0).done(300.0), Some(true));
        assert_eq!(draw_circle(false, 1.0).done(300.0), Some(false));
        assert_eq!(draw_circle(true, 0.5).done(300.0), None);
    }

    #[test]
    fn straight_and_back_is_not_circle() {
        let mut c = Circle::default();
        for i in 0..=20 {
            c.update(i as f32 * 3.0, 0.0, 2.0);
        }
        for i in (0..=20).rev() {
            c.update(i as f32 * 3.0, 0.5, 2.0);
        }
        assert_eq!(c.done(300.0), None);
    }

    #[test]
    fn exact_sector() {
        assert_eq!(exact(10.0, -10.0), Dir::NE);
        assert_eq!(exact(10.0, -3.0), Dir::E);
        assert_eq!(exact(-10.0, -8.0), Dir::NW);
        assert_eq!(exact(0.5, 10.0), Dir::S);
    }

    #[test]
    fn exact_directions() {
        let all = |_| true;
        assert_eq!(pick(0.0, -10.0, all), Some(Dir::N));
        assert_eq!(pick(10.0, 0.0, all), Some(Dir::E));
        assert_eq!(pick(0.0, 10.0, all), Some(Dir::S));
        assert_eq!(pick(-10.0, 0.0, all), Some(Dir::W));
        assert_eq!(pick(10.0, -10.0, all), Some(Dir::NE));
        assert_eq!(pick(-10.0, 10.0, all), Some(Dir::SW));
        assert_eq!(pick(-10.0, -1.0, all), Some(Dir::W));
    }

    #[test]
    fn falls_back_to_nearest_neighbour() {
        // Только NE и NW: движение чуть правее севера — NE, чуть левее — NW.
        let only = |d| d == Dir::NE || d == Dir::NW;
        assert_eq!(pick(1.0, -10.0, only), Some(Dir::NE));
        assert_eq!(pick(-1.0, -10.0, only), Some(Dir::NW));
        // Влево-вниз почти по горизонтали при наличии только SW.
        assert_eq!(pick(-10.0, 2.0, |d| d == Dir::SW), Some(Dir::SW));
        // Далеко от доступных направлений — ничего.
        assert_eq!(pick(0.0, 10.0, |d| d == Dir::N), None);
    }
}
