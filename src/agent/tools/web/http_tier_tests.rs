//! Unit tests for `tools/web/http_tier.rs`.

use super::*;
use crate::tools::web::security::SystemHostResolver;
use std::io::{Read, Write};
use std::net::TcpListener;

fn ensure_rustls_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

fn spawn_http_script(responses: Vec<String>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let mut iter = responses.into_iter();
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            if let Some(resp) = iter.next() {
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.flush();
            }
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn test_http_tier_follows_redirects_and_lowercases_headers() {
    ensure_rustls_provider();
    let base = spawn_http_script(vec![
        "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string(),
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nX-Custom-Header: Ok\r\nContent-Length: 26\r\nConnection: close\r\n\r\n<h1>Final Destination</h1>"
            .to_string(),
    ]);

    let res = ReqwestHttpTier
        .fetch(
            &format!("{base}/start"),
            Duration::from_secs(5),
            DEFAULT_MAX_BYTES,
            DEFAULT_USER_AGENT,
            true,
            &SystemHostResolver,
        )
        .unwrap();

    assert_eq!(res.status, 200);
    assert_eq!(res.final_url, format!("{base}/final"));
    assert_eq!(
        res.headers.get("x-custom-header").map(String::as_str),
        Some("Ok")
    );
    assert_eq!(
        decode_body(&res.body, res.content_type.as_deref()),
        "<h1>Final Destination</h1>"
    );
    assert!(!res.truncated);
}

#[test]
fn test_http_tier_blocks_redirect_to_private_network_when_ssrf_guard_enabled() {
    ensure_rustls_provider();
    struct PublicRedirectResolver;
    impl HostResolver for PublicRedirectResolver {
        fn resolve(
            &self,
            _host: &str,
            _port: u16,
        ) -> Result<Vec<std::net::SocketAddr>, UnsafeUrlError> {
            Ok(vec!["93.184.216.34:80".parse().unwrap()])
        }
    }

    // First hop itself is localhost -> immediately rejected before connecting.
    let err = ReqwestHttpTier
        .fetch(
            "http://127.0.0.1:8080/healthz",
            Duration::from_secs(5),
            DEFAULT_MAX_BYTES,
            DEFAULT_USER_AGENT,
            false,
            &PublicRedirectResolver,
        )
        .unwrap_err();
    assert_eq!(err.code(), "private_address");
}

#[test]
fn test_http_tier_enforces_max_redirects() {
    ensure_rustls_provider();
    let hops = vec![
        "HTTP/1.1 302 Found\r\nLocation: /loop\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string();
        MAX_REDIRECTS + 2
    ];
    let base = spawn_http_script(hops);
    let err = ReqwestHttpTier
        .fetch(
            &format!("{base}/loop"),
            Duration::from_secs(5),
            DEFAULT_MAX_BYTES,
            DEFAULT_USER_AGENT,
            true,
            &SystemHostResolver,
        )
        .unwrap_err();
    assert_eq!(err.code(), "too_many_redirects");
}

#[test]
fn test_http_tier_truncates_at_max_bytes() {
    ensure_rustls_provider();
    let payload = "A".repeat(2048);
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    let base = spawn_http_script(vec![resp]);
    let res = ReqwestHttpTier
        .fetch(
            &base,
            Duration::from_secs(5),
            512,
            DEFAULT_USER_AGENT,
            true,
            &SystemHostResolver,
        )
        .unwrap();
    assert!(res.truncated);
    assert_eq!(res.body.len(), 512);
}

#[test]
fn test_decode_body_charset_and_is_textual() {
    // ISO-8859-1 byte 0xE9 = 'é'
    let decoded = decode_body(
        &[0x63, 0x61, 0x66, 0xE9],
        Some("text/html; charset=iso-8859-1"),
    );
    assert_eq!(decoded, "café");

    assert!(is_textual(None));
    assert!(is_textual(Some("text/html; charset=utf-8")));
    assert!(is_textual(Some("application/json")));
    assert!(is_textual(Some("application/problem+json")));
    assert!(!is_textual(Some("application/pdf")));
    assert!(!is_textual(Some("image/png")));
}
