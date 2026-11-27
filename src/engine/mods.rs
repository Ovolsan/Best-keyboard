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
        let ops = self.list.iter().filter(|(_, s)| *s == ModState::Latched).map(|(vk, _)| KeyOp::Release(*vk)).collect();
        self.list.retain(|(_, s)| *s != ModState::Latched);
        ops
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
