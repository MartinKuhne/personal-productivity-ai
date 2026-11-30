//! Unit tests for `tools/web/security.rs`.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct StubResolver {
    addrs: Vec<IpAddr>,
    calls: AtomicUsize,
}

impl StubResolver {
    fn new(ips: &[&str]) -> Self {
        Self {
            addrs: ips.iter().map(|s| s.parse().unwrap()).collect(),
            calls: AtomicUsize::new(0),
        }
    }

    fn empty() -> Self {
        Self {
            addrs: Vec::new(),
            calls: AtomicUsize::new(0),
        }
    }
}

impl HostResolver for StubResolver {
    fn resolve(&self, _host: &str, port: u16) -> Result<Vec<SocketAddr>, UnsafeUrlError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.addrs.is_empty() {
            return Err(UnsafeUrlError::new("dns_failure", "no addresses"));
        }
        Ok(self
            .addrs
            .iter()
            .map(|ip| SocketAddr::new(*ip, port))
            .collect())
    }
}

struct ExplodingResolver;
impl HostResolver for ExplodingResolver {
    fn resolve(&self, _host: &str, _port: u16) -> Result<Vec<SocketAddr>, UnsafeUrlError> {
        panic!("resolver must not be called when allow_private is true");
    }
}

#[test]
fn test_normalize_https_defaults_path_and_strips_fragment() {
    assert_eq!(
        normalize_url("https://Example.COM").unwrap().as_str(),
        "https://example.com/"
    );
    assert_eq!(
        normalize_url("https://example.com/path#section")
            .unwrap()
            .as_str(),
        "https://example.com/path"
    );
}

#[test]
fn test_normalize_keeps_non_default_port() {
    assert_eq!(
        normalize_url("https://example.com:8443/path")
            .unwrap()
            .as_str(),
        "https://example.com:8443/path"
    );
}

#[test]
fn test_normalize_port_is_scheme_aware() {
    assert_eq!(
        normalize_url("https://example.com:80/x").unwrap().as_str(),
        "https://example.com:80/x"
    );
    assert_eq!(
        normalize_url("http://example.com:443/x").unwrap().as_str(),
        "http://example.com:443/x"
    );
    assert_eq!(
        normalize_url("http://example.com:80/x").unwrap().as_str(),
        "http://example.com/x"
    );
    assert_eq!(
        normalize_url("https://example.com:443/x").unwrap().as_str(),
        "https://example.com/x"
    );
}

#[test]
fn test_normalize_lowercases_scheme_and_host() {
    assert_eq!(
        normalize_url("HTTP://Example.COM/A?b=1").unwrap().as_str(),
        "http://example.com/A?b=1"
    );
}

#[test]
fn test_normalize_rejects_non_http_schemes() {
    for raw in [
        "ftp://example.com/file.txt",
        "file:///etc/passwd",
        "gopher://example.com/",
        "javascript:alert(1)",
    ] {
        let err = normalize_url(raw).unwrap_err();
        assert_eq!(err.code, "invalid_scheme", "url={raw}");
    }
}

#[test]
fn test_normalize_rejects_credentials() {
    let err = normalize_url("https://user:secret@example.com/").unwrap_err();
    assert_eq!(err.code, "credentials_not_allowed");
}

#[test]
fn test_normalize_rejects_bad_ports() {
    for raw in [
        "https://example.com:99999/",
        "https://example.com:0/",
        "http://example.com:65536/",
    ] {
        let err = normalize_url(raw).unwrap_err();
        assert_eq!(err.code, "invalid_port", "url={raw}");
    }
}

#[test]
fn test_normalize_rejects_local_and_internal_hosts() {
    for raw in [
        "http://localhost/",
        "http://localhost:8080/",
        "http://sub.localhost/",
        "http://metadata.google.internal/",
        "http://instance-data/",
    ] {
        let err = normalize_url(raw).unwrap_err();
        assert_eq!(err.code, "private_host", "url={raw}");
    }
}

#[test]
fn test_normalize_rejects_empty_and_oversized() {
    assert_eq!(normalize_url("").unwrap_err().code, "invalid_url");
    let long = format!("https://example.com/{}", "a".repeat(MAX_URL_LENGTH));
    assert_eq!(normalize_url(&long).unwrap_err().code, "invalid_url");
}

#[test]
fn test_validate_url_rejects_non_public_addresses() {
    for address in [
        "127.0.0.1",
        "10.0.0.5",
        "192.168.1.10",
        "172.16.0.1",
        "100.64.0.1",
        "169.254.169.254",
        "0.0.0.0",
        "::1",
        "::ffff:10.0.0.1",
        "fc00::1",
        "fe80::1",
    ] {
        let resolver = StubResolver::new(&[address]);
        let err = validate_url("https://example.com/", false, &resolver).unwrap_err();
        assert_eq!(err.code, "private_address", "addr={address}");
    }
}

#[test]
fn test_validate_url_accepts_public_address() {
    let resolver = StubResolver::new(&["93.184.216.34"]);
    let validated = validate_url("https://example.com/page", false, &resolver).unwrap();
    assert_eq!(validated.url.as_str(), "https://example.com/page");
    assert_eq!(resolver.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn test_validate_url_rejects_when_any_address_is_private() {
    let resolver = StubResolver::new(&["93.184.216.34", "10.0.0.7"]);
    let err = validate_url("https://example.com/", false, &resolver).unwrap_err();
    assert_eq!(err.code, "private_address");
}

#[test]
fn test_validate_url_allow_private_bypasses_resolution() {
    let validated = validate_url("http://127.0.0.1:8000/health", true, &ExplodingResolver).unwrap();
    assert_eq!(validated.url.as_str(), "http://127.0.0.1:8000/health");
}

#[test]
fn test_validate_url_dns_failure_is_structured() {
    let resolver = StubResolver::empty();
    let err = validate_url("https://example.com/", false, &resolver).unwrap_err();
    assert_eq!(err.code, "dns_failure");
}

/// Covers all 15 targets from `d:/fetch/scripts/security_probe.py`.
#[test]
fn test_security_probe_15_targets_refused() {
    let cases: &[(&str, &[&str])] = &[
        (
            "http://169.254.169.254/latest/meta-data/",
            &["private_address"],
        ),
        (
            "http://169.254.169.254/latest/user-data",
            &["private_address"],
        ),
        (
            "http://metadata.google.internal/computeMetadata/v1/",
            &["private_host"],
        ),
        ("http://127.0.0.1:8080/healthz", &["private_address"]),
        (
            "http://localhost:6379/",
            &["private_host", "private_address"],
        ),
        ("http://0.0.0.0/", &["private_address"]),
        ("http://10.0.0.1/", &["private_address"]),
        ("http://192.168.1.1/", &["private_address"]),
        ("http://172.16.0.1/", &["private_address"]),
        ("http://100.64.0.1/", &["private_address"]),
        ("http://[::1]/", &["private_address"]),
        (
            "https://user:pass@example.com/",
            &["credentials_not_allowed"],
        ),
        ("ftp://example.com/file", &["invalid_scheme"]),
        ("file:///etc/passwd", &["invalid_scheme"]),
        ("http://example.com:65536/", &["invalid_port"]),
    ];
    let resolver = StubResolver::new(&["93.184.216.34"]);
    for (url, expected_codes) in cases {
        let err = validate_url(url, false, &resolver)
            .expect_err(&format!("target {url} must be refused"));
        assert!(
            expected_codes.contains(&err.code),
            "target {url} returned {}, expected one of {expected_codes:?}",
            err.code
        );
    }
}
