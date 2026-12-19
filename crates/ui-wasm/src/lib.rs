mod spring;

use serde::Deserialize;
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    Document, Element, HtmlElement, HtmlInputElement, HtmlSelectElement, KeyboardEvent,
    PointerEvent, ScrollBehavior, ScrollIntoViewOptions, SubmitEvent, Window,
};

#[derive(Debug, Default)]
struct UiState {
    query: String,
    active_url: String,
    active_tab_id: Option<u64>,
    split_ratio: f64,
    ai_panel_open: bool,
    shield_open: bool,
    settings_open: bool,
    find_bar_open: bool,
    resizing: bool,
    ai_text: String,
}

#[derive(Debug, Deserialize)]
struct SearchResultDto {
    index: usize,
    title: String,
    url: String,
    domain: String,
    snippet: String,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SearchOutcomeDto {
    Results {
        items: Vec<SearchResultDto>,
        #[allow(dead_code)]
        source: String,
    },
    Blocked {
        #[allow(dead_code)]
        status: u16,
        reason: String,
    },
    TabRedirect {
        url: String,
        label: String,
    },
}

#[derive(Debug, Deserialize)]
struct TabDto {
    id: u64,
    title: String,
    url: String,
    active: bool,
    sleeping: bool,
    muted: bool,
}

#[derive(Debug, Deserialize)]
struct BookmarkDto {
    title: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct HistoryDto {
    title: String,
    url: String,
}

#[derive(Debug, Deserialize)]
struct DownloadDto {
    file_name: String,
    target_path: String,
    status: String,
}

#[derive(Debug, Deserialize)]
struct SettingsDto {
    adblock_enabled: bool,
    cookie_blocking_enabled: bool,
    cookie_preset: String,
    dark_sites_enabled: bool,
    dpi_mode: String,
    dpi_tls_mode: String,
    dpi_http_mode: String,
    dpi_dns_mode: String,
    dpi_whitelist: Vec<String>,
    sleep_whitelist: Vec<String>,
    ai_base_url: String,
    ai_model_id: String,
    ai_send_snippets: bool,
    auto_open_fallback: bool,
    vertical_tabs: bool,
    sleep_idle_minutes: u32,
    sleep_low_ram_minutes: u32,
    split_ratio: f64,
    ai_panel_open: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerEventDto {
    StateSync {
        view_mode: String,
        query: String,
        search_tab: String,
        active_url: String,
        tabs: Vec<TabDto>,
        bookmarks: Vec<BookmarkDto>,
        history: Vec<HistoryDto>,
        downloads: Vec<DownloadDto>,
        settings: SettingsDto,
        ai_key_present: bool,
        sonic_feature_enabled: bool,
        page_loading: bool,
        find_bar_open: bool,
    },
    FocusAddress,
    SearchStarted {
        query: String,
        tab: String,
    },
    SearchResults {
        query: String,
        tab: String,
        outcome: SearchOutcomeDto,
    },
    AiStarted {
        #[allow(dead_code)]
        request_id: u64,
    },
    AiChunk {
        #[allow(dead_code)]
        request_id: u64,
        delta: String,
    },
    AiDone {
        #[allow(dead_code)]
        request_id: u64,
    },
    Notice {
        #[allow(dead_code)]
        level: String,
        message: String,
    },
    AiError {
        message: String,
    },
}

fn post_ipc(window: &Window, payload: serde_json::Value) {
    let Ok(ipc) = js_sys::Reflect::get(window, &JsValue::from_str("ipc")) else {
        return;
    };
    if ipc.is_undefined() || ipc.is_null() {
        return;
    }
    let Ok(func) = js_sys::Reflect::get(&ipc, &JsValue::from_str("postMessage")) else {
        return;
    };
    if let Some(post_fn) = func.dyn_ref::<js_sys::Function>() {
        if let Ok(json_str) = serde_json::to_string(&payload) {
            let _ = post_fn.call1(&ipc, &JsValue::from_str(&json_str));
        }
    }
}

fn by_id<T: JsCast>(doc: &Document, id: &str) -> Option<T> {
    doc.get_element_by_id(id)?.dyn_into::<T>().ok()
}

fn set_hidden(doc: &Document, id: &str, hidden: bool) {
    if let Some(el) = doc.get_element_by_id(id) {
        let _ = if hidden {
            el.set_attribute("hidden", "")
        } else {
            el.remove_attribute("hidden")
        };
    }
}

fn show_notice(doc: &Document, text: &str) {
    if let Some(bar) = doc.get_element_by_id("notice-bar") {
        bar.set_text_content(Some(text));
        let _ = bar.remove_attribute("hidden");
    }
}

fn render_tabs(doc: &Document, window: &Window, tabs: &[TabDto]) {
    let Some(container) = doc.get_element_by_id("tab-list") else {
        return;
    };
    container.set_inner_html("");

    for tab in tabs {
        let Ok(item) = doc.create_element("div") else {
            continue;
        };
        let mut cls = "tab-item".to_string();
        if tab.active {
            cls.push_str(" is-active");
        }
        if tab.sleeping {
            cls.push_str(" is-sleeping");
        }
        item.set_class_name(&cls);
        let _ = item.set_attribute("title", &tab.url);

        if tab.sleeping {
            if let Ok(dot) = doc.create_element("span") {
                dot.set_class_name("tab-sleep-dot");
                let _ = item.append_child(&dot);
            }
        }

        if let Ok(title_el) = doc.create_element("span") {
            title_el.set_class_name("tab-title");
            let label = if tab.muted {
                format!("[без звука] {}", tab.title)
            } else {
                tab.title.clone()
            };
            title_el.set_text_content(Some(&label));
            let _ = item.append_child(&title_el);
        }

        let tab_id = tab.id;
        let win_switch = window.clone();
        let switch_cb = Closure::<dyn FnMut()>::new(move || {
            post_ipc(&win_switch, json!({ "type": "switch_tab", "id": tab_id }));
        });
        let _ = item.add_event_listener_with_callback("click", switch_cb.as_ref().unchecked_ref());
        switch_cb.forget();

        if let Ok(close_btn) = doc.create_element("button") {
            close_btn.set_class_name("tab-close-btn");
            let _ = close_btn.set_attribute("type", "button");
            let _ = close_btn.set_attribute("aria-label", "Закрыть вкладку");
            close_btn.set_text_content(Some("x"));

            let win_close = window.clone();
            let close_cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
                ev.stop_propagation();
                post_ipc(&win_close, json!({ "type": "close_tab", "id": tab_id }));
            });
            let _ =
                close_btn.add_event_listener_with_callback("click", close_cb.as_ref().unchecked_ref());
            close_cb.forget();
            let _ = item.append_child(&close_btn);
        }

