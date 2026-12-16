//! Resolve the effective proxy for one request URL.
//!
//! `ureq`'s built-in Windows proxy handling reads `ProxyServer` from the
//! registry and blindly prepends `http://`, so a value that already carries a
//! scheme (`http://127.0.0.1:8889`) turns into `http://http://...`. It also
//! cannot match Windows `ProxyOverride` patterns such as `127.*.*.*`, which
//! wrongly sends local API traffic through the proxy. This module reads the
//! registry itself, normalizes the server value and applies Windows-style
//! wildcard bypass rules per target host.

use std::env;

use url::Url;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::HSTRING;

use super::ProxySetting;

const INTERNET_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
const ENV_PROXY_VARS: [&str; 6] = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
];

pub(crate) struct ResolvedProxy {
    pub proxy: Option<ureq::Proxy>,
    /// Describes the effective proxy so the agent cache rebuilds when the
    /// system proxy settings change at runtime.
    pub key: String,
}

pub(crate) fn resolve_proxy(setting: &ProxySetting, url: &str) -> ResolvedProxy {
    match setting {
        ProxySetting::None => direct(),
        ProxySetting::Manual(spec) => proxy_for_spec(spec, &format!("manual:{spec}")),
        ProxySetting::System => resolve_system_proxy(url),
    }
}

fn direct() -> ResolvedProxy {
    ResolvedProxy {
        proxy: None,
        key: "direct".to_string(),
    }
}

fn proxy_for_spec(spec: &str, key: &str) -> ResolvedProxy {
    match ureq::Proxy::new(spec) {
        Ok(proxy) => ResolvedProxy {
            proxy: Some(proxy),
            key: format!("proxy:{key}"),
        },
        Err(err) => {
            tracing::warn!("invalid proxy {spec}: {err}");
            direct()
        }
    }
}

fn resolve_system_proxy(url: &str) -> ResolvedProxy {
    let host = url_host(url);
    if let Some((_, spec)) = env_proxy() {
        let bypass = env_no_proxy();
        if host.as_deref().is_some_and(|host| bypassed(&bypass, host)) {
            return direct();
        }
        return proxy_for_spec(&spec, &format!("env:{spec}|{}", bypass.join(",")));
    }

    let Some(host) = host else {
        return direct();
    };
    let Some((enabled, server, mut bypass)) = read_internet_settings() else {
        return direct();
    };
    if !enabled {
        return direct();
    }
    bypass.extend(env_no_proxy());
    if bypassed(&bypass, &host) {
        return direct();
    }
    let Some(server) = server else {
        return direct();
    };
    let Some(selected) = select_proxy_server(&server, &url_scheme(url)) else {
        return direct();
    };
    let Some(spec) = normalize_proxy_uri(&selected) else {
        return direct();
    };
    proxy_for_spec(&spec, &format!("system:{spec}"))
}

fn env_proxy() -> Option<(&'static str, String)> {
    for name in ENV_PROXY_VARS {
        if let Ok(value) = env::var(name) {
            let value = value.trim();
            if !value.is_empty() {
                return Some((name, value.to_string()));
            }
        }
    }
    None
}

fn env_no_proxy() -> Vec<String> {
    for name in ["NO_PROXY", "no_proxy"] {
        if let Ok(value) = env::var(name) {
            return value
                .split(',')
                .map(|entry| entry.trim().to_string())
                .filter(|entry| !entry.is_empty())
                .collect();
        }
    }
    Vec::new()
}

