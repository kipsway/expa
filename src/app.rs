use crate::ai::{
    build_search_ai_prompts, build_summary_prompts, delete_api_key, has_api_key, save_api_key,
    AiRequest,
};
use crate::dpi::DpiConfig;
use crate::ipc::{ClientCommand, SearchTab, ServerEvent, ViewMode};
use crate::search::launcher::{open_external_search, ExternalTarget};
use crate::search::{SearchOutcome, SearchResult};
use crate::storage::{
    Bookmark, CookiePreset, DpiMode, DownloadEntry, HistoryEntry, LocalStorage, Settings,
};
use crate::tabs::bar::{parse_address_input, AddressInput};
use crate::tabs::session::{load_session, save_session};
use crate::tabs::{TabId, TabManager};
use std::time::{SystemTime, UNIX_EPOCH};

/// Действия для дочерних `wry::WebView`, выполняемые главным циклом `tao`.
#[derive(Debug, Clone)]
pub enum WebViewAction {
    OpenOrNavigate { id: TabId, url: String },
    Activate { id: TabId, url: String },
    Destroy(TabId),
    Reload(TabId),
    Back(TabId),
    Forward(TabId),
    Print(TabId),
    SetMuted { id: TabId, muted: bool },
    Find { id: TabId, query: String, forward: bool },
    ExtractText(TabId),
    ApplyCosmetic { id: TabId, url: String },
    ApplyCosmeticExtra {
        id: TabId,
        url: String,
        classes: Vec<String>,
        ids: Vec<String>,
    },
    SetDarkMode(bool),
}

/// Асинхронные задачи для фонового Tokio runtime.
#[derive(Debug, Clone)]
pub enum AsyncTask {
    Search {
        query: String,
        tab: SearchTab,
    },
    Ai(AiRequest),
    RefreshFilters {
        enabled: bool,
        cookie_blocking: bool,
        preset: CookiePreset,
        whitelist: Vec<String>,
    },
    RebuildAdblockFlags {
        enabled: bool,
        cookie_blocking: bool,
        preset: CookiePreset,
        whitelist: Vec<String>,
    },
    ApplyDpi(DpiConfig),
}

/// Результат обработки команды или события.
#[derive(Default)]
pub struct DispatchResult {
    pub events: Vec<ServerEvent>,
    pub webview_actions: Vec<WebViewAction>,
    pub async_tasks: Vec<AsyncTask>,
    pub restart_app: bool,
}

/// Внутренние события главного цикла `tao` (пересылаются через `EventLoopProxy`).
#[derive(Debug)]
pub enum AppEvent {
    IpcRaw(String),
    Hotkey(String),
    TabLoadStarted { tab_id: TabId, url: String },
    TabLoadFinished { tab_id: TabId, url: String },
    TabTitleChanged { tab_id: TabId, title: String },
    OpenUrlNewTab { url: String, activate: bool },
    DownloadStarted { file_name: String, target_path: String },
    DownloadCompleted { target_path: String, success: bool },
    SearchCompleted {
        query: String,
        tab: SearchTab,
        outcome: SearchOutcome,
    },
    AiChunk { request_id: u64, delta: String },
    AiDone { request_id: u64 },
    AiError { request_id: u64, message: String },
    PageTextExtracted { url: String, text: String },
    CosmeticClasses {
        tab_id: TabId,
        url: String,
        classes: Vec<String>,
        ids: Vec<String>,
    },
    FiltersRefreshed(Result<usize, String>),
    SleepTick,
}

const MAX_HISTORY_ENTRIES: usize = 500;
const MAX_DOWNLOAD_ENTRIES: usize = 100;

/// Центральное состояние браузера (аналог `app.rs` в Axiom).
pub struct AppState {
    pub storage: LocalStorage,
    pub settings: Settings,
    pub bookmarks: Vec<Bookmark>,
    pub history: Vec<HistoryEntry>,
    pub downloads: Vec<DownloadEntry>,
    pub tabs: TabManager,
    pub view_mode: ViewMode,
    pub query: String,
    pub search_tab: SearchTab,
    pub active_url: String,
    pub page_loading: bool,
    pub shield_open: bool,
    pub settings_open: bool,
    pub find_bar_open: bool,
    pub last_search_results: Vec<SearchResult>,
    pub next_ai_request_id: u64,
    pub active_ai_request_id: u64,
}

