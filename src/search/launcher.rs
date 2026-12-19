use std::path::PathBuf;
use std::process::Command;

/// Внешний запасной поисковик.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalTarget {
    ChromeGoogle,
    Yandex,
}

impl ExternalTarget {
    pub fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "chrome_google" => Some(Self::ChromeGoogle),
            "yandex" => Some(Self::Yandex),
            _ => None,
        }
    }

    pub fn build_url(self, query: &str) -> String {
        let encoded = percent_encode(query.trim());
        match self {
            Self::ChromeGoogle => format!("https://www.google.com/search?q={encoded}"),
            Self::Yandex => format!("https://yandex.ru/search/?text={encoded}"),
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::ChromeGoogle => "Chrome (Google)",
            Self::Yandex => "Яндекс Браузер",
        }
    }
}

/// Открывает запрос в Chrome/Яндекс Браузере, найденном через реестр Windows.
/// Если целевой браузер не найден, использует системный браузер по умолчанию (`open::that`).
pub fn open_external_search(target: ExternalTarget, query: &str) -> Result<String, String> {
    let url = target.build_url(query);

    if let Some(exe) = find_browser_executable(target) {
        if Command::new(&exe).arg(&url).spawn().is_ok() {
            return Ok(format!(
                "Запрос открыт в {}.",
                target.display_name()
            ));
        }
    }

    open::that(&url)
        .map(|_| {
            format!(
                "{} не найден, запрос открыт в браузере по умолчанию.",
                target.display_name()
            )
        })
        .map_err(|err| format!("Не удалось открыть внешний браузер: {err}"))
}

/// Открывает произвольный URL в браузере по умолчанию.
pub fn open_default_browser(url: &str) -> Result<(), String> {
    open::that(url).map_err(|err| format!("Не удалось открыть ссылку: {err}"))
}

#[cfg(target_os = "windows")]
fn find_browser_executable(target: ExternalTarget) -> Option<PathBuf> {
    let (app_path_key, start_menu_keys): (&str, &[&str]) = match target {
        ExternalTarget::ChromeGoogle => (
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe",
            &[r"SOFTWARE\Clients\StartMenuInternet\Google Chrome\shell\open\command"],
        ),
        ExternalTarget::Yandex => (
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\browser.exe",
            &[r"SOFTWARE\Clients\StartMenuInternet\Yandex\shell\open\command"],
        ),
    };

    for root in [windows_registry::LOCAL_MACHINE, windows_registry::CURRENT_USER] {
        if let Ok(key) = root.open(app_path_key) {
            if let Ok(path_str) = key.get_string("") {
                let p = clean_registry_exe_path(&path_str);
                if p.exists() {
                    return Some(p);
                }
            }
        }
        for sm_key in start_menu_keys {
            if let Ok(key) = root.open(sm_key) {
                if let Ok(cmd) = key.get_string("") {
                    let p = clean_registry_exe_path(&cmd);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }

    None
}

#[cfg(not(target_os = "windows"))]
fn find_browser_executable(_target: ExternalTarget) -> Option<PathBuf> {
    None
}

#[cfg(target_os = "windows")]
fn clean_registry_exe_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return PathBuf::from(&rest[..end]);
        }
    }
    let first = trimmed.split_whitespace().next().unwrap_or(trimmed);
    PathBuf::from(first)
}

/// Минимальное RFC-3986 percent-кодирование для query-параметров.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push(hex_upper(byte >> 4));
            out.push(hex_upper(byte & 0x0F));
        }
    }
    out
}

/// Декодирует percent-encoded строку (`uddg=` редиректы DuckDuckGo).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(10 + (b - b'a')),
        b'A'..=b'F' => Some(10 + (b - b'A')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encode_decode_roundtrip() {
        let raw = "rust browser поиск & тест";
        let enc = percent_encode(raw);
        assert!(!enc.contains(' '));
        assert_eq!(percent_decode(&enc), raw);
    }
}