        let _ = container.append_child(&item);
    }
}

fn render_bookmarks(doc: &Document, window: &Window, items: &[BookmarkDto]) {
    let Some(container) = doc.get_element_by_id("bookmarks-list") else {
        return;
    };
    container.set_inner_html("");
    if items.is_empty() {
        let _ = container.set_text_content(Some("Нет закладок"));
        return;
    }
    for b in items {
        let Ok(row) = doc.create_element("div") else {
            continue;
        };
        row.set_class_name("mini-row");
        if let Ok(open_btn) = doc.create_element("button") {
            open_btn.set_class_name("mini-row-text");
            let _ = open_btn.set_attribute("type", "button");
            open_btn.set_text_content(Some(&b.title));
            let url = b.url.clone();
            let win_c = window.clone();
            let cb = Closure::<dyn FnMut()>::new(move || {
                post_ipc(&win_c, json!({ "type": "submit_input", "text": url }));
            });
            let _ = open_btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = row.append_child(&open_btn);
        }
        if let Ok(del_btn) = doc.create_element("button") {
            del_btn.set_class_name("tab-close-btn");
            let _ = del_btn.set_attribute("type", "button");
            del_btn.set_text_content(Some("x"));
            let url = b.url.clone();
            let win_c = window.clone();
            let cb = Closure::<dyn FnMut()>::new(move || {
                post_ipc(&win_c, json!({ "type": "remove_bookmark", "url": url }));
            });
            let _ = del_btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = row.append_child(&del_btn);
        }
        let _ = container.append_child(&row);
    }
}

fn render_history(doc: &Document, window: &Window, items: &[HistoryDto]) {
    let Some(container) = doc.get_element_by_id("history-list") else {
        return;
    };
    container.set_inner_html("");
    if items.is_empty() {
        container.set_text_content(Some("История пуста"));
        return;
    }
    for h in items {
        let Ok(row) = doc.create_element("div") else {
            continue;
        };
        row.set_class_name("mini-row");
        if let Ok(open_btn) = doc.create_element("button") {
            open_btn.set_class_name("mini-row-text");
            let _ = open_btn.set_attribute("type", "button");
            open_btn.set_text_content(Some(&h.title));
            let _ = open_btn.set_attribute("title", &h.url);
            let url = h.url.clone();
            let win_c = window.clone();
            let cb = Closure::<dyn FnMut()>::new(move || {
                post_ipc(&win_c, json!({ "type": "submit_input", "text": url }));
            });
            let _ = open_btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = row.append_child(&open_btn);
        }
        let _ = container.append_child(&row);
    }
}

fn render_downloads(doc: &Document, items: &[DownloadDto]) {
    let Some(container) = doc.get_element_by_id("downloads-list") else {
        return;
    };
    container.set_inner_html("");
    if items.is_empty() {
        container.set_text_content(Some("Загрузок нет"));
        return;
    }
    for d in items {
        let Ok(row) = doc.create_element("div") else {
            continue;
        };
        row.set_class_name("mini-row");
        let _ = row.set_attribute("title", &d.target_path);
        if let Ok(name_el) = doc.create_element("span") {
            name_el.set_class_name("tab-title");
            name_el.set_text_content(Some(&d.file_name));
            let _ = row.append_child(&name_el);
        }
        if let Ok(status_el) = doc.create_element("span") {
            status_el.set_text_content(Some(&d.status));
            let _ = row.append_child(&status_el);
        }
        let _ = container.append_child(&row);
    }
}

fn render_domain_whitelist(
    doc: &Document,
    window: &Window,
    container_id: &str,
    remove_cmd: &'static str,
    domains: &[String],
) {
    let Some(container) = doc.get_element_by_id(container_id) else {
        return;
    };
    container.set_inner_html("");
    for d in domains {
        let Ok(row) = doc.create_element("div") else {
            continue;
        };
        row.set_class_name("mini-row");
        if let Ok(label) = doc.create_element("span") {
            label.set_class_name("tab-title");
            label.set_text_content(Some(d));
            let _ = row.append_child(&label);
        }
        if let Ok(del_btn) = doc.create_element("button") {
            del_btn.set_class_name("tab-close-btn");
            let _ = del_btn.set_attribute("type", "button");
            del_btn.set_text_content(Some("x"));
            let domain = d.clone();
            let win_c = window.clone();
            let cb = Closure::<dyn FnMut()>::new(move || {
                post_ipc(&win_c, json!({ "type": remove_cmd, "domain": domain }));
            });
            let _ = del_btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = row.append_child(&del_btn);
        }
        let _ = container.append_child(&row);
    }
}

fn highlight_citation(doc: &Document, index: usize) {
    if let Ok(cards) = doc.query_selector_all(".result-card") {
        for i in 0..cards.length() {
            if let Some(node) = cards.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let _ = el.class_list().remove_1("is-cited");
                }
            }
        }
    }
    if let Some(card) = doc.get_element_by_id(&format!("search-card-{index}")) {
        let _ = card.class_list().add_1("is-cited");
        let opts = ScrollIntoViewOptions::new();
        opts.set_behavior(ScrollBehavior::Smooth);
        card.scroll_into_view_with_scroll_into_view_options(&opts);
    }
}

fn render_ai_text_with_citations(doc: &Document, text: &str) {
    let Some(out) = doc.get_element_by_id("ai-output") else {
        return;
    };
    out.set_inner_html("");

    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let before = &rest[..open];
        if !before.is_empty() {
            let _ = out.append_child(&doc.create_text_node(before));
        }
        let after_open = &rest[open + 1..];
        if let Some(close) = after_open.find(']') {
            let inside = &after_open[..close];
            if !inside.is_empty() && inside.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(idx) = inside.parse::<usize>() {
                    if let Ok(btn) = doc.create_element("button") {
                        btn.set_class_name("cite-btn");
                        let _ = btn.set_attribute("type", "button");
                        btn.set_text_content(Some(&format!("[{idx}]")));
                        let doc_c = doc.clone();
                        let cb = Closure::<dyn FnMut()>::new(move || {
                            highlight_citation(&doc_c, idx);
                        });
                        let _ = btn
                            .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                        cb.forget();
                        let _ = out.append_child(&btn);
                        rest = &after_open[close + 1..];
                        continue;
                    }
                }
            }
        }
        let _ = out.append_child(&doc.create_text_node("["));
        rest = after_open;
    }
    if !rest.is_empty() {
        let _ = out.append_child(&doc.create_text_node(rest));
    }
}

