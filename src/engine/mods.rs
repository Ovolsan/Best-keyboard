//! Модификаторы, включённые с панели: на одно нажатие, зафиксированные, `toggle:` и `hold:`.

use crate::keys;
use std::collections::HashMap;

/// Состояние модификатора, включённого с панели.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModState {
    /// До следующей клавиши.
    Latched,
    /// Зафиксирован двойным касанием.
    Locked,
    /// Включён кнопкой `toggle:`.
    Toggled,
    /// Держится, пока держат кнопку `hold:` (на Windows такие клавиши нажаты по-настоящему).
    Held,
}

/// Что сделать с клавишей в системе (на Windows — SendInput; на Android ничего: модификаторы
/// применяются к следующей клавише сами).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOp {
    Press(u16),
    Release(u16),
}

#[derive(Default)]
pub struct Mods {
    pub list: Vec<(u16, ModState)>,
    /// Когда последний раз касались кнопки модификатора — для двойного касания, мс.
    last_sticky: HashMap<u16, u64>,
    /// Shift на одно нажатие включила заглавная сама (`auto_shift`), а не кнопка. Такой Shift в системе
    /// не нажат: на Windows он добавляется к следующей клавише (`auto_on`), на Android — как любой Shift.
    auto: bool,
    /// Автоматический Shift сняли касанием Shift: не включать снова, пока не напечатают что-нибудь.
    auto_dismissed: bool,
}

impl Mods {
    pub fn state(&self, vk: u16) -> Option<ModState> {
        self.list.iter().find(|(k, _)| *k == vk).map(|(_, s)| *s)
    }

    fn set(&mut self, vk: u16, state: Option<ModState>) {
        self.list.retain(|(k, _)| *k != vk);
        if let Some(s) = state {
            self.list.push((vk, s));
        }
    }

    pub fn shift_on(&self) -> bool {
        self.list.iter().any(|(vk, _)| keys::is_shift(*vk))
    }

    /// Касание — до следующей клавиши, быстрое второе касание — фиксация, ещё касание — выключить.
    pub fn sticky(&mut self, vk: u16, now_ms: u64, double_ms: u32) -> Vec<KeyOp> {
        // Касание Shift снимает автоматический Shift (он в системе не нажат — отпускать нечего).
        if keys::is_shift(vk) && self.auto_on() {
            self.set(vk, None);
            self.set(keys::vk::VK_LSHIFT.0, None);
            self.auto = false;
            self.auto_dismissed = true;
            self.last_sticky.insert(vk, now_ms);
            return Vec::new();
        }
        // Другой модификатор после «. » — сочетание, а не заглавная: автоматический Shift убрать.
        if self.auto_on() {
            self.set(keys::vk::VK_LSHIFT.0, None);
        }
        self.auto = false;
        let double = self.last_sticky.get(&vk).is_some_and(|t| now_ms.saturating_sub(*t) < double_ms as u64);
        self.last_sticky.insert(vk, now_ms);
        match self.state(vk) {
            None => {
                self.set(vk, Some(ModState::Latched));
                vec![KeyOp::Press(vk)]
            }
            Some(ModState::Latched) if double => {
                self.set(vk, Some(ModState::Locked));
                Vec::new()
            }
            Some(_) => {
                self.set(vk, None);
                vec![KeyOp::Release(vk)]
            }
        }
    }

    /// `toggle:` — держать до повторного касания.
    pub fn toggle(&mut self, vk: u16) -> Vec<KeyOp> {
        if self.state(vk).is_some() {
            self.set(vk, None);
            vec![KeyOp::Release(vk)]
        } else {
            self.set(vk, Some(ModState::Toggled));
            vec![KeyOp::Press(vk)]
        }
    }

    /// `hold:` / `press:` модификатора (на Android — состояние; на Windows клавиша нажата сама).
    pub fn hold(&mut self, vk: u16, on: bool) {
        if on {
            self.set(vk, Some(ModState::Held));
        } else if self.state(vk) == Some(ModState::Held) {
            self.set(vk, None);
        }
    }

    /// После обычной клавиши модификаторы на одно нажатие отпускаются.
    pub fn release_latched(&mut self) -> Vec<KeyOp> {
        let auto = std::mem::take(&mut self.auto);
        let ops = self
            .list
            .iter()
            .filter(|(vk, s)| *s == ModState::Latched && !(auto && *vk == keys::vk::VK_LSHIFT.0))
            .map(|(vk, _)| KeyOp::Release(*vk))
            .collect();
        self.list.retain(|(_, s)| *s != ModState::Latched);
        ops
    }

    /// Заглавная сама (`engine::autocap`): нужна — Shift на одно нажатие, если Shift ещё не включён;
    /// больше не нужна — снять Shift, который включила она же (включённый кнопкой не трогается).
    /// Возвращает, поменялось ли что-нибудь. Клавиш в системе не нажимает (см. `auto`).
    /// Снятый касанием Shift снова не включается, пока не станет «не нужен» (напечатали что-то).
    pub fn auto_shift(&mut self, want: bool) -> bool {
        let shift = keys::vk::VK_LSHIFT.0;
        if want {
            // Включён Ctrl, Alt или Win — будет сочетание: заглавная не нужна.
            let other = self.list.iter().any(|(vk, _)| keys::is_modifier(*vk) && !keys::is_shift(*vk));
            if self.auto_dismissed || self.shift_on() || other {
                return false;
            }
            self.set(shift, Some(ModState::Latched));
            self.auto = true;
            return true;
        }
        self.auto_dismissed = false;
        let ours = self.auto_on();
        self.auto = false;
        if ours {
            self.set(shift, None);
        }
        ours
    }

