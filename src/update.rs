//! Проверка обновлений: сравнивает версию программы с последним выпуском на GitHub и предлагает
//! скачать архив (Windows) или APK (Android). Сама ничего не скачивает и не устанавливает — открывает
//! файл выпуска в браузере.
//!
//! Версия программы — `version` в Cargo.toml, это дата выпуска: «2026.12.4». Выпуски на GitHub
//! подписаны той же датой: «20261204». Сеть: на Windows — WinHTTP, на Android — Java (окно редактора).

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const REPO: &str = "Ovolsan/Best-keyboard";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Сама проверка при запуске — не чаще раза в сутки.
const DAY: u64 = 24 * 60 * 60;

/// Версия числами: «2026.12.4» и метка выпуска «20261204» дают одно и то же [2026, 12, 4].
fn parts(v: &str) -> Vec<u32> {
    let s = v.trim().trim_start_matches(['v', 'V']);
    if s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()) {
        return vec![s[..4].parse().unwrap_or(0), s[4..6].parse().unwrap_or(0), s[6..].parse().unwrap_or(0)];
    }
    s.split(['.', '-']).map(|x| x.parse().unwrap_or(0)).collect()
}

/// `a` новее `b`.
pub fn newer(a: &str, b: &str) -> bool {
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (pa.get(i).copied().unwrap_or(0), pb.get(i).copied().unwrap_or(0));
        if x != y {
            return x > y;
        }
    }
    false
}

/// «2026.12.4» → «20261204», как подписаны выпуски на GitHub.
pub fn label(v: &str) -> String {
    match parts(v).as_slice() {
        [y, m, d] if *y > 2000 => format!("{y}{m:02}{d:02}"),
        _ => v.to_string(),
    }
}

/// Последний выпуск.
#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    /// Страница выпуска на GitHub.
    pub page: String,
    /// Начало описания выпуска.
    pub notes: String,
    /// Файл для этой системы: архив Windows (`_x64.zip`) или APK (`_arm64.apk`).
    pub download: Option<String>,
}

impl Release {
    /// Новее этой программы.
    pub fn is_newer(&self) -> bool {
        newer(&self.tag, VERSION)
    }
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

fn parse_release(json: &[u8]) -> Result<Release, String> {
    let r: ApiRelease = serde_json::from_slice(json).map_err(|e| format!("непонятный ответ GitHub: {e}"))?;
    let (exact, any) = if cfg!(windows) { ("_x64.zip", ".zip") } else { ("_arm64.apk", ".apk") };
    let download = r
        .assets
        .iter()
        .find(|a| a.name.to_lowercase().ends_with(exact))
        .or_else(|| r.assets.iter().find(|a| a.name.to_lowercase().ends_with(any)))
        .map(|a| a.browser_download_url.clone());
    let body = r.body.unwrap_or_default().replace("\r\n", "\n");
    let notes = body.trim().lines().map(plain).take(10).collect::<Vec<_>>().join("\n");
    Ok(Release { tag: r.tag_name, page: r.html_url, notes, download })
}

/// Строка описания выпуска без разметки GitHub: заголовки `###`, `**жирный**`, `` `код` ``.
fn plain(line: &str) -> String {
    line.trim_start_matches('#').trim_start().replace("**", "").replace('`', "")
}

/// Спрашивает GitHub о последнем выпуске (несколько секунд — звать не из потока окон).
pub fn latest() -> Result<Release, String> {
    parse_release(&http_get("api.github.com", &format!("/repos/{REPO}/releases/latest"))?)
}

/// Что запомнено между запусками (`config/update.toml`): когда проверяли, что нашли, какую версию пропустить.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UpdateState {
    #[serde(default)]
    pub checked: u64,
    #[serde(default)]
    pub latest: String,
    #[serde(default)]
    pub skip: String,
}

impl UpdateState {
    pub fn load(dir: &Path) -> UpdateState {
        std::fs::read_to_string(dir.join("update.toml")).ok().and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        if let Ok(text) = toml::to_string(self) {
            let header = "# Проверка обновлений: когда проверяли, последний выпуск, пропущенная версия. Файл пишет программа.\n\n";
            let _ = std::fs::write(dir.join("update.toml"), format!("{header}{text}"));
        }
    }

    /// Пора проверить снова (прошли сутки).
    pub fn due(&self) -> bool {
        now().saturating_sub(self.checked) >= DAY
    }

