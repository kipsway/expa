pub mod launcher;

use crate::ipc::SearchTab;
use crate::tabs::bar::extract_domain;
use launcher::{percent_decode, percent_encode};
use reqwest::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(300);
const MAX_CACHE_ENTRIES: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const DDG_HTML_URL: &str = "https://html.duckduckgo.com/html/";
const DDG_LITE_URL: &str = "https://lite.duckduckgo.com/lite/";

/// Одна карточка результата поиска.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub index: usize,
    pub title: String,
    pub url: String,
    pub domain: String,
    pub snippet: String,
}

/// Исход поискового запроса.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SearchOutcome {
    Results {
        items: Vec<SearchResult>,
        source: String,
    },
    Blocked {
        status: u16,
        reason: String,
    },
    TabRedirect {
        url: String,
        label: String,
    },
}

/// Единый интерфейс поискового провайдера (включая задел под BYOK Search API).
pub trait SearchProvider: Send + Sync {
    fn search<'a>(
        &'a self,
        query: &'a str,
        tab: SearchTab,
    ) -> Pin<Box<dyn Future<Output = SearchOutcome> + Send + 'a>>;
}

struct CachedEntry {
    created_at: Instant,
    outcome: SearchOutcome,
}

/// Бесплатный провайдер DuckDuckGo HTML/Lite с кэшем TTL в памяти.
pub struct DdgSearchProvider {
    client: Client,
    cache: Arc<Mutex<HashMap<(String, u8), CachedEntry>>>,
}

impl DdgSearchProvider {
    pub fn new() -> Self {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            client,
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn get_cached(&self, key: &(String, u8)) -> Option<SearchOutcome> {
        let guard = self.cache.lock().ok()?;
        let entry = guard.get(key)?;
        if entry.created_at.elapsed() <= CACHE_TTL {
            Some(entry.outcome.clone())
        } else {
            None
        }
    }

    fn put_cached(&self, key: (String, u8), outcome: SearchOutcome) {
        if let Ok(mut guard) = self.cache.lock() {
            if guard.len() >= MAX_CACHE_ENTRIES {
                guard.retain(|_, v| v.created_at.elapsed() <= CACHE_TTL);
                if guard.len() >= MAX_CACHE_ENTRIES {
                    if let Some(first_key) = guard.keys().next().cloned() {
                        guard.remove(&first_key);
                    }
                }
            }
            guard.insert(
                key,
                CachedEntry {
                    created_at: Instant::now(),
                    outcome,
                },
            );
        }
    }

    async fn fetch_html_endpoint(&self, endpoint: &str, query: &str) -> Result<(u16, String), String> {
        let resp = self
            .client
            .post(endpoint)
            .form(&[("q", query), ("kl", "ru-ru")])
            .send()
            .await
            .map_err(|err| format!("Ошибка сети: {err}"))?;

        let status = resp.status().as_u16();
        let body = resp
            .text()
            .await
            .map_err(|err| format!("Ошибка чтения ответа: {err}"))?;
        Ok((status, body))
    }
}

impl SearchProvider for DdgSearchProvider {
    fn search<'a>(
        &'a self,
        query: &'a str,
        tab: SearchTab,
    ) -> Pin<Box<dyn Future<Output = SearchOutcome> + Send + 'a>> {
        Box::pin(async move {
            let clean_query = query.trim();
            if clean_query.is_empty() {
                return SearchOutcome::Results {
                    items: Vec::new(),
                    source: "ddg".to_string(),
                };
            }

            // Для Картинок/Видео/Новостей отдаем прямой переход в WebView (с adblock) или внешний браузер.
            match tab {
                SearchTab::Images => {
                    return SearchOutcome::TabRedirect {
                        url: format!(
                            "https://duckduckgo.com/?q={}&iax=images&ia=images",
                            percent_encode(clean_query)
                        ),
                        label: "Открыть выдачу картинок".to_string(),
                    };
                }
                SearchTab::Videos => {
                    return SearchOutcome::TabRedirect {
                        url: format!(
                            "https://duckduckgo.com/?q={}&iax=videos&ia=videos",
                            percent_encode(clean_query)
                        ),
                        label: "Открыть выдачу видео".to_string(),
                    };
                }
                SearchTab::News => {
                    return SearchOutcome::TabRedirect {
                        url: format!(
                            "https://duckduckgo.com/?q={}&iar=news&ia=news",
                            percent_encode(clean_query)
                        ),
                        label: "Открыть ленту новостей".to_string(),
                    };
                }
                SearchTab::All => {}
            }

            let cache_key = (clean_query.to_lowercase(), tab_key(tab));
            if let Some(hit) = self.get_cached(&cache_key) {
                return hit;
            }

            // 1. Пробуем DuckDuckGo HTML.
            let mut last_status = 0u16;
            let mut last_reason = String::new();

            match self.fetch_html_endpoint(DDG_HTML_URL, clean_query).await {
                Ok((200, body)) => {
                    let parsed = parse_ddg_html(&body);
                    if !parsed.is_empty() {
                        let outcome = SearchOutcome::Results {
                            items: parsed,
                            source: "DuckDuckGo HTML".to_string(),
                        };
                        self.put_cached(cache_key, outcome.clone());
                        return outcome;
                    }
                    if looks_like_challenge(&body) {
                        last_status = 202;
                        last_reason = "DuckDuckGo запросил проверку (капча).".to_string();
                    }
                }
                Ok((status, _)) => {
                    last_status = status;
                    last_reason = format!("DuckDuckGo HTML вернул статус {status}.");
                }
                Err(err) => {
                    last_reason = err;
                }
            }

            // 2. Fallback на DuckDuckGo Lite.
            match self.fetch_html_endpoint(DDG_LITE_URL, clean_query).await {
                Ok((200, body)) => {
                    let parsed = parse_ddg_lite(&body);
                    if !parsed.is_empty() {
                        let outcome = SearchOutcome::Results {
                            items: parsed,
                            source: "DuckDuckGo Lite".to_string(),
                        };
                        self.put_cached(cache_key, outcome.clone());
                        return outcome;
                    }
                    if looks_like_challenge(&body) {
                        last_status = 202;
                        last_reason = "DuckDuckGo Lite запросил проверку (капча).".to_string();
                    } else if last_reason.is_empty() {
                        last_reason = "DuckDuckGo вернул пустую выдачу.".to_string();
                    }
                }
                Ok((status, _)) => {
                    last_status = status;
                    last_reason = format!("DuckDuckGo Lite вернул статус {status}.");
                }
                Err(err) => {
                    if last_reason.is_empty() {
                        last_reason = err;
                    }
                }
            }

            SearchOutcome::Blocked {
                status: last_status,
                reason: if last_reason.is_empty() {
                    "Не удалось получить выдачу от DuckDuckGo.".to_string()
                } else {
                    last_reason
                },
            }
        })
    }
}

