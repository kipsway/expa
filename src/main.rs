#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod ai;
mod app;
mod dpi;
mod ipc;
mod search;
mod storage;
mod tabs;
mod ui_host;

use adblock::AdblockService;
use app::{AppEvent, AppState, AsyncTask, DispatchResult, WebViewAction};
use dpi::{apply_webview2_proxy_env, DpiConfig, DpiManager};
use ipc::{encode_eval_script, parse_client_command, ServerEvent};
use search::{DdgSearchProvider, SearchProvider};
use std::sync::Arc;
use std::time::Duration;
use tabs::webview::{compute_content_bounds, TabWebViewHost};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{Rect, WebViewBuilder};

const WINDOW_TITLE: &str = "expa";

fn main() {
    install_panic_hook();

    let after_restart = std::env::args().any(|a| a == "--after-restart");
    let _instance_guard = match acquire_single_instance(after_restart) {
        Some(guard) => guard,
        None => {
            log_line("Second instance launched: focusing existing window and exiting.");
            focus_existing_window();
            return;
        }
    };
    log_line("expa starting...");

    if let Err(err) = ai::init_keyring() {
        eprintln!("Ошибка инициализации хранилища ключей: {err}");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("Не удалось создать Tokio runtime");
    let search_provider = Arc::new(DdgSearchProvider::new());

    let mut state = AppState::load();
    let adblock = AdblockService::load(
        state.storage.data_dir(),
        state.settings.adblock_enabled,
        state.settings.cookie_blocking_enabled,
        state.settings.cookie_preset,
        state.settings.adblock_whitelist.clone(),
    );

    // Изолированный прокси Omoikane стартует и передается в WebView2 ДО создания первого msedgewebview2.exe.
    let dpi_manager = Arc::new(tokio::sync::Mutex::new(DpiManager::new()));
    let initial_dpi_cfg = DpiConfig::from(&state.settings);
    let initial_proxy_arg = runtime.block_on(async {
        let mut mgr = dpi_manager.lock().await;
        match mgr.apply(initial_dpi_cfg).await {
            Ok(arg) => arg,
            Err(err) => {
                eprintln!("Ошибка запуска DPI на старте: {err}");
                None
            }
        }
    });
    apply_webview2_proxy_env(initial_proxy_arg.as_deref());

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(360.0, 560.0))
        .build(&event_loop)
        .expect("Не удалось создать окно приложения");

    let ui_webview = {
        let proxy_ipc = proxy.clone();
        let initial_size = window.inner_size();
        let scale = window.scale_factor();
        let logical = initial_size.to_logical::<f64>(scale);

        WebViewBuilder::new()
            .with_background_color((17, 17, 22, 255))
            .with_bounds(Rect {
                position: wry::dpi::LogicalPosition::new(0.0, 0.0).into(),
                size: wry::dpi::LogicalSize::new(logical.width, logical.height).into(),
            })
            .with_custom_protocol("app".into(), |_webview_id, request| {
                ui_host::handle_protocol(&request)
            })
            .with_ipc_handler(move |request| {
                let body = request.body().clone();
                let _ = proxy_ipc.send_event(AppEvent::IpcRaw(body));
            })
            .with_url("app://localhost/index.html")
            .build_as_child(&window)
            .expect("Не удалось инициализировать UI WebView")
    };

    // Фоновый таймер проверки сна вкладок (раз в 15 секунд).
    {
        let sleep_proxy = proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(15));
            if sleep_proxy.send_event(AppEvent::SleepTick).is_err() {
                break;
            }
        });
    }

    // При первом запуске автоматически скачиваем списки фильтров adblock,
    // чтобы защита работала сразу без ручного нажатия кнопки.
    if state.settings.adblock_enabled && !adblock.has_cached_lists() {
        let cache_dir = adblock.cache_dir().to_path_buf();
        let cookie_blocking = state.settings.cookie_blocking_enabled;
        let preset = state.settings.cookie_preset;
        let ab_proxy = proxy.clone();
        runtime.spawn(async move {
            let res = adblock::download_filter_lists(cache_dir, cookie_blocking, preset).await;
            let _ = ab_proxy.send_event(AppEvent::FiltersRefreshed(res));
        });
    }

    let mut tab_views = TabWebViewHost::new();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::CloseRequested => {
                    state.save_all();
                    tab_views.destroy_all();
                    let dpi_close = dpi_manager.clone();
                    runtime.block_on(async {
                        dpi_close.lock().await.stop();
                    });
                    *control_flow = ControlFlow::Exit;
                }
                WindowEvent::Resized(new_size) => {
                    let scale = window.scale_factor();
                    let logical = new_size.to_logical::<f64>(scale);
                    let _ = ui_webview.set_bounds(Rect {
                        position: wry::dpi::LogicalPosition::new(0.0, 0.0).into(),
                        size: wry::dpi::LogicalSize::new(logical.width, logical.height).into(),
                    });
                    let content_bounds = compute_content_bounds(
                        &window,
                        state.find_bar_open,
                        state.settings.vertical_tabs,
                    );
                    tab_views.sync_visibility_and_bounds(
                        state.tabs.active_id(),
                        state.should_show_web_hwnd(),
                        content_bounds,
                    );
                }
                _ => {}
            },
            Event::UserEvent(user_event) => {
                let result: DispatchResult = match user_event {
                    AppEvent::IpcRaw(raw) => match parse_client_command(&raw) {
                        Ok(cmd) => {
                            if matches!(cmd, ipc::ClientCommand::UiReady) {
                                log_line("UI ready: WASM loaded and connected over IPC.");
                            } else if let ipc::ClientCommand::UiBootError { ref message } = cmd {
                                log_line(&format!("UI boot error: {message}"));
                            }
                            state.handle_command(cmd)
                        }
                        Err(err) => {
                            let mut r = DispatchResult::default();
                            r.events.push(ServerEvent::Notice {
                                level: "warn".to_string(),
                                message: err.to_string(),
                            });
                            r
                        }
                    },
                    AppEvent::Hotkey(action) => state.handle_hotkey(&action),
                    AppEvent::TabLoadStarted { tab_id, url } => {
                        state.handle_tab_load_started(tab_id, url)
                    }
                    AppEvent::TabLoadFinished { tab_id, url } => {
                        state.handle_tab_load_finished(tab_id, url)
                    }
                    AppEvent::TabTitleChanged { tab_id, title } => {
                        state.handle_tab_title_changed(tab_id, title)
                    }
                    AppEvent::OpenUrlNewTab { url, activate } => {
                        state.handle_open_url_new_tab(url, activate)
                    }
                    AppEvent::DownloadStarted {
                        file_name,
                        target_path,
                    } => state.handle_download_started(file_name, target_path),
                    AppEvent::DownloadCompleted {
                        target_path,
                        success,
                    } => state.handle_download_completed(target_path, success),
                    AppEvent::SearchCompleted {
                        query,
                        tab,
                        outcome,
                    } => state.handle_search_completed(query, tab, outcome),
                    AppEvent::AiChunk { request_id, delta } => {
                        state.handle_ai_chunk(request_id, delta)
                    }
                    AppEvent::AiDone { request_id } => state.handle_ai_done(request_id),
                    AppEvent::AiError {
                        request_id,
                        message,
                    } => state.handle_ai_error(request_id, message),
                    AppEvent::PageTextExtracted { url, text } => {
                        state.handle_page_text_extracted(url, text)
                    }
                    AppEvent::CosmeticClasses {
                        tab_id,
                        url,
                        classes,
                        ids,
                    } => state.handle_cosmetic_classes(tab_id, url, classes, ids),
                    AppEvent::FiltersRefreshed(res) => {
                        if res.is_ok() {
                            adblock.update_flags(
                                state.settings.adblock_enabled,
                                state.settings.cookie_blocking_enabled,
                                state.settings.cookie_preset,
                                state.settings.adblock_whitelist.clone(),
                            );
                        }
                        state.handle_filters_refreshed(res)
                    }
                    AppEvent::SleepTick => state.handle_sleep_tick(),
                };

                for task in result.async_tasks {
                    match task {
                        AsyncTask::Search { query, tab } => {
                            let provider = search_provider.clone();
                            let task_proxy = proxy.clone();
                            runtime.spawn(async move {
                                let outcome = provider.search(&query, tab).await;
                                let _ = task_proxy.send_event(AppEvent::SearchCompleted {
                                    query,
                                    tab,
                                    outcome,
                                });
                            });
                        }
                        AsyncTask::Ai(req) => {
                            let task_proxy = proxy.clone();
                            runtime.spawn(async move {
                                ai::run_sse_completion(req, task_proxy).await;
                            });
                        }
                        AsyncTask::RefreshFilters {
                            enabled: _,
                            cookie_blocking,
                            preset,
                            whitelist: _,
                        } => {
                            let cache_dir = adblock.cache_dir().to_path_buf();
                            let task_proxy = proxy.clone();
                            runtime.spawn(async move {
                                let res = adblock::download_filter_lists(
                                    cache_dir,
                                    cookie_blocking,
                                    preset,
                                )
                                .await;
                                let _ = task_proxy.send_event(AppEvent::FiltersRefreshed(res));
                            });
                        }
                        AsyncTask::RebuildAdblockFlags {
                            enabled,
                            cookie_blocking,
                            preset,
                            whitelist,
                        } => {
                            adblock.update_flags(enabled, cookie_blocking, preset, whitelist);
                        }
                        AsyncTask::ApplyDpi(cfg) => {
                            let mgr = dpi_manager.clone();
                            runtime.spawn(async move {
                                let mut guard = mgr.lock().await;
                                if let Err(err) = guard.apply(cfg).await {
                                    eprintln!("Ошибка переключения DPI: {err}");
                                }
                            });
                        }
                    }
                }

                let content_bounds = compute_content_bounds(
                    &window,
                    state.find_bar_open,
                    state.settings.vertical_tabs,
                );
                for action in result.webview_actions {
                    match action {
                        WebViewAction::OpenOrNavigate { id, url } => {
                            if tab_views.has_view(id) {
                                tab_views.load_url(id, &url);
                            } else if let Err(err) = tab_views.ensure_created(
                                id,
                                &url,
                                &window,
                                &proxy,
                                content_bounds,
                                &adblock,
                            ) {
                                let _ = ui_webview.evaluate_script(
                                    &encode_eval_script(&ServerEvent::Notice {
                                        level: "warn".to_string(),
                                        message: format!("Не удалось открыть вкладку: {err}"),
                                    })
                                    .unwrap_or_default(),
                                );
                            }
                        }
                        WebViewAction::Activate { id, url } => {
                            if !tab_views.has_view(id) {
                                let _ = tab_views.ensure_created(
                                    id,
                                    &url,
                                    &window,
                                    &proxy,
                                    content_bounds,
                                    &adblock,
                                );
                            }
                        }
                        WebViewAction::Destroy(id) => tab_views.destroy(id),
                        WebViewAction::Reload(id) => tab_views.reload(id),
                        WebViewAction::Back(id) => tab_views.go_back(id),
                        WebViewAction::Forward(id) => tab_views.go_forward(id),
                        WebViewAction::Print(id) => tab_views.print(id),
                        WebViewAction::SetMuted { id, muted } => tab_views.set_muted(id, muted),
                        WebViewAction::Find { id, query, forward } => {
                            tab_views.find_in_page(id, &query, forward)
                        }
                        WebViewAction::ExtractText(id) => tab_views.extract_visible_text(id),
                        WebViewAction::ApplyCosmetic { id, url } => {
                            let (css, scriptlet) = adblock.cosmetic_css_and_script(&url);
                            tab_views.apply_cosmetic_css(id, &css, &scriptlet);
                        }
                        WebViewAction::ApplyCosmeticExtra {
                            id,
                            url,
                            classes,
                            ids,
                        } => {
                            let css = adblock.hidden_class_id_css(&url, &classes, &ids);
                            tab_views.apply_cosmetic_css(id, &css, "");
                        }
                        WebViewAction::SetDarkMode(enabled) => tab_views.set_dark_mode_all(enabled),
                    }
                }

                tab_views.sync_visibility_and_bounds(
                    state.tabs.active_id(),
                    state.should_show_web_hwnd(),
                    content_bounds,
                );

                for evt in result.events {
                    if let Ok(script) = encode_eval_script(&evt) {
                        let _ = ui_webview.evaluate_script(&script);
                    }
                }

                if result.restart_app {
                    state.save_all();
                    tab_views.destroy_all();
                    let dpi_close = dpi_manager.clone();
                    runtime.block_on(async {
                        dpi_close.lock().await.stop();
                    });
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe)
                            .arg("--after-restart")
                            .spawn();
                    }
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}