    /// Запомнить найденный выпуск.
    pub fn found(dir: &Path, r: &Release) -> UpdateState {
        let mut st = UpdateState::load(dir);
        st.checked = now();
        st.latest = r.tag.clone();
        st.save(dir);
        st
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Открыть страницу GitHub в браузере. Только адреса GitHub.
pub fn open(url: &str) {
    if !url.starts_with("https://github.com/") {
        return;
    }
    // Программа работает от администратора, поэтому через Проводник: так браузер запускается
    // обычным, а не от администратора.
    #[cfg(windows)]
    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
    #[cfg(not(windows))]
    let _ = crate::editor::android_java(c"openUrl", url);
}

/// HTTPS GET через Java (`EditorNative.httpGet`): Java отвечает «код ответа, перевод строки, тело»,
/// при ошибке сети — «0, перевод строки, текст ошибки».
#[cfg(not(windows))]
fn http_get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    java_reply(&crate::editor::android_java(c"httpGet", &format!("https://{host}{path}")).ok_or("нет связи с Android")?)
}

/// Ответ Java на `httpGet`: код ответа, перевод строки, тело; код 0 — ошибка сети, в теле — что случилось.
#[cfg_attr(windows, allow(dead_code))]
fn java_reply(reply: &str) -> Result<Vec<u8>, String> {
    let (code, body) = reply.split_once('\n').unwrap_or((reply, ""));
    match code.trim().parse::<u32>().unwrap_or(0) {
        0 => Err(format!("GitHub недоступен: {body}")),
        s => status_result(s, body.as_bytes().to_vec()),
    }
}

fn status_result(status: u32, body: Vec<u8>) -> Result<Vec<u8>, String> {
    match status {
        200 => Ok(body),
        404 => Err("на GitHub ещё нет выпусков".to_string()),
        403 | 429 => Err("GitHub временно ограничил проверки — попробуйте позже".to_string()),
        s => Err(format!("GitHub ответил {s}")),
    }
}

/// HTTPS GET через WinHTTP Windows (прокси системы, свои сертификаты).
#[cfg(windows)]
fn http_get(host: &str, path: &str) -> Result<Vec<u8>, String> {
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::{HSTRING, PCWSTR, w};

    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }
    let fail = |what: &str| format!("{what}: {}", windows::core::Error::from_thread().message());

    unsafe {
        let agent = HSTRING::from(format!("Best-keyboard/{VERSION}"));
        let session = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(fail("нет доступа к сети"));
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 15_000);
        let connect = Handle(WinHttpConnect(session.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if connect.0.is_null() {
            return Err(fail("не удалось подключиться к GitHub"));
        }
        let request = Handle(WinHttpOpenRequest(connect.0, w!("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE));
        if request.0.is_null() {
            return Err(fail("не удалось подключиться к GitHub"));
        }
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0).map_err(|e| format!("GitHub недоступен: {}", e.message()))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(|e| format!("GitHub не ответил: {}", e.message()))?;
        let mut status = 0u32;
        let mut len = size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut len,
            std::ptr::null_mut(),
        );
        let mut body = Vec::new();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let mut read = 0u32;
            WinHttpReadData(request.0, buf.as_mut_ptr() as *mut core::ffi::c_void, buf.len() as u32, &mut read)
                .map_err(|e| format!("ответ GitHub оборвался: {}", e.message()))?;
            if read == 0 || body.len() > 4 << 20 {
                break;
            }
            body.extend_from_slice(&buf[..read as usize]);
        }
        status_result(status, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(label("2026.12.4"), "20261204");
        assert_eq!(label("20261204"), "20261204");
        assert!(newer("20261210", "2026.12.4"));
        assert!(!newer("20261204", "2026.12.4"));
        assert!(!newer("20261128", "2026.12.4"));
        assert!(newer("2027.1.1", "2026.12.31"));
    }

    #[test]
    fn release_from_github() {
        let json = br####"{"tag_name":"20261210","html_url":"https://github.com/Ovolsan/Best-keyboard/releases/tag/20261210",
            "body":"### Line 1\r\n- **Line** `2`","assets":[
              {"name":"BestKeyboard_20261210_arm64.apk","browser_download_url":"https://github.com/a.apk"},
              {"name":"BestKeyboard_20261210_x64.zip","browser_download_url":"https://github.com/b.zip"}]}"####;
        let r = parse_release(json).unwrap();
        assert_eq!(r.tag, "20261210");
        assert_eq!(r.download.as_deref(), Some(if cfg!(windows) { "https://github.com/b.zip" } else { "https://github.com/a.apk" }));
        assert_eq!(r.notes, "Line 1\n- Line 2");
        assert!(parse_release(b"{}").is_err());
    }

    #[test]
    fn reply_from_java() {
        assert_eq!(java_reply("200\n{\"a\":\"b\nc\"}").unwrap(), b"{\"a\":\"b\nc\"}");
        assert_eq!(java_reply("0\nнет интернета").unwrap_err(), "GitHub недоступен: нет интернета");
        assert_eq!(java_reply("404\n{}").unwrap_err(), "на GitHub ещё нет выпусков");
        assert!(java_reply("").is_err());
    }
}
