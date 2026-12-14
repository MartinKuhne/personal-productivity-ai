//! Unit tests for `tools/web/search.rs`.

use super::*;

fn spawn_mock_server(body: impl Into<String>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body_str = body.into();
    let response_str = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        body_str.len(),
        body_str
    );
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            use std::io::{Read, Write};
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response_str.as_bytes());
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    });
    format!("http://127.0.0.1:{}", port)
}

fn ensure_rustls_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// `tool_web_search` renders every hit with its title, url and content, and a
/// result set that fits on one page always reports the final-page hint.
#[test]
fn test_tool_web_search_renders_hits_and_reports_the_final_page() {
    type SearchCase<'a> = (
        &'a str,
        serde_json::Value,
        usize,
        &'a [&'a str],
        Option<&'a str>,
    );
    let cases: Vec<SearchCase<'_>> = vec![
        (
            "one hit is rendered in full",
            serde_json::json!({
                "results": [
                    {
                        "title": "Test Title",
                        "url": "https://test.com",
                        "content": "Test content"
                    }
                ]
            }),
            1,
            &["Test Title", "https://test.com", "Test content"],
            None,
        ),
        (
            "an empty result set reports the sentinel",
            serde_json::json!({ "results": [] }),
            0,
            &["No results found."],
            Some("No results found."),
        ),
    ];
    for (label, mock_json, expected_total, expected_parts, expected_exact) in cases {
        let cache = crate::tools::registry::cache::ToolCache::new();
        ensure_rustls_provider();
        let server_url = spawn_mock_server(mock_json.to_string());
        let result = tool_web_search(
            &server_url,
            Some("test query"),
            None,
            &cache,
            &crate::utils::uuid::SystemUuidGenerator,
        )
        .unwrap();

        for part in expected_parts {
            assert!(
                result.results.contains(part),
                "case '{label}': expected the result text to contain {part:?}, got: {}",
                result.results
            );
        }
        if let Some(exact) = expected_exact {
            assert_eq!(result.results, exact, "case '{label}': full result text");
        }
        assert_eq!(result.total, expected_total, "case '{label}'");
        assert!(
            result.cursor.is_none(),
            "case '{label}': a single-page result must omit the cursor"
        );
        assert_eq!(
            result.hint.as_deref(),
            Some("Final page."),
            "case '{label}'"
        );
    }
}

#[test]
fn test_tool_web_search_cursor_pagination_32_page_size() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();
    let total = 70;
    let results: Vec<serde_json::Value> = (1..=total)
        .map(|i| {
            serde_json::json!({
                "title": format!("Title {}", i),
                "url": format!("https://example.com/{}", i),
                "content": format!("Content for result {}", i),
            })
        })
        .collect();
    let mock_json = serde_json::json!({ "results": results });
    let server_url = spawn_mock_server(mock_json.to_string());

    // Page 1
    let page1 = tool_web_search(
        &server_url,
        Some("q"),
        None,
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert_eq!(page1.total, 70);
    assert!(page1.cursor.is_some());
    assert!(page1.hint.is_none());
    let cursor1 = page1.cursor.unwrap();

    // Page 2
    let page2 = tool_web_search(
        &server_url,
        None,
        Some(cursor1),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert_eq!(page2.total, 70);
    assert!(page2.cursor.is_some());
    assert!(page2.hint.is_none());
    let cursor2 = page2.cursor.unwrap();

    // Page 3 (final)
    let page3 = tool_web_search(
        &server_url,
        None,
        Some(cursor2),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert_eq!(page3.total, 70);
    assert!(page3.cursor.is_none());
    assert_eq!(page3.hint.as_deref(), Some("Final page."));
}

#[test]
fn test_tool_web_search_invalid_json() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    ensure_rustls_provider();
    let server_url = spawn_mock_server("invalid json");
    let result = tool_web_search(
        &server_url,
        Some("test query"),
        None,
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    );
    assert!(result.is_err());
}

#[test]
fn test_tool_web_search_uses_cursor_and_ignores_query() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    let uuid = crate::utils::uuid::SystemUuidGenerator;
    let items: Vec<String> = (0..70).map(|i| format!("result {i}")).collect();
    let first_page = cache.web_search_sessions.create_session(items, &uuid);
    let cursor = first_page.cursor.expect("session should have cursor");

    let res = tool_web_search(
        "http://127.0.0.1:1",
        Some("fresh query to ignore"),
        Some(cursor),
        &cache,
        &uuid,
    )
    .expect("tool_web_search with cursor should succeed and ignore query");
    assert_eq!(res.count, 32);
    assert_eq!(res.total, 70);
}

#[test]
fn test_tool_web_search_rejects_missing_query_and_cursor() {
    let cache = crate::tools::registry::cache::ToolCache::new();
    let err = tool_web_search(
        "http://127.0.0.1:1",
        None,
        None,
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap_err();
    assert!(err.contains("Give `query`"), "unexpected error: {err}");
}