fn render_search_outcome(doc: &Document, window: &Window, query: &str, outcome: &SearchOutcomeDto) {
    set_hidden(doc, "search-skeleton", true);
    let Some(list) = doc.get_element_by_id("search-results-list") else {
        return;
    };
    list.set_inner_html("");

    match outcome {
        SearchOutcomeDto::Results { items, .. } => {
            set_hidden(doc, "search-empty-card", !items.is_empty());
            if items.is_empty() {
                if let Some(lbl) = doc.get_element_by_id("search-query-label") {
                    lbl.set_text_content(Some(query));
                }
                if let Some(reason) = doc.get_element_by_id("search-fallback-reason") {
                    reason.set_text_content(Some("DuckDuckGo вернул пустую выдачу."));
                }
                return;
            }
            for item in items {
                let Ok(card) = doc.create_element("article") else {
                    continue;
                };
                card.set_class_name("result-card");
                let _ = card.set_attribute("id", &format!("search-card-{}", item.index));

                if let Ok(meta) = doc.create_element("div") {
                    meta.set_class_name("result-meta");
                    if let Ok(badge) = doc.create_element("span") {
                        badge.set_class_name("result-index");
                        badge.set_text_content(Some(&format!("[{}]", item.index)));
                        let _ = meta.append_child(&badge);
                    }
                    if let Ok(dom) = doc.create_element("span") {
                        dom.set_text_content(Some(&item.domain));
                        let _ = meta.append_child(&dom);
                    }
                    let _ = card.append_child(&meta);
                }

                if let Ok(title_btn) = doc.create_element("button") {
                    title_btn.set_class_name("result-title-btn");
                    let _ = title_btn.set_attribute("type", "button");
                    title_btn.set_text_content(Some(&item.title));
                    let url = item.url.clone();
                    let win_c = window.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        post_ipc(&win_c, json!({ "type": "submit_input", "text": url }));
                    });
                    let _ = title_btn
                        .add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                    let _ = card.append_child(&title_btn);
                }

                if !item.snippet.is_empty() {
                    if let Ok(sn) = doc.create_element("p") {
                        sn.set_class_name("result-snippet");
                        sn.set_text_content(Some(&item.snippet));
                        let _ = card.append_child(&sn);
                    }
                }

                let _ = list.append_child(&card);
            }
        }
        SearchOutcomeDto::Blocked { reason, .. } => {
            set_hidden(doc, "search-empty-card", false);
            if let Some(lbl) = doc.get_element_by_id("search-query-label") {
                lbl.set_text_content(Some(query));
            }
            if let Some(r_el) = doc.get_element_by_id("search-fallback-reason") {
                r_el.set_text_content(Some(reason));
            }
        }
        SearchOutcomeDto::TabRedirect { url, label } => {
            set_hidden(doc, "search-empty-card", true);
            if let Ok(card) = doc.create_element("div") {
                card.set_class_name("fallback-card");
                if let Ok(p) = doc.create_element("p") {
                    p.set_class_name("card-muted");
                    p.set_text_content(Some(
                        "Эта категория открывается прямо в браузере с включенной защитой от рекламы.",
                    ));
                    let _ = card.append_child(&p);
                }
                if let Ok(btn) = doc.create_element("button") {
                    btn.set_class_name("flat-btn");
                    let _ = btn.set_attribute("type", "button");
                    btn.set_text_content(Some(label));
                    let target_url = url.clone();
                    let win_c = window.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        post_ipc(&win_c, json!({ "type": "submit_input", "text": target_url }));
                    });
                    let _ =
                        btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                    let _ = card.append_child(&btn);
                }
                let _ = list.append_child(&card);
            }
        }
    }
}

