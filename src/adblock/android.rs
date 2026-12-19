/// Задел под Android WebView.
///
/// Архитектурный план порта:
/// - Перехватывать сетевые запросы в `WebViewClient.shouldInterceptRequest`
///   с учетом обертки `wry`.
/// - Подключить `ServiceWorkerController.setServiceWorkerClient()` для запросов
///   из сервис-воркеров.
/// - На Android WebView отсутствует нативный `Notification` API, поэтому HTML-окна
///   уведомлений блокируются косметическими правилами и списками фильтров.
#[allow(dead_code)]
pub fn platform_notes() -> &'static str {
    "Android WebView: shouldInterceptRequest + ServiceWorkerController.setServiceWorkerClient()."
}
