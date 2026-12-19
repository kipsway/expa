use crate::search::SearchOutcome;
use crate::storage::{
    Bookmark, CookiePreset, DpiDnsMode, DpiHttpMode, DpiMode, DpiTlsMode, DownloadEntry,
    HistoryEntry, Settings,
};
use crate::tabs::{TabDto, TabId};
use serde::{Deserialize, Serialize};

/// Максимальный размер одного входящего IPC-сообщения от UI (64 КБ).
pub const MAX_IPC_PAYLOAD_BYTES: usize = 64 * 1024;
/// Максимальная длина строки поиска или URL.
pub const MAX_QUERY_LEN: usize = 2048;

/// Вкладка результатов поиска.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SearchTab {
    #[default]
    All,
    Images,
    Videos,
    News,
}

/// Текущий экран оболочки браузера.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    #[default]
    Start,
    Split,
    Web,
}

/// Команда от WASM UI в ядро Rust.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientCommand {
    UiReady,
    UiBootError { message: String },
    SubmitInput { text: String },
    SelectSearchTab { tab: SearchTab },
    SetSplitRatio { ratio: f32 },
    ToggleAiPanel { open: bool },
    ToggleShieldPopover { open: bool },
    ToggleSettings { open: bool },
    ToggleFindBar { open: bool },
    FindInPage { query: String, forward: bool },
    GoHome,
    ReloadActive,
    NavigateBack,
    NavigateForward,
    CreateNewTab,
    CycleNextTab,
    SwitchTab { id: TabId },
    CloseTab { id: TabId },
    ToggleMuteActive,
    PrintActive,
    AddCurrentBookmark,
    RemoveBookmark { url: String },
    ClearHistory,
    AddSleepException { domain: String },
    RemoveSleepException { domain: String },
    AddDpiException { domain: String },
    RemoveDpiException { domain: String },
    UpdateAdblock { enabled: bool },
    UpdateCookieBlocking { enabled: bool },
    UpdateCookiePreset { preset: CookiePreset },
    UpdateDarkSites { enabled: bool },
    UpdateDpiMode { mode: DpiMode },
    UpdateDpiTls { mode: DpiTlsMode },
    UpdateDpiHttp { mode: DpiHttpMode },
    UpdateDpiDns { mode: DpiDnsMode },
    UpdateAiConfig {
        base_url: String,
        model_id: String,
        send_snippets: bool,
    },
    SaveAiApiKey {
        api_key: String,
    },
    DeleteAiApiKey,
    UpdateSleepPolicy {
        idle_minutes: u32,
        low_ram_minutes: u32,
    },
    UpdateAutoOpenFallback { enabled: bool },
    UpdateVerticalTabs { enabled: bool },
    ToggleSiteWhitelist { domain: String },
    RefreshFilters,
    SummarizeActivePage,
    AskAiFollowup { prompt: String },
    OpenExternalFallback { target: String, query: String },
}

/// Событие от ядра Rust в WASM UI.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    StateSync {
        view_mode: ViewMode,
        query: String,
        search_tab: SearchTab,
        active_url: String,
        tabs: Vec<TabDto>,
        bookmarks: Vec<Bookmark>,
        history: Vec<HistoryEntry>,
        downloads: Vec<DownloadEntry>,
        settings: Settings,
        ai_key_present: bool,
        sonic_feature_enabled: bool,
        page_loading: bool,
        find_bar_open: bool,
    },
    FocusAddress,
    SearchStarted {
        query: String,
        tab: SearchTab,
    },
    SearchResults {
        query: String,
        tab: SearchTab,
        outcome: SearchOutcome,
    },
    AiStarted {
        request_id: u64,
    },
    AiChunk {
        request_id: u64,
        delta: String,
    },
    AiDone {
        request_id: u64,
    },
    Notice {
        level: String,
        message: String,
    },
    AiError {
        message: String,
    },
}

/// Ошибка валидации IPC-сообщения.
#[derive(Debug)]
pub struct IpcValidationError(pub String);

impl std::fmt::Display for IpcValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Строгая проверка входящей команды перед передачей в цикл приложения.
pub fn parse_client_command(raw: &str) -> Result<ClientCommand, IpcValidationError> {
    if raw.len() > MAX_IPC_PAYLOAD_BYTES {
        return Err(IpcValidationError(
            "IPC-сообщение превышает допустимый размер".to_string(),
        ));
    }

    let cmd: ClientCommand = serde_json::from_str(raw)
        .map_err(|err| IpcValidationError(format!("Некорректный формат команды: {err}")))?;

    validate_command(&cmd)?;
    Ok(cmd)
}

