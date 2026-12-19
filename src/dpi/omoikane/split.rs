use crate::storage::{DpiHttpMode, DpiTlsMode};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

/// Находит смещение имени хоста (SNI) внутри TLS ClientHello, если буфер похож на ClientHello.
pub fn find_sni_offset(buf: &[u8]) -> Option<usize> {
    // TLS record: ContentType=0x16 (Handshake), Version=0x03xx, Length (2 байта)
    if buf.len() < 43 || buf[0] != 0x16 || buf[1] != 0x03 {
        return None;
    }
    // HandshakeType=0x01 (ClientHello)
    if buf[5] != 0x01 {
        return None;
    }

    let mut pos = 5 + 4 + 2 + 32; // header + version + random
    if pos >= buf.len() {
        return None;
    }

    // Session ID
    let sid_len = buf[pos] as usize;
    pos = pos.checked_add(1 + sid_len)?;
    if pos + 2 > buf.len() {
        return None;
    }

    // Cipher Suites
    let cs_len = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
    pos = pos.checked_add(2 + cs_len)?;
    if pos >= buf.len() {
        return None;
    }

    // Compression Methods
    let cm_len = buf[pos] as usize;
    pos = pos.checked_add(1 + cm_len)?;
    if pos + 2 > buf.len() {
        return None;
    }

    // Extensions
    let ext_total = u16::from_be_bytes([buf[pos], buf[pos + 1]]) as usize;
    pos += 2;
    let ext_end = pos.saturating_add(ext_total).min(buf.len());

    while pos + 4 <= ext_end {
        let ext_type = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let ext_len = u16::from_be_bytes([buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if ext_type == 0x0000 {
            // server_name extension
            let sni_start = pos + 5;
            if sni_start < ext_end {
                return Some(sni_start);
            }
        }
        pos = pos.checked_add(ext_len)?;
    }

    None
}

/// Отправляет первый пакет TLS ClientHello с учетом выбранной стратегии фрагментации.
pub async fn write_tls_fragmented(
    stream: &mut TcpStream,
    data: &[u8],
    mode: DpiTlsMode,
) -> std::io::Result<()> {
    let split_at = match mode {
        DpiTlsMode::None => None,
        DpiTlsMode::Sni => find_sni_offset(data).map(|idx| idx.saturating_add(1).min(data.len())),
        DpiTlsMode::Random => {
            if data.len() > 16 {
                // Детерминированное псевдослучайное смещение внутри заголовка без внешней зависимости rand.
                let seed = data.len() ^ (data.get(11).copied().unwrap_or(3) as usize);
                Some(5 + (seed % (data.len().min(64) - 6).max(1)))
            } else {
                None
            }
        }
    };

    if let Some(idx) = split_at {
        if idx > 0 && idx < data.len() {
            stream.write_all(&data[..idx]).await?;
            stream.flush().await?;
            stream.write_all(&data[idx..]).await?;
            return stream.flush().await;
        }
    }

    stream.write_all(data).await?;
    stream.flush().await
}

/// Отправляет первый HTTP-запрос с опциональным разделением строки заголовка.
pub async fn write_http_fragmented(
    stream: &mut TcpStream,
    data: &[u8],
    mode: DpiHttpMode,
) -> std::io::Result<()> {
    if mode == DpiHttpMode::Fragment && data.len() > 12 {
        let split_at = 3.min(data.len() - 1);
        stream.write_all(&data[..split_at]).await?;
        stream.flush().await?;
        stream.write_all(&data[split_at..]).await?;
        return stream.flush().await;
    }
    stream.write_all(data).await?;
    stream.flush().await
}
