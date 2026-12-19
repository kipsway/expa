pub mod omoikane;
pub mod sonicdpi;

use crate::storage::{DpiDnsMode, DpiHttpMode, DpiMode, DpiTlsMode, Settings};
use omoikane::OmoikaneInstance;
use sonicdpi::SonicDpiProcess;

/// Конфигурация запуска активного DPI-бэкенда.
#[derive(Debug, Clone)]
pub struct DpiConfig {
    pub mode: DpiMode,
    pub tls_mode: DpiTlsMode,
    pub http_mode: DpiHttpMode,
    pub dns_mode: DpiDnsMode,
    pub whitelist: Vec<String>,
}

impl From<&Settings> for DpiConfig {
    fn from(s: &Settings) -> Self {
        Self {
            mode: s.dpi_mode,
            tls_mode: s.dpi_tls_mode,
            http_mode: s.dpi_http_mode,
            dns_mode: s.dpi_dns_mode,
            whitelist: s.dpi_whitelist.clone(),
        }
    }
}

/// Единый интерфейс бэкендов обхода DPI (`Off` / `Omoikane` / опц. `SonicDPI`).
pub trait DpiBackend {
    fn proxy_arg(&self) -> Option<String>;
    fn status_label(&self) -> &'static str;
}

/// Менеджер жизненного цикла DPI-подсистемы в главном процессе.
pub struct DpiManager {
    omoikane: Option<OmoikaneInstance>,
    sonic: Option<SonicDpiProcess>,
    active_mode: DpiMode,
}

impl DpiManager {
    pub fn new() -> Self {
        Self {
            omoikane: None,
            sonic: None,
            active_mode: DpiMode::Off,
        }
    }

    pub fn active_mode(&self) -> DpiMode {
        self.active_mode
    }

    /// Останавливает текущий бэкенд (если запущен).
    pub fn stop(&mut self) {
        if let Some(om) = self.omoikane.take() {
            om.stop();
        }
        if let Some(mut s) = self.sonic.take() {
            s.stop();
        }
        self.active_mode = DpiMode::Off;
    }

    /// Применяет новую конфигурацию DPI и возвращает аргумент `--proxy-server=...` для WebView2.
    pub async fn apply(&mut self, cfg: DpiConfig) -> Result<Option<String>, String> {
        self.stop();

        match cfg.mode {
            DpiMode::Off => {
                self.active_mode = DpiMode::Off;
                Ok(None)
            }
            DpiMode::Omoikane => {
                let instance = OmoikaneInstance::start(
                    cfg.tls_mode,
                    cfg.http_mode,
                    cfg.dns_mode,
                    cfg.whitelist,
                )
                .await?;
                let proxy_url = instance.proxy_url();
                self.omoikane = Some(instance);
                self.active_mode = DpiMode::Omoikane;
                Ok(Some(format!("--proxy-server={proxy_url}")))
            }
            DpiMode::SonicDpi => {
                let proc = SonicDpiProcess::start(None)?;
                self.sonic = Some(proc);
                self.active_mode = DpiMode::SonicDpi;
                Ok(None)
            }
        }
    }
}

impl DpiBackend for DpiManager {
    fn proxy_arg(&self) -> Option<String> {
        self.omoikane
            .as_ref()
            .map(|i| format!("--proxy-server={}", i.proxy_url()))
    }

    fn status_label(&self) -> &'static str {
        match self.active_mode {
            DpiMode::Off => "DPI выключен",
            DpiMode::Omoikane => "Omoikane активен (только браузер)",
            DpiMode::SonicDpi => "SonicDPI активен (системный трафик)",
        }
    }
}

impl Drop for DpiManager {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Устанавливает `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` ДО старта первого `msedgewebview2.exe`.
/// Изолирует прокси Omoikane строго на наш WebView2 без правки системного прокси Windows.
pub fn apply_webview2_proxy_env(proxy_arg: Option<&str>) {
    // Безопасно вызывается один раз в однопоточном контексте до создания первого WebView2.
    unsafe {
        match proxy_arg {
            Some(arg) => std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", arg),
            None => std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"),
        }
    }
}
