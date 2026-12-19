pub mod android;
pub mod linux;
pub mod resources;
pub mod windows;

use crate::storage::CookiePreset;
use crate::tabs::bar::{domain_in_whitelist, extract_domain};
use adblock::engine::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request as AdblockRequest;
use reqwest::Client;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Встраиваемый косметический скрипт для всех дочерних WebView.
pub const COSMETIC_JS: &str = include_str!("cosmetic.js");

/// Базовые списки (всегда при включенной защите).
/// `ruadlist+easylist.txt` уже содержит EasyList и RU AdList в одном файле:
/// отдельно `easylist.txt` или сырой `advblock.txt` с `%include` НЕ подключаем.
const BASE_LISTS: &[(&str, &str)] = &[
    (
        "ruadlist+easylist.txt",
        "https://easylist-downloads.adblockplus.org/ruadlist+easylist.txt",
    ),
    (
        "easyprivacy.txt",
        "https://easylist-downloads.adblockplus.org/easyprivacy.txt",
    ),
];

/// Пресет по умолчанию «Полная защита от куки, попапов и уведомлений».
/// `fanboy-annoyance.txt` уже включает EasyList Cookie, Fanboy's Social и Notifications:
/// НЕ добавляем поверх него `easylist-cookie.txt` и `fanboy-notifications.txt`.
const COOKIE_FULL_LISTS: &[(&str, &str)] = &[
    (
        "fanboy-annoyance.txt",
        "https://secure.fanboy.co.nz/fanboy-annoyance.txt",
    ),
    (
        "ubo-annoyances-cookies.txt",
        "https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt",
    ),
];

/// Альтернативный облегченный пресет «Только куки и уведомления» (ВМЕСТО fanboy-annoyance.txt).
const COOKIE_MINIMAL_LISTS: &[(&str, &str)] = &[
    (
        "easylist-cookie.txt",
        "https://easylist-downloads.adblockplus.org/easylist-cookie.txt",
    ),
    (
        "fanboy-notifications.txt",
        "https://easylist-downloads.adblockplus.org/fanboy-notifications.txt",
    ),
];

/// Результат проверки сетевого запроса.
#[derive(Debug, Clone)]
pub struct NetworkDecision {
    pub block: bool,
    pub redirect_data_url: Option<String>,
    pub csp: Option<String>,
}

/// Внутреннее состояние движка `adblock = "0.13.6"`.
pub struct AdblockInner {
    engine: Engine,
    enabled: bool,
    whitelist: Vec<String>,
}

/// Потокобезопасная обертка над движком фильтрации.
#[derive(Clone)]
pub struct AdblockService {
    inner: Arc<RwLock<AdblockInner>>,
    cache_dir: PathBuf,
}

