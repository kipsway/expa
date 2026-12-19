use crate::adblock::{self, AdblockService};
use crate::app::AppEvent;
use crate::tabs::TabId;
use std::collections::HashMap;
use std::path::PathBuf;
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use wry::{
    dpi::{LogicalPosition, LogicalSize},
    NewWindowFeatures, NewWindowResponse, PageLoadEvent, Rect, WebView, WebViewBuilder,
};

/// Высота верхней панели (46 px), компактной строки вкладок (30 px) и ширина боковой панели (200 px).
pub const TOPBAR_HEIGHT_PX: f64 = 46.0;
pub const TABBAR_HEIGHT_PX: f64 = 30.0;
pub const VERTICAL_TABBAR_WIDTH_PX: f64 = 200.0;
pub const FIND_BAR_HEIGHT_PX: f64 = 38.0;

/// Скрипт инициализации для дочерних WebView: пересылает горячие клавиши
/// (`Ctrl+T`, `Ctrl+W`, `Ctrl+L`, `Ctrl+Tab`, `Ctrl+F`, `F5`) в главное окно Rust.
const HOTKEY_BRIDGE_SCRIPT: &str = r#"
(function() {
  if (window.__rb_hotkey_bound) return;
  window.__rb_hotkey_bound = true;
  document.addEventListener('keydown', function(e) {
    var key = e.key;
    var action = null;
    if (e.ctrlKey && !e.altKey && !e.metaKey) {
      var low = key.toLowerCase();
      if (low === 't') action = 'new_tab';
      else if (low === 'w') action = 'close_tab';
      else if (low === 'l') action = 'focus_address';
      else if (low === 'f') action = 'find_in_page';
      else if (key === 'Tab') action = 'next_tab';
    } else if (key === 'F5') {
      action = 'reload';
    }
    if (action && window.ipc && window.ipc.postMessage) {
      e.preventDefault();
      window.ipc.postMessage(JSON.stringify({ __rb_hotkey: action }));
    }
  }, true);
})();
"#;

/// Хранилище живых дочерних `wry::WebView` для неспящих вкладок.
pub struct TabWebViewHost {
    views: HashMap<TabId, WebView>,
}

impl TabWebViewHost {
    pub fn new() -> Self {
        Self {
            views: HashMap::new(),
        }
    }

    pub fn has_view(&self, id: TabId) -> bool {
        self.views.contains_key(&id)
    }