    /// Сейчас включён автоматический Shift (в системе не нажат: добавить его к следующей клавише).
    pub fn auto_on(&self) -> bool {
        self.auto && self.state(keys::vk::VK_LSHIFT.0) == Some(ModState::Latched)
    }

    /// Действие из слоя Shift уже «со Shift» по смыслу: наш Shift на это время отпускается
    /// (на одно нажатие — израсходован). Возвращает, что отпущено, — для `restore_shift`.
    pub fn suspend_shift(&mut self) -> Vec<(u16, ModState)> {
        let ours: Vec<(u16, ModState)> = self.list.iter().copied().filter(|(vk, _)| keys::is_shift(*vk)).collect();
        self.list.retain(|(vk, _)| !keys::is_shift(*vk));
        ours
    }

    /// Вернуть Shift после действия из слоя Shift (кроме того, что был на одно нажатие).
    pub fn restore_shift(&mut self, ours: &[(u16, ModState)]) -> Vec<KeyOp> {
        let mut ops = Vec::new();
        for &(vk, s) in ours {
            if s != ModState::Latched {
                self.set(vk, Some(s));
                ops.push(KeyOp::Press(vk));
            }
        }
        ops
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::vk::*;

    #[test]
    fn sticky_latch_lock_off() {
        let mut m = Mods::default();
        assert_eq!(m.sticky(VK_LSHIFT.0, 1000, 350), vec![KeyOp::Press(VK_LSHIFT.0)]);
        assert_eq!(m.state(VK_LSHIFT.0), Some(ModState::Latched));
        assert!(m.sticky(VK_LSHIFT.0, 1200, 350).is_empty());
        assert_eq!(m.state(VK_LSHIFT.0), Some(ModState::Locked));
        assert!(m.release_latched().is_empty(), "зафиксированный не отпускается");
        assert_eq!(m.sticky(VK_LSHIFT.0, 3000, 350), vec![KeyOp::Release(VK_LSHIFT.0)]);
        assert_eq!(m.state(VK_LSHIFT.0), None);
        // Медленно второй раз — выключить, а не зафиксировать.
        m.sticky(VK_LCONTROL.0, 5000, 350);
        m.sticky(VK_LCONTROL.0, 6000, 350);
        assert_eq!(m.state(VK_LCONTROL.0), None);
    }

    #[test]
    fn tap_dismisses_auto_shift() {
        let mut m = Mods::default();
        assert!(m.auto_shift(true));
        // Касание Shift снимает его, в системе ничего не нажимая и не отпуская.
        assert!(m.sticky(VK_LSHIFT.0, 1000, 350).is_empty());
        assert!(!m.shift_on());
        assert!(!m.auto_shift(true), "снятый не включается снова сам");
        assert!(!m.shift_on());
        // Напечатали букву — заглавная больше не нужна; после следующей «. » снова включается.
        m.auto_shift(false);
        assert!(m.auto_shift(true));
        // Второе касание после снятия — обычный Shift на одно нажатие.
        m.sticky(VK_LSHIFT.0, 2000, 350);
        assert_eq!(m.sticky(VK_LSHIFT.0, 5000, 350), vec![KeyOp::Press(VK_LSHIFT.0)]);
        assert_eq!(m.state(VK_LSHIFT.0), Some(ModState::Latched));
    }

    #[test]
    fn auto_shift_only_takes_back_its_own() {
        let mut m = Mods::default();
        assert!(m.auto_shift(true));
        assert!(m.auto_on() && m.shift_on());
        // Автоматический Shift в системе не нажат — и отпускать его не нужно.
        assert!(m.release_latched().is_empty());
        assert!(!m.shift_on());
        m.auto_shift(true);
        assert!(m.auto_shift(false));
        assert!(!m.shift_on());
        // Shift, включённый кнопкой, заглавная не снимает и второй раз не включает.
        m.sticky(VK_LSHIFT.0, 0, 350);
        assert!(!m.auto_shift(true));
        assert!(!m.auto_shift(false));
        assert!(m.shift_on() && !m.auto_on());
        m.release_latched();
        // Касание Shift снимает автоматический, и он не включается снова, пока не напечатают что-то.
        m.auto_shift(true);
        assert!(m.sticky(VK_LSHIFT.0, 5000, 350).is_empty());
        assert!(!m.shift_on());
        assert!(!m.auto_shift(true), "сняли — не включать снова");
        assert!(!m.shift_on());
        m.auto_shift(false);
        assert!(m.auto_shift(true), "напечатали — снова можно");
        // Двойное касание после снятия не фиксирует Shift: второе касание — просто включить.
        m.sticky(VK_LSHIFT.0, 9000, 350);
        assert_eq!(m.sticky(VK_LSHIFT.0, 9100, 350), vec![KeyOp::Press(VK_LSHIFT.0)]);
        assert_eq!(m.state(VK_LSHIFT.0), Some(ModState::Latched));
    }

    #[test]
    fn shift_layer_consumes_latched() {
        let mut m = Mods::default();
        m.sticky(VK_LSHIFT.0, 0, 350);
        let ours = m.suspend_shift();
        assert!(!m.shift_on());
        assert!(m.restore_shift(&ours).is_empty());
        assert!(!m.shift_on(), "Shift на одно нажатие израсходован");
        m.toggle(VK_LSHIFT.0);
        let ours = m.suspend_shift();
        assert_eq!(m.restore_shift(&ours), vec![KeyOp::Press(VK_LSHIFT.0)]);
        assert!(m.shift_on());
    }
}
