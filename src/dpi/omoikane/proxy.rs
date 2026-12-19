use crate::dpi::omoikane::dns::resolve_host;
use crate::dpi::omoikane::policy::DpiPolicy;
use crate::dpi::omoikane::split::{write_http_fragmented, write_tls_fragmented};
use crate::storage::{DpiDnsMode, DpiTlsMode};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const FIRST_PACKET_TIMEOUT: Duration = Duration::from_secs(4);

/// Основной цикл явного локального HTTP/HTTPS-прокси (только на `127.0.0.1`).
/// Не изменяет системные настройки прокси Windows.
pub async fn run_proxy_loop(
    listener: TcpListener,
    policy: DpiPolicy,
    dns_mode: DpiDnsMode,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((client, _addr)) => {
                        let p = policy.clone();
                        tokio::spawn(async move {
                            let _ = handle_client(client, p, dns_mode).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        }
    }
}

async fn handle_client(
    mut client: TcpStream,
    policy: DpiPolicy,
    dns_mode: DpiDnsMode,
) -> std::io::Result<()> {
    let mut header_buf = vec![0u8; 8192];
    let n = client.read(&mut header_buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req_bytes = &header_buf[..n];
    let req_str = String::from_utf8_lossy(req_bytes);
    let first_line = req_str.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    if method.eq_ignore_ascii_case("CONNECT") {
        let (host, port) = parse_host_port(target, 443);
        handle_connect_tunnel(client, &host, port, &policy, dns_mode).await
    } else {
        let (host, port) = extract_http_host(target, &req_str);
        if host.is_empty() {
            return Ok(());
        }
        let addr = resolve_host(&host, port, dns_mode).await?;
        let mut upstream =
            tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await??;
        let http_mode = policy.effective_http_mode(&host);
        write_http_fragmented(&mut upstream, req_bytes, http_mode).await?;
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        Ok(())
    }
}

async fn handle_connect_tunnel(
    mut client: TcpStream,
    host: &str,
    port: u16,
    policy: &DpiPolicy,
    dns_mode: DpiDnsMode,
) -> std::io::Result<()> {
    let addr = resolve_host(host, port, dns_mode).await?;
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;

    // Читаем первый пакет (TLS ClientHello), чтобы уметь сделать повтор при RST/таймауте.
    let mut hello_buf = vec![0u8; 4096];
    let hello_len = match tokio::time::timeout(FIRST_PACKET_TIMEOUT, client.read(&mut hello_buf))
        .await
    {
        Ok(Ok(n)) if n > 0 => n,
        _ => return Ok(()),
    };
    let hello = &hello_buf[..hello_len];

    let initial_mode = policy.effective_tls_mode(host);
    let upstream = try_connect_with_hello(addr, hello, initial_mode).await;

    let mut active_upstream = match upstream {
        Ok(stream) => stream,
        Err(_first_err) if policy.record_tls_failure(host, initial_mode) => {
            // Прозрачный однократный повтор в режиме random при сбросе в режиме sni.
            try_connect_with_hello(addr, hello, DpiTlsMode::Random).await?
        }
        Err(err) => return Err(err),
    };

    let _ = tokio::io::copy_bidirectional(&mut client, &mut active_upstream).await;
    Ok(())
}

async fn try_connect_with_hello(
    addr: std::net::SocketAddr,
    hello: &[u8],
    mode: DpiTlsMode,
) -> std::io::Result<TcpStream> {
    let mut upstream = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await??;
    let _ = upstream.set_nodelay(true);
    write_tls_fragmented(&mut upstream, hello, mode).await?;
    Ok(upstream)
}

fn parse_host_port(target: &str, default_port: u16) -> (String, u16) {
    if let Some((h, p)) = target.rsplit_once(':') {
        if let Ok(port) = p.parse::<u16>() {
            return (h.trim_matches(['[', ']']).to_string(), port);
        }
    }
    (target.trim_matches(['[', ']']).to_string(), default_port)
}

fn extract_http_host(target: &str, raw_req: &str) -> (String, u16) {
    if let Some(rest) = target.strip_prefix("http://") {
        let host_port = rest.split('/').next().unwrap_or("");
        return parse_host_port(host_port, 80);
    }
    for line in raw_req.lines().skip(1) {
        if line.len() > 5 && line[..5].eq_ignore_ascii_case("host:") {
            return parse_host_port(line[5..].trim(), 80);
        }
    }
    (String::new(), 80)
}
