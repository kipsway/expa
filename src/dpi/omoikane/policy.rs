use crate::storage::{DpiHttpMode, DpiTlsMode};
use crate::tabs::bar::domain_in_whitelist;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Политика обхода DPI на уровне доменов (наши доработки поверх Omoikane).
#[derive(Debug, Clone)]
pub struct DpiPolicy {
    pub tls_mode: DpiTlsMode,
    pub http_mode: DpiHttpMode,
    pub whitelist: Vec<String>,
    /// Кэш рабочей стратегии по домену (например, после автоотката `sni -> random`).
    learned_tls: Arc<Mutex<HashMap<String, DpiTlsMode>>>,
}

impl DpiPolicy {
    pub fn new(tls_mode: DpiTlsMode, http_mode: DpiHttpMode, whitelist: Vec<String>) -> Self {
        Self {
            tls_mode,
            http_mode,
            whitelist,
            learned_tls: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Проверяет, нужно ли пропускать домен напрямую без фрагментации.
    pub fn is_whitelisted(&self, host: &str) -> bool {
        if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" {
            return true;
        }
        domain_in_whitelist(host, &self.whitelist)
    }

    /// Возвращает эффективную стратегию TLS для домена (с учетом кэша автопереключения).
    pub fn effective_tls_mode(&self, host: &str) -> DpiTlsMode {
        if self.is_whitelisted(host) {
            return DpiTlsMode::None;
        }
        if let Ok(guard) = self.learned_tls.lock() {
            if let Some(mode) = guard.get(&host.to_ascii_lowercase()) {
                return *mode;
            }
        }
        self.tls_mode
    }

    /// Возвращает эффективную стратегию HTTP для домена.
    pub fn effective_http_mode(&self, host: &str) -> DpiHttpMode {
        if self.is_whitelisted(host) {
            return DpiHttpMode::None;
        }
        self.http_mode
    }

    /// Автопереключение `sni -> random` при сбросе соединения (RST) или таймауте.
    /// Возвращает `true`, если стоит повторить попытку в режиме `random`.
    pub fn record_tls_failure(&self, host: &str, attempted: DpiTlsMode) -> bool {
        if attempted != DpiTlsMode::Sni {
            return false;
        }
        if let Ok(mut guard) = self.learned_tls.lock() {
            guard.insert(host.to_ascii_lowercase(), DpiTlsMode::Random);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitelist_bypasses_fragmentation() {
        let p = DpiPolicy::new(DpiTlsMode::Sni, DpiHttpMode::Fragment, vec!["sber.ru".into()]);
        assert_eq!(p.effective_tls_mode("localhost"), DpiTlsMode::None);
        assert_eq!(p.effective_tls_mode("online.sber.ru"), DpiTlsMode::None);
        assert_eq!(p.effective_http_mode("online.sber.ru"), DpiHttpMode::None);
        assert_eq!(p.effective_tls_mode("example.org"), DpiTlsMode::Sni);
    }

    #[test]
    fn sni_failure_falls_back_to_random_once() {
        let p = DpiPolicy::new(DpiTlsMode::Sni, DpiHttpMode::Fragment, Vec::new());
        assert!(p.record_tls_failure("example.org", DpiTlsMode::Sni));
        assert_eq!(p.effective_tls_mode("example.org"), DpiTlsMode::Random);
        assert!(!p.record_tls_failure("example.org", DpiTlsMode::Random));
    }
}