fn apply_server_event(doc: &Document, window: &Window, state: &Rc<RefCell<UiState>>, raw_json: &str) {
    let Ok(evt) = serde_json::from_str::<ServerEventDto>(raw_json) else {
        return;
    };

    match evt {
        ServerEventDto::StateSync {
            view_mode,
            query,
            search_tab,
            active_url,
            tabs,
            bookmarks,
            history,
            downloads,
            settings,
            ai_key_present,
            sonic_feature_enabled,
            page_loading,
            find_bar_open,
        } => {
            {
                let mut st = state.borrow_mut();
                st.query = query.clone();
                st.active_url = active_url.clone();
                st.active_tab_id = tabs.iter().find(|t| t.active).map(|t| t.id);
                st.split_ratio = settings.split_ratio.clamp(0.2, 0.8);
                st.ai_panel_open = settings.ai_panel_open;
                st.find_bar_open = find_bar_open;
            }

            if let Some(body) = doc.body() {
                let _ = body.set_attribute("data-view", &view_mode);
                let _ = body.set_attribute(
                    "data-ai-open",
                    if settings.ai_panel_open { "true" } else { "false" },
                );
                let _ = body.set_attribute(
                    "data-find-open",
                    if find_bar_open { "true" } else { "false" },
                );
                let _ = body.set_attribute(
                    "data-vertical-tabs",
                    if settings.vertical_tabs { "true" } else { "false" },
                );
                let _ = body.style().set_property(
                    "--split-ratio",
                    &format!("{:.4}", settings.split_ratio.clamp(0.2, 0.8)),
                );
            }

            set_hidden(doc, "find-bar", !find_bar_open);
            render_tabs(doc, window, &tabs);
            render_bookmarks(doc, window, &bookmarks);
            render_start_tiles(doc, window, &bookmarks);
            render_history(doc, window, &history);
            render_downloads(doc, &downloads);
            render_domain_whitelist(
                doc,
                window,
                "sleep-whitelist",
                "remove_sleep_exception",
                &settings.sleep_whitelist,
            );
            render_domain_whitelist(
                doc,
                window,
                "dpi-whitelist",
                "remove_dpi_exception",
                &settings.dpi_whitelist,
            );

            let top_val = if view_mode == "web" { &active_url } else { &query };
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "top-input") {
                inp.set_value(top_val);
            }
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "mobile-input") {
                inp.set_value(top_val);
            }

            if let Some(lbl) = doc.get_element_by_id("web-url-label") {
                lbl.set_text_content(Some(&active_url));
            }
            set_hidden(doc, "web-skeleton", !page_loading);

            let active_flag = if settings.adblock_enabled { "true" } else { "false" };
            for id in ["shield-dot", "start-shield-dot"] {
                if let Some(dot) = doc.get_element_by_id(id) {
                    let _ = dot.set_attribute("data-active", active_flag);
                }
            }

            if let Ok(tab_btns) = doc.query_selector_all(".tab-btn") {
                for i in 0..tab_btns.length() {
                    if let Some(node) = tab_btns.item(i) {
                        if let Ok(el) = node.dyn_into::<Element>() {
                            let is_active =
                                el.get_attribute("data-tab").as_deref() == Some(search_tab.as_str());
                            let list = el.class_list();
                            if is_active {
                                let _ = list.add_1("is-active");
                            } else {
                                let _ = list.remove_1("is-active");
                            }
                        }
                    }
                }
            }

            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-adblock") {
                chk.set_checked(settings.adblock_enabled);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-cookies") {
                chk.set_checked(settings.cookie_blocking_enabled);
            }
            if let Some(sel) = by_id::<HtmlSelectElement>(doc, "sel-cookie-preset") {
                sel.set_value(&settings.cookie_preset);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-dark-sites") {
                chk.set_checked(settings.dark_sites_enabled);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-dark-sites-settings") {
                chk.set_checked(settings.dark_sites_enabled);
            }
            if let Some(sel) = by_id::<HtmlSelectElement>(doc, "sel-dpi-mode") {
                sel.set_value(&settings.dpi_mode);
            }
            if let Some(opt) = doc.get_element_by_id("opt-sonic-dpi") {
                if sonic_feature_enabled {
                    let _ = opt.remove_attribute("disabled");
                } else {
                    let _ = opt.set_attribute("disabled", "");
                }
            }
            if let Some(sel) = by_id::<HtmlSelectElement>(doc, "sel-dpi-tls") {
                sel.set_value(&settings.dpi_tls_mode);
            }
            if let Some(sel) = by_id::<HtmlSelectElement>(doc, "sel-dpi-http") {
                sel.set_value(&settings.dpi_http_mode);
            }
            if let Some(sel) = by_id::<HtmlSelectElement>(doc, "sel-dpi-dns") {
                sel.set_value(&settings.dpi_dns_mode);
            }
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "inp-ai-base-url") {
                inp.set_value(&settings.ai_base_url);
            }
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "inp-ai-model-id") {
                inp.set_value(&settings.ai_model_id);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-ai-snippets") {
                chk.set_checked(settings.ai_send_snippets);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-auto-fallback") {
                chk.set_checked(settings.auto_open_fallback);
            }
            if let Some(chk) = by_id::<HtmlInputElement>(doc, "chk-vertical-tabs") {
                chk.set_checked(settings.vertical_tabs);
            }
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "inp-sleep-idle") {
                inp.set_value(&settings.sleep_idle_minutes.to_string());
            }
            if let Some(inp) = by_id::<HtmlInputElement>(doc, "inp-sleep-low-ram") {
                inp.set_value(&settings.sleep_low_ram_minutes.to_string());
            }
            if let Some(st_el) = doc.get_element_by_id("ai-key-status") {
                st_el.set_text_content(Some(if ai_key_present {
                    "Статус ключа: сохранен в Windows Credential Manager."
                } else {
                    "Статус ключа: не задан."
                }));
            }
        }
        ServerEventDto::FocusAddress => {
            let target_id = if doc
                .body()
                .and_then(|b| b.get_attribute("data-view"))
                .as_deref()
                == Some("start")
            {
                "start-input"
            } else {
                "top-input"
            };
            if let Some(inp) = by_id::<HtmlInputElement>(doc, target_id) {
                let _ = inp.focus();
                inp.select();
            }
        }
        ServerEventDto::SearchStarted { query, tab } => {
            set_hidden(doc, "search-skeleton", false);
            set_hidden(doc, "search-empty-card", true);
            if let Some(list) = doc.get_element_by_id("search-results-list") {
                list.set_inner_html("");
            }
            if let Some(lbl) = doc.get_element_by_id("search-query-label") {
                let tab_ru = match tab.as_str() {
                    "images" => "Картинки",
                    "videos" => "Видео",
                    "news" => "Новости",
                    _ => "Всё",
                };
                lbl.set_text_content(Some(&format!("{query} ({tab_ru})")));
            }
        }
        ServerEventDto::SearchResults { query, outcome, .. } => {
            render_search_outcome(doc, window, &query, &outcome);
        }
        ServerEventDto::AiStarted { .. } => {
            state.borrow_mut().ai_text.clear();
            set_hidden(doc, "ai-skeleton", false);
            set_hidden(doc, "ai-error-card", true);
            if let Some(out) = doc.get_element_by_id("ai-output") {
                out.set_inner_html("");
            }
        }
        ServerEventDto::AiChunk { delta, .. } => {
            set_hidden(doc, "ai-skeleton", true);
            let full = {
                let mut st = state.borrow_mut();
                st.ai_text.push_str(&delta);
                st.ai_text.clone()
            };
            render_ai_text_with_citations(doc, &full);
        }
        ServerEventDto::AiDone { .. } => {
            set_hidden(doc, "ai-skeleton", true);
        }
        ServerEventDto::Notice { message, .. } => {
            show_notice(doc, &message);
        }
        ServerEventDto::AiError { message } => {
            set_hidden(doc, "ai-skeleton", true);
            set_hidden(doc, "ai-error-card", false);
            if let Some(el) = doc.get_element_by_id("ai-status-text") {
                el.set_text_content(Some(&message));
            }
        }
    }
}

