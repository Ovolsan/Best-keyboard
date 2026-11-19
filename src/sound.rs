//! Звук нажатий: встроенные тихие щелчки или свои WAV-файлы.

use std::cell::{Cell, UnsafeCell};
use std::path::Path;
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEOUT, PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_INQUEUE,
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutSetVolume, waveOutUnprepareHeader, waveOutWrite,
};
use windows::core::{PCWSTR, PSTR};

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

/// Сколько щелчков одного вида может звучать одновременно (при быстром наборе они накладываются).
const VOICES: usize = 8;

/// Заранее открытый поток вывода с готовым буфером звука: запуск — одна быстрая запись буфера.
struct Voice {
    out: HWAVEOUT,
    hdr: Box<UnsafeCell<WAVEHDR>>,
}

enum Sound {
    /// Несколько голосов по очереди: новый щелчок не ждёт и не обрывает предыдущий.
    Voices { voices: Vec<Voice>, next: Cell<usize>, _data: Vec<u8> },
    /// Формат, который не открылся напрямую, — через PlaySound (медленнее, но играет).
    Fallback(Vec<u8>),
}

impl Sound {
    fn new(wav: Vec<u8>, volume: u32) -> Sound {
        let Some((format, data)) = parse_wav(&wav) else { return Sound::Fallback(wav) };
        let mut voices = Vec::new();
        for _ in 0..VOICES {
            let mut out = HWAVEOUT(std::ptr::null_mut());
            unsafe {
                if waveOutOpen(Some(&mut out), WAVE_MAPPER, format.as_ptr().cast::<WAVEFORMATEX>(), None, None, CALLBACK_NULL) != 0 {
                    break;
                }
                let hdr = Box::new(UnsafeCell::new(WAVEHDR {
                    lpData: PSTR(data.as_ptr().cast_mut()),
                    dwBufferLength: data.len() as u32,
                    ..Default::default()
                }));
                if waveOutPrepareHeader(out, hdr.get(), size_of::<WAVEHDR>() as u32) != 0 {
                    waveOutClose(out);
                    break;
                }
                waveOutSetVolume(Some(out), volume_word(volume));
                voices.push(Voice { out, hdr });
            }
        }
        if voices.is_empty() {
            return Sound::Fallback(wav);
        }
        Sound::Voices { voices, next: Cell::new(0), _data: data }
    }

    fn play(&self) {
        match self {
            Sound::Voices { voices, next, .. } => {
                let n = voices.len();
                let start = next.get();
                let busy = |i: usize| unsafe { (*voices[i].hdr.get()).dwFlags & WHDR_INQUEUE != 0 };
                // Свободный голос, начиная со следующего по очереди; все заняты — самый старый
                // начинается заново (сброс медленный, поэтому только в крайнем случае).
                let i = (0..n).map(|k| (start + k) % n).find(|&i| !busy(i)).unwrap_or(start);
                next.set((i + 1) % n);
                let v = &voices[i];
                unsafe {
                    if busy(i) {
                        waveOutReset(v.out);
                    }
                    waveOutWrite(v.out, v.hdr.get(), size_of::<WAVEHDR>() as u32);
                }
            }
            Sound::Fallback(wav) => unsafe {
                let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
            },
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        match self {
            Sound::Voices { voices, .. } => {
                for v in voices.iter() {
                    unsafe {
                        waveOutReset(v.out);
                        waveOutUnprepareHeader(v.out, v.hdr.get(), size_of::<WAVEHDR>() as u32);
                        waveOutClose(v.out);
                    }
                }
            }
            // Остановить звук, пока его буфер ещё жив.
            Sound::Fallback(_) => unsafe {
                let _ = PlaySoundW(PCWSTR::null(), None, SND_MEMORY);
            },
        }
    }
}

/// Звуки в памяти: буферы живут столько же, сколько проигрыватель.
pub struct Player {
    sounds: [Option<Sound>; 3],
}

impl Player {
    /// `files` — свой файл для каждого вида (пусто — встроенный щелчок, `none` — без звука).
    /// Пути считаются от папки настроек.
    pub fn new(dir: &Path, files: [&str; 3], volume: u32) -> Player {
        set_volume(volume);
        let sounds = std::array::from_fn(|i| {
            let kind = Kind::ALL[i];
            let wav = match files[i].trim() {
                "" => Some(click(kind.pitch())),
                f if f.eq_ignore_ascii_case("none") => None,
                f => std::fs::read(dir.join(f)).ok(),
            };
            wav.map(|w| Sound::new(w, volume))
        });
        Player { sounds }
    }

    pub fn play(&self, kind: Kind) {
        if let Some(s) = &self.sounds[kind as usize] {
            s.play();
        }
    }
}

fn volume_word(volume: u32) -> u32 {
    let v = (volume.min(100) * 0xFFFF / 100) & 0xFFFF;
    v | (v << 16)
}

/// Громкость звуков этой программы, 0–100.
pub fn set_volume(volume: u32) {
    unsafe {
        waveOutSetVolume(None, volume_word(volume));
    }
}

/// WAV-файл → описание формата (для waveOut, с полем cbSize) и сами звуковые данные.
fn parse_wav(w: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if w.len() < 12 || &w[0..4] != b"RIFF" || &w[8..12] != b"WAVE" {
        return None;
    }
    let (mut format, mut data) = (None, None);
    let mut i = 12;
    while i + 8 <= w.len() {
        let len = u32::from_le_bytes(w[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &w[i + 8..(i + 8).saturating_add(len).min(w.len())];
        match &w[i..i + 4] {
            b"fmt " => format = Some(body.to_vec()),
            b"data" => data = Some(body.to_vec()),
            _ => {}
        }
        i = i.saturating_add(8 + len + (len & 1));
    }
    let mut format = format.filter(|f| f.len() >= 16)?;
    if format.len() < 18 {
        format.resize(18, 0);
    }
    Some((format, data.filter(|d| !d.is_empty())?))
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
        let (format, data) = parse_wav(&w).unwrap();
        assert_eq!(format.len(), 18);
        assert_eq!(u16::from_le_bytes([format[2], format[3]]), 1, "моно");
        assert_eq!(data.len(), w.len() - 44);
        assert!(parse_wav(b"RIFF....WAVEjunk").is_none());
    }

    /// Быстрый набор: щелчок запускается мгновенно и не ждёт предыдущего (громкость 0 — тест беззвучный).
    #[test]
    fn rapid_clicks_do_not_wait() {
        use std::time::{Duration, Instant};
        let p = Player::new(Path::new("."), ["", "", ""], 0);
        let voices = matches!(&p.sounds[0], Some(Sound::Voices { .. }));
        // Как при очень быстром наборе: щелчок каждые 40 мс; считается время самих вызовов.
        let mut new = Duration::ZERO;
        let mut worst = Duration::ZERO;
        for _ in 0..40 {
            let t = Instant::now();
            p.play(Kind::Key);
            let d = t.elapsed();
            new += d;
            worst = worst.max(d);
            std::thread::sleep(Duration::from_millis(40));
        }
        let wav = click(2200.0);
        let t = Instant::now();
        for _ in 0..40 {
            unsafe {
                let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
            }
        }
        let old = t.elapsed();
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_MEMORY);
        }
        println!("голоса waveOut: {voices}; 40 щелчков: сейчас {new:?} (самый долгий {worst:?}), через PlaySound {old:?}");
        if voices {
            assert!(worst < Duration::from_millis(15), "{worst:?}");
        }
    }
}
