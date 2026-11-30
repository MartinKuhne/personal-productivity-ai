//! URL normalization and SSRF protection for outbound web fetches.
//!
//! Unit tests live in the sibling `security_tests.rs` sidecar.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use url::{Host, Url};

/// Maximum accepted URL byte length before rejecting as malformed.
pub const MAX_URL_LENGTH: usize = 2_048;

const BLOCKED_HOSTNAMES: &[&str] = &[
    "localhost",
    "localhost.localdomain",
    "metadata",
    "metadata.google.internal",
    "instance-data",
];

/// Structured rejection raised when a URL violates SSRF or syntax rules.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UnsafeUrlError {
    /// Machine-readable refusal code (e.g. `private_address`, `private_host`).
    pub code: &'static str,
    /// Human-readable reason explaining why the URL was refused.
    pub message: String,
}

impl UnsafeUrlError {
    /// Creates a new [`UnsafeUrlError`] with the given refusal code and message.
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for UnsafeUrlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "blocked_url ({}): {}", self.code, self.message)
    }
}

impl std::error::Error for UnsafeUrlError {}

/// Abstraction over DNS host resolution for deterministic SSRF testing.
pub trait HostResolver: Send + Sync {
    /// Resolves `host` and `port` into concrete socket addresses.
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, UnsafeUrlError>;
}

/// Production [`HostResolver`] backed by `std::net::ToSocketAddrs`.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemHostResolver;

impl HostResolver for SystemHostResolver {
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, UnsafeUrlError> {
        let addrs: Vec<SocketAddr> = (host, port)
            .to_socket_addrs()
            .map_err(|_| {
                UnsafeUrlError::new("dns_failure", format!("could not resolve host: {host}"))
            })?
            .collect();
        if addrs.is_empty() {
            return Err(UnsafeUrlError::new(
                "dns_failure",
                format!("host resolved to no addresses: {host}"),
            ));
        }
        Ok(addrs)
    }
}

/// A normalized URL together with its validated public socket addresses.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ValidatedUrl {
    /// Normalized public `http` or `https` URL with fragment removed.
    pub url: Url,
    /// Validated public socket addresses pinned for this hop (empty when private networks are allowed).
    pub resolved_addrs: Vec<SocketAddr>,
}

/// Returns `true` when `ip` is globally routable on the public internet.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    let is_unspecified_net = o[0] == 0;
    let is_rfc1918 =
        o[0] == 10 || (o[0] == 172 && (16..=31).contains(&o[1])) || (o[0] == 192 && o[1] == 168);
    // RFC 6598 Shared Address Space (CGNAT 100.64.0.0/10) is not flagged by Ipv4Addr::is_private().
    let is_cgnat = o[0] == 100 && (o[1] & 0b1100_0000) == 64;
    let is_loopback = o[0] == 127;
    let is_link_local = o[0] == 169 && o[1] == 254;
    let is_ietf_protocol = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let is_doc = (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113);
    let is_6to4_relay = o[0] == 192 && o[1] == 88 && o[2] == 99;
    let is_benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let is_multicast_or_reserved = o[0] >= 224;

    !(is_unspecified_net
        || is_rfc1918
        || is_cgnat
        || is_loopback
        || is_link_local
        || is_ietf_protocol
        || is_doc
        || is_6to4_relay
        || is_benchmark
        || is_multicast_or_reserved)
}

fn is_public_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let s = v6.segments();
    let is_unspecified = v6.is_unspecified();
    let is_loopback = v6.is_loopback();
    let is_multicast = (s[0] & 0xff00) == 0xff00;
    let is_link_local = (s[0] & 0xffc0) == 0xfe80;
    let is_unique_local = (s[0] & 0xfe00) == 0xfc00;
    let is_doc = s[0] == 0x2001 && s[1] == 0x0db8;
    let is_nat64 = s[0] == 0x0064 && s[1] == 0xff9b;
    let is_benchmark = s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0;
    let is_discard = s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0;

    !(is_unspecified
        || is_loopback
        || is_multicast
        || is_link_local
        || is_unique_local
        || is_doc
        || is_nat64
        || is_benchmark
        || is_discard)
}