impl AppState {
    pub fn load() -> Self {
        let storage = LocalStorage::open_default();
        let settings = storage.load_settings();
        let bookmarks = storage.load_bookmarks();
        let history = storage.load_history();
        let downloads = storage.load_downloads();
        let mut tabs = TabManager::new();
        tabs.restore(load_session(&storage));

        let (view_mode, active_url) = match tabs.active_tab() {
            Some(t) => (ViewMode::Web, t.url.clone()),
            None => (ViewMode::Start, String::new()),
        };

        Self {
            storage,
            settings,
            bookmarks,
            history,
            downloads,
            tabs,
            view_mode,
            query: String::new(),
            search_tab: SearchTab::All,
            active_url,
            page_loading: false,
            shield_open: false,
            settings_open: false,
            find_bar_open: false,
            last_search_results: Vec::new(),
            next_ai_request_id: 1,
            active_ai_request_id: 0,
        }
    }

    fn alloc_ai_request_id(&mut self) -> u64 {
        let id = self.next_ai_request_id;
        self.next_ai_request_id += 1;
        self.active_ai_request_id = id;
        id
    }

    pub fn save_all(&self) {
        if let Err(err) = self.storage.save_settings(&self.settings) {
            eprintln!("Ошибка сохранения settings.json: {err}");
        }
        if let Err(err) = self.storage.save_bookmarks(&self.bookmarks) {
            eprintln!("Ошибка сохранения bookmarks.json: {err}");
        }
        if let Err(err) = self.storage.save_history(&self.history) {
            eprintln!("Ошибка сохранения history.json: {err}");
        }
        if let Err(err) = self.storage.save_downloads(&self.downloads) {
            eprintln!("Ошибка сохранения downloads.json: {err}");
        }
        if let Err(err) = save_session(&self.storage, &self.tabs.snapshot()) {
            eprintln!("Ошибка сохранения session.json: {err}");
        }
    }

    fn persist_session(&self) {
        let _ = save_session(&self.storage, &self.tabs.snapshot());
    }

    pub fn sonic_feature_enabled() -> bool {
        cfg!(feature = "dpi-sonic")
    }

    pub fn should_show_web_hwnd(&self) -> bool {
        self.view_mode == ViewMode::Web
            && self.tabs.active_id().is_some()
            && !self.shield_open
            && !self.settings_open
    }

    pub fn sync_event(&self) -> ServerEvent {
        let active_url = self
            .tabs
            .active_tab()
            .map(|t| t.url.clone())
            .unwrap_or_else(|| self.active_url.clone());
        let page_loading = self
            .tabs
            .active_tab()
            .map(|t| t.loading)
            .unwrap_or(self.page_loading);

        ServerEvent::StateSync {
            view_mode: self.view_mode,
            query: self.query.clone(),
            search_tab: self.search_tab,
            active_url,
            tabs: self.tabs.to_dtos(),
            bookmarks: self.bookmarks.clone(),
            history: self.history.iter().rev().take(50).cloned().collect(),
            downloads: self.downloads.iter().rev().take(50).cloned().collect(),
            settings: self.settings.clone(),
            ai_key_present: has_api_key(),
            sonic_feature_enabled: Self::sonic_feature_enabled(),
            page_loading,
            find_bar_open: self.find_bar_open,
        }
    }

    pub fn handle_search_completed(
        &mut self,
        query: String,
        tab: SearchTab,
        outcome: SearchOutcome,
    ) -> DispatchResult {
        let mut res = DispatchResult::default();
        if query != self.query || tab != self.search_tab {
            return res;
        }

        match &outcome {
            SearchOutcome::Results { items, .. } => {
                self.last_search_results = items.clone();
                if self.settings.ai_panel_open && self.settings.ai_send_snippets {
                    let req_id = self.alloc_ai_request_id();
                    let (system_prompt, user_prompt) =
                        build_search_ai_prompts(&query, items, true);
                    res.events.push(ServerEvent::AiStarted { request_id: req_id });
                    res.async_tasks.push(AsyncTask::Ai(AiRequest {
                        request_id: req_id,
                        base_url: self.settings.ai_base_url.clone(),
                        model_id: self.settings.ai_model_id.clone(),
                        system_prompt,
                        user_prompt,
                    }));
                }
            }
            SearchOutcome::Blocked { .. } => {
                self.last_search_results.clear();
                if self.settings.auto_open_fallback {
                    let _ = open_external_search(ExternalTarget::ChromeGoogle, &query);
                }
            }
            SearchOutcome::TabRedirect { .. } => {}
        }

        res.events.push(ServerEvent::SearchResults {
            query,
            tab,
            outcome,
        });
        res
    }

