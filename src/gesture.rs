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

#[cfg(test)]
mod tests {
    use super::*;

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