fn on_click(doc: &Document, id: &str, mut handler: impl FnMut() + 'static) {
    if let Some(el) = doc.get_element_by_id(id) {
        let cb = Closure::<dyn FnMut()>::new(move || handler());
        let _ = el.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

fn on_change(doc: &Document, id: &str, mut handler: impl FnMut() + 'static) {
    if let Some(el) = doc.get_element_by_id(id) {
        let cb = Closure::<dyn FnMut()>::new(move || handler());
        let _ = el.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

fn bind_search_form(doc: &Document, window: &Window, form_id: &str, input_id: &str) {
    let Some(form) = doc.get_element_by_id(form_id) else {
        return;
    };
    let doc_c = doc.clone();
    let win_c = window.clone();
    let input_id_owned = input_id.to_string();

    let cb = Closure::<dyn FnMut(SubmitEvent)>::new(move |ev: SubmitEvent| {
        ev.prevent_default();
        if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, &input_id_owned) {
            let text = inp.value();
            post_ipc(&win_c, json!({ "type": "submit_input", "text": text }));
        }
    });
    let _ = form.add_event_listener_with_callback("submit", cb.as_ref().unchecked_ref());
    cb.forget();
}

fn update_clock(doc: &Document) {
    let now = js_sys::Date::new_0();
    let hh = now.get_hours();
    let mm = now.get_minutes();
    if let Some(el) = doc.get_element_by_id("clock") {
        el.set_text_content(Some(&format!("{hh:02}:{mm:02}")));
    }
    if let Some(el) = doc.get_element_by_id("date") {
        let days = [
            "воскресенье",
            "понедельник",
            "вторник",
            "среда",
            "четверг",
            "пятница",
            "суббота",
        ];
        let months = [
            "января",
            "февраля",
            "марта",
            "апреля",
            "мая",
            "июня",
            "июля",
            "августа",
            "сентября",
            "октября",
            "ноября",
            "декабря",
        ];
        let wd = days.get(now.get_day() as usize).copied().unwrap_or("");
        let m = months.get(now.get_month() as usize).copied().unwrap_or("");
        let d = now.get_date();
        el.set_text_content(Some(&format!("{wd}, {d} {m}")));
    }
}

fn render_start_tiles(doc: &Document, window: &Window, items: &[BookmarkDto]) {
    let Some(container) = doc.get_element_by_id("start-tiles") else {
        return;
    };
    container.set_inner_html("");
    for b in items.iter().take(6) {
        if let Ok(btn) = doc.create_element("button") {
            btn.set_class_name("tile");
            let _ = btn.set_attribute("type", "button");
            btn.set_text_content(Some(&b.title));
            let url = b.url.clone();
            let win_c = window.clone();
            let cb = Closure::<dyn FnMut()>::new(move || {
                post_ipc(&win_c, json!({ "type": "submit_input", "text": url }));
            });
            let _ = btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = container.append_child(&btn);
        }
    }
}

fn storage_set(window: &Window, key: &str, value: &str) {
    if let Ok(ls) = js_sys::Reflect::get(window, &JsValue::from_str("localStorage")) {
        if let Ok(f) = js_sys::Reflect::get(&ls, &JsValue::from_str("setItem")) {
            if let Some(func) = f.dyn_ref::<js_sys::Function>() {
                let _ = func.call2(&ls, &JsValue::from_str(key), &JsValue::from_str(value));
            }
        }
    }
}

fn storage_get(window: &Window, key: &str) -> Option<String> {
    let ls = js_sys::Reflect::get(window, &JsValue::from_str("localStorage")).ok()?;
    let f = js_sys::Reflect::get(&ls, &JsValue::from_str("getItem")).ok()?;
    let func = f.dyn_ref::<js_sys::Function>()?;
    let val = func.call1(&ls, &JsValue::from_str(key)).ok()?;
    val.as_string()
}

fn apply_theme(doc: &Document, theme: &str) {
    if let Some(root) = doc.document_element() {
        let _ = root.set_attribute("data-theme", theme);
    }
    if let Ok(cards) = doc.query_selector_all("[data-theme-pick]") {
        for i in 0..cards.length() {
            if let Some(node) = cards.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let active = el.get_attribute("data-theme-pick").as_deref() == Some(theme);
                    let list = el.class_list();
                    if active {
                        let _ = list.add_1("is-active");
                    } else {
                        let _ = list.remove_1("is-active");
                    }
                }
            }
        }
    }
}

fn apply_accent(doc: &Document, color: &str) {
    if let Some(root) = doc.document_element() {
        if let Ok(html) = root.dyn_into::<HtmlElement>() {
            let _ = html.style().set_property("--acc", color);
        }
    }
    if let Ok(dots) = doc.query_selector_all("[data-acc-pick]") {
        for i in 0..dots.length() {
            if let Some(node) = dots.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let active = el.get_attribute("data-acc-pick").as_deref() == Some(color);
                    let list = el.class_list();
                    if active {
                        let _ = list.add_1("is-active");
                    } else {
                        let _ = list.remove_1("is-active");
                    }
                }
            }
        }
    }
}

fn bind_settings_ui(doc: &Document, window: &Window) {
    // Разделы левого меню настроек Axiom.
    if let Ok(tabs) = doc.query_selector_all("[data-st-tab]") {
        for i in 0..tabs.length() {
            if let Some(node) = tabs.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let key = el
                        .get_attribute("data-st-tab")
                        .unwrap_or_else(|| "appearance".to_string());
                    let doc_c = doc.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        let (title, sub) = match key.as_str() {
                            "ai" => ("Поиск и ИИ", "Настройки OpenAI-совместимого API (BYOK) и резервов."),
                            "shield" => ("Защита и DPI", "Параметры блокировки рекламы, куки и Omoikane."),
                            "memory" => ("Память и вкладки", "Раскладка панели вкладок и выгрузка по простою."),
                            "data" => ("Данные", "Локальные закладки, история и загрузки."),
                            _ => ("Внешний вид", "Тема, цвета и раскладка. Всё меняется сразу."),
                        };
                        if let Some(t) = doc_c.get_element_by_id("st-title") {
                            t.set_text_content(Some(title));
                        }
                        if let Some(s) = doc_c.get_element_by_id("st-sub") {
                            s.set_text_content(Some(sub));
                        }
                        if let Ok(all_tabs) = doc_c.query_selector_all("[data-st-tab]") {
                            for j in 0..all_tabs.length() {
                                if let Some(n) = all_tabs.item(j) {
                                    if let Ok(te) = n.dyn_into::<Element>() {
                                        let act = te.get_attribute("data-st-tab").as_deref() == Some(key.as_str());
                                        let list = te.class_list();
                                        if act { let _ = list.add_1("is-active"); } else { let _ = list.remove_1("is-active"); }
                                    }
                                }
                            }
                        }
                        if let Ok(panels) = doc_c.query_selector_all("[data-st-panel]") {
                            for j in 0..panels.length() {
                                if let Some(n) = panels.item(j) {
                                    if let Ok(pe) = n.dyn_into::<Element>() {
                                        let show = pe.get_attribute("data-st-panel").as_deref() == Some(key.as_str());
                                        let _ = if show {
                                            pe.remove_attribute("hidden")
                                        } else {
                                            pe.set_attribute("hidden", "")
                                        };
                                    }
                                }
                            }
                        }
                    });
                    let _ = el.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                }
            }
        }
    }

    // Темы Axiom.
    if let Ok(cards) = doc.query_selector_all("[data-theme-pick]") {
        for i in 0..cards.length() {
            if let Some(node) = cards.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let theme = el
                        .get_attribute("data-theme-pick")
                        .unwrap_or_else(|| "graphite".to_string());
                    let doc_c = doc.clone();
                    let win_c = window.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        apply_theme(&doc_c, &theme);
                        storage_set(&win_c, "expa_theme", &theme);
                    });
                    let _ = el.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                }
            }
        }
    }

    // Акцентные цвета.
    if let Ok(dots) = doc.query_selector_all("[data-acc-pick]") {
        for i in 0..dots.length() {
            if let Some(node) = dots.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let color = el
                        .get_attribute("data-acc-pick")
                        .unwrap_or_else(|| "#8b9cff".to_string());
                    let doc_c = doc.clone();
                    let win_c = window.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        apply_accent(&doc_c, &color);
                        storage_set(&win_c, "expa_accent", &color);
                    });
                    let _ = el.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                }
            }
        }
    }

    if let Some(saved_theme) = storage_get(window, "expa_theme") {
        apply_theme(doc, &saved_theme);
    }
    if let Some(saved_acc) = storage_get(window, "expa_accent") {
        apply_accent(doc, &saved_acc);
    }
}

