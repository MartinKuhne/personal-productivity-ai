//! Unit tests for `tools/web/fetch.rs` (two-tier retrieval, clock split, doc quality, and honest error contract).

use super::*;
use crate::tools::browser_runner::tests::MockBrowserRunner;
use crate::tools::web::http_tier::HttpTierError;
use crate::tools::web::security::{HostResolver, UnsafeUrlError};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};

fn spawn_mock_server(body: impl Into<String>) -> String {
    spawn_mock_http_response(200, "text/html; charset=utf-8", body)
}

fn spawn_mock_http_response(status: u16, content_type: &str, body: impl Into<String>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let body_str = body.into();
    let reason = match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Status",
    };
    let response_str = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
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

fn local_test_config() -> AgentConfig {
    let mut cfg = AgentConfig::default();
    cfg.web_fetch_allow_private_networks = true;
    cfg
}

fn local_test_options() -> WebFetchOptions {
    WebFetchOptions {
        allow_private_networks: true,
        ..WebFetchOptions::default()
    }
}

struct PublicStubResolver;
impl HostResolver for PublicStubResolver {
    fn resolve(&self, _host: &str, port: u16) -> Result<Vec<SocketAddr>, UnsafeUrlError> {
        Ok(vec![SocketAddr::new(
            "93.184.216.34".parse().unwrap(),
            port,
        )])
    }
}

struct StubHttpTier {
    status: u16,
    body: String,
    content_type: Option<String>,
    headers: HashMap<String, String>,
    fail_err: Option<HttpTierError>,
    was_called: AtomicBool,
}

impl StubHttpTier {
    fn ok(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: body.into(),
            content_type: Some("text/html; charset=utf-8".to_string()),
            headers: HashMap::new(),
            fail_err: None,
            was_called: AtomicBool::new(false),
        }
    }

    fn err(err: HttpTierError) -> Self {
        Self {
            status: 0,
            body: String::new(),
            content_type: None,
            headers: HashMap::new(),
            fail_err: Some(err),
            was_called: AtomicBool::new(false),
        }
    }
}

impl HttpTier for StubHttpTier {
    fn fetch(
        &self,
        url: &str,
        _timeout: Duration,
        _max_bytes: usize,
        _user_agent: &str,
        _allow_private: bool,
        _resolver: &dyn HostResolver,
    ) -> Result<RawHttpResponse, HttpTierError> {
        self.was_called.store(true, Ordering::SeqCst);
        if let Some(ref e) = self.fail_err {
            return Err(e.clone());
        }
        Ok(RawHttpResponse {
            status: self.status,
            redirects: 0,
            final_url: url.to_string(),
            headers: self.headers.clone(),
            body: self.body.as_bytes().to_vec(),
            content_type: self.content_type.clone(),
            truncated: false,
        })
    }
}

fn rich_body(prefix_html: &str) -> String {
    format!(
        "<html><body>{prefix_html}{}</body></html>",
        "<p>Substantial editorial article paragraph with meaningful readable content.</p>"
            .repeat(20)
    )
}

