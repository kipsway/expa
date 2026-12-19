use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use wry::http::header::{
    ACCESS_CONTROL_ALLOW_ORIGIN, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE,
};
use wry::http::{Request, Response, StatusCode};

const INDEX_HTML: &[u8] = include_bytes!("../ui/index.html");
const THEME_CSS: &[u8] = include_bytes!("../ui/theme.css");
const BOOT_JS: &[u8] = include_bytes!("../ui/boot.js");

include!(concat!(env!("OUT_DIR"), "/embedded_ui.rs"));

/// CSP для внутренней оболочки `app://`:
/// - `script-src 'self' 'wasm-unsafe-eval'` разрешает локальные `boot.js`, `ui_wasm.js` и компиляцию WASM (без inline-скриптов).
/// - `connect-src 'self'` ОБЯЗАТЕЛЕН для `fetch("./ui_wasm_bg.wasm")` внутри `ui_wasm.js`.
/// - `style-src 'self' 'unsafe-inline'` разрешает динамические CSS-переменные тем и пружины `SpringButton`.
const UI_CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'none'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

/// Обработчик локальной схемы `app://` (аналог `axiom://` в Axiom).
/// В релизном `expa.exe` все ресурсы (`index.html`, `theme.css`, `boot.js`, `ui_wasm.js`, `ui_wasm_bg.wasm`)
/// вшиты прямо в исполняемый файл.
pub fn handle_protocol(request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let raw_path = request.uri().path();
    let path = raw_path.trim_start_matches('/');

    // Защита от обхода каталогов.
    if path.contains("..") || path.contains('\\') {
        return text_response(StatusCode::BAD_REQUEST, "Некорректный путь ресурса");
    }

    match path {
        "" | "index.html" => asset_response(
            StatusCode::OK,
            "text/html; charset=utf-8",
            Cow::Borrowed(INDEX_HTML),
        ),
        "theme.css" => asset_response(
            StatusCode::OK,
            "text/css; charset=utf-8",
            Cow::Borrowed(THEME_CSS),
        ),
        "boot.js" => asset_response(
            StatusCode::OK,
            "text/javascript; charset=utf-8",
            Cow::Borrowed(BOOT_JS),
        ),
        "ui_wasm.js" => match EMBEDDED_UI_WASM_JS {
            Some(bytes) => asset_response(
                StatusCode::OK,
                "text/javascript; charset=utf-8",
                Cow::Borrowed(bytes),
            ),
            None => load_ui_file(path, "text/javascript; charset=utf-8"),
        },
        "ui_wasm_bg.wasm" => match EMBEDDED_UI_WASM_BG {
            Some(bytes) => asset_response(
                StatusCode::OK,
                "application/wasm",
                Cow::Borrowed(bytes),
            ),
            None => load_ui_file(path, "application/wasm"),
        },
        _ => text_response(StatusCode::NOT_FOUND, "Ресурс не найден"),
    }
}

fn load_ui_file(file_name: &str, mime: &'static str) -> Response<Cow<'static, [u8]>> {
    for base in candidate_ui_dirs() {
        let target = base.join(file_name);
        if let Ok(bytes) = fs::read(&target) {
            return asset_response(StatusCode::OK, mime, Cow::Owned(bytes));
        }
    }

    let msg = format!(
        "Файл {file_name} не найден. Соберите crates/ui-wasm командой wasm-bindgen в каталог ui/."
    );
    text_response(StatusCode::NOT_FOUND, &msg)
}

fn candidate_ui_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(3);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("ui"));
        }
    }
    dirs.push(PathBuf::from("ui"));
    dirs.push(PathBuf::from("target/ui"));
    dirs
}

fn asset_response(
    status: StatusCode,
    content_type: &'static str,
    body: Cow<'static, [u8]>,
) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, content_type)
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(CACHE_CONTROL, "no-store")
        .header(CONTENT_SECURITY_POLICY, UI_CSP)
        .body(body)
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(b"internal error" as &'static [u8])))
}

fn text_response(status: StatusCode, text: &str) -> Response<Cow<'static, [u8]>> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .header(ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(CONTENT_SECURITY_POLICY, UI_CSP)
        .body(Cow::Owned(text.as_bytes().to_vec()))
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(b"" as &'static [u8])))
}