    /// Создает дочерний WebView для вкладки (если его еще нет) и привязывает обработчики.
    pub fn ensure_created(
        &mut self,
        id: TabId,
        url: &str,
        window: &Window,
        proxy: &EventLoopProxy<AppEvent>,
        bounds: Rect,
        adblock: &AdblockService,
    ) -> Result<(), wry::Error> {
        if self.views.contains_key(&id) {
            return Ok(());
        }

        let proxy_load = proxy.clone();
        let proxy_title = proxy.clone();
        let proxy_new_win = proxy.clone();
        let proxy_dl_start = proxy.clone();
        let proxy_dl_done = proxy.clone();
        let proxy_ipc = proxy.clone();

        let webview = WebViewBuilder::new()
            .with_bounds(bounds)
            .with_url(url)
            .with_initialization_script(HOTKEY_BRIDGE_SCRIPT)
            .with_initialization_script(adblock::COSMETIC_JS)
            .with_ipc_handler(move |request| {
                let body = request.body();
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(body) {
                    if let Some(action) = val.get("__rb_hotkey").and_then(|v| v.as_str()) {
                        let _ = proxy_ipc.send_event(AppEvent::Hotkey(action.to_string()));
                    } else if let Some(text) = val.get("__rb_page_text").and_then(|v| v.as_str()) {
                        let url = val
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let _ = proxy_ipc.send_event(AppEvent::PageTextExtracted {
                            url,
                            text: text.to_string(),
                        });
                    } else if let Some(obj) = val.get("__rb_cosmetic_classes") {
                        let url = obj
                            .get("url")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let classes = obj
                            .get("classes")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let ids = obj
                            .get("ids")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let _ = proxy_ipc.send_event(AppEvent::CosmeticClasses {
                            tab_id: id,
                            url,
                            classes,
                            ids,
                        });
                    }
                }
            })
            .with_on_page_load_handler(move |event, page_url| match event {
                PageLoadEvent::Started => {
                    let _ = proxy_load.send_event(AppEvent::TabLoadStarted {
                        tab_id: id,
                        url: page_url,
                    });
                }
                PageLoadEvent::Finished => {
                    let _ = proxy_load.send_event(AppEvent::TabLoadFinished {
                        tab_id: id,
                        url: page_url,
                    });
                }
            })
            .with_document_title_changed_handler(move |title| {
                let _ = proxy_title.send_event(AppEvent::TabTitleChanged { tab_id: id, title });
            })
            .with_new_window_req_handler(move |target_url, features| {
                if is_oauth_popup(&target_url, &features) {
                    NewWindowResponse::Allow
                } else {
                    let _ = proxy_new_win.send_event(AppEvent::OpenUrlNewTab {
                        url: target_url,
                        activate: true,
                    });
                    NewWindowResponse::Deny
                }
            })
            .with_download_started_handler(move |dl_url, path| {
                if path.as_os_str().is_empty() {
                    *path = default_download_path(&dl_url);
                }
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file")
                    .to_string();
                let target_path = path.to_string_lossy().to_string();
                let _ = proxy_dl_start.send_event(AppEvent::DownloadStarted {
                    file_name,
                    target_path,
                });
                true
            })
            .with_download_completed_handler(move |_dl_url, path, success| {
                let target_path = path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let _ = proxy_dl_done.send_event(AppEvent::DownloadCompleted {
                    target_path,
                    success,
                });
            })
            .build_as_child(window)?;

        adblock::windows::attach_webview2_hooks(&webview, adblock.clone());
        self.views.insert(id, webview);
        Ok(())
    }

    /// Уничтожает дочерний WebView (при закрытии или засыпании вкладки для экономии ОЗУ).
    pub fn destroy(&mut self, id: TabId) {
        self.views.remove(&id);
    }

    /// Уничтожает все дочерние WebView (например, перед сменой прокси Omoikane).
    pub fn destroy_all(&mut self) {
        self.views.clear();
    }

    /// Показывает только активную вкладку, если открыт экран Web и нет перекрывающих панелей.
    pub fn sync_visibility_and_bounds(
        &self,
        active_id: Option<TabId>,
        show_web: bool,
        bounds: Rect,
    ) {
        for (id, view) in &self.views {
            let visible = show_web && active_id == Some(*id);
            let _ = view.set_visible(visible);
            if visible {
                let _ = view.set_bounds(bounds);
            }
        }
    }

    pub fn load_url(&self, id: TabId, url: &str) {
        if let Some(view) = self.views.get(&id) {
            let _ = view.load_url(url);
        }
    }

    pub fn reload(&self, id: TabId) {
        if let Some(view) = self.views.get(&id) {
            let _ = view.reload();
        }
    }

    pub fn go_back(&self, id: TabId) {
        if let Some(view) = self.views.get(&id) {
            let _ = view.evaluate_script("history.back();");
        }
    }

    pub fn go_forward(&self, id: TabId) {
        if let Some(view) = self.views.get(&id) {
            let _ = view.evaluate_script("history.forward();");
        }
    }

    pub fn print(&self, id: TabId) {
        if let Some(view) = self.views.get(&id) {
            let _ = view.print();
        }
    }

    pub fn set_muted(&self, id: TabId, muted: bool) {
        if let Some(view) = self.views.get(&id) {
            let flag = if muted { "true" } else { "false" };
            let script = format!(
                "document.querySelectorAll('video, audio').forEach(function(el) {{ el.muted = {flag}; }});"
            );
            let _ = view.evaluate_script(&script);
        }
    }