#[test]
fn test_tool_web_fetch_mock() {
    let cache = ToolCache::new();
    ensure_rustls_provider();
    let server_url = spawn_mock_server("<html><body><h1>Hello World</h1></body></html>");
    let input = crate::tools::dtos::WebFetchInput {
        url: Some(server_url.clone()),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let mock_uuid = uuid::Uuid::nil();
    let result = tool_web_fetch_with_config(
        &input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::FixedUuidGenerator::new(mock_uuid),
    )
    .unwrap();
    assert!(result.content.contains("Hello") || result.content.contains("World"));
    assert!(result.total_lines > 0);
    assert!(cache.web_documents.get(&format!("{server_url}/")).is_some());
}

#[test]
fn test_tool_web_fetch_refuses_loopback_by_default() {
    let cache = ToolCache::new();
    let input = crate::tools::dtos::WebFetchInput {
        url: Some("http://127.0.0.1:8080/secret".to_string()),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let err = tool_web_fetch(&input, &cache, &crate::utils::uuid::SystemUuidGenerator).unwrap_err();
    assert!(err.contains("private_address"), "unexpected err: {err}");
    assert!(
        cache
            .web_documents
            .get(&"http://127.0.0.1:8080/secret".to_string())
            .is_none()
    );
}

#[test]
fn test_tool_web_fetch_error() {
    let cache = ToolCache::new();
    ensure_rustls_provider();
    let input = crate::tools::dtos::WebFetchInput {
        url: Some("http://127.0.0.1:1".to_string()),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let result = tool_web_fetch_with_config(
        &input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    );
    assert!(result.is_err());
}

#[test]
fn test_tool_web_fetch_pagination() {
    let cache = ToolCache::new();
    ensure_rustls_provider();
    let html =
        "<html><body><p>line1</p><p>line2</p><p>line3</p><p>line4</p><p>line5</p></body></html>";
    let server_url = spawn_mock_server(html);
    let input = crate::tools::dtos::WebFetchInput {
        url: Some(server_url),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let result = tool_web_fetch_with_config(
        &input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(result.total_lines >= 3);
    assert!(result.content.lines().count() > 0);
    assert!(result.cursor.is_some() || result.hint.is_some());
    assert!(!result.from_cache);
}

#[test]
fn test_tool_web_fetch_cursor_pagination() {
    let cache = ToolCache::new();
    ensure_rustls_provider();
    let mut html = String::from("<html><body>");
    for i in 0..150 {
        html.push_str(&format!("<p>line{}</p>", i));
    }
    html.push_str("</body></html>");
    let server_url = spawn_mock_server(html);

    let first_input = crate::tools::dtos::WebFetchInput {
        url: Some(server_url),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let first = tool_web_fetch_with_config(
        &first_input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(!first.from_cache);
    assert!(first.hint.is_none());
    assert!(first.cursor.is_some());
    let cursor = first.cursor.clone().unwrap();

    let second_input = crate::tools::dtos::WebFetchInput {
        url: None,
        headers: false,
        force_refetch: false,
        cursor: Some(cursor),
    };
    let second = tool_web_fetch(
        &second_input,
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(second.from_cache);
    assert_eq!(second.total_lines, first.total_lines);

    let first_page_lines: Vec<&str> = first.content.lines().filter(|l| !l.is_empty()).collect();
    let second_page_lines: Vec<&str> = second.content.lines().filter(|l| !l.is_empty()).collect();
    let last_n: usize = first_page_lines
        .last()
        .unwrap()
        .strip_prefix("line")
        .and_then(|n| n.parse().ok())
        .unwrap();
    let next_n: usize = second_page_lines
        .first()
        .unwrap()
        .strip_prefix("line")
        .and_then(|n| n.parse().ok())
        .unwrap();
    assert_eq!(next_n, last_n + 1);
}

#[test]
fn test_tool_web_fetch_headers_cache_and_force_refetch() {
    let cache = ToolCache::new();
    ensure_rustls_provider();
    let server_url = spawn_mock_server("<html><body><h1>Test</h1></body></html>");
    let input = crate::tools::dtos::WebFetchInput {
        url: Some(server_url.clone()),
        headers: true,
        force_refetch: false,
        cursor: None,
    };
    let first = tool_web_fetch_with_config(
        &input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(!first.from_cache);
    assert!(first.response_headers.unwrap().contains_key("content-type"));

    let second = tool_web_fetch_with_config(
        &input,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(second.from_cache);
    assert_eq!(first.content, second.content);

    let forced = crate::tools::dtos::WebFetchInput {
        url: Some(server_url),
        headers: false,
        force_refetch: true,
        cursor: None,
    };
    let third = tool_web_fetch_with_config(
        &forced,
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(!third.from_cache);
}

#[test]
fn test_tool_web_fetch_escalates_js_shell_to_browser_and_caches() {
    let cache = ToolCache::new();
    let mut headers = HashMap::new();
    headers.insert("server".to_string(), "mock-chrome".to_string());

    let http_tier = StubHttpTier::ok(
        200,
        "<html><body><div id='app'></div><script>hydrate()</script></body></html>",
    );
    let mut runner = MockBrowserRunner::new().with_html(rich_body(
        "<h1>Hydrated by Client JS</h1><p>Dynamic Content</p>",
    ));
    runner.return_headers = headers;

    let input = crate::tools::dtos::WebFetchInput {
        url: Some("https://example.com/spa".to_string()),
        headers: true,
        force_refetch: false,
        cursor: None,
    };

    let first = tool_web_fetch_with_tiers(
        &input,
        &WebFetchOptions::default(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
        &http_tier,
        None,
        Some(&runner),
        &PublicStubResolver,
    )
    .unwrap();

    assert!(first.content.contains("Hydrated by Client JS"));
    assert!(first.content.contains("Dynamic Content"));
    assert!(!first.from_cache);
    assert_eq!(
        first.response_headers.unwrap().get("server").unwrap(),
        "mock-chrome"
    );
    assert!(http_tier.was_called.load(Ordering::SeqCst));
    assert!(runner.was_called.load(Ordering::SeqCst));

    // Cache hit bypasses both HTTP and browser tiers.
    http_tier.was_called.store(false, Ordering::SeqCst);
    runner.was_called.store(false, Ordering::SeqCst);
    let second = tool_web_fetch_with_tiers(
        &input,
        &WebFetchOptions::default(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
        &http_tier,
        None,
        Some(&runner),
        &PublicStubResolver,
    )
    .unwrap();
    assert!(second.from_cache);
    assert!(!http_tier.was_called.load(Ordering::SeqCst));
    assert!(!runner.was_called.load(Ordering::SeqCst));
}

#[test]
fn test_tool_web_fetch_escalates_403_stub_to_browser_and_succeeds() {
    let cache = ToolCache::new();
    let http_tier = StubHttpTier::ok(403, "<html><body>stub</body></html>");
    let runner = MockBrowserRunner::new()
        .with_status(Some(200))
        .with_html(rich_body("<h1>Real Article After 403</h1>"));

    let report = fetch_url_detailed(
        "https://example.com/article",
        &WebFetchOptions::default(),
        &http_tier,
        None,
        Some(&runner),
        &PublicStubResolver,
        Some(Arc::clone(&cache.browser_state)),
    )
    .unwrap();

    assert_eq!(report.tier, FetchTier::Browser);
    assert_eq!(report.status, Some(200));
    assert!(report.markdown.contains("Real Article After 403"));
}

#[test]
fn test_tool_web_fetch_keeps_tier1_when_browser_returns_worse_wall() {
    let cache = ToolCache::new();
    let tier1_html = format!(
        "<html><head><title>Laptop Deals</title></head><body><div class=\"cf-chl\"></div>{}</body></html>",
        "<p>Daily deals on laptops, memory drives and storage, printers and ink.</p>".repeat(60)
    );
    let http_tier = StubHttpTier::ok(200, tier1_html);
    let runner = MockBrowserRunner::new()
        .with_status(Some(403))
        .with_html("<html><body><h1>Error Page | eBay</h1></body></html>");

    let report = fetch_url_detailed(
        "https://example.com/deals",
        &WebFetchOptions::default(),
        &http_tier,
        None,
        Some(&runner),
        &PublicStubResolver,
        Some(Arc::clone(&cache.browser_state)),
    )
    .unwrap();

    assert_eq!(report.tier, FetchTier::Http);
    assert_eq!(report.status, Some(200));
    assert!(report.markdown.contains("Daily deals on laptops"));
}

#[test]
fn test_tool_web_fetch_reports_honest_errors_and_never_caches_walls() {
    let cache = ToolCache::new();
    let http_tier = StubHttpTier::ok(
        403,
        "<html><head><title>Just a moment...</title></head><body>cf-chl</body></html>",
    );
    let runner = MockBrowserRunner::new()
        .with_status(Some(403))
        .with_html("<html><head><title>Just a moment...</title></head><body>cf-chl</body></html>");

    let input = crate::tools::dtos::WebFetchInput {
        url: Some("https://example.com/wall".to_string()),
        headers: false,
        force_refetch: false,
        cursor: None,
    };
    let err = tool_web_fetch_with_tiers(
        &input,
        &WebFetchOptions::default(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
        &http_tier,
        None,
        Some(&runner),
        &PublicStubResolver,
    )
    .unwrap_err();
    assert!(err.contains("cloudflare_challenge"), "err={err}");
    assert!(err.contains("403"), "err={err}");
    assert!(
        cache
            .web_documents
            .get(&"https://example.com/wall".to_string())
            .is_none(),
        "blocked response must never be cached"
    );

    // Tier 1 timeout escalates to Tier 2 browser and succeeds when browser renders content.
    let timeout_http = StubHttpTier::err(HttpTierError::Timeout("slow loris".to_string()));
    let good_runner = MockBrowserRunner::new()
        .with_status(Some(200))
        .with_html(rich_body("<h1>Recovered After HTTP Timeout</h1>"));
    let recovered = fetch_url_detailed(
        "https://example.com/slow",
        &WebFetchOptions::default(),
        &timeout_http,
        None,
        Some(&good_runner),
        &PublicStubResolver,
        None,
    )
    .unwrap();
    assert_eq!(recovered.tier, FetchTier::Browser);
    assert!(recovered.markdown.contains("Recovered After HTTP Timeout"));

    // Thin browser render -> rendered_shell error, not cached.
    let shell_http = StubHttpTier::ok(200, "<html><body><script>x()</script></body></html>");
    let thin_runner = MockBrowserRunner::new()
        .with_status(Some(200))
        .with_html("<html><body><p>still empty</p></body></html>");
    let shell_err = fetch_url_detailed(
        "https://example.com/shell",
        &WebFetchOptions::default(),
        &shell_http,
        None,
        Some(&thin_runner),
        &PublicStubResolver,
        None,
    )
    .unwrap_err();
    assert!(matches!(shell_err, FetchFailure::RenderedShell { .. }));
}

#[test]
fn test_tool_web_fetch_falls_back_to_http_when_browser_runner_fails() {
    let cases = [
        (
            "runner failure",
            MockBrowserRunner::new().with_failure(1),
            "HTTP Content After Crash",
        ),
        (
            "runner timeout",
            MockBrowserRunner::new().with_timeout(),
            "HTTP Content After Timeout",
        ),
    ];
    for (label, runner, expected) in cases {
        let cache = ToolCache::new();
        ensure_rustls_provider();
        let server_url = spawn_mock_server(format!("<html><body><p>{expected}</p></body></html>"));
        let input = crate::tools::dtos::WebFetchInput {
            url: Some(server_url),
            headers: false,
            force_refetch: true,
            cursor: None,
        };
        let result = tool_web_fetch_with_tiers(
            &input,
            &local_test_options(),
            &cache,
            &crate::utils::uuid::SystemUuidGenerator,
            &ReqwestHttpTier,
            None,
            Some(&runner),
            &SystemHostResolver,
        )
        .unwrap();
        assert!(result.content.contains(expected), "{label}");
        assert!(!result.from_cache);
    }
}

#[test]
fn test_tool_web_fetch_replaces_inline_data_uris_via_browser_and_http() {
    let cache = ToolCache::new();
    let html_with_alt = rich_body(
        r#"<p>Before <img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" alt="Sample Logo"> After</p>"#,
    );
    let http_shell = StubHttpTier::ok(200, "<html><body><script>x()</script></body></html>");
    let runner = MockBrowserRunner::new().with_html(html_with_alt);
    let res = tool_web_fetch_with_tiers(
        &crate::tools::dtos::WebFetchInput {
            url: Some("https://example.com/img".to_string()),
            headers: false,
            force_refetch: true,
            cursor: None,
        },
        &WebFetchOptions::default(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
        &http_shell,
        None,
        Some(&runner),
        &PublicStubResolver,
    )
    .unwrap();
    assert!(!res.content.contains("data:image/png;base64"));
    assert!(res.content.contains("[Image: Sample Logo]"));

    ensure_rustls_provider();
    let server_url = spawn_mock_server(
        r#"<html><body><p>Text <img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" alt="Http Icon"> End</p></body></html>"#,
    );
    let http_res = tool_web_fetch_with_config(
        &crate::tools::dtos::WebFetchInput {
            url: Some(server_url),
            headers: false,
            force_refetch: true,
            cursor: None,
        },
        &local_test_config(),
        &cache,
        &crate::utils::uuid::SystemUuidGenerator,
    )
    .unwrap();
    assert!(!http_res.content.contains("data:image/png;base64"));
    assert!(http_res.content.contains("[Image: Http Icon]"));
}

#[test]
fn test_tier1_share_and_doc_quality_ranking() {
    assert_eq!(
        tier1_share_ms(45_000),
        HTTP_MIN_MS.max((45_000_f64 * HTTP_TIER_SHARE) as u64)
    );
    assert!(45_000 - tier1_share_ms(45_000) >= BROWSER_RESERVE_MS);
    assert!(tier1_share_ms(24_000) >= HTTP_MIN_MS);
    assert_eq!(
        tier1_share_ms(HTTP_MIN_MS + BROWSER_RESERVE_MS),
        HTTP_MIN_MS + BROWSER_RESERVE_MS
    );

    let empty_headers = HashMap::new();
    let thin_real = format!(
        "<html><head><title>Post</title></head><body><p>{}</p></body></html>",
        "brief but real. ".repeat(20)
    );
    let wordy_deny = format!(
        "<html><head><title>Denied</title></head><body><p>{}</p></body></html>",
        "denied. ".repeat(400)
    );
    assert!(
        doc_quality(Some(200), &thin_real, &empty_headers)
            > doc_quality(Some(403), &wordy_deny, &empty_headers)
    );

    let empty_shell =
        "<html><head><title>Reddit</title></head><body><script>x</script></body></html>";
    let honest_wall = format!(
        "<html><head><title>Prove your humanity</title></head><body><p>{}</p></body></html>",
        "verify. ".repeat(60)
    );
    assert!(
        doc_quality(Some(200), &honest_wall, &empty_headers)
            > doc_quality(Some(200), empty_shell, &empty_headers)
    );

    assert_eq!(doc_quality(Some(403), &wordy_deny, &empty_headers).0, 0);
}

#[test]
fn test_tool_web_fetch_uses_cursor_and_ignores_fresh_params() {
    let cache = ToolCache::new();
    let uuid = crate::utils::uuid::SystemUuidGenerator;
    let lines: Vec<String> = (0..70).map(|i| format!("line {i}")).collect();

    for (url, force_refetch) in [
        (Some("https://example.com/page".to_string()), false),
        (None, true),
        (Some("https://example.com/page".to_string()), true),
    ] {
        let first_page = cache.web_lines.create_session(lines.clone(), &uuid);
        let cursor = first_page.cursor.expect("session should have cursor");
        let input = crate::tools::dtos::WebFetchInput {
            url,
            headers: false,
            force_refetch,
            cursor: Some(cursor),
        };
        let res = tool_web_fetch(&input, &cache, &uuid).unwrap();
        assert_eq!(res.count, 6);
        assert_eq!(res.total_lines, 70);
    }
}

#[test]
fn test_tool_web_fetch_rejects_missing_url_and_cursor() {
    let cache = ToolCache::new();
    let input = crate::tools::dtos::WebFetchInput {
        url: None,
        headers: false,
        force_refetch: false,
        cursor: None,
    };
    let err = tool_web_fetch(&input, &cache, &crate::utils::uuid::SystemUuidGenerator).unwrap_err();
    assert!(err.contains("Give `url`"), "unexpected error: {err}");
}

#[derive(Clone, Default)]
struct TelemetryCaptureLayer {
    records: std::sync::Arc<
        std::sync::Mutex<
            Vec<(
                tracing::Level,
                Option<String>,
                crate::tools::web::FetchTelemetry,
            )>,
        >,
    >,
}

#[derive(Default)]
struct TelemetryVisitor {
    name: Option<String>,
    error_code: Option<String>,
    telemetry_json: Option<String>,
}

impl tracing::field::Visit for TelemetryVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        let clean = rendered.trim_matches('"').to_string();
        match field.name() {
            "name" => self.name = Some(clean),
            "error_code" => self.error_code = Some(clean),
            "telemetry" => self.telemetry_json = Some(clean),
            _ => {}
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "name" => self.name = Some(value.to_string()),
            "error_code" => self.error_code = Some(value.to_string()),
            "telemetry" => self.telemetry_json = Some(value.to_string()),
            _ => {}
        }
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for TelemetryCaptureLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut visitor = TelemetryVisitor::default();
        event.record(&mut visitor);
        if visitor.name.as_deref() == Some(crate::tools::web::telemetry::EVENT_WEB_FETCH_OUTCOME)
            && let Some(json) = visitor.telemetry_json
            && let Ok(parsed) = serde_json::from_str::<crate::tools::web::FetchTelemetry>(&json)
        {
            self.records.lock().unwrap().push((
                *event.metadata().level(),
                visitor.error_code,
                parsed,
            ));
        }
    }
}

#[test]
fn test_web_fetch_emits_structured_telemetry_for_all_outcomes() {
    use tracing_subscriber::layer::SubscriberExt;

    let layer = TelemetryCaptureLayer::default();
    let subscriber = tracing_subscriber::registry().with(layer.clone());

    tracing::subscriber::with_default(subscriber, || {
        let cache = ToolCache::new();
        let uuid = crate::utils::uuid::SystemUuidGenerator;

        // 1. Tier 1 success with redacted secret query param + subsequent cache hit.
        let ok_http = StubHttpTier::ok(
            200,
            format!(
                "<html><head><title>Article   Title</title></head><body>{}</body></html>",
                "<p>Rich editorial body paragraph with real information.</p>".repeat(35)
            ),
        );
        let input = crate::tools::dtos::WebFetchInput {
            url: Some("https://example.com/article?q=rust&token=secret123#top".to_string()),
            headers: false,
            force_refetch: false,
            cursor: None,
        };
        tool_web_fetch_with_tiers(
            &input,
            &WebFetchOptions::default(),
            &cache,
            &uuid,
            &ok_http,
            None,
            None,
            &PublicStubResolver,
        )
        .unwrap();
        tool_web_fetch_with_tiers(
            &input,
            &WebFetchOptions::default(),
            &cache,
            &uuid,
            &ok_http,
            None,
            None,
            &PublicStubResolver,
        )
        .unwrap();

        // 2. Escalation to Tier 2 browser + quality degradation keeping Tier 1.
        let tier1_decent = StubHttpTier::ok(
            403,
            rich_body("<h1>Partial Readable Content</h1><p>Enough real copy here.</p>"),
        );
        let escalated_runner = MockBrowserRunner::new()
            .with_status(Some(200))
            .with_html(rich_body("<h1>Recovered Via Browser</h1>"));
        let esc_rep = fetch_url_detailed(
            "https://example.com/escalated",
            &WebFetchOptions::default(),
            &tier1_decent,
            None,
            Some(&escalated_runner),
            &PublicStubResolver,
            None,
        )
        .unwrap();
        assert_eq!(esc_rep.tier, FetchTier::Browser);

        let usable_tier1 = StubHttpTier::ok(
            200,
            format!(
                "<html><body><script>x()</script>{}</body></html>",
                "<p>Clean Tier 1 paragraph with 1,000+ chars.</p>".repeat(25)
            ),
        );
        let worse_runner = MockBrowserRunner::new()
            .with_status(Some(403))
            .with_html("<html><title>Just a moment...</title><body>blocked</body></html>");
        let kept_rep = fetch_url_detailed(
            "https://example.com/kept",
            &WebFetchOptions::default(),
            &usable_tier1,
            None,
            Some(&worse_runner),
            &PublicStubResolver,
            None,
        )
        .unwrap();
        assert_eq!(kept_rep.tier, FetchTier::Http);

        // 3. Failure paths emit ERROR with standardized codes.
        let _ = fetch_url_detailed(
            "http://127.0.0.1/admin",
            &WebFetchOptions::default(),
            &ok_http,
            None,
            None,
            &PublicStubResolver,
            None,
        );

        let shell_http = StubHttpTier::ok(200, "<html><body><script>x()</script></body></html>");
        let login_html = format!(
            r#"<html><head><title>Log in</title></head><body><form><input type="password" name="pw"><p>Forgot your password? Sign in to continue.</p>{}</form></body></html>"#,
            "member portal access. ".repeat(40)
        );
        let login_runner = MockBrowserRunner::new()
            .with_status(Some(200))
            .with_html(login_html);
        let _ = fetch_url_detailed(
            "https://example.com/login",
            &WebFetchOptions::default(),
            &shell_http,
            None,
            Some(&login_runner),
            &PublicStubResolver,
            None,
        );

        let not_found_http = StubHttpTier::ok(404, "<html><body>Not found</body></html>");
        let _ = fetch_url_detailed(
            "https://example.com/404",
            &WebFetchOptions::default(),
            &not_found_http,
            None,
            None,
            &PublicStubResolver,
            None,
        );

        let empty_runner = MockBrowserRunner::new()
            .with_status(Some(200))
            .with_html("<html><body><div>loading</div></body></html>");
        let _ = fetch_url_detailed(
            "https://example.com/empty",
            &WebFetchOptions::default(),
            &shell_http,
            None,
            Some(&empty_runner),
            &PublicStubResolver,
            None,
        );

        let mut pdf_http = StubHttpTier::ok(200, "%PDF-1.7");
        pdf_http.content_type = Some("application/pdf".to_string());
        let _ = fetch_url_detailed(
            "https://example.com/doc.pdf",
            &WebFetchOptions::default(),
            &pdf_http,
            None,
            None,
            &PublicStubResolver,
            None,
        );

        let err_http = StubHttpTier::err(HttpTierError::Timeout("timed out".to_string()));
        let _ = fetch_url_detailed(
            "https://example.com/down",
            &WebFetchOptions::default(),
            &err_http,
            None,
            None,
            &PublicStubResolver,
            None,
        );
    });

    let records = layer.records.lock().unwrap();
    assert_eq!(
        records.len(),
        10,
        "expected 10 telemetry records, got {}",
        records.len()
    );

    // 0: Tier 1 ok with sanitized URL & title.
    assert_eq!(records[0].0, tracing::Level::INFO);
    assert_eq!(records[0].2.outcome, "ok");
    assert_eq!(records[0].2.tier, "http");
    assert!(!records[0].2.url.contains("secret123"));
    assert!(records[0].2.url.contains("q=rust"));
    assert_eq!(records[0].2.page_title.as_deref(), Some("Article Title"));

    // 1: Cache hit.
    assert_eq!(records[1].0, tracing::Level::INFO);
    assert_eq!(records[1].2.outcome, "cache_hit");
    assert_eq!(records[1].2.tier, "cache");
    assert!(records[1].2.from_cache);

    // 2: Escalated Tier 2 win (403 under 2,000 visible chars classifies as http_403 block).
    assert_eq!(records[2].2.outcome, "ok");
    assert_eq!(records[2].2.tier, "browser");
    assert!(records[2].2.escalated);
    assert_eq!(
        records[2].2.escalation_reason.as_deref(),
        Some("blocked:http_403")
    );
    assert!(records[2].2.browser.is_some());

    // 3: Tier 1 kept over degraded Tier 2.
    assert_eq!(records[3].2.outcome, "ok");
    assert_eq!(records[3].2.tier, "http");
    assert!(records[3].2.tier1_kept_over_tier2);

    // 4..9: Failures all logged at ERROR with exact codes.
    let expected_failures = [
        (
            4,
            crate::tools::web::telemetry::ERR_WEB_FETCH_SSRF,
            "url_rejected",
        ),
        (
            5,
            crate::tools::web::telemetry::ERR_WEB_FETCH_BLOCKED,
            "blocked",
        ),
        (
            6,
            crate::tools::web::telemetry::ERR_WEB_FETCH_HTTP,
            "http_error",
        ),
        (
            7,
            crate::tools::web::telemetry::ERR_WEB_FETCH_SHELL,
            "rendered_shell",
        ),
        (
            8,
            crate::tools::web::telemetry::ERR_WEB_FETCH_UNSUPPORTED_CT,
            "unsupported_content_type",
        ),
        (
            9,
            crate::tools::web::telemetry::ERR_WEB_FETCH_TRANSPORT,
            "transport_error",
        ),
    ];
    for (idx, code, outcome) in expected_failures {
        assert_eq!(records[idx].0, tracing::Level::ERROR, "idx={idx}");
        assert_eq!(records[idx].1.as_deref(), Some(code), "idx={idx}");
        assert_eq!(records[idx].2.outcome, outcome, "idx={idx}");
        assert_eq!(
            records[idx].2.error_code.as_deref(),
            Some(code),
            "idx={idx}"
        );
    }
    assert_eq!(records[5].2.failure_reason.as_deref(), Some("login_gate"));
    assert!(records[5].2.tier2_login_evidence.is_some());
}