    pub fn handle_ai_chunk(&self, request_id: u64, delta: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        if request_id == self.active_ai_request_id {
            res.events.push(ServerEvent::AiChunk { request_id, delta });
        }
        res
    }

    pub fn handle_ai_done(&self, request_id: u64) -> DispatchResult {
        let mut res = DispatchResult::default();
        if request_id == self.active_ai_request_id {
            res.events.push(ServerEvent::AiDone { request_id });
        }
        res
    }

    pub fn handle_ai_error(&self, request_id: u64, message: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        if request_id == self.active_ai_request_id {
            res.events.push(ServerEvent::AiError { message });
        }
        res
    }

    pub fn handle_page_text_extracted(&mut self, url: String, text: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        if text.trim().is_empty() {
            res.events.push(ServerEvent::AiError {
                message: "На странице не найден видимый текст для пересказа.".to_string(),
            });
            return res;
        }
        self.view_mode = ViewMode::Split;
        self.settings.ai_panel_open = true;
        self.shield_open = false;
        self.settings_open = false;
        let req_id = self.alloc_ai_request_id();
        let (system_prompt, user_prompt) = build_summary_prompts(&url, &text);
        res.events.push(self.sync_event());
        res.events.push(ServerEvent::AiStarted { request_id: req_id });
        res.async_tasks.push(AsyncTask::Ai(AiRequest {
            request_id: req_id,
            base_url: self.settings.ai_base_url.clone(),
            model_id: self.settings.ai_model_id.clone(),
            system_prompt,
            user_prompt,
        }));
        res
    }

    /// Обработка горячих клавиш из окна `tao` или дочернего WebView.
    pub fn handle_hotkey(&mut self, action: &str) -> DispatchResult {
        match action {
            "new_tab" => self.handle_command(ClientCommand::CreateNewTab),
            "close_tab" => {
                if let Some(id) = self.tabs.active_id() {
                    self.handle_command(ClientCommand::CloseTab { id })
                } else {
                    DispatchResult::default()
                }
            }
            "focus_address" => {
                let mut res = DispatchResult::default();
                res.events.push(ServerEvent::FocusAddress);
                res
            }
            "next_tab" => {
                let mut res = DispatchResult::default();
                if let Some(id) = self.tabs.cycle_next() {
                    if let Some(tab) = self.tabs.get(id) {
                        self.view_mode = ViewMode::Web;
                        self.active_url = tab.url.clone();
                        self.persist_session();
                        res.webview_actions.push(WebViewAction::Activate {
                            id,
                            url: tab.url.clone(),
                        });
                    }
                    res.events.push(self.sync_event());
                }
                res
            }
            "find_in_page" => self.handle_command(ClientCommand::ToggleFindBar {
                open: !self.find_bar_open,
            }),
            "reload" => self.handle_command(ClientCommand::ReloadActive),
            _ => DispatchResult::default(),
        }
    }

    /// Периодическая проверка сна вкладок (5 мин / 1 мин при нехватке ОЗУ + исключения).
    pub fn handle_sleep_tick(&mut self) -> DispatchResult {
        let mut res = DispatchResult::default();
        let candidates = self.tabs.collect_sleep_candidates(
            self.settings.sleep_idle_minutes,
            self.settings.sleep_low_ram_minutes,
            &self.settings.sleep_whitelist,
        );
        if !candidates.is_empty() {
            for id in candidates {
                res.webview_actions.push(WebViewAction::Destroy(id));
            }
            self.persist_session();
            res.events.push(self.sync_event());
        }
        res
    }

