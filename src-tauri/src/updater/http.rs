use std::time::Duration;

use reqwest::redirect::Policy;

pub(crate) fn parse_windows_proxy_for_https(raw: &str) -> Option<String> {
    let mut https_candidate: Option<String> = None;
    let mut fallback_candidate: Option<String> = None;

    for token in raw.split([';', ',']) {
        let entry = token.trim();
        if entry.is_empty() || entry.eq_ignore_ascii_case("DIRECT") {
            continue;
        }

        let (scheme, proxy_proto, host_port) = if let Some((k, v)) = entry.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            // Windows per-scheme ProxyServer entries like "https=127.0.0.1:7890"
            // describe an HTTP CONNECT proxy unless an explicit scheme is included.
            (Some(key), "http://", v.trim())
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(entry, "PROXY ") {
            (Some("http".to_string()), "http://", rest.trim())
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(entry, "HTTPS ") {
            (Some("https".to_string()), "https://", rest.trim())
        } else if let Some(rest) = strip_prefix_ignore_ascii_case(entry, "HTTP ") {
            (Some("http".to_string()), "http://", rest.trim())
        } else if strip_prefix_ignore_ascii_case(entry, "SOCKS").is_some() {
            continue;
        } else {
            (None, "http://", entry)
        };

        if host_port.is_empty() {
            continue;
        }
        if matches!(scheme.as_deref(), Some(s) if s.starts_with("socks")) {
            continue;
        }

        let normalized = if host_port.starts_with("http://") || host_port.starts_with("https://") {
            host_port.to_string()
        } else if host_port.contains("://") {
            // reqwest in this crate is built without SOCKS proxy support.
            continue;
        } else {
            format!("{proxy_proto}{host_port}")
        };

        if scheme.as_deref() == Some("https") {
            https_candidate = Some(normalized);
            break;
        }
        if fallback_candidate.is_none() {
            fallback_candidate = Some(normalized);
        }
    }

    https_candidate.or(fallback_candidate)
}

fn strip_prefix_ignore_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    value
        .get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &value[prefix.len()..])
}

fn has_env_proxy() -> bool {
    const KEYS: [&str; 6] = [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ];
    KEYS.iter()
        .any(|key| std::env::var_os(key).is_some_and(|val| !val.is_empty()))
}

#[cfg(windows)]
fn normalize_windows_bypass(raw: &str) -> Option<String> {
    let entries: Vec<&str> = raw
        .split([';', ','])
        .map(str::trim)
        .filter(|entry| !entry.is_empty() && !entry.eq_ignore_ascii_case("<local>"))
        .collect();
    (!entries.is_empty()).then(|| entries.join(","))
}

