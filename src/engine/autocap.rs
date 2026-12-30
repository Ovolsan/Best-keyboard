//! Заглавная сама: Shift включается на одно нажатие в начале новой строки и после «. », «? », «! ».
//!
//! На Windows клавиатура не видит текст в чужом окне, поэтому помнит, что напечатала сама
//! (`AutoCap`); на Android текст перед курсором даёт поле ввода (`wants_capital`).

/// Нужна ли заглавная, если перед курсором такой текст: новая строка или конец предложения и пробел.
pub fn wants_capital(before: &str) -> bool {
    before.ends_with('\n') || before.ends_with(". ") || before.ends_with("? ") || before.ends_with("! ")
}

/// Хвост того, что напечатала клавиатура (Windows). Пусто — неизвестно, что перед курсором.
#[derive(Default, Debug)]
pub struct AutoCap {
    tail: String,
}

/// Сколько последних знаков помнить (чтобы ⌫ возвращал прежнее состояние).
const KEEP: usize = 16;

impl AutoCap {
    /// Напечатан текст.
    pub fn typed(&mut self, s: &str) {
        self.tail.push_str(&s.replace("\r\n", "\n").replace('\r', "\n"));
        let n = self.tail.chars().count();
        if n > KEEP {
            self.tail = self.tail.chars().skip(n - KEEP).collect();
        }
    }

    /// ⌫: стёрт последний знак.
    pub fn backspace(&mut self) {
        self.tail.pop();
    }

    /// Курсор ушёл неизвестно куда (стрелки, щелчок, другое окно, сочетание с Ctrl…).
    pub fn reset(&mut self) {
        self.tail.clear();
    }

    pub fn wants(&self) -> bool {
        wants_capital(&self.tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentence_ends_and_new_lines() {
        let mut a = AutoCap::default();
        assert!(!a.wants(), "в начале ничего не известно");
        a.typed("Привет.");
        assert!(!a.wants());
        a.typed(" ");
        assert!(a.wants());
        a.typed("К");
        assert!(!a.wants());
        a.backspace();
        assert!(a.wants(), "стёрли букву — снова после «. »");
        a.typed("ну?");
        assert!(!a.wants());
        a.typed(" ");
        assert!(a.wants());
        a.typed("x!\n");
        assert!(a.wants());
        a.reset();
        assert!(!a.wants());
        a.typed("\r");
        assert!(a.wants());
        assert!(wants_capital("Да! ") && !wants_capital("т.е.") && !wants_capital("") && !wants_capital("3.5"));
    }
}