#[cfg(target_os = "windows")]
struct SingleInstanceGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(target_os = "windows")]
fn acquire_single_instance(wait_for_release: bool) -> Option<SingleInstanceGuard> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Local\\ExpaBrowserMutex\0"
        .encode_utf16()
        .collect();
    let max_attempts = if wait_for_release { 20 } else { 1 };

    for attempt in 0..max_attempts {
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        if unsafe { GetLastError() } != ERROR_ALREADY_EXISTS {
            return Some(SingleInstanceGuard(handle));
        }
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(handle);
        }
        if attempt + 1 < max_attempts {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn focus_existing_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    let title: Vec<u16> = format!("{WINDOW_TITLE}\0").encode_utf16().collect();
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(target_os = "windows"))]
struct SingleInstanceGuard;

#[cfg(not(target_os = "windows"))]
fn acquire_single_instance(_wait_for_release: bool) -> Option<SingleInstanceGuard> {
    Some(SingleInstanceGuard)
}

#[cfg(not(target_os = "windows"))]
fn focus_existing_window() {}

fn log_line(msg: &str) {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join("expa");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("expa.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("PANIC: {info}");
        log_line(&msg);
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
            let title: Vec<u16> = "expa - ошибка\0".encode_utf16().collect();
            let body: Vec<u16> = format!("{msg}\0").encode_utf16().collect();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    body.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }));
}
