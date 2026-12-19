# expa

Ультралегкий браузер на Rust (архитектура Axiom + Omoikane, MVP под Windows x64 с платформенными швами под Linux и Android). Без Tauri, Node.js, React, Vite, VPN-библиотек, расширений Firefox и C/Go-бинарников DPI в базовой сборке.

## Состав проекта

- `src/main.rs`: single-instance mutex на Windows, главный цикл `tao = "0.38.0"`, Tokio runtime, старт `DpiManager` до создания первого `msedgewebview2.exe`.
- `src/app.rs`: состояние приложения, обработка команд, маршрутизация задач.
- `src/ipc.rs`: типизированный протокол UI <-> Rust с проверкой размеров, URL и доменов.
- `src/ui_host.rs`: раздача локальной статики `ui/` по схеме `app://` со строгим CSP.
- `src/storage.rs`: атомарные локальные `settings.json`, `bookmarks.json`, `history.json`, `downloads.json` (без секретных ключей).
- `src/tabs/`: жизненный цикл вкладок, дочерние `wry = "0.58.2"` WebView, горячие клавиши, `NewWindowRequested` (OAuth-попапы разрешены), загрузки, сессия `session.json` и сон по простою (5 мин / 1 мин при нехватке ОЗУ + исключения).
- `src/search/`: DuckDuckGo HTML/Lite с кэшем TTL, очистка `uddg=`, шорткаты `!g` / `!y` и запуск Chrome/Яндекс через реестр Windows (`open::that` как fallback).
- `src/ai/`: OpenAI-совместимый SSE-стрим (BYOK), ключ хранится только в Windows Credential Manager (`keyring-core` + `windows-native-keyring-store`), пересказ открытой страницы.
- `src/adblock/`: `adblock = "0.13.6"` (`ruadlist+easylist.txt` + `easyprivacy.txt` + пресеты куки без дублирования), `brave/adblock-resources`, `cosmetic.js` (`Notification` deny, снятие `scroll-lock`, `MutationObserver`), COM-хуки WebView2 (`WebResourceRequested`, `PermissionRequested -> Deny`) и заделы `linux.rs` / `android.rs`.
- `src/dpi/`: встроенный in-process прокси на базе `Ave-Sergeev/Omoikane` (`127.0.0.1:0`, без правки системного прокси Windows, белый список доменов, автооткат `sni -> random`, DoH JSON + системный DNS) и опциональный каркас `dpi-sonic` (`by-sonic/sonicdpi`).
- `crates/ui-wasm/`: тонкий UI-слой на Rust (`wasm32-unknown-unknown`, `wasm-bindgen = "0.2.130"`) с оптимизированной пружинной физикой `millkivey/apple-buttons`.
- `ui/`: минимальный статический HTML/CSS-каркас в матовом графите.
- `scripts/measure.ps1`: замер веса `expa.exe`, `ui_wasm_bg.wasm` и суммарного ОЗУ с `msedgewebview2.exe`.

## Сборка (Windows x64, Rust >= 1.92)

```powershell
rustup target add wasm32-unknown-unknown
cargo build -p ui-wasm --target wasm32-unknown-unknown --release
wasm-bindgen target\wasm32-unknown-unknown\release\ui_wasm.wasm --out-dir ui --target web --no-typescript
cargo build --release
```

Опциональная сборка с каркасом `SonicDPI` (требует UAC и `WinDivert 2.2.2` под `LGPL-3`/`GPL-2`):

```powershell
cargo build --release --features dpi-sonic
```

Замер веса и памяти (при запущенном браузере):

```powershell
powershell -ExecutionPolicy Bypass -File scripts\measure.ps1
```

## Горячие клавиши

- `Ctrl+T`: новая вкладка
- `Ctrl+W`: закрыть вкладку
- `Ctrl+L`: фокус на адресной строке
- `Ctrl+Tab`: переключение на следующую вкладку
- `Ctrl+F`: поиск по странице
- `F5`: обновить страницу

## Честные ограничения MVP

- `Omoikane` работает только внутри браузера без прав администратора и драйверов, но как user-space прокси может быть слабее пакетных движков и не заменяет VPN (не обходит блокировки по IP или региону).
- Серверная вклейка видеорекламы и быстро меняющиеся анти-адблок скрипты иногда прорываются до обновления списков.
- Все данные хранятся локально; телеметрии, аккаунтов и облачной синхронизации нет.

## Лицензии

Код проекта: `MIT` (`LICENSE`). Подробная атрибуция всех использованных библиотек, списков и методологий находится в файле `NOTICE`.