fn bind_resizer(doc: &Document, window: &Window, state: Rc<RefCell<UiState>>) {
    let Some(resizer) = by_id::<HtmlElement>(doc, "split-resizer") else {
        return;
    };

    {
        let st_rc = state.clone();
        let target = resizer.clone();
        let cb = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            let _ = target.set_pointer_capture(ev.pointer_id());
            st_rc.borrow_mut().resizing = true;
        });
        let _ = resizer.add_event_listener_with_callback("pointerdown", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    {
        let st_rc = state.clone();
        let doc_c = doc.clone();
        let cb = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            if !st_rc.borrow().resizing {
                return;
            }
            let Some(track) = doc_c.get_element_by_id("panes-track") else {
                return;
            };
            let rect = track.get_bounding_client_rect();
            if rect.width() <= 0.0 {
                return;
            }
            let ratio = ((ev.client_x() as f64 - rect.left()) / rect.width()).clamp(0.2, 0.8);
            st_rc.borrow_mut().split_ratio = ratio;
            if let Some(body) = doc_c.body() {
                let _ = body
                    .style()
                    .set_property("--split-ratio", &format!("{:.4}", ratio));
            }
        });
        let _ = resizer.add_event_listener_with_callback("pointermove", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    {
        let st_rc = state.clone();
        let win_c = window.clone();
        let target = resizer.clone();
        let cb = Closure::<dyn FnMut(PointerEvent)>::new(move |ev: PointerEvent| {
            let _ = target.release_pointer_capture(ev.pointer_id());
            let should_send = {
                let mut st = st_rc.borrow_mut();
                if st.resizing {
                    st.resizing = false;
                    true
                } else {
                    false
                }
            };
            if should_send {
                let ratio = st_rc.borrow().split_ratio;
                post_ipc(&win_c, json!({ "type": "set_split_ratio", "ratio": ratio }));
            }
        });
        let _ = resizer.add_event_listener_with_callback("pointerup", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    {
        let st_rc = state;
        let win_c = window.clone();
        let cb = Closure::<dyn FnMut()>::new(move || {
            let next = !st_rc.borrow().ai_panel_open;
            st_rc.borrow_mut().ai_panel_open = next;
            post_ipc(&win_c, json!({ "type": "toggle_ai_panel", "open": next }));
        });
        let _ = resizer.add_event_listener_with_callback("dblclick", cb.as_ref().unchecked_ref());
        cb.forget();
    }
}

fn bind_swipe_segment(doc: &Document) {
    let scroll_to = |doc: &Document, target_id: &str, active_seg: &str, other_seg: &str| {
        if let Some(el) = doc.get_element_by_id(target_id) {
            let opts = ScrollIntoViewOptions::new();
            opts.set_behavior(ScrollBehavior::Smooth);
            el.scroll_into_view_with_scroll_into_view_options(&opts);
        }
        if let Some(a) = doc.get_element_by_id(active_seg) {
            let _ = a.class_list().add_1("is-active");
            let _ = a.set_attribute("aria-selected", "true");
        }
        if let Some(b) = doc.get_element_by_id(other_seg) {
            let _ = b.class_list().remove_1("is-active");
            let _ = b.set_attribute("aria-selected", "false");
        }
    };

    let d1 = doc.clone();
    on_click(doc, "seg-search", move || {
        scroll_to(&d1, "pane-search", "seg-search", "seg-ai");
    });

    let d2 = doc.clone();
    on_click(doc, "seg-ai", move || {
        scroll_to(&d2, "pane-ai", "seg-ai", "seg-search");
    });
}

fn bind_hotkeys(doc: &Document, window: &Window, state: Rc<RefCell<UiState>>) {
    let doc_c = doc.clone();
    let win_c = window.clone();
    let cb = Closure::<dyn FnMut(KeyboardEvent)>::new(move |ev: KeyboardEvent| {
        let key = ev.key();
        if ev.ctrl_key() && !ev.alt_key() && !ev.meta_key() {
            match key.to_ascii_lowercase().as_str() {
                "t" => {
                    ev.prevent_default();
                    post_ipc(&win_c, json!({ "type": "create_new_tab" }));
                }
                "w" => {
                    if let Some(id) = state.borrow().active_tab_id {
                        ev.prevent_default();
                        post_ipc(&win_c, json!({ "type": "close_tab", "id": id }));
                    }
                }
                "l" => {
                    ev.prevent_default();
                    let target_id = if doc_c
                        .body()
                        .and_then(|b| b.get_attribute("data-view"))
                        .as_deref()
                        == Some("start")
                    {
                        "start-input"
                    } else {
                        "top-input"
                    };
                    if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, target_id) {
                        let _ = inp.focus();
                        inp.select();
                    }
                }
                "f" => {
                    ev.prevent_default();
                    let next = !state.borrow().find_bar_open;
                    post_ipc(&win_c, json!({ "type": "toggle_find_bar", "open": next }));
                    if next {
                        if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "find-input") {
                            let _ = inp.focus();
                        }
                    }
                }
                "tab" => {
                    ev.prevent_default();
                    post_ipc(&win_c, json!({ "type": "cycle_next_tab" }));
                }
                _ => {}
            }
        } else if key == "F5" {
            ev.prevent_default();
            post_ipc(&win_c, json!({ "type": "reload_active" }));
        } else if key == "Escape" {
            set_hidden(&doc_c, "settings-drawer", true);
            set_hidden(&doc_c, "shield-popover", true);
            let mut st = state.borrow_mut();
            if st.settings_open {
                st.settings_open = false;
                post_ipc(&win_c, json!({ "type": "toggle_settings", "open": false }));
            }
            if st.shield_open {
                st.shield_open = false;
                post_ipc(&win_c, json!({ "type": "toggle_shield_popover", "open": false }));
            }
        }
    });
    let _ = doc.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
    cb.forget();
}

