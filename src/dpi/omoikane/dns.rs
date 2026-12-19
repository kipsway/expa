use crate::storage::DpiDnsMode;
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const DNS_TIMEOUT: Duration = Duration::from_secs(4);
const DNS_CACHE_TTL: Duration = Duration::from_secs(120);
const DOH_ENDPOINTS: &[&str] = &[
    "https://cloudflare-dns.com/dns-query",
    "https://dns.google/resolve",
];

static DNS_CACHE: OnceLock<Mutex<HashMap<String, (IpAddr, Instant)>>> = OnceLock::new();
static DOH_CLIENT: OnceLock<Client> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<String, (IpAddr, Instant)>> {
    DNS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn doh_client() -> &'static Client {
    DOH_CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(DNS_TIMEOUT)
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

/// Резолвер DNS для `Omoikane`.
/// - Для IP-литералов и `localhost` возвращает адрес сразу.
/// - Для `Doh` / `Doh3` использует DoH JSON (`application/dns-json`) с кэшем TTL 120 с
///   и безопасным fallback на системный DNS ОС.
/// - Для `System` / `Plain` / `Dot` / `Doq` использует системный резолвер ОС
///   (без дополнительных тяжелых TLS/QUIC DNS-крейтов в MVP).
pub async fn resolve_host(host: &str, port: u16, mode: DpiDnsMode) -> std::io::Result<SocketAddr> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(SocketAddr::new(ip, port));
    }

    if host.eq_ignore_ascii_case("localhost") {
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }

    if matches!(mode, DpiDnsMode::Doh | DpiDnsMode::Doh3) {
        if let Some(ip) = get_cached_ip(host) {
            return Ok(SocketAddr::new(ip, port));
        }
        if let Some(ip) = query_doh_json(host).await {
            put_cached_ip(host, ip);
            return Ok(SocketAddr::new(ip, port));
        }
    }

    let mut addrs = tokio::net::lookup_host((host, port)).await?;
    addrs.next().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Не удалось разрешить адрес хоста: {host}"),
        )
    })
}

fn get_cached_ip(host: &str) -> Option<IpAddr> {
    let key = host.to_ascii_lowercase();
    let guard = cache().lock().ok()?;
    let (ip, ts) = guard.get(&key)?;
    if ts.elapsed() <= DNS_CACHE_TTL {
        Some(*ip)
    } else {
        None
    }
}

fn put_cached_ip(host: &str, ip: IpAddr) {
    let key = host.to_ascii_lowercase();
    if let Ok(mut guard) = cache().lock() {
        if guard.len() >= 256 {
            guard.retain(|_, (_, ts)| ts.elapsed() <= DNS_CACHE_TTL);
        }
        guard.insert(key, (ip, Instant::now()));
    }
}

async fn query_doh_json(host: &str) -> Option<IpAddr> {
    for endpoint in DOH_ENDPOINTS {
        let Ok(resp) = doh_client()
            .get(*endpoint)
            .query(&[("name", host), ("type", "A")])
            .header("accept", "application/dns-json")
            .send()
            .await
        else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Ok(json) = resp.json::<Value>().await else {
            continue;
        };
        let Some(answers) = json.get("Answer").and_then(Value::as_array) else {
            continue;
        };
        for ans in answers {
            // Record type 1 = A (IPv4).
            if ans.get("type").and_then(Value::as_u64) == Some(1) {
                if let Some(data) = ans.get("data").and_then(Value::as_str) {
                    if let Ok(ip) = data.parse::<IpAddr>() {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}
