use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Режим обхода DPI. По умолчанию выключен.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DpiMode {
    #[default]
    Off,
    Omoikane,
    SonicDpi,
}

/// Стратегия фрагментации TLS ClientHello для Omoikane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DpiTlsMode {
    #[default]
    Sni,
    Random,
    None,
}

/// Стратегия фрагментации HTTP для Omoikane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DpiHttpMode {
    #[default]
    Fragment,
    None,
}

/// Режим DNS для Omoikane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DpiDnsMode {
    #[default]
    System,
    Plain,
    Dot,
    Doq,
    Doh,
    Doh3,
}

/// Пресет фильтров куки-баннеров и попапов.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CookiePreset {
    #[default]
    Full,
    Minimal,
}

/// Настройки браузера, сохраняемые локально в JSON.
/// Секретные API-ключи здесь НЕ хранятся (только Windows Credential Manager на Этапе 3).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub adblock_enabled: bool,
    pub cookie_blocking_enabled: bool,
    pub cookie_preset: CookiePreset,
    pub dark_sites_enabled: bool,
    pub dpi_mode: DpiMode,
    pub dpi_tls_mode: DpiTlsMode,
    pub dpi_http_mode: DpiHttpMode,
    pub dpi_dns_mode: DpiDnsMode,
    pub dpi_whitelist: Vec<String>,
    pub adblock_whitelist: Vec<String>,
    pub sleep_idle_minutes: u32,
    pub sleep_low_ram_minutes: u32,
    pub sleep_whitelist: Vec<String>,
    pub ai_base_url: String,
    pub ai_model_id: String,
    pub ai_send_snippets: bool,
    pub auto_open_fallback: bool,
    pub vertical_tabs: bool,
    pub split_ratio: f32,
    pub ai_panel_open: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            adblock_enabled: true,
            cookie_blocking_enabled: true,
            cookie_preset: CookiePreset::Full,
            dark_sites_enabled: false,
            dpi_mode: DpiMode::Off,
            dpi_tls_mode: DpiTlsMode::Sni,
            dpi_http_mode: DpiHttpMode::Fragment,
            dpi_dns_mode: DpiDnsMode::System,
            dpi_whitelist: Vec::new(),
            adblock_whitelist: Vec::new(),
            sleep_idle_minutes: 5,
            sleep_low_ram_minutes: 1,
            sleep_whitelist: Vec::new(),
            ai_base_url: "https://api.openai.com/v1".to_string(),
            ai_model_id: String::new(),
            ai_send_snippets: true,
            auto_open_fallback: false,
            vertical_tabs: false,
            split_ratio: 0.5,
            ai_panel_open: true,
        }
    }
}

/// Запись локальной закладки.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

/// Запись локальной истории посещений.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub visited_unix_secs: u64,
}

/// Запись локальной загрузки.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub file_name: String,
    pub target_path: String,
    pub status: String,
}

/// Локальное хранилище без телеметрии и облачной синхронизации.
#[derive(Debug, Clone)]
pub struct LocalStorage {
    data_dir: PathBuf,
}

impl LocalStorage {
    pub fn open_default() -> Self {
        let base = default_data_dir();
        if let Err(err) = fs::create_dir_all(&base) {
            eprintln!("Не удалось создать каталог данных {}: {err}", base.display());
        }
        Self { data_dir: base }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn load_settings(&self) -> Settings {
        let path = self.data_dir.join("settings.json");
        match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str(&raw).unwrap_or_else(|err| {
                eprintln!("Ошибка чтения settings.json: {err}. Используются значения по умолчанию.");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        let path = self.data_dir.join("settings.json");
        write_json_atomic(&path, settings)
    }

    pub fn load_bookmarks(&self) -> Vec<Bookmark> {
        read_json_or_default(&self.data_dir.join("bookmarks.json"))
    }

    pub fn save_bookmarks(&self, bookmarks: &[Bookmark]) -> io::Result<()> {
        write_json_atomic(&self.data_dir.join("bookmarks.json"), bookmarks)
    }

    pub fn load_history(&self) -> Vec<HistoryEntry> {
        read_json_or_default(&self.data_dir.join("history.json"))
    }

    pub fn save_history(&self, history: &[HistoryEntry]) -> io::Result<()> {
        write_json_atomic(&self.data_dir.join("history.json"), history)
    }

    pub fn load_downloads(&self) -> Vec<DownloadEntry> {
        read_json_or_default(&self.data_dir.join("downloads.json"))
    }

    pub fn save_downloads(&self, downloads: &[DownloadEntry]) -> io::Result<()> {
        write_json_atomic(&self.data_dir.join("downloads.json"), downloads)
    }
}

fn default_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(dir) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(dir).join("expa");
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(dir).join("expa");
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("expa");
        }
    }

    PathBuf::from(".expa-data")
}

fn read_json_or_default<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn write_json_atomic<T: Serialize + ?Sized>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(value)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    fs::write(&tmp_path, json)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path)
}
