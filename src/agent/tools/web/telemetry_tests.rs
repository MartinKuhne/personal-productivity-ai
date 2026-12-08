//! Unit tests for `tools/web/telemetry.rs` (URL redaction, title sanitization, and tracing telemetry emission).

use super::*;
use std::sync::{Arc, Mutex};
use tracing_subscriber::layer::SubscriberExt;

#[derive(Clone, Debug)]
struct CapturedEvent {
    level: tracing::Level,
    name: Option<String>,
    error_code: Option<String>,
    outcome: Option<String>,
    telemetry_json: Option<String>,
}

#[derive(Clone, Default)]
struct CaptureLayer {
    events: Arc<Mutex<Vec<CapturedEvent>>>,
}

#[derive(Default)]
struct FieldVisitor {
    name: Option<String>,
    error_code: Option<String>,
    outcome: Option<String>,
    telemetry_json: Option<String>,
}

impl tracing::field::Visit for FieldVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        let clean = rendered.trim_matches('"').to_string();
        match field.name() {
            "name" => self.name = Some(clean),
            "error_code" => self.error_code = Some(clean),
            "outcome" => self.outcome = Some(clean),
            "telemetry" => self.telemetry_json = Some(clean),
            _ => {}
        }
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "name" => self.name = Some(value.to_string()),
            "error_code" => self.error_code = Some(value.to_string()),
            "outcome" => self.outcome = Some(value.to_string()),
            "telemetry" => self.telemetry_json = Some(value.to_string()),
            _ => {}
        }
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CaptureLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        self.events.lock().unwrap().push(CapturedEvent {
            level: *event.metadata().level(),
            name: visitor.name,
            error_code: visitor.error_code,
            outcome: visitor.outcome,
            telemetry_json: visitor.telemetry_json,
        });
    }
}

#[test]
fn sanitize_url_redacts_credentials_fragments_and_sensitive_query_params() {
    let raw = "https://alice:s3cr3t@example.com/search?q=rust+async&api_key=XYZ&access_token=abc&sig=deadbeef&email=u@example.com&custom_token=123#section";
    let clean = sanitize_url_for_log(raw);
    assert!(!clean.contains("alice"), "username leaked: {clean}");
    assert!(!clean.contains("s3cr3t"), "password leaked: {clean}");
    assert!(!clean.contains("XYZ"), "api_key leaked: {clean}");
    assert!(!clean.contains("abc"), "access_token leaked: {clean}");
    assert!(!clean.contains("deadbeef"), "sig leaked: {clean}");
    assert!(!clean.contains("u@example.com"), "email leaked: {clean}");
    assert!(
        !clean.contains("custom_token=123"),
        "custom_token leaked: {clean}"
    );
    assert!(!clean.contains("#section"), "fragment leaked: {clean}");
    assert!(clean.contains("[REDACTED]@example.com"), "clean={clean}");
    assert!(clean.contains("q=rust+async"), "benign param lost: {clean}");
    assert!(clean.contains("api_key=[REDACTED]"), "clean={clean}");
}

#[test]
fn sanitize_url_handles_malformed_urls_and_length_cap() {
    let malformed = "https://bob:pw@bad host/path\n#frag";
    let clean = sanitize_url_for_log(malformed);
    assert!(!clean.contains("bob:pw"));
    assert!(!clean.contains("#frag"));
    assert!(!clean.contains('\n'));
    assert!(clean.starts_with("https://[REDACTED]@"));

    let long_url = format!("https://example.com/{}", "a".repeat(800));
    let capped = sanitize_url_for_log(&long_url);
    assert_eq!(capped.chars().count(), 512);
}

#[test]
fn host_and_title_helpers_clean_whitespace_and_control_chars() {
    assert_eq!(
        extract_host_for_log("  https://Example.COM/foo?bar=1 "),
        "example.com"
    );
    assert_eq!(extract_host_for_log("not-a-url"), "");

    assert_eq!(sanitize_title_for_log("  \n\t "), None);
    assert_eq!(
        sanitize_title_for_log("Just   a\tmoment...\nPlease wait"),
        Some("Just a moment... Please wait".to_string())
    );
    let long_title = "x".repeat(200);
    assert_eq!(sanitize_title_for_log(&long_title).unwrap().len(), 120);
}

#[test]
fn emit_fetch_telemetry_emits_info_on_success_and_error_with_code_on_failure() {
    let layer = CaptureLayer::default();
    let subscriber = tracing_subscriber::registry().with(layer.clone());

    tracing::subscriber::with_default(subscriber, || {
        let ok_rec = FetchTelemetry {
            url: "https://example.com/".to_string(),
            final_url: Some("https://example.com/".to_string()),
            host: "example.com".to_string(),
            outcome: "ok".to_string(),
            tier: "http".to_string(),
            status: Some(200),
            html_bytes: 2373,
            visible_chars: 926,
            markdown_bytes: 1444,
            total_lines: Some(30),
            elapsed_ms: 120,
            tier1_attempted: true,
            tier1_elapsed_ms: Some(100),
            tier1_status: Some(200),
            ..Default::default()
        };
        emit_fetch_telemetry(&ok_rec);

        let err_rec = FetchTelemetry {
            url: "https://www.nytimes.com/".to_string(),
            host: "www.nytimes.com".to_string(),
            outcome: "blocked".to_string(),
            error_code: Some(ERR_WEB_FETCH_BLOCKED.to_string()),
            failure_reason: Some("datadome".to_string()),
            tier: "browser".to_string(),
            status: Some(403),
            elapsed_ms: 1100,
            escalated: true,
            escalation_reason: Some("blocked:datadome".to_string()),
            browser_available: true,
            ..Default::default()
        };
        emit_fetch_telemetry(&err_rec);
    });

    let events = layer.events.lock().unwrap();
    assert_eq!(events.len(), 2);

    assert_eq!(events[0].level, tracing::Level::INFO);
    assert_eq!(events[0].name.as_deref(), Some(EVENT_WEB_FETCH_OUTCOME));
    assert_eq!(events[0].outcome.as_deref(), Some("ok"));
    let parsed_ok: FetchTelemetry =
        serde_json::from_str(events[0].telemetry_json.as_ref().unwrap()).unwrap();
    assert_eq!(parsed_ok.host, "example.com");
    assert_eq!(parsed_ok.status, Some(200));

    assert_eq!(events[1].level, tracing::Level::ERROR);
    assert_eq!(events[1].name.as_deref(), Some(EVENT_WEB_FETCH_OUTCOME));
    assert_eq!(events[1].error_code.as_deref(), Some(ERR_WEB_FETCH_BLOCKED));
    let parsed_err: FetchTelemetry =
        serde_json::from_str(events[1].telemetry_json.as_ref().unwrap()).unwrap();
    assert_eq!(parsed_err.failure_reason.as_deref(), Some("datadome"));
    assert!(parsed_err.escalated);
}
