//! Звук нажатий: встроенные тихие щелчки или свои WAV-файлы.

use std::path::Path;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, waveOutSetVolume};
use windows::core::PCWSTR;

/// Какой звук: как в Comfort Keys — буквы и цифры, удаление, служебные клавиши.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Key,
    Delete,
    System,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::Key, Kind::Delete, Kind::System];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Key => "Буквы, цифры и знаки",
            Kind::Delete => "Backspace и Delete",
            Kind::System => "Служебные клавиши и команды",
        }
    }

    /// Высота встроенного щелчка, Гц.
    fn pitch(self) -> f32 {
        match self {
            Kind::Key => 2200.0,
            Kind::Delete => 1300.0,
            Kind::System => 900.0,
        }
    }
}

/// Звуки в памяти: Windows играет их асинхронно прямо из буфера, поэтому буферы живут
/// столько же, сколько проигрыватель.
pub struct Player {
    sounds: [Option<Vec<u8>>; 3],
}

impl Player {
    /// `files` — свой файл для каждого вида (пусто — встроенный щелчок, `none` — без звука).
    /// Пути считаются от папки настроек.
    pub fn new(dir: &Path, files: [&str; 3], volume: u32) -> Player {
        let sounds = std::array::from_fn(|i| {
            let kind = Kind::ALL[i];
            match files[i].trim() {
                "" => Some(click(kind.pitch())),
                f if f.eq_ignore_ascii_case("none") => None,
                f => std::fs::read(dir.join(f)).ok(),
            }
        });
        set_volume(volume);
        Player { sounds }
    }

    pub fn play(&self, kind: Kind) {
        if let Some(wav) = &self.sounds[kind as usize] {
            unsafe {
                let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
            }
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // Остановить звук, пока его буфер ещё жив.
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_MEMORY);
        }
    }
}

/// Громкость звуков этой программы, 0–100.
pub fn set_volume(volume: u32) {
    let v = (volume.min(100) * 0xFFFF / 100) & 0xFFFF;
    unsafe {
        waveOutSetVolume(None, v | (v << 16));
    }
}

/// Короткий мягкий щелчок: синус с быстрым затуханием, 16 бит, моно.
fn click(pitch: f32) -> Vec<u8> {
    const RATE: u32 = 22050;
    let n = (RATE as f32 * 0.028) as usize;
    let samples: Vec<i16> = (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let attack = (i as f32 / 40.0).min(1.0);
            let env = attack * (-t * 140.0).exp();
            let s = (std::f32::consts::TAU * pitch * t).sin() * 0.6 + (std::f32::consts::TAU * pitch * 2.03 * t).sin() * 0.15;
            (s * env * 12000.0) as i16
        })
        .collect();
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(1u16.to_le_bytes()); // моно
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for s in samples {
        wav.extend(s.to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_is_valid_wav() {
        let w = click(2000.0);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
        assert_eq!(&w[36..40], b"data");
        assert!(w.len() > 1000);
    }
}
