/// Классификация ввода пользователя в адресной строке.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddressInput {
    Empty,
    BangGoogle(String),
    BangYandex(String),
    Url(String),
    Search(String),
}

/// Разбирает строку из адресного поля: пустой ввод, !g, !y, URL или поисковый запрос.
pub fn parse_address_input(raw: &str) -> AddressInput {
    let input = raw.trim();
    if input.is_empty() {
        return AddressInput::Empty;
    }

    if let Some(q) = input.strip_prefix("!g ").map(str::trim) {
        if !q.is_empty() {
            return AddressInput::BangGoogle(q.to_string());
        }
    }
    if let Some(q) = input.strip_prefix("!y ").map(str::trim) {
        if !q.is_empty() {
            return AddressInput::BangYandex(q.to_string());
        }
    }

    if looks_like_url(input) {
        AddressInput::Url(normalize_url(input))
    } else {
        AddressInput::Search(input.to_string())
    }
}

pub fn looks_like_url(input: &str) -> bool {
    if input.contains(' ') {
        return false;
    }
    if input.starts_with("http://") || input.starts_with("https://") {
        return true;
    }
    if input.starts_with("localhost") || input.starts_with("127.0.0.1") {
        return true;
    }
    let parts: Vec<&str> = input.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|p| !p.is_empty())
        && parts.last().is_some_and(|t| t.len() >= 2)
}

pub fn normalize_url(input: &str) -> String {
    if input.starts_with("http://") || input.starts_with("https://") {
        input.to_string()
    } else if input.starts_with("localhost") || input.starts_with("127.0.0.1") {
        format!("http://{input}")
    } else {
        format!("https://{input}")
    }
}

/// Извлекает домен (host без порта) из URL в нижнем регистре.
pub fn extract_domain(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    without_scheme
        .split('/')
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Проверяет, совпадает ли домен URL со списком исключений (поддерживает поддомены).
pub fn domain_in_whitelist(url: &str, whitelist: &[String]) -> bool {
    let host = extract_domain(url);
    if host.is_empty() {
        return false;
    }
    whitelist.iter().any(|entry| {
        let e = entry.trim().to_ascii_lowercase();
        !e.is_empty() && (host == e || host.ends_with(&format!(".{e}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bangs_urls_and_queries() {
        assert_eq!(parse_address_input("   "), AddressInput::Empty);
        assert_eq!(
            parse_address_input("!g rust wry"),
            AddressInput::BangGoogle("rust wry".to_string())
        );
        assert_eq!(
            parse_address_input("!y погода"),
            AddressInput::BangYandex("погода".to_string())
        );
        assert_eq!(
            parse_address_input("example.com"),
            AddressInput::Url("https://example.com".to_string())
        );
        assert_eq!(
            parse_address_input("localhost:8080"),
            AddressInput::Url("http://localhost:8080".to_string())
        );
        assert_eq!(
            parse_address_input("как собрать rust"),
            AddressInput::Search("как собрать rust".to_string())
        );
    }

    #[test]
    fn whitelist_matches_exact_and_subdomains() {
        let list = vec!["bank.ru".to_string()];
        assert!(domain_in_whitelist("https://bank.ru/login", &list));
        assert!(domain_in_whitelist("https://online.bank.ru/", &list));
        assert!(!domain_in_whitelist("https://notbank.ru/", &list));
    }
}
