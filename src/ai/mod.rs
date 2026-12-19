use crate::app::AppEvent;
use crate::search::SearchResult;
use reqwest::Client;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tao::event_loop::EventLoopProxy;

const KEYRING_SERVICE: &str = "expa-ai";
const KEYRING_USER: &str = "openai_compatible_api_key";
const AI_TIMEOUT: Duration = Duration::from_secs(45);

/// Единая блокировка доступа к записи Credential Manager (исключает гонки потоков).
static KEYRING_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn keyring_guard() -> &'static Mutex<()> {
    KEYRING_LOCK.get_or_init(|| Mutex::new(()))
}

/// Инициализирует нативное хранилище учетных данных Windows (`keyring-core` + `windows-native-keyring-store`).
pub fn init_keyring() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let store = windows_native_keyring_store::Store::new()
            .map_err(|err| format!("Не удалось открыть Windows Credential Manager: {err}"))?;
        keyring_core::set_default_store(store);
    }
    Ok(())
}

/// Сохраняет API-ключ ИИ в системном хранилище (никогда не записывается в JSON).
pub fn save_api_key(key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return delete_api_key();
    }

    let _guard = keyring_guard()
        .lock()
        .map_err(|_| "Ошибка блокировки хранилища ключей".to_string())?;
    let entry = keyring_core::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|err| format!("Ошибка создания записи ключа: {err}"))?;
    entry
        .set_password(trimmed)
        .map_err(|err| format!("Не удалось сохранить API-ключ в хранилище ОС: {err}"))
}

/// Читает API-ключ ИИ из системного хранилища.
pub fn load_api_key() -> Result<Option<String>, String> {
    let _guard = keyring_guard()
        .lock()
        .map_err(|_| "Ошибка блокировки хранилища ключей".to_string())?;
    let entry = keyring_core::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|err| format!("Ошибка обращения к записи ключа: {err}"))?;
    match entry.get_password() {
        Ok(secret) if !secret.trim().is_empty() => Ok(Some(secret)),
        Ok(_) => Ok(None),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(err) => Err(format!("Не удалось прочитать API-ключ: {err}")),
    }
}

/// Удаляет API-ключ из системного хранилища.
pub fn delete_api_key() -> Result<(), String> {
    let _guard = keyring_guard()
        .lock()
        .map_err(|_| "Ошибка блокировки хранилища ключей".to_string())?;
    let entry = keyring_core::Entry::new(KEYRING_SERVICE, KEYRING_USER)
        .map_err(|err| format!("Ошибка обращения к записи ключа: {err}"))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(err) => Err(format!("Не удалось удалить API-ключ: {err}")),
    }
}

pub fn has_api_key() -> bool {
    matches!(load_api_key(), Ok(Some(_)))
}

/// Параметры потокового запроса к OpenAI-совместимому API (BYOK).
#[derive(Debug, Clone)]
pub struct AiRequest {
    pub request_id: u64,
    pub base_url: String,
    pub model_id: String,
    pub system_prompt: String,
    pub user_prompt: String,
}

/// Формирует промпт для ответа по результатам поиска (с нумерацией `[1]`, `[2]`).
pub fn build_search_ai_prompts(
    query: &str,
    snippets: &[SearchResult],
    send_snippets: bool,
) -> (String, String) {
    let system = "Отвечай кратко, точно и по делу на русском языке. Без эмодзи и воды. Если даны источники с номерами [1], [2], ссылайся на них в квадратных скобках.".to_string();

    if !send_snippets || snippets.is_empty() {
        return (system, query.to_string());
    }

    let mut ctx = String::new();
    for item in snippets.iter().take(8) {
        ctx.push_str(&format!(
            "[{}] {} ({})\n{}\n\n",
            item.index, item.title, item.domain, item.snippet
        ));
    }

    let user = format!("Запрос пользователя: {query}\n\nИсточники:\n{ctx}");
    (system, user)
}