    pub fn handle_tab_load_started(&mut self, tab_id: TabId, url: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        let active_id = self.tabs.active_id();
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.loading = true;
            if !url.is_empty() {
                tab.url = url.clone();
            }
            if active_id == Some(tab_id) {
                self.active_url = tab.url.clone();
                self.page_loading = true;
            }
            res.events.push(self.sync_event());
        }
        res
    }

    pub fn handle_tab_load_finished(&mut self, tab_id: TabId, url: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        let active_id = self.tabs.active_id();
        let mut record = None;
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.loading = false;
            if !url.is_empty() {
                tab.url = url;
            }
            if active_id == Some(tab_id) {
                self.active_url = tab.url.clone();
                self.page_loading = false;
            }
            record = Some((tab.title.clone(), tab.url.clone()));
        }
        if let Some((title, url)) = record {
            self.push_history(title, url.clone());
            self.persist_session();
            res.webview_actions
                .push(WebViewAction::ApplyCosmetic { id: tab_id, url });
            res.webview_actions
                .push(WebViewAction::SetDarkMode(self.settings.dark_sites_enabled));
            res.events.push(self.sync_event());
        }
        res
    }

    pub fn handle_cosmetic_classes(
        &self,
        tab_id: TabId,
        url: String,
        classes: Vec<String>,
        ids: Vec<String>,
    ) -> DispatchResult {
        let mut res = DispatchResult::default();
        res.webview_actions.push(WebViewAction::ApplyCosmeticExtra {
            id: tab_id,
            url,
            classes,
            ids,
        });
        res
    }

    pub fn handle_filters_refreshed(&self, result: Result<usize, String>) -> DispatchResult {
        let mut res = DispatchResult::default();
        let message = match result {
            Ok(count) => format!("Обновлено списков фильтров: {count}."),
            Err(err) => err,
        };
        res.events.push(ServerEvent::Notice {
            level: "info".to_string(),
            message,
        });
        res
    }

    pub fn handle_tab_title_changed(&mut self, tab_id: TabId, title: String) -> DispatchResult {
        let mut res = DispatchResult::default();
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            if !title.trim().is_empty() {
                tab.title = title;
                self.persist_session();
                res.events.push(self.sync_event());
            }
        }
        res
    }

    pub fn handle_open_url_new_tab(&mut self, url: String, activate: bool) -> DispatchResult {
        let mut res = DispatchResult::default();
        let id = self.tabs.create_tab(url.clone(), activate);
        if activate {
            self.view_mode = ViewMode::Web;
            self.active_url = url.clone();
            self.page_loading = true;
            self.shield_open = false;
            self.settings_open = false;
            res.webview_actions
                .push(WebViewAction::OpenOrNavigate { id, url });
        }
        self.persist_session();
        res.events.push(self.sync_event());
        res
    }

    pub fn handle_download_started(
        &mut self,
        file_name: String,
        target_path: String,
    ) -> DispatchResult {
        let mut res = DispatchResult::default();
        self.downloads.push(DownloadEntry {
            file_name,
            target_path,
            status: "Загрузка".to_string(),
        });
        if self.downloads.len() > MAX_DOWNLOAD_ENTRIES {
            let overflow = self.downloads.len() - MAX_DOWNLOAD_ENTRIES;
            self.downloads.drain(0..overflow);
        }
        let _ = self.storage.save_downloads(&self.downloads);
        res.events.push(self.sync_event());
        res
    }

    pub fn handle_download_completed(
        &mut self,
        target_path: String,
        success: bool,
    ) -> DispatchResult {
        let mut res = DispatchResult::default();
        if let Some(entry) = self
            .downloads
            .iter_mut()
            .rev()
            .find(|d| d.target_path == target_path)
        {
            entry.status = if success {
                "Готово".to_string()
            } else {
                "Ошибка".to_string()
            };
        }
        let _ = self.storage.save_downloads(&self.downloads);
        res.events.push(self.sync_event());
        res
    }

    fn push_history(&mut self, title: String, url: String) {
        if url.is_empty() || url.starts_with("about:") {
            return;
        }
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if self.history.last().is_some_and(|h| h.url == url) {
            if let Some(last) = self.history.last_mut() {
                last.title = title;
                last.visited_unix_secs = ts;
            }
        } else {
            self.history.push(HistoryEntry {
                title,
                url,
                visited_unix_secs: ts,
            });
            if self.history.len() > MAX_HISTORY_ENTRIES {
                let overflow = self.history.len() - MAX_HISTORY_ENTRIES;
                self.history.drain(0..overflow);
            }
        }
        let _ = self.storage.save_history(&self.history);
    }

    /// Обрабатывает проверенную IPC-команду.
    pub fn handle_command(&mut self, cmd: ClientCommand) -> DispatchResult {
        let mut res = DispatchResult::default();

        match cmd {
            ClientCommand::UiReady => {
                if let Some(active) = self.tabs.active_tab() {
                    if self.view_mode == ViewMode::Web && !active.sleeping {
                        res.webview_actions.push(WebViewAction::Activate {
                            id: active.id,
                            url: active.url.clone(),
                        });
                    }
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::UiBootError { message } => {
                eprintln!("UI boot error: {message}");
                res.events.push(ServerEvent::Notice {
                    level: "warn".to_string(),
                    message: format!("Ошибка запуска интерфейса: {message}"),
                });
            }
            ClientCommand::SubmitInput { text } => match parse_address_input(&text) {
                AddressInput::Empty => {
                    self.view_mode = ViewMode::Start;
                    self.query.clear();
                    res.events.push(self.sync_event());
                }
                AddressInput::BangGoogle(q) => {
                    let message = match open_external_search(ExternalTarget::ChromeGoogle, &q) {
                        Ok(m) | Err(m) => m,
                    };
                    res.events.push(ServerEvent::Notice {
                        level: "info".to_string(),
                        message,
                    });
                }
                AddressInput::BangYandex(q) => {
                    let message = match open_external_search(ExternalTarget::Yandex, &q) {
                        Ok(m) | Err(m) => m,
                    };
                    res.events.push(ServerEvent::Notice {
                        level: "info".to_string(),
                        message,
                    });
                }
                AddressInput::Url(normalized) => {
                    let target_id = if let Some(active) = self.tabs.active_tab_mut() {
                        active.url = normalized.clone();
                        active.loading = true;
                        active.sleeping = false;
                        active.id
                    } else {
                        self.tabs.create_tab(normalized.clone(), true)
                    };
                    self.view_mode = ViewMode::Web;
                    self.active_url = normalized.clone();
                    self.page_loading = true;
                    self.shield_open = false;
                    self.settings_open = false;
                    self.persist_session();
                    res.webview_actions.push(WebViewAction::OpenOrNavigate {
                        id: target_id,
                        url: normalized,
                    });
                    res.events.push(self.sync_event());
                }
                AddressInput::Search(q) => {
                    self.view_mode = ViewMode::Split;
                    self.query = q.clone();
                    self.search_tab = SearchTab::All;
                    self.page_loading = false;
                    self.find_bar_open = false;
                    self.last_search_results.clear();
                    res.events.push(self.sync_event());
                    res.events.push(ServerEvent::SearchStarted {
                        query: q.clone(),
                        tab: self.search_tab,
                    });
                    res.async_tasks.push(AsyncTask::Search {
                        query: q.clone(),
                        tab: self.search_tab,
                    });
                    // Если сниппеты отключены, ИИ можно запускать сразу без ожидания DDG.
                    if self.settings.ai_panel_open && !self.settings.ai_send_snippets {
                        let req_id = self.alloc_ai_request_id();
                        let (system_prompt, user_prompt) =
                            build_search_ai_prompts(&q, &[], false);
                        res.events.push(ServerEvent::AiStarted { request_id: req_id });
                        res.async_tasks.push(AsyncTask::Ai(AiRequest {
                            request_id: req_id,
                            base_url: self.settings.ai_base_url.clone(),
                            model_id: self.settings.ai_model_id.clone(),
                            system_prompt,
                            user_prompt,
                        }));
                    }
                }
            },
            ClientCommand::CreateNewTab => {
                self.view_mode = ViewMode::Start;
                self.query.clear();
                self.find_bar_open = false;
                self.shield_open = false;
                self.settings_open = false;
                res.events.push(self.sync_event());
                res.events.push(ServerEvent::FocusAddress);
            }
            ClientCommand::CycleNextTab => {
                return self.handle_hotkey("next_tab");
            }
            ClientCommand::SwitchTab { id } => {
                if self.tabs.set_active(id) {
                    if let Some(tab) = self.tabs.get(id) {
                        self.view_mode = ViewMode::Web;
                        self.active_url = tab.url.clone();
                        self.page_loading = tab.loading;
                        self.shield_open = false;
                        self.settings_open = false;
                        res.webview_actions.push(WebViewAction::Activate {
                            id,
                            url: tab.url.clone(),
                        });
                    }
                    self.persist_session();
                    res.events.push(self.sync_event());
                }
            }
            ClientCommand::CloseTab { id } => {
                if self.tabs.close_tab(id) {
                    res.webview_actions.push(WebViewAction::Destroy(id));
                    if let Some(active) = self.tabs.active_tab() {
                        self.view_mode = ViewMode::Web;
                        self.active_url = active.url.clone();
                        self.page_loading = active.loading;
                        res.webview_actions.push(WebViewAction::Activate {
                            id: active.id,
                            url: active.url.clone(),
                        });
                    } else {
                        self.view_mode = ViewMode::Start;
                        self.active_url.clear();
                        self.page_loading = false;
                        self.find_bar_open = false;
                    }
                    self.persist_session();
                    res.events.push(self.sync_event());
                }
            }
            ClientCommand::ToggleFindBar { open } => {
                self.find_bar_open = open;
                res.events.push(self.sync_event());
            }
            ClientCommand::FindInPage { query, forward } => {
                if let Some(id) = self.tabs.active_id() {
                    if !query.is_empty() {
                        res.webview_actions.push(WebViewAction::Find {
                            id,
                            query,
                            forward,
                        });
                    }
                }
            }
            ClientCommand::SelectSearchTab { tab } => {
                self.search_tab = tab;
                res.events.push(self.sync_event());
                if !self.query.is_empty() {
                    res.events.push(ServerEvent::SearchStarted {
                        query: self.query.clone(),
                        tab: self.search_tab,
                    });
                    res.async_tasks.push(AsyncTask::Search {
                        query: self.query.clone(),
                        tab: self.search_tab,
                    });
                }
            }
            ClientCommand::SetSplitRatio { ratio } => {
                self.settings.split_ratio = ratio.clamp(0.2, 0.8);
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::ToggleAiPanel { open } => {
                self.settings.ai_panel_open = open;
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::ToggleShieldPopover { open } => {
                self.shield_open = open;
                if open {
                    self.settings_open = false;
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::ToggleSettings { open } => {
                self.settings_open = open;
                if open {
                    self.shield_open = false;
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::GoHome => {
                self.view_mode = ViewMode::Start;
                self.page_loading = false;
                self.find_bar_open = false;
                res.events.push(self.sync_event());
            }
            ClientCommand::ReloadActive => {
                if let Some(id) = self.tabs.active_id() {
                    res.webview_actions.push(WebViewAction::Reload(id));
                }
            }
            ClientCommand::NavigateBack => {
                if let Some(id) = self.tabs.active_id() {
                    res.webview_actions.push(WebViewAction::Back(id));
                }
            }
            ClientCommand::NavigateForward => {
                if let Some(id) = self.tabs.active_id() {
                    res.webview_actions.push(WebViewAction::Forward(id));
                }
            }
            ClientCommand::ToggleMuteActive => {
                if let Some(tab) = self.tabs.active_tab_mut() {
                    tab.muted = !tab.muted;
                    let id = tab.id;
                    let muted = tab.muted;
                    res.webview_actions
                        .push(WebViewAction::SetMuted { id, muted });
                    self.persist_session();
                    res.events.push(self.sync_event());
                }
            }
            ClientCommand::PrintActive => {
                if let Some(id) = self.tabs.active_id() {
                    res.webview_actions.push(WebViewAction::Print(id));
                }
            }
            ClientCommand::AddCurrentBookmark => {
                if let Some(tab) = self.tabs.active_tab() {
                    if !self.bookmarks.iter().any(|b| b.url == tab.url) {
                        self.bookmarks.push(Bookmark {
                            title: tab.title.clone(),
                            url: tab.url.clone(),
                        });
                        let _ = self.storage.save_bookmarks(&self.bookmarks);
                        res.events.push(ServerEvent::Notice {
                            level: "info".to_string(),
                            message: "Страница добавлена в закладки.".to_string(),
                        });
                        res.events.push(self.sync_event());
                    }
                }
            }
            ClientCommand::RemoveBookmark { url } => {
                self.bookmarks.retain(|b| b.url != url);
                let _ = self.storage.save_bookmarks(&self.bookmarks);
                res.events.push(self.sync_event());
            }
            ClientCommand::ClearHistory => {
                self.history.clear();
                let _ = self.storage.save_history(&self.history);
                res.events.push(self.sync_event());
            }
            ClientCommand::AddSleepException { domain } => {
                let d = domain.trim().to_ascii_lowercase();
                if !d.is_empty() && !self.settings.sleep_whitelist.contains(&d) {
                    self.settings.sleep_whitelist.push(d);
                    let _ = self.storage.save_settings(&self.settings);
                    res.events.push(self.sync_event());
                }
            }
            ClientCommand::RemoveSleepException { domain } => {
                let d = domain.trim().to_ascii_lowercase();
                self.settings.sleep_whitelist.retain(|x| x != &d);
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::AddDpiException { domain } => {
                let d = domain.trim().to_ascii_lowercase();
                if !d.is_empty() && !self.settings.dpi_whitelist.contains(&d) {
                    self.settings.dpi_whitelist.push(d);
                    let _ = self.storage.save_settings(&self.settings);
                    if self.settings.dpi_mode == DpiMode::Omoikane {
                        res.async_tasks
                            .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                    }
                    res.events.push(self.sync_event());
                }
            }
            ClientCommand::RemoveDpiException { domain } => {
                let d = domain.trim().to_ascii_lowercase();
                self.settings.dpi_whitelist.retain(|x| x != &d);
                let _ = self.storage.save_settings(&self.settings);
                if self.settings.dpi_mode == DpiMode::Omoikane {
                    res.async_tasks
                        .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateAdblock { enabled } => {
                self.settings.adblock_enabled = enabled;
                let _ = self.storage.save_settings(&self.settings);
                res.async_tasks.push(AsyncTask::RebuildAdblockFlags {
                    enabled: self.settings.adblock_enabled,
                    cookie_blocking: self.settings.cookie_blocking_enabled,
                    preset: self.settings.cookie_preset,
                    whitelist: self.settings.adblock_whitelist.clone(),
                });
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateCookieBlocking { enabled } => {
                self.settings.cookie_blocking_enabled = enabled;
                let _ = self.storage.save_settings(&self.settings);
                res.async_tasks.push(AsyncTask::RebuildAdblockFlags {
                    enabled: self.settings.adblock_enabled,
                    cookie_blocking: self.settings.cookie_blocking_enabled,
                    preset: self.settings.cookie_preset,
                    whitelist: self.settings.adblock_whitelist.clone(),
                });
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateCookiePreset { preset } => {
                self.settings.cookie_preset = preset;
                let _ = self.storage.save_settings(&self.settings);
                res.async_tasks.push(AsyncTask::RebuildAdblockFlags {
                    enabled: self.settings.adblock_enabled,
                    cookie_blocking: self.settings.cookie_blocking_enabled,
                    preset: self.settings.cookie_preset,
                    whitelist: self.settings.adblock_whitelist.clone(),
                });
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateDarkSites { enabled } => {
                self.settings.dark_sites_enabled = enabled;
                let _ = self.storage.save_settings(&self.settings);
                res.webview_actions.push(WebViewAction::SetDarkMode(enabled));
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateDpiMode { mode } => {
                if mode == DpiMode::SonicDpi && !Self::sonic_feature_enabled() {
                    res.events.push(ServerEvent::Notice {
                        level: "warn".to_string(),
                        message: "Сборка выполнена без feature dpi-sonic. Доступен режим Omoikane."
                            .to_string(),
                    });
                    return res;
                }
                let previous_mode = self.settings.dpi_mode;
                self.settings.dpi_mode = mode;
                let _ = self.storage.save_settings(&self.settings);
                self.persist_session();
                if mode == DpiMode::SonicDpi || previous_mode != mode {
                    res.restart_app = true;
                } else {
                    res.async_tasks
                        .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                }
                res.events.push(self.sync_event());
                let msg = match mode {
                    DpiMode::Off => "Omoikane выключен. Перезапуск браузера с восстановлением вкладок.",
                    DpiMode::Omoikane => "Omoikane включен. Перезапуск браузера для привязки WebView2 (вкладки сохранены).",
                    DpiMode::SonicDpi => "Запуск SonicDPI (требует UAC и WinDivert, влияет на трафик системы).",
                };
                res.events.push(ServerEvent::Notice {
                    level: "info".to_string(),
                    message: msg.to_string(),
                });
            }
            ClientCommand::UpdateDpiTls { mode } => {
                self.settings.dpi_tls_mode = mode;
                let _ = self.storage.save_settings(&self.settings);
                if self.settings.dpi_mode == DpiMode::Omoikane {
                    res.async_tasks
                        .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateDpiHttp { mode } => {
                self.settings.dpi_http_mode = mode;
                let _ = self.storage.save_settings(&self.settings);
                if self.settings.dpi_mode == DpiMode::Omoikane {
                    res.async_tasks
                        .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateDpiDns { mode } => {
                self.settings.dpi_dns_mode = mode;
                let _ = self.storage.save_settings(&self.settings);
                if self.settings.dpi_mode == DpiMode::Omoikane {
                    res.async_tasks
                        .push(AsyncTask::ApplyDpi(DpiConfig::from(&self.settings)));
                }
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateAiConfig {
                base_url,
                model_id,
                send_snippets,
            } => {
                self.settings.ai_base_url = base_url.trim().to_string();
                self.settings.ai_model_id = model_id.trim().to_string();
                self.settings.ai_send_snippets = send_snippets;
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
                res.events.push(ServerEvent::Notice {
                    level: "info".to_string(),
                    message: "Настройки ИИ сохранены локально. API-ключ хранится только в Windows Credential Manager.".to_string(),
                });
            }
            ClientCommand::SaveAiApiKey { api_key } => {
                let message = match save_api_key(&api_key) {
                    Ok(()) => "API-ключ сохранен в Windows Credential Manager.".to_string(),
                    Err(err) => err,
                };
                res.events.push(self.sync_event());
                res.events.push(ServerEvent::Notice {
                    level: "info".to_string(),
                    message,
                });
            }
            ClientCommand::DeleteAiApiKey => {
                let message = match delete_api_key() {
                    Ok(()) => "API-ключ удален из Windows Credential Manager.".to_string(),
                    Err(err) => err,
                };
                res.events.push(self.sync_event());
                res.events.push(ServerEvent::Notice {
                    level: "info".to_string(),
                    message,
                });
            }
            ClientCommand::UpdateSleepPolicy {
                idle_minutes,
                low_ram_minutes,
            } => {
                self.settings.sleep_idle_minutes = idle_minutes;
                self.settings.sleep_low_ram_minutes = low_ram_minutes;
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateAutoOpenFallback { enabled } => {
                self.settings.auto_open_fallback = enabled;
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::UpdateVerticalTabs { enabled } => {
                self.settings.vertical_tabs = enabled;
                let _ = self.storage.save_settings(&self.settings);
                res.events.push(self.sync_event());
            }
            ClientCommand::ToggleSiteWhitelist { domain } => {
                let d = domain.trim().to_ascii_lowercase();
                if d.is_empty() {
                    res.events.push(ServerEvent::Notice {
                        level: "info".to_string(),
                        message: "Сначала откройте сайт, чтобы изменить его статус в белом списке."
                            .to_string(),
                    });
                    return res;
                }
                if let Some(pos) = self.settings.adblock_whitelist.iter().position(|x| x == &d) {
                    self.settings.adblock_whitelist.remove(pos);
                } else {
                    self.settings.adblock_whitelist.push(d);
                }
                let _ = self.storage.save_settings(&self.settings);
                res.async_tasks.push(AsyncTask::RebuildAdblockFlags {
                    enabled: self.settings.adblock_enabled,
                    cookie_blocking: self.settings.cookie_blocking_enabled,
                    preset: self.settings.cookie_preset,
                    whitelist: self.settings.adblock_whitelist.clone(),
                });
                res.events.push(self.sync_event());
            }
            ClientCommand::RefreshFilters => {
                res.events.push(ServerEvent::Notice {
                    level: "info".to_string(),
                    message: "Обновление списков фильтров запущено.".to_string(),
                });
                res.async_tasks.push(AsyncTask::RefreshFilters {
                    enabled: self.settings.adblock_enabled,
                    cookie_blocking: self.settings.cookie_blocking_enabled,
                    preset: self.settings.cookie_preset,
                    whitelist: self.settings.adblock_whitelist.clone(),
                });
            }
            ClientCommand::SummarizeActivePage => {
                if let Some(id) = self.tabs.active_id() {
                    res.webview_actions.push(WebViewAction::ExtractText(id));
                } else {
                    res.events.push(ServerEvent::AiError {
                        message: "Нет открытой страницы для краткого пересказа.".to_string(),
                    });
                }
            }
            ClientCommand::AskAiFollowup { prompt } => {
                self.view_mode = ViewMode::Split;
                self.settings.ai_panel_open = true;
                let req_id = self.alloc_ai_request_id();
                let (system_prompt, user_prompt) = build_search_ai_prompts(
                    &prompt,
                    &self.last_search_results,
                    self.settings.ai_send_snippets,
                );
                res.events.push(ServerEvent::AiStarted { request_id: req_id });
                res.async_tasks.push(AsyncTask::Ai(AiRequest {
                    request_id: req_id,
                    base_url: self.settings.ai_base_url.clone(),
                    model_id: self.settings.ai_model_id.clone(),
                    system_prompt,
                    user_prompt,
                }));
            }
            ClientCommand::OpenExternalFallback { target, query } => {
                if let Some(ext) = ExternalTarget::from_str(&target) {
                    let message = match open_external_search(ext, &query) {
                        Ok(m) | Err(m) => m,
                    };
                    res.events.push(ServerEvent::Notice {
                        level: "info".to_string(),
                        message,
                    });
                }
            }
        }

        res
    }
}
