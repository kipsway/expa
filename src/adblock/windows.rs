#[cfg(target_os = "windows")]
use crate::adblock::AdblockService;
#[cfg(target_os = "windows")]
use wry::WebView;

/// Освобождает `PWSTR`, выделенный WebView2 через `CoTaskMemAlloc`.
#[cfg(target_os = "windows")]
unsafe fn take_pwstr(ptr: windows_core::PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let out = unsafe { ptr.to_string().unwrap_or_default() };
    unsafe {
        windows_sys::Win32::System::Com::CoTaskMemFree(ptr.0 as *const std::ffi::c_void);
    }
    out
}

/// Подключает нативные перехватчики `CoreWebView2` на Windows:
/// 1) `AddWebResourceRequestedFilter` + `WebResourceRequested` (возврат `204` на рекламу и трекеры).
/// 2) `CoreWebView2.PermissionRequested` -> `Deny` для `Notifications` (Web Push).
/// 3) `CoreWebView2_4.FrameCreated` + `CoreWebView2Frame3.PermissionRequested` -> `Deny` для `Notifications` в iframe.
#[cfg(target_os = "windows")]
pub fn attach_webview2_hooks(webview: &WebView, adblock: AdblockService) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2Frame3, ICoreWebView2PermissionRequestedEventArgs2, ICoreWebView2_2,
        ICoreWebView2_4, COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS,
        COREWEBVIEW2_PERMISSION_STATE_DENY, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
    };
    use webview2_com::{
        FrameCreatedEventHandler, FramePermissionRequestedEventHandler,
        PermissionRequestedEventHandler, WebResourceRequestedEventHandler,
    };
    use windows_core::{w, Interface, PWSTR};
    use wry::WebViewExtWindows;

    let controller = webview.controller();
    let Ok(core) = (unsafe { controller.CoreWebView2() }) else {
        return;
    };

    // 1. Фильтр всех сетевых ресурсов WebView2.
    unsafe {
        let _ = core.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL);
    }

    let mut wr_token = 0i64;
    let ab_for_req = adblock.clone();
    let wr_handler = WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
        let (Some(core_wv), Some(event_args)) = (sender, args) else {
            return Ok(());
        };
        let Ok(req) = (unsafe { event_args.Request() }) else {
            return Ok(());
        };

        let mut uri_ptr = PWSTR::null();
        if unsafe { req.Uri(&mut uri_ptr) }.is_err() || uri_ptr.is_null() {
            return Ok(());
        }
        let target_url = unsafe { take_pwstr(uri_ptr) };

        let mut src_ptr = PWSTR::null();
        let source_url = if unsafe { core_wv.Source(&mut src_ptr) }.is_ok() && !src_ptr.is_null() {
            unsafe { take_pwstr(src_ptr) }
        } else {
            target_url.clone()
        };

        let decision = ab_for_req.check_request(&target_url, &source_url, "other");
        if decision.block {
            if let Ok(core2) = core_wv.cast::<ICoreWebView2_2>() {
                if let Ok(env) = unsafe { core2.Environment() } {
                    if let Ok(resp) = unsafe {
                        env.CreateWebResourceResponse(None, 204, w!("No Content"), w!(""))
                    } {
                        let _ = unsafe { event_args.SetResponse(&resp) };
                    }
                }
            }
        }
        Ok(())
    }));

    unsafe {
        let _ = core.add_WebResourceRequested(&wr_handler, &mut wr_token);
    }

    // 2. Нативный отказ от уведомлений (Web Push) в главном документе.
    let mut perm_token = 0i64;
    let perm_handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(event_args) = args else {
            return Ok(());
        };
        let mut kind = Default::default();
        if unsafe { event_args.PermissionKind(&mut kind) }.is_ok()
            && kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS
        {
            unsafe {
                let _ = event_args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
            }
            if let Ok(args2) = event_args.cast::<ICoreWebView2PermissionRequestedEventArgs2>() {
                unsafe {
                    let _ = args2.SetHandled(true);
                }
            }
        }
        Ok(())
    }));

    unsafe {
        let _ = core.add_PermissionRequested(&perm_handler, &mut perm_token);
    }

    // 3. Нативный отказ от уведомлений (Web Push) внутри всех iframe.
    if let Ok(core4) = core.cast::<ICoreWebView2_4>() {
        let mut frame_token = 0i64;
        let frame_handler = FrameCreatedEventHandler::create(Box::new(move |_sender, args| {
            let Some(event_args) = args else {
                return Ok(());
            };
            let Ok(frame) = (unsafe { event_args.Frame() }) else {
                return Ok(());
            };
            if let Ok(frame3) = frame.cast::<ICoreWebView2Frame3>() {
                let mut f_perm_token = 0i64;
                let f_perm_handler = FramePermissionRequestedEventHandler::create(Box::new(
                    move |_frame_sender, perm_args| {
                        let Some(p_args) = perm_args else {
                            return Ok(());
                        };
                        let mut kind = Default::default();
                        if unsafe { p_args.PermissionKind(&mut kind) }.is_ok()
                            && kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS
                        {
                            unsafe {
                                let _ = p_args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
                                let _ = p_args.SetHandled(true);
                            }
                        }
                        Ok(())
                    },
                ));
                unsafe {
                    let _ = frame3.add_PermissionRequested(&f_perm_handler, &mut f_perm_token);
                }
            }
            Ok(())
        }));
        unsafe {
            let _ = core4.add_FrameCreated(&frame_handler, &mut frame_token);
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn attach_webview2_hooks(_webview: &wry::WebView, _adblock: crate::adblock::AdblockService) {}