impl AdblockService {
    pub fn load(
        data_dir: &Path,
        enabled: bool,
        cookie_blocking: bool,
        preset: CookiePreset,
        whitelist: Vec<String>,
    ) -> Self {
        let cache_dir = data_dir.join("adblock");
        let _ = fs::create_dir_all(&cache_dir);
        let engine = build_engine_from_cache(&cache_dir, cookie_blocking, preset);

        Self {
            inner: Arc::new(RwLock::new(AdblockInner {
                engine,
                enabled,
                whitelist,
            })),
            cache_dir,
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    pub fn update_flags(
        &self,
        enabled: bool,
        cookie_blocking: bool,
        preset: CookiePreset,
        whitelist: Vec<String>,
    ) {
        let rebuilt = build_engine_from_cache(&self.cache_dir, cookie_blocking, preset);
        if let Ok(mut guard) = self.inner.write() {
            guard.engine = rebuilt;
            guard.enabled = enabled;
            guard.whitelist = whitelist;
        }
    }

    pub fn check_request(&self, url: &str, source_url: &str, request_type: &str) -> NetworkDecision {
        let Ok(guard) = self.inner.read() else {
            return NetworkDecision {
                block: false,
                redirect_data_url: None,
                csp: None,
            };
        };

        if !guard.enabled || domain_in_whitelist(source_url, &guard.whitelist) {
            return NetworkDecision {
                block: false,
                redirect_data_url: None,
                csp: None,
            };
        }

        let Ok(req) = AdblockRequest::new(url, source_url, request_type) else {
            return NetworkDecision {
                block: false,
                redirect_data_url: None,
                csp: None,
            };
        };

        let result = guard.engine.check_network_request(&req);
        let csp = if request_type == "main_frame" {
            guard.engine.get_csp_directives(&req)
        } else {
            None
        };

        NetworkDecision {
            block: result.matched && result.redirect.is_none(),
            redirect_data_url: result.redirect,
            csp,
        }
    }

    /// Возвращает CSS-правила скрытия + `:style(...)` и безопасный скриптлет для URL.
    pub fn cosmetic_css_and_script(&self, url: &str) -> (String, String) {
        let Ok(guard) = self.inner.read() else {
            return (String::new(), String::new());
        };
        if !guard.enabled || domain_in_whitelist(url, &guard.whitelist) {
            return (String::new(), String::new());
        }

        let host = extract_domain(url);
        let res = guard.engine.url_cosmetic_resources(url);
        let mut css = String::new();
        if !res.hide_selectors.is_empty() {
            let joined = res.hide_selectors.into_iter().collect::<Vec<_>>().join(",");
            css.push_str(&format!("{joined} {{ display: none !important; }}\n"));
        }

        let script = if resources::is_scriptlet_allowed_for_host(&res.injected_script, &host) {
            res.injected_script
        } else {
            String::new()
        };

        (css, script)
    }

    /// Дополнительные CSS-правила для динамически появившихся классов и id (`MutationObserver`).
    pub fn hidden_class_id_css(&self, url: &str, classes: &[String], ids: &[String]) -> String {
        let Ok(guard) = self.inner.read() else {
            return String::new();
        };
        if !guard.enabled || domain_in_whitelist(url, &guard.whitelist) {
            return String::new();
        }
        let res = guard.engine.url_cosmetic_resources(url);
        let selectors = guard.engine.hidden_class_id_selectors(
            classes,
            ids,
            &res.exceptions,
        );
        if selectors.is_empty() {
            String::new()
        } else {
            format!("{} {{ display: none !important; }}", selectors.join(","))
        }
    }

    /// Обновляет локальные кэши выбранных списков фильтров и пересобирает движок.
    pub async fn refresh_filters(
        &self,
        enabled: bool,
        cookie_blocking: bool,
        preset: CookiePreset,
        whitelist: Vec<String>,
    ) -> Result<usize, String> {
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|err| format!("Ошибка HTTP-клиента: {err}"))?;

        let mut lists = Vec::new();
        lists.extend_from_slice(BASE_LISTS);
        if cookie_blocking {
            match preset {
                CookiePreset::Full => lists.extend_from_slice(COOKIE_FULL_LISTS),
                CookiePreset::Minimal => lists.extend_from_slice(COOKIE_MINIMAL_LISTS),
            }
        }

        let mut updated = 0usize;
        for (file_name, url) in lists {
            if let Ok(resp) = client.get(*url).send().await {
                if resp.status().is_success() {
                    if let Ok(text) = resp.text().await {
                        if write_cache_file(&self.cache_dir.join(file_name), text.as_bytes()).is_ok()
                        {
                            updated += 1;
                        }
                    }
                }
            }
        }

        // Обновляем локальный кэш ресурсов brave/adblock-resources.
        if let Ok(resp) = client.get(resources::RESOURCES_METADATA_URL).send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    let _ = resources::save_cached_resources(&self.cache_dir, &bytes);
                }
            }
        }

        let rebuilt = build_engine_from_cache(&self.cache_dir, cookie_blocking, preset);
        if let Ok(mut guard) = self.inner.write() {
            guard.engine = rebuilt;
            guard.enabled = enabled;
            guard.whitelist = whitelist;
        }

        if updated == 0 {
            Err("Не удалось скачать ни одного списка фильтров. Проверьте сеть.".to_string())
        } else {
            Ok(updated)
        }
    }
}

fn build_engine_from_cache(
    cache_dir: &Path,
    cookie_blocking: bool,
    preset: CookiePreset,
) -> Engine {
    let mut filter_set = FilterSet::new(false);
    let parse_opts = ParseOptions::default();

    let mut files: Vec<&str> = BASE_LISTS.iter().map(|(f, _)| *f).collect();
    if cookie_blocking {
        match preset {
            CookiePreset::Full => files.extend(COOKIE_FULL_LISTS.iter().map(|(f, _)| *f)),
            CookiePreset::Minimal => files.extend(COOKIE_MINIMAL_LISTS.iter().map(|(f, _)| *f)),
        }
    }

    for file_name in files {
        let path = cache_dir.join(file_name);
        if let Ok(content) = fs::read_to_string(&path) {
            // Пропускаем пустые строки и комментарии; невалидные вложенные селекторы парсер пропускает сам.
            filter_set.add_filter_list(&content, parse_opts);
        }
    }

    let mut engine = Engine::from_filter_set(filter_set, true);
    let cached_resources = resources::load_cached_resources(cache_dir);
    if !cached_resources.is_empty() {
        engine.use_resources(cached_resources);
    }
    engine
}

fn write_cache_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("txt.tmp");
    fs::write(&tmp, bytes)?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)
}