/// Validates and canonicalizes an untrusted URL string without performing DNS resolution.
pub fn normalize_url(raw: &str) -> Result<Url, UnsafeUrlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_URL_LENGTH {
        return Err(UnsafeUrlError::new(
            "invalid_url",
            "URL is empty or too long",
        ));
    }

    if let Some(colon) = trimmed.find(':') {
        let before_delim = trimmed[..colon].find(['/', '?', '#']).is_none();
        if before_delim && colon > 0 {
            let scheme = &trimmed[..colon];
            if scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
                && !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
            {
                return Err(UnsafeUrlError::new(
                    "invalid_scheme",
                    "only http and https are allowed",
                ));
            }
        }
    }

    let mut parsed = Url::parse(trimmed).map_err(|err| match err {
        url::ParseError::InvalidPort => UnsafeUrlError::new("invalid_port", "invalid port"),
        _ => UnsafeUrlError::new("invalid_url", format!("invalid URL: {err}")),
    })?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(UnsafeUrlError::new(
            "invalid_scheme",
            "only http and https are allowed",
        ));
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(UnsafeUrlError::new(
            "credentials_not_allowed",
            "URLs with credentials are rejected",
        ));
    }

    if parsed.port() == Some(0) {
        return Err(UnsafeUrlError::new("invalid_port", "invalid port"));
    }

    match parsed.host() {
        None => return Err(UnsafeUrlError::new("invalid_url", "URL has no host")),
        Some(Host::Domain(domain)) => {
            let clean = domain.trim_end_matches('.').to_ascii_lowercase();
            if clean.is_empty() {
                return Err(UnsafeUrlError::new("invalid_url", "URL has no host"));
            }
            if BLOCKED_HOSTNAMES.contains(&clean.as_str())
                || clean.ends_with(".localhost")
                || clean.ends_with(".internal")
            {
                return Err(UnsafeUrlError::new(
                    "private_host",
                    "host is not routable on the public internet",
                ));
            }
            if clean != domain {
                parsed
                    .set_host(Some(&clean))
                    .map_err(|_| UnsafeUrlError::new("invalid_url", "invalid host"))?;
            }
        }
        Some(Host::Ipv4(_)) | Some(Host::Ipv6(_)) => {}
    }

    parsed.set_fragment(None);
    if parsed.path().is_empty() {
        parsed.set_path("/");
    }
    Ok(parsed)
}

/// Validates and resolves `raw`, rejecting non-public addresses unless `allow_private` is `true`.
pub fn validate_url(
    raw: &str,
    allow_private: bool,
    resolver: &dyn HostResolver,
) -> Result<ValidatedUrl, UnsafeUrlError> {
    let url = normalize_url(raw)?;
    if allow_private {
        return Ok(ValidatedUrl {
            url,
            resolved_addrs: Vec::new(),
        });
    }

    let port = url
        .port_or_known_default()
        .ok_or_else(|| UnsafeUrlError::new("invalid_port", "missing port"))?;

    match url.host() {
        Some(Host::Ipv4(v4)) => {
            let ip = IpAddr::V4(v4);
            if !is_public_ip(ip) {
                return Err(UnsafeUrlError::new(
                    "private_address",
                    format!("host resolves to non-public address: {ip}"),
                ));
            }
            Ok(ValidatedUrl {
                url,
                resolved_addrs: vec![SocketAddr::new(ip, port)],
            })
        }
        Some(Host::Ipv6(v6)) => {
            let ip = IpAddr::V6(v6);
            if !is_public_ip(ip) {
                return Err(UnsafeUrlError::new(
                    "private_address",
                    format!("host resolves to non-public address: {ip}"),
                ));
            }
            Ok(ValidatedUrl {
                url,
                resolved_addrs: vec![SocketAddr::new(ip, port)],
            })
        }
        Some(Host::Domain(host)) => {
            let addrs = resolver.resolve(host, port)?;
            if addrs.is_empty() {
                return Err(UnsafeUrlError::new(
                    "dns_failure",
                    format!("host resolved to no addresses: {host}"),
                ));
            }
            for addr in &addrs {
                if !is_public_ip(addr.ip()) {
                    return Err(UnsafeUrlError::new(
                        "private_address",
                        format!("host resolves to non-public address: {}", addr.ip()),
                    ));
                }
            }
            Ok(ValidatedUrl {
                url,
                resolved_addrs: addrs,
            })
        }
        None => Err(UnsafeUrlError::new("invalid_url", "URL has no host")),
    }
}

#[cfg(test)]
#[path = "security_tests.rs"]
mod tests;