fn read_internet_settings() -> Option<(bool, Option<String>, Vec<String>)> {
    let enabled = reg_dword("ProxyEnable") == Some(1);
    let server = reg_string("ProxyServer");
    let bypass = reg_string("ProxyOverride")
        .map(|value| {
            value
                .split(';')
                .map(|entry| entry.trim().to_string())
                .filter(|entry| !entry.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some((enabled, server, bypass))
}

fn reg_string(name: &str) -> Option<String> {
    let key = HSTRING::from(INTERNET_SETTINGS);
    let name = HSTRING::from(name);
    let mut size = 0u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status.0 != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize / 2).max(1)];
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if status.0 != 0 {
        return None;
    }
    let end = buffer
        .iter()
        .position(|value| *value == 0)
        .unwrap_or(buffer.len());
    String::from_utf16(&buffer[..end]).ok()
}

fn reg_dword(name: &str) -> Option<u32> {
    let key = HSTRING::from(INTERNET_SETTINGS);
    let name = HSTRING::from(name);
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    (status.0 == 0).then_some(value)
}

fn url_host(url: &str) -> Option<String> {
    let host = Url::parse(url).ok()?.host_str()?.to_string();
    Some(
        host.trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase(),
    )
}

fn url_scheme(url: &str) -> String {
    Url::parse(url)
        .ok()
        .map(|parsed| parsed.scheme().to_string())
        .unwrap_or_else(|| "http".to_string())
}

/// Pick the server entry for the request scheme from `ProxyServer`. Windows
/// stores either a single `host:port` or protocol-specific pairs such as
/// `http=host:port;https=host:port`.
fn select_proxy_server(raw: &str, scheme: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    if !raw.contains('=') {
        return Some(raw.to_string());
    }
    let mut http = None;
    let mut https = None;
    let mut other = None;
    let mut socks = None;
    for part in raw.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "http" => http = Some(value.to_string()),
            "https" => https = Some(value.to_string()),
            "socks" => socks = Some(value.to_string()),
            _ if other.is_none() => other = Some(value.to_string()),
            _ => {}
        }
    }
    let chosen = if scheme.eq_ignore_ascii_case("https") {
        https.or(http).or(other)
    } else {
        http.or(https).or(other)
    };
    if chosen.is_none() && socks.is_some() {
        tracing::warn!("Windows SOCKS proxy settings are not supported; connecting directly");
    }
    chosen
}

fn normalize_proxy_uri(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches('"');
    if raw.is_empty() {
        return None;
    }
    if raw.contains("://") {
        Some(raw.to_string())
    } else {
        Some(format!("http://{raw}"))
    }
}

fn bypassed(patterns: &[String], host: &str) -> bool {
    let host = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    patterns
        .iter()
        .any(|pattern| bypass_pattern_matches(pattern, &host))
}

fn bypass_pattern_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.trim().trim_matches('"');
    if pattern.is_empty() {
        return false;
    }
    if pattern.eq_ignore_ascii_case("<local>") {
        return !host.contains('.') && !host.contains(':');
    }
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix('.') {
        let suffix = suffix.to_ascii_lowercase();
        return !suffix.is_empty() && host.ends_with(&format!(".{suffix}"));
    }
    wildcard_match(&pattern.to_ascii_lowercase(), host)
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star = None;
    let mut star_text = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some(pi);
            star_text = ti;
            pi += 1;
        } else if let Some(star_index) = star {
            star_text += 1;
            ti = star_text;
            pi = star_index + 1;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_registry_proxy_with_existing_scheme() {
        let selected = select_proxy_server("http://127.0.0.1:8889", "http").unwrap();
        let uri = normalize_proxy_uri(&selected).unwrap();
        assert_eq!(uri, "http://127.0.0.1:8889");
        let proxy = ureq::Proxy::new(&uri).unwrap();
        assert_eq!(proxy.host(), "127.0.0.1");
        assert_eq!(proxy.port(), 8889);
    }

    #[test]
    fn selects_protocol_specific_proxy_server() {
        let raw = "http=127.0.0.1:8889;https=127.0.0.1:9999";
        assert_eq!(
            normalize_proxy_uri(&select_proxy_server(raw, "http").unwrap()).unwrap(),
            "http://127.0.0.1:8889"
        );
        assert_eq!(
            normalize_proxy_uri(&select_proxy_server(raw, "https").unwrap()).unwrap(),
            "http://127.0.0.1:9999"
        );
    }

    #[test]
    fn matches_windows_wildcard_bypass_entries() {
        let patterns: Vec<String> = [
            "localhost",
            "127.*.*.*",
            "192.168.*.*",
            "*.example.cn",
            "<local>",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert!(bypassed(&patterns, "127.0.0.1"));
        assert!(bypassed(&patterns, "192.168.1.20"));
        assert!(bypassed(&patterns, "www.example.cn"));
        assert!(bypassed(&patterns, "localhost"));
        assert!(bypassed(&patterns, "intranet"));
        assert!(!bypassed(&patterns, "example.com"));
        assert!(!bypassed(&patterns, "10.0.0.1"));
    }

    #[test]
    fn manual_proxy_resolves_host_and_port() {
        let resolved = resolve_proxy(
            &ProxySetting::Manual("http://127.0.0.1:8889".to_string()),
            "http://127.0.0.1/musicnew/apis/local/local.php",
        );
        let proxy = resolved.proxy.expect("proxy");
        assert_eq!(proxy.host(), "127.0.0.1");
        assert_eq!(proxy.port(), 8889);
    }
}