fn tab_key(tab: SearchTab) -> u8 {
    match tab {
        SearchTab::All => 0,
        SearchTab::Images => 1,
        SearchTab::Videos => 2,
        SearchTab::News => 3,
    }
}

fn looks_like_challenge(html: &str) -> bool {
    let low = html.to_ascii_lowercase();
    low.contains("anomaly-modal")
        || low.contains("captcha")
        || low.contains("challenge-form")
        || low.contains("bots use duckduckgo")
}

/// Синхронный разбор HTML-версии DuckDuckGo (без `.await` внутри).
fn parse_ddg_html(body: &str) -> Vec<SearchResult> {
    let doc = Html::parse_document(body);
    let Ok(card_sel) = Selector::parse("div.result") else {
        return Vec::new();
    };
    let Ok(title_sel) = Selector::parse("a.result__a") else {
        return Vec::new();
    };
    let Ok(snip_sel) = Selector::parse("a.result__snippet, div.result__snippet") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for card in doc.select(&card_sel) {
        let Some(link) = card.select(&title_sel).next() else {
            continue;
        };
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let url = clean_ddg_redirect(href);
        if url.is_empty() {
            continue;
        }
        let title = collapse_ws(&link.text().collect::<Vec<_>>().join(" "));
        if title.is_empty() {
            continue;
        }
        let snippet = card
            .select(&snip_sel)
            .next()
            .map(|el| collapse_ws(&el.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        let domain = extract_domain(&url);

        out.push(SearchResult {
            index: out.len() + 1,
            title,
            url,
            domain,
            snippet,
        });
        if out.len() >= 15 {
            break;
        }
    }
    out
}

/// Синхронный разбор Lite-версии DuckDuckGo (табличная верстка).
fn parse_ddg_lite(body: &str) -> Vec<SearchResult> {
    let doc = Html::parse_document(body);
    let Ok(link_sel) = Selector::parse("a.result-link") else {
        return Vec::new();
    };
    let Ok(snip_sel) = Selector::parse("td.result-snippet") else {
        return Vec::new();
    };

    let snippets: Vec<String> = doc
        .select(&snip_sel)
        .map(|el| collapse_ws(&el.text().collect::<Vec<_>>().join(" ")))
        .collect();

    let mut out = Vec::new();
    for (i, link) in doc.select(&link_sel).enumerate() {
        let Some(href) = link.value().attr("href") else {
            continue;
        };
        let url = clean_ddg_redirect(href);
        if url.is_empty() {
            continue;
        }
        let title = collapse_ws(&link.text().collect::<Vec<_>>().join(" "));
        if title.is_empty() {
            continue;
        }
        let snippet = snippets.get(i).cloned().unwrap_or_default();
        let domain = extract_domain(&url);

        out.push(SearchResult {
            index: out.len() + 1,
            title,
            url,
            domain,
            snippet,
        });
        if out.len() >= 15 {
            break;
        }
    }
    out
}

/// Извлекает целевой URL из редиректа вида `//duckduckgo.com/l/?uddg=https%3A%2F%2F...`.
fn clean_ddg_redirect(raw: &str) -> String {
    let href = raw.trim();
    if let Some(pos) = href.find("uddg=") {
        let after = &href[pos + 5..];
        let encoded = after.split('&').next().unwrap_or(after);
        let decoded = percent_decode(encoded);
        if decoded.starts_with("http://") || decoded.starts_with("https://") {
            return decoded;
        }
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    String::new()
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