    pub fn find_in_page(&self, id: TabId, query: &str, forward: bool) {
        if let Some(view) = self.views.get(&id) {
            if let Ok(js_q) = serde_json::to_string(query) {
                let backwards = if forward { "false" } else { "true" };
                let script = format!("window.find({js_q}, false, {backwards}, true, false, true, false);");
                let _ = view.evaluate_script(&script);
            }
        }
    }

    pub fn extract_visible_text(&self, id: TabId) {
        if let Some(view) = self.views.get(&id) {
            let script = r#"
(function() {
  var text = (document.body && document.body.innerText) ? document.body.innerText.slice(0, 12000) : "";
  if (window.ipc && window.ipc.postMessage) {
    window.ipc.postMessage(JSON.stringify({ __rb_page_text: text, url: location.href }));
  }
})();
"#;
            let _ = view.evaluate_script(script);
        }
    }

    pub fn apply_cosmetic_css(&self, id: TabId, css: &str, scriptlet: &str) {
        if let Some(view) = self.views.get(&id) {
            if !css.is_empty() {
                if let Ok(js_css) = serde_json::to_string(css) {
                    let call = format!(
                        "if (window.__rb_apply_cosmetic) {{ window.__rb_apply_cosmetic({js_css}); }}"
                    );
                    let _ = view.evaluate_script(&call);
                }
            }
            if !scriptlet.is_empty() {
                let _ = view.evaluate_script(scriptlet);
            }
        }
    }

    pub fn set_dark_mode_all(&self, enabled: bool) {
        let flag = if enabled { "true" } else { "false" };
        let script = format!(
            "if (window.__rb_set_dark_mode) {{ window.__rb_set_dark_mode({flag}); }}"
        );
        for view in self.views.values() {
            let _ = view.evaluate_script(&script);
        }
    }
}

/// Вычисляет область под дочерний `WebView2` ниже верхней панели и полосы вкладок.
pub fn compute_content_bounds(window: &Window, show_find_bar: bool, vertical_tabs: bool) -> Rect {
    let scale = window.scale_factor();
    let logical = window.inner_size().to_logical::<f64>(scale);
    let left_offset = if vertical_tabs {
        VERTICAL_TABBAR_WIDTH_PX
    } else {
        0.0
    };
    let top_offset = TOPBAR_HEIGHT_PX
        + if vertical_tabs { 0.0 } else { TABBAR_HEIGHT_PX }
        + if show_find_bar {
            FIND_BAR_HEIGHT_PX
        } else {
            0.0
        };
    let width = (logical.width - left_offset).max(1.0);
    let height = (logical.height - top_offset).max(1.0);

    Rect {
        position: LogicalPosition::new(left_offset, top_offset).into(),
        size: LogicalSize::new(width, height).into(),
    }
}

/// Не ломаем OAuth-попапы: если сайт явно запросил размер окна или URL ведет на вход.
fn is_oauth_popup(url: &str, features: &NewWindowFeatures) -> bool {
    if features.size.is_some() {
        return true;
    }
    let low = url.to_ascii_lowercase();
    let markers = [
        "/oauth",
        "/authorize",
        "accounts.google.com",
        "login.microsoftonline.com",
        "oauth.yandex.ru",
        "passport.yandex.ru",
        "id.vk.com",
        "github.com/login/oauth",
    ];
    markers.iter().any(|m| low.contains(m))
}

fn default_download_path(url: &str) -> PathBuf {
    let file_part = url
        .split('?')
        .next()
        .unwrap_or("download")
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("download");

    #[cfg(target_os = "windows")]
    if let Some(home) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(home).join("Downloads").join(file_part);
    }

    #[cfg(not(target_os = "windows"))]
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join("Downloads").join(file_part);
    }

    PathBuf::from(file_part)
}
