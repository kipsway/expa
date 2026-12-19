use adblock::resources::Resource;
use std::fs;
use std::path::Path;

/// Базовый URL репозитория `brave/adblock-resources` для метаданных скриптлетов.
pub const RESOURCES_METADATA_URL: &str =
    "https://raw.githubusercontent.com/brave/adblock-resources/master/metadata.json";

/// Загружает локально кэшированный набор ресурсов для `##+js(...)` и `$redirect`.
/// Возвращает пустой вектор, если кэш еще не скачан.
pub fn load_cached_resources(cache_dir: &Path) -> Vec<Resource> {
    let path = cache_dir.join("resources.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<Resource>>(&raw).unwrap_or_default()
}

/// Сохраняет загруженные ресурсы в локальный кэш (`resources.json`).
pub fn save_cached_resources(cache_dir: &Path, json_bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(cache_dir)?;
    let path = cache_dir.join("resources.json");
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json_bytes)?;
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, path)
}

/// Проверяет, безопасен ли скриптлет для указанного домена.
/// Не применяем `trusted-set-cookie` вслепую на доменах Google (вызывает капчи).
pub fn is_scriptlet_allowed_for_host(script: &str, host: &str) -> bool {
    let low_host = host.to_ascii_lowercase();
    let is_google = low_host == "google.com"
        || low_host.ends_with(".google.com")
        || low_host == "google.ru"
        || low_host.ends_with(".google.ru");

    if is_google && script.contains("trusted-set-cookie") {
        return false;
    }
    true
}
