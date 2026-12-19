pub mod dns;
pub mod policy;
pub mod proxy;
pub mod split;

use crate::storage::{DpiDnsMode, DpiHttpMode, DpiTlsMode};
use policy::DpiPolicy;
use tokio::net::TcpListener;
use tokio::sync::watch;

/// In-process прокси на базе архитектуры `Ave-Sergeev/Omoikane` (Apache-2.0).
/// Работает на свободном порту `127.0.0.1` строго внутри процесса браузера
/// и не изменяет системный прокси Windows.
pub struct OmoikaneInstance {
    port: u16,
    shutdown_tx: watch::Sender<bool>,
}

impl OmoikaneInstance {
    /// Запускает локальный слушатель на `127.0.0.1:0` (свободный порт ОС).
    pub async fn start(
        tls_mode: DpiTlsMode,
        http_mode: DpiHttpMode,
        dns_mode: DpiDnsMode,
        whitelist: Vec<String>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|err| format!("Не удалось открыть локальный порт Omoikane: {err}"))?;
        let port = listener
            .local_addr()
            .map_err(|err| format!("Не удалось определить порт Omoikane: {err}"))?
            .port();

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let policy = DpiPolicy::new(tls_mode, http_mode, whitelist);

        tokio::spawn(async move {
            proxy::run_proxy_loop(listener, policy, dns_mode, shutdown_rx).await;
        });

        Ok(Self { port, shutdown_tx })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn stop(self) {
        let _ = self.shutdown_tx.send(true);
    }
}

impl Drop for OmoikaneInstance {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}