/// Формирует промпт для краткого пересказа открытой страницы.
pub fn build_summary_prompts(url: &str, page_text: &str) -> (String, String) {
    let system = "Сделай краткий и точный пересказ страницы на русском языке (3-6 коротких пунктов). Без эмодзи и вводных фраз.".to_string();
    let clipped: String = page_text.chars().take(12_000).collect();
    let user = format!("Адрес: {url}\n\nТекст страницы:\n{clipped}");
    (system, user)
}

/// Выполняет SSE-стрим POST `/chat/completions` и отправляет чанки через `EventLoopProxy`.
pub async fn run_sse_completion(req: AiRequest, proxy: EventLoopProxy<AppEvent>) {
    let api_key = match load_api_key() {
        Ok(Some(k)) => k,
        Ok(None) => {
            let _ = proxy.send_event(AppEvent::AiError {
                request_id: req.request_id,
                message: "API-ключ не задан. Откройте настройки ИИ и сохраните ключ в хранилище Windows.".to_string(),
            });
            return;
        }
        Err(err) => {
            let _ = proxy.send_event(AppEvent::AiError {
                request_id: req.request_id,
                message: err,
            });
            return;
        }
    };

    if req.model_id.trim().is_empty() {
        let _ = proxy.send_event(AppEvent::AiError {
            request_id: req.request_id,
            message: "Не указан Model ID. Задайте его в настройках ИИ.".to_string(),
        });
        return;
    }

    let endpoint = format!(
        "{}/chat/completions",
        req.base_url.trim().trim_end_matches('/')
    );

    let client = match Client::builder().timeout(AI_TIMEOUT).build() {
        Ok(c) => c,
        Err(err) => {
            let _ = proxy.send_event(AppEvent::AiError {
                request_id: req.request_id,
                message: format!("Ошибка инициализации HTTP-клиента: {err}"),
            });
            return;
        }
    };

    let body = json!({
        "model": req.model_id,
        "stream": true,
        "messages": [
            { "role": "system", "content": req.system_prompt },
            { "role": "user", "content": req.user_prompt }
        ]
    });

    let mut response = match client
        .post(&endpoint)
        .bearer_auth(api_key)
        .header("Accept", "text/event-stream")
        .json(&body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(err) => {
            let msg = if err.is_timeout() {
                "Превышено время ожидания ответа от ИИ.".to_string()
            } else {
                format!("Ошибка соединения с сервером ИИ: {err}")
            };
            let _ = proxy.send_event(AppEvent::AiError {
                request_id: req.request_id,
                message: msg,
            });
            return;
        }
    };

    let status = response.status();
    if !status.is_success() {
        let msg = match status.as_u16() {
            401 => "Ошибка 401: неверный или отозванный API-ключ.".to_string(),
            429 => "Ошибка 429: превышен лимит запросов провайдера ИИ.".to_string(),
            404 => "Ошибка 404: проверьте Base URL и Model ID в настройках ИИ.".to_string(),
            code => format!("Сервер ИИ вернул ошибку HTTP {code}."),
        };
        let _ = proxy.send_event(AppEvent::AiError {
            request_id: req.request_id,
            message: msg,
        });
        return;
    }

    let mut line_buf = String::new();
    while let Ok(Some(bytes)) = response.chunk().await {
        let piece = String::from_utf8_lossy(&bytes);
        line_buf.push_str(&piece);

        while let Some(nl) = line_buf.find('\n') {
            let line = line_buf[..nl].trim().to_string();
            line_buf.drain(..=nl);

            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                continue;
            };
            if data == "[DONE]" {
                let _ = proxy.send_event(AppEvent::AiDone {
                    request_id: req.request_id,
                });
                return;
            }
            if let Ok(json_val) = serde_json::from_str::<Value>(data) {
                if let Some(delta) = json_val
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
                {
                    if !delta.is_empty() {
                        let _ = proxy.send_event(AppEvent::AiChunk {
                            request_id: req.request_id,
                            delta: delta.to_string(),
                        });
                    }
                }
            }
        }
    }

    let _ = proxy.send_event(AppEvent::AiDone {
        request_id: req.request_id,
    });
}