#[cfg(windows)]
fn resolve_windows_pac_proxy_sync(target_url: &str) -> Option<(String, Option<String>)> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpGetIEProxyConfigForCurrentUser, WinHttpGetProxyForUrl,
        WinHttpOpen, WINHTTP_ACCESS_TYPE_NAMED_PROXY, WINHTTP_ACCESS_TYPE_NO_PROXY,
        WINHTTP_AUTOPROXY_AUTO_DETECT, WINHTTP_AUTOPROXY_CONFIG_URL, WINHTTP_AUTOPROXY_OPTIONS,
        WINHTTP_AUTO_DETECT_TYPE_DHCP, WINHTTP_AUTO_DETECT_TYPE_DNS_A,
        WINHTTP_CURRENT_USER_IE_PROXY_CONFIG, WINHTTP_PROXY_INFO,
    };

    unsafe fn pwstr_to_string(ptr: *mut u16) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let text = std::ffi::OsString::from_wide(std::slice::from_raw_parts(ptr, len))
            .to_string_lossy()
            .into_owned();
        let trimmed = text.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    unsafe fn free_pwstr(ptr: *mut u16) {
        if !ptr.is_null() {
            let _ = GlobalFree(ptr as _);
        }
    }

    if has_env_proxy() {
        return None;
    }

    unsafe {
        let mut ie_cfg = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
        if WinHttpGetIEProxyConfigForCurrentUser(&mut ie_cfg) == 0 {
            return None;
        }

        let auto_detect = ie_cfg.fAutoDetect != 0;
        let auto_config_url = pwstr_to_string(ie_cfg.lpszAutoConfigUrl);
        let static_proxy = pwstr_to_string(ie_cfg.lpszProxy);
        let static_bypass = pwstr_to_string(ie_cfg.lpszProxyBypass);

        free_pwstr(ie_cfg.lpszAutoConfigUrl);
        free_pwstr(ie_cfg.lpszProxy);
        free_pwstr(ie_cfg.lpszProxyBypass);

        // If a static proxy is configured, reqwest already reads it directly, unless
        // a caller falls back here for PAC/WPAD scripts.
        if let Some(proxy_str) = static_proxy {
            return parse_windows_proxy_for_https(&proxy_str)
                .map(|url| (url, static_bypass.as_deref().and_then(normalize_windows_bypass)));
        }

        if auto_config_url.is_none() && !auto_detect {
            return None;
        }

        let agent: Vec<u16> = std::ffi::OsStr::new("BD2ModManager")
            .encode_wide()
            .chain(Some(0))
            .collect();
        let session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_NO_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            return None;
        }

        let url_wide: Vec<u16> = std::ffi::OsStr::new(target_url)
            .encode_wide()
            .chain(Some(0))
            .collect();
        let pac_wide: Option<Vec<u16>> = auto_config_url.as_deref().map(|pac| {
            std::ffi::OsStr::new(pac)
                .encode_wide()
                .chain(Some(0))
                .collect()
        });

        let mut options = WINHTTP_AUTOPROXY_OPTIONS {
            fAutoLogonIfChallenged: 1,
            ..Default::default()
        };
        if let Some(ref pac) = pac_wide {
            options.dwFlags = WINHTTP_AUTOPROXY_CONFIG_URL;
            options.lpszAutoConfigUrl = pac.as_ptr();
        } else {
            options.dwFlags = WINHTTP_AUTOPROXY_AUTO_DETECT;
            options.dwAutoDetectFlags =
                WINHTTP_AUTO_DETECT_TYPE_DHCP | WINHTTP_AUTO_DETECT_TYPE_DNS_A;
        }

        let mut proxy_info = WINHTTP_PROXY_INFO::default();
        let ok = WinHttpGetProxyForUrl(session, url_wide.as_ptr(), &mut options, &mut proxy_info);
        let _ = WinHttpCloseHandle(session);

        let resolved = if ok != 0 && proxy_info.dwAccessType == WINHTTP_ACCESS_TYPE_NAMED_PROXY {
            let proxy_str = pwstr_to_string(proxy_info.lpszProxy);
            let bypass_str = pwstr_to_string(proxy_info.lpszProxyBypass);
            proxy_str
                .as_deref()
                .and_then(parse_windows_proxy_for_https)
                .map(|url| (url, bypass_str.as_deref().and_then(normalize_windows_bypass)))
        } else {
            None
        };

        free_pwstr(proxy_info.lpszProxy);
        free_pwstr(proxy_info.lpszProxyBypass);

        resolved
    }
}

#[cfg(not(windows))]
fn resolve_windows_pac_proxy_sync(_target_url: &str) -> Option<(String, Option<String>)> {
    None
}

async fn resolve_system_proxy(target_url: &str) -> Option<(String, Option<String>)> {
    if has_env_proxy() {
        return None;
    }
    let url = target_url.to_string();
    tokio::task::spawn_blocking(move || resolve_windows_pac_proxy_sync(&url))
        .await
        .ok()
        .flatten()
}

pub async fn build_github_client(
    target_url: &str,
    connect_timeout: Duration,
    read_timeout: Option<Duration>,
    total_timeout: Option<Duration>,
    redirect_policy: Option<Policy>,
) -> Result<reqwest::Client, reqwest::Error> {
    let mut builder = reqwest::Client::builder()
        .user_agent("BD2ModManager")
        .connect_timeout(connect_timeout);

    if let Some(read_timeout) = read_timeout {
        builder = builder.read_timeout(read_timeout);
    }
    if let Some(total_timeout) = total_timeout {
        builder = builder.timeout(total_timeout);
    }
    if let Some(policy) = redirect_policy {
        builder = builder.redirect(policy);
    }

    if let Some((proxy_url, bypass)) = resolve_system_proxy(target_url).await {
        if let Ok(mut proxy) = reqwest::Proxy::all(&proxy_url) {
            if let Some(bypass) = bypass.as_deref() {
                proxy = proxy.no_proxy(reqwest::NoProxy::from_string(bypass));
            }
            builder = builder.proxy(proxy);
        }
    }

    builder.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_proxy_strings_for_https() {
        assert_eq!(
            parse_windows_proxy_for_https("127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_for_https("PROXY 127.0.0.1:7890; DIRECT").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_for_https("http=127.0.0.1:7890;https=127.0.0.1:7891").as_deref(),
            Some("http://127.0.0.1:7891")
        );
        assert_eq!(
            parse_windows_proxy_for_https("HTTPS proxy.local:8443; PROXY 127.0.0.1:7890").as_deref(),
            Some("https://proxy.local:8443")
        );
        assert_eq!(
            parse_windows_proxy_for_https("socks=127.0.0.1:1080;http=127.0.0.1:7890").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert_eq!(
            parse_windows_proxy_for_https("DIRECT"),
            None
        );
        assert_eq!(
            parse_windows_proxy_for_https("SOCKS 127.0.0.1:1080"),
            None
        );
    }
}
