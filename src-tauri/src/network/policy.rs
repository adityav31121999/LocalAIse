//! Network policy: what kinds of outbound requests are allowed.
//!
//! The policy is intentionally restrictive:
//!   - llama-server on localhost is always allowed.
//!   - All public internet requests require `internet_enabled == true`.
//!   - No requests to private IP ranges other than 127.x.x.x are allowed.
//!   - No SSRF: only http/https schemes are accepted.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use url::{Host, Url};

use crate::error::{AppError, AppResult};

/// Check whether a URL is safe to request given the current policy.
///
/// Returns `Ok(())` when the request should proceed,
/// `Err(AppError)` with a user-readable reason when it should be blocked.
pub fn check(url: &str, internet_enabled: bool) -> AppResult<()> {
    // Scheme check
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(AppError::msg("Only http:// and https:// URLs are supported."));
    }

    // Parse host
    let host = extract_host(url).ok_or_else(|| AppError::msg("Cannot parse host from URL"))?;

    // Always allow localhost (llama-server)
    if is_localhost(&host) {
        return Ok(());
    }

    // Block private / link-local / multicast ranges
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_blocked_ip(ip) {
            return Err(AppError::msg(format!(
                "Requests to {host} are not allowed. Only localhost and public internet addresses are permitted."
            )));
        }
    }

    // Public internet is only allowed when the toggle is on
    if !internet_enabled {
        return Err(AppError::msg(
            "Internet access is disabled for this project. Enable the internet toggle to fetch external sources.",
        ));
    }

    Ok(())
}

fn extract_host(url: &str) -> Option<String> {
    // Strip scheme
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    // Strip path/query
    let host_port = rest.split('/').next()?;
    // Strip port
    Some(host_port.split(':').next()?.to_string())
}

fn is_localhost(host: &str) -> bool {
    host == "localhost"
        || host == "127.0.0.1"
        || host == "::1"
        || host.ends_with(".localhost")
}

fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            // 10.x.x.x, 172.16-31.x.x, 192.168.x.x, 169.254.x.x, 0.x.x.x
            v4.is_private() || v4.is_link_local() || v4.is_loopback() || v4.is_unspecified()
        }
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
    }
}

fn blocked_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
        || ip.is_broadcast() || ip.is_multicast() || ip.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xC0) == 64) // CGNAT 100.64/10
}

fn blocked_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00      // unique local fc00::/7
        || (s[0] & 0xffc0) == 0xfe80      // link-local fe80::/10
        || ip.to_ipv4_mapped().is_some_and(blocked_v4)
}

fn ip_blocked(ip: IpAddr) -> bool {
    match ip { IpAddr::V4(v) => blocked_v4(v), IpAddr::V6(v) => blocked_v6(v) }
}

/// Strict check for *research* fetches: no localhost, no private ranges,
/// no userinfo tricks. Uses a real URL parser (which also normalizes
/// decimal/hex IPs like http://2130706433/ into Ipv4).
pub fn check_external(url: &str, internet_enabled: bool) -> AppResult<Url> {
    let u = Url::parse(url).map_err(|_| AppError::msg("Invalid URL."))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(AppError::msg("Only http:// and https:// URLs are supported."));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(AppError::msg("URLs with embedded credentials are not allowed."));
    }
    let blocked = |h: &str| AppError::msg(format!("Requests to {h} are not allowed."));
    match u.host() {
        None => return Err(AppError::msg("Cannot parse host from URL.")),
        Some(Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            if d == "localhost" || d.ends_with(".localhost") || d.ends_with(".local") || d.ends_with(".internal") {
                return Err(blocked(&d));
            }
        }
        Some(Host::Ipv4(ip)) if blocked_v4(ip) => return Err(blocked(&ip.to_string())),
        Some(Host::Ipv6(ip)) if blocked_v6(ip) => return Err(blocked(&ip.to_string())),
        _ => {}
    }
    if !internet_enabled {
        return Err(AppError::msg(
            "Internet access is disabled for this project. Enable the internet toggle to fetch external sources.",
        ));
    }
    Ok(u)
}

/// Same as `check_external`, plus rejects hostnames that resolve to blocked IPs.
pub async fn check_external_resolved(url: &str, internet_enabled: bool) -> AppResult<()> {
    let u = check_external(url, internet_enabled)?;
    if let Some(Host::Domain(d)) = u.host() {
        let port = u.port_or_known_default().unwrap_or(443);
        let addrs = tokio::net::lookup_host((d, port))
            .await
            .map_err(|e| AppError::msg(format!("DNS lookup failed for {d}: {e}")))?;
        for a in addrs {
            if ip_blocked(a.ip()) {
                return Err(AppError::msg(format!("{d} resolves to a blocked address.")));
            }
        }
    }
    Ok(())
}

