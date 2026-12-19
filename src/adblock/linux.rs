/// Задел под Linux (WebKitGTK).
///
/// Архитектурный план порта:
/// - Компилировать списки в `WebKitUserContentFilterStore`.
/// - Учитывать лимит WebKit: до 150 000 правил на один JSON-файл
///   (нарезать фильтры на чанки с повторением правил-исключений).
/// - Перехватывать сигнал `permission-request` и отклонять `WebKitNotificationPermissionRequest`.
#[allow(dead_code)]
pub fn platform_notes() -> &'static str {
    "Linux WebKitGTK: WebKitUserContentFilterStore (лимит 150 000 правил на файл) + отказ WebKitNotificationPermissionRequest."
}