#[wasm_bindgen(start)]
pub fn start() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(doc) = window.document() else {
        return;
    };

    let state = Rc::new(RefCell::new(UiState {
        split_ratio: 0.5,
        ai_panel_open: true,
        ..UiState::default()
    }));

    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        let receiver = Closure::<dyn FnMut(String)>::new(move |json_str: String| {
            apply_server_event(&doc_c, &win_c, &st_rc, &json_str);
        });
        let _ = js_sys::Reflect::set(
            &window,
            &JsValue::from_str("__app_receive"),
            receiver.as_ref().unchecked_ref(),
        );
        receiver.forget();
    }

    if let Ok(buttons) = doc.query_selector_all(".apple-btn") {
        for i in 0..buttons.length() {
            if let Some(node) = buttons.item(i) {
                if let Ok(el) = node.dyn_into::<HtmlElement>() {
                    spring::attach_spring_button(&window, el);
                }
            }
        }
    }

    bind_search_form(&doc, &window, "start-search-form", "start-input");
    bind_search_form(&doc, &window, "top-search-form", "top-input");
    bind_search_form(&doc, &window, "mobile-search-form", "mobile-input");
    bind_hotkeys(&doc, &window, state.clone());

    if let Ok(tabs) = doc.query_selector_all(".tab-btn") {
        for i in 0..tabs.length() {
            if let Some(node) = tabs.item(i) {
                if let Ok(el) = node.dyn_into::<Element>() {
                    let tab_name = el
                        .get_attribute("data-tab")
                        .unwrap_or_else(|| "all".to_string());
                    let win_c = window.clone();
                    let cb = Closure::<dyn FnMut()>::new(move || {
                        post_ipc(
                            &win_c,
                            json!({ "type": "select_search_tab", "tab": tab_name }),
                        );
                    });
                    let _ =
                        el.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
                    cb.forget();
                }
            }
        }
    }

    for (id, cmd) in [
        ("btn-home", "go_home"),
        ("btn-reload", "reload_active"),
        ("btn-back", "navigate_back"),
        ("btn-forward", "navigate_forward"),
        ("btn-new-tab", "create_new_tab"),
        ("btn-bookmark", "add_current_bookmark"),
        ("btn-mute", "toggle_mute_active"),
        ("btn-print", "print_active"),
        ("btn-clear-history", "clear_history"),
        ("btn-refresh-filters", "refresh_filters"),
        ("btn-summarize", "summarize_active_page"),
    ] {
        let win_c = window.clone();
        let cmd_s = cmd.to_string();
        on_click(&doc, id, move || {
            post_ipc(&win_c, json!({ "type": cmd_s }));
        });
    }

    // Поиск по странице
    for (btn_id, forward) in [("btn-find-prev", false), ("btn-find-next", true)] {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, btn_id, move || {
            if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "find-input") {
                post_ipc(
                    &win_c,
                    json!({ "type": "find_in_page", "query": inp.value(), "forward": forward }),
                );
            }
        });
    }
    {
        let win_c = window.clone();
        on_click(&doc, "btn-find-close", move || {
            post_ipc(&win_c, json!({ "type": "toggle_find_bar", "open": false }));
        });
    }

    for (id, target) in [
        ("btn-fallback-chrome", "chrome_google"),
        ("btn-fallback-yandex", "yandex"),
    ] {
        let win_c = window.clone();
        let st_rc = state.clone();
        let target_s = target.to_string();
        on_click(&doc, id, move || {
            let query = st_rc.borrow().query.clone();
            post_ipc(
                &win_c,
                json!({ "type": "open_external_fallback", "target": target_s, "query": query }),
            );
        });
    }

    if let Some(form) = doc.get_element_by_id("ai-followup-form") {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let cb = Closure::<dyn FnMut(SubmitEvent)>::new(move |ev: SubmitEvent| {
            ev.prevent_default();
            if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "ai-followup-input") {
                let prompt = inp.value();
                if !prompt.trim().is_empty() {
                    post_ipc(&win_c, json!({ "type": "ask_ai_followup", "prompt": prompt }));
                }
            }
        });
        let _ = form.add_event_listener_with_callback("submit", cb.as_ref().unchecked_ref());
        cb.forget();
    }

    let toggle_shield = {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        move || {
            let next = !st_rc.borrow().shield_open;
            {
                let mut st = st_rc.borrow_mut();
                st.shield_open = next;
                if next {
                    st.settings_open = false;
                }
            }
            set_hidden(&doc_c, "shield-popover", !next);
            if next {
                set_hidden(&doc_c, "settings-drawer", true);
            }
            post_ipc(&win_c, json!({ "type": "toggle_shield_popover", "open": next }));
        }
    };
    on_click(&doc, "btn-shield", toggle_shield.clone());
    on_click(&doc, "start-btn-shield", toggle_shield);

    let toggle_settings = {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        move || {
            let next = !st_rc.borrow().settings_open;
            {
                let mut st = st_rc.borrow_mut();
                st.settings_open = next;
                if next {
                    st.shield_open = false;
                }
            }
            set_hidden(&doc_c, "settings-drawer", !next);
            if next {
                set_hidden(&doc_c, "shield-popover", true);
            }
            post_ipc(&win_c, json!({ "type": "toggle_settings", "open": next }));
        }
    };
    on_click(&doc, "btn-settings", toggle_settings.clone());
    on_click(&doc, "start-btn-settings", toggle_settings);
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        on_click(&doc, "btn-close-settings", move || {
            st_rc.borrow_mut().settings_open = false;
            set_hidden(&doc_c, "settings-drawer", true);
            post_ipc(&win_c, json!({ "type": "toggle_settings", "open": false }));
        });
    }

    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-adblock", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-adblock") {
                post_ipc(&win_c, json!({ "type": "update_adblock", "enabled": chk.checked() }));
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-cookies", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-cookies") {
                post_ipc(
                    &win_c,
                    json!({ "type": "update_cookie_blocking", "enabled": chk.checked() }),
                );
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "sel-cookie-preset", move || {
            if let Some(sel) = by_id::<HtmlSelectElement>(&doc_c, "sel-cookie-preset") {
                post_ipc(
                    &win_c,
                    json!({ "type": "update_cookie_preset", "preset": sel.value() }),
                );
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-dark-sites", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-dark-sites") {
                post_ipc(&win_c, json!({ "type": "update_dark_sites", "enabled": chk.checked() }));
            }
        });
    }
    {
        let win_c = window.clone();
        let st_rc = state.clone();
        on_click(&doc, "btn-whitelist-site", move || {
            let domain = extract_domain(&st_rc.borrow().active_url);
            post_ipc(&win_c, json!({ "type": "toggle_site_whitelist", "domain": domain }));
        });
    }
    for (id, msg_type, key) in [
        ("sel-dpi-mode", "update_dpi_mode", "mode"),
        ("sel-dpi-tls", "update_dpi_tls", "mode"),
        ("sel-dpi-http", "update_dpi_http", "mode"),
        ("sel-dpi-dns", "update_dpi_dns", "mode"),
    ] {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let id_s = id.to_string();
        let t_s = msg_type.to_string();
        let k_s = key.to_string();
        on_change(&doc, id, move || {
            if let Some(sel) = by_id::<HtmlSelectElement>(&doc_c, &id_s) {
                let mut map = serde_json::Map::new();
                map.insert("type".to_string(), serde_json::Value::String(t_s.clone()));
                map.insert(k_s.clone(), serde_json::Value::String(sel.value()));
                post_ipc(&win_c, serde_json::Value::Object(map));
            }
        });
    }

    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, "btn-save-ai", move || {
            let base_url = by_id::<HtmlInputElement>(&doc_c, "inp-ai-base-url")
                .map(|i| i.value())
                .unwrap_or_default();
            let model_id = by_id::<HtmlInputElement>(&doc_c, "inp-ai-model-id")
                .map(|i| i.value())
                .unwrap_or_default();
            let send_snippets = by_id::<HtmlInputElement>(&doc_c, "chk-ai-snippets")
                .map(|i| i.checked())
                .unwrap_or(true);
            post_ipc(
                &win_c,
                json!({
                    "type": "update_ai_config",
                    "base_url": base_url,
                    "model_id": model_id,
                    "send_snippets": send_snippets
                }),
            );
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, "btn-save-api-key", move || {
            if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "inp-ai-api-key") {
                let key = inp.value();
                inp.set_value("");
                post_ipc(&win_c, json!({ "type": "save_ai_api_key", "api_key": key }));
            }
        });
    }
    {
        let win_c = window.clone();
        on_click(&doc, "btn-delete-api-key", move || {
            post_ipc(&win_c, json!({ "type": "delete_ai_api_key" }));
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        on_click(&doc, "btn-copy-ai", move || {
            let text = st_rc.borrow().ai_text.clone();
            if text.is_empty() {
                return;
            }
            let copied = (|| -> Option<()> {
                let nav = js_sys::Reflect::get(&win_c, &JsValue::from_str("navigator")).ok()?;
                let clip = js_sys::Reflect::get(&nav, &JsValue::from_str("clipboard")).ok()?;
                let write_fn = js_sys::Reflect::get(&clip, &JsValue::from_str("writeText")).ok()?;
                let f = write_fn.dyn_ref::<js_sys::Function>()?;
                let _ = f.call1(&clip, &JsValue::from_str(&text));
                Some(())
            })()
            .is_some();
            show_notice(
                &doc_c,
                if copied {
                    "Ответ ИИ скопирован."
                } else {
                    "Не удалось получить доступ к буферу обмена."
                },
            );
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state.clone();
        on_click(&doc, "btn-ai-open-settings", move || {
            st_rc.borrow_mut().settings_open = true;
            st_rc.borrow_mut().shield_open = false;
            set_hidden(&doc_c, "settings-drawer", false);
            set_hidden(&doc_c, "shield-popover", true);
            post_ipc(&win_c, json!({ "type": "toggle_settings", "open": true }));
        });
    }
    {
        let win_c = window.clone();
        let st_rc = state.clone();
        on_click(&doc, "btn-ai-retry", move || {
            let q = st_rc.borrow().query.clone();
            if !q.is_empty() {
                post_ipc(&win_c, json!({ "type": "ask_ai_followup", "prompt": q }));
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, "btn-save-sleep", move || {
            let idle = by_id::<HtmlInputElement>(&doc_c, "inp-sleep-idle")
                .and_then(|i| i.value().parse::<u32>().ok())
                .unwrap_or(5);
            let low_ram = by_id::<HtmlInputElement>(&doc_c, "inp-sleep-low-ram")
                .and_then(|i| i.value().parse::<u32>().ok())
                .unwrap_or(1);
            post_ipc(
                &win_c,
                json!({
                    "type": "update_sleep_policy",
                    "idle_minutes": idle,
                    "low_ram_minutes": low_ram
                }),
            );
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, "btn-add-sleep-domain", move || {
            if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "inp-sleep-domain") {
                let d = inp.value().trim().to_string();
                if !d.is_empty() {
                    inp.set_value("");
                    post_ipc(&win_c, json!({ "type": "add_sleep_exception", "domain": d }));
                }
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_click(&doc, "btn-add-dpi-domain", move || {
            if let Some(inp) = by_id::<HtmlInputElement>(&doc_c, "inp-dpi-domain") {
                let d = inp.value().trim().to_string();
                if !d.is_empty() {
                    inp.set_value("");
                    post_ipc(&win_c, json!({ "type": "add_dpi_exception", "domain": d }));
                }
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-auto-fallback", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-auto-fallback") {
                post_ipc(
                    &win_c,
                    json!({ "type": "update_auto_open_fallback", "enabled": chk.checked() }),
                );
            }
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-vertical-tabs", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-vertical-tabs") {
                post_ipc(
                    &win_c,
                    json!({ "type": "update_vertical_tabs", "enabled": chk.checked() }),
                );
            }
        });
    }

    bind_resizer(&doc, &window, state.clone());
    bind_swipe_segment(&doc);
    bind_settings_ui(&doc, &window);
    update_clock(&doc);

    // Обновление часов каждые 30 секунд.
    {
        let doc_clock = doc.clone();
        let cb = Closure::<dyn FnMut()>::new(move || {
            update_clock(&doc_clock);
        });
        let _ = window.set_interval_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(),
            30_000,
        );
        cb.forget();
    }

    // Закрытие уведомления по клику.
    {
        let doc_n = doc.clone();
        on_click(&doc, "notice-bar", move || {
            set_hidden(&doc_n, "notice-bar", true);
        });
    }

    // Кнопки раздела "Защита и DPI" внутри настроек.
    {
        let win_c = window.clone();
        on_click(&doc, "btn-st-refresh-filters", move || {
            post_ipc(&win_c, json!({ "type": "refresh_filters" }));
        });
    }
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        let st_rc = state;
        on_click(&doc, "btn-st-open-shield", move || {
            {
                let mut st = st_rc.borrow_mut();
                st.settings_open = false;
                st.shield_open = true;
            }
            set_hidden(&doc_c, "settings-drawer", true);
            set_hidden(&doc_c, "shield-popover", false);
            post_ipc(&win_c, json!({ "type": "toggle_settings", "open": false }));
            post_ipc(&win_c, json!({ "type": "toggle_shield_popover", "open": true }));
        });
    }

    // Синхронизируем дубль переключателя темного режима в настройках.
    {
        let doc_c = doc.clone();
        let win_c = window.clone();
        on_change(&doc, "chk-dark-sites-settings", move || {
            if let Some(chk) = by_id::<HtmlInputElement>(&doc_c, "chk-dark-sites-settings") {
                post_ipc(&win_c, json!({ "type": "update_dark_sites", "enabled": chk.checked() }));
            }
        });
    }

    post_ipc(&window, json!({ "type": "ui_ready" }));
}

fn extract_domain(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_string()
}