fn validate_command(cmd: &ClientCommand) -> Result<(), IpcValidationError> {
    match cmd {
        ClientCommand::SubmitInput { text } => {
            if text.len() > MAX_QUERY_LEN {
                return Err(IpcValidationError(
                    "Строка ввода превышает 2048 символов".to_string(),
                ));
            }
        }
        ClientCommand::FindInPage { query, .. } => {
            if query.len() > 256 {
                return Err(IpcValidationError(
                    "Запрос поиска по странице слишком длинный".to_string(),
                ));
            }
        }
        ClientCommand::SetSplitRatio { ratio } => {
            if !ratio.is_finite() || !(0.2..=0.8).contains(ratio) {
                return Err(IpcValidationError(
                    "Коэффициент разделения экрана вне диапазона 0.2..0.8".to_string(),
                ));
            }
        }
        ClientCommand::UpdateAiConfig {
            base_url, model_id, ..
        } => {
            let trimmed = base_url.trim();
            if !trimmed.is_empty()
                && !trimmed.starts_with("https://")
                && !trimmed.starts_with("http://")
            {
                return Err(IpcValidationError(
                    "Base URL ИИ должен начинаться с https:// или http://".to_string(),
                ));
            }
            if base_url.len() > 512 || model_id.len() > 256 {
                return Err(IpcValidationError(
                    "Слишком длинный адрес или идентификатор модели ИИ".to_string(),
                ));
            }
        }
        ClientCommand::UpdateSleepPolicy {
            idle_minutes,
            low_ram_minutes,
        } => {
            if *idle_minutes == 0 || *idle_minutes > 120 {
                return Err(IpcValidationError(
                    "Интервал сна вкладки должен быть от 1 до 120 минут".to_string(),
                ));
            }
            if *low_ram_minutes == 0 || *low_ram_minutes > 60 {
                return Err(IpcValidationError(
                    "Интервал сна при нехватке ОЗУ должен быть от 1 до 60 минут".to_string(),
                ));
            }
        }
        ClientCommand::ToggleSiteWhitelist { domain }
        | ClientCommand::AddSleepException { domain }
        | ClientCommand::RemoveSleepException { domain }
        | ClientCommand::AddDpiException { domain }
        | ClientCommand::RemoveDpiException { domain } => {
            if domain.len() > 255 || domain.contains('/') || domain.contains(' ') {
                return Err(IpcValidationError("Некорректное имя домена".to_string()));
            }
        }
        ClientCommand::AskAiFollowup { prompt } => {
            if prompt.trim().is_empty() || prompt.len() > MAX_QUERY_LEN {
                return Err(IpcValidationError(
                    "Уточнение к ИИ должно содержать от 1 до 2048 символов".to_string(),
                ));
            }
        }
        ClientCommand::OpenExternalFallback { target, query } => {
            if target != "chrome_google" && target != "yandex" {
                return Err(IpcValidationError(
                    "Неизвестный внешний поисковик".to_string(),
                ));
            }
            if query.len() > MAX_QUERY_LEN {
                return Err(IpcValidationError(
                    "Слишком длинный поисковый запрос".to_string(),
                ));
            }
        }
        _ => {}
    }

    Ok(())
}

/// Упаковывает событие Rust в безопасный вызов `window.__app_receive(...)`.
pub fn encode_eval_script(event: &ServerEvent) -> Result<String, serde_json::Error> {
    let json = serde_json::to_string(event)?;
    let js_string = serde_json::to_string(&json)?;
    Ok(format!(
        "if (window.__app_receive) {{ window.__app_receive({js_string}); }}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_split_ratio_and_scheme() {
        assert!(parse_client_command(r#"{"type":"set_split_ratio","ratio":0.95}"#).is_err());
        assert!(parse_client_command(
            r#"{"type":"update_ai_config","base_url":"ftp://bad","model_id":"m","send_snippets":true}"#
        )
        .is_err());
        assert!(parse_client_command(r#"{"type":"set_split_ratio","ratio":0.5}"#).is_ok());
    }
}