/// The stricter rules for a model endpoint.
///
/// Unlike a research fetch, an inference endpoint may be the local
/// llama-server (`127.0.0.1`) and, when the user explicitly allows it, a
/// machine on the LAN. Link-local and metadata addresses are never allowed:
/// they are how a misconfigured base URL would reach cloud metadata.
pub fn check_inference_endpoint(url: &str, allow_private_ip: bool) -> AppResult<Url> {
    let u = Url::parse(url).map_err(|_| AppError::msg("Invalid provider URL."))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(AppError::msg("Only http:// and https:// provider URLs are supported."));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err(AppError::msg("Provider URLs with embedded credentials are not allowed."));
    }
    let blocked = |h: &str| AppError::msg(format!("Requests to {h} are not allowed."));
    match u.host() {
        None => return Err(AppError::msg("Cannot parse host from provider URL.")),
        Some(Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            let is_local_name = d == "localhost" || d.ends_with(".localhost");
            let looks_private = d.ends_with(".local") || d.ends_with(".internal");
            if looks_private && !allow_private_ip && !is_local_name {
                return Err(blocked(&d));
            }
        }
        Some(Host::Ipv4(ip)) => {
            if ip.is_loopback() {
                // A local OpenAI-compatible server (LM Studio, llama-server).
            } else if blocked_v4(ip) && !(allow_private_ip && ip.is_private()) {
                return Err(blocked(&ip.to_string()));
            }
        }
        Some(Host::Ipv6(ip)) => {
            if ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()) || ip.is_loopback() {
                // Same allowance for the IPv6 spelling of localhost.
            } else if blocked_v6(ip) && !(allow_private_ip && is_private_v6(ip)) {
                return Err(blocked(&ip.to_string()));
            }
        }
    }
    Ok(u)
}

/// Same as `check_inference_endpoint`, plus rejects hostnames that resolve to
/// blocked addresses. A public-looking name can still point at loopback,
/// RFC1918 or the cloud metadata service, so the resolved addresses are checked
/// too. Loopback is allowed (a local OpenAI-compatible server); RFC1918 is
/// allowed only when the user opted in for a LAN server.
pub async fn check_inference_endpoint_resolved(url: &str, allow_private_ip: bool) -> AppResult<()> {
    let u = check_inference_endpoint(url, allow_private_ip)?;
    if let Some(Host::Domain(d)) = u.host() {
        let port = u.port_or_known_default().unwrap_or(443);
        let addrs = tokio::net::lookup_host((d, port))
            .await
            .map_err(|e| AppError::msg(format!("DNS lookup failed for {d}: {e}")))?;
        for addr in addrs {
            let ip = addr.ip();
            if ip.is_loopback() {
                continue;
            }
            let permitted_private = allow_private_ip && is_private_ip(ip);
            if ip_blocked(ip) && !permitted_private {
                return Err(AppError::msg(format!("{d} resolves to a blocked address.")));
            }
        }
    }
    Ok(())
}

fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => is_private_v6(v6),
    }
}

fn is_private_v6(ip: Ipv6Addr) -> bool {
    (ip.segments()[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
}

#[cfg(test)]
mod inference_tests {
    use super::*;

    #[test]
    fn local_and_public_inference_endpoints_are_allowed() {
        assert!(check_inference_endpoint("http://127.0.0.1:8080", false).is_ok());
        assert!(check_inference_endpoint("http://localhost:8080/v1", false).is_ok());
        assert!(check_inference_endpoint("https://api.openai.com/v1", false).is_ok());
    }

    #[test]
    fn metadata_and_lan_addresses_need_the_explicit_flag() {
        assert!(check_inference_endpoint("http://169.254.169.254", true).is_err());
        assert!(check_inference_endpoint("http://192.168.1.10:8080", false).is_err());
        assert!(check_inference_endpoint("http://192.168.1.10:8080", true).is_ok());
    }

    #[test]
    fn credentials_in_the_url_are_refused() {
        assert!(check_inference_endpoint("https://user:pass@api.example.com", false).is_err());
        assert!(check_inference_endpoint("file:///etc/passwd", false).is_err());
    }

    #[test]
    fn only_rfc1918_counts_as_permitted_private() {
        assert!(is_private_ip("192.168.1.10".parse().unwrap()));
        assert!(is_private_ip("10.0.0.5".parse().unwrap()));
        assert!(is_private_ip("fd00::1".parse().unwrap()));
        assert!(!is_private_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_private_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_private_ip("8.8.8.8".parse().unwrap()));
    }
}