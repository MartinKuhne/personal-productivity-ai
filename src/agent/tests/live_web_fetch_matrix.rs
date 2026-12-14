//! Integration tests reproducing the `d:/fetch` security probe and 21-site live test matrix.

use fastmd_agent::tools::ToolCache;
use fastmd_agent::tools::browser_locator::SystemBrowserLocator;
use fastmd_agent::tools::dtos::WebFetchInput;
use fastmd_agent::tools::web::http_tier::ReqwestHttpTier;
use fastmd_agent::tools::web::security::SystemHostResolver;
use fastmd_agent::tools::web::{FetchFailure, WebFetchOptions, fetch_url_detailed, tool_web_fetch};
use fastmd_agent::utils::uuid::SystemUuidGenerator;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const MIN_HTML_BYTES: usize = 500;

struct MatrixTarget {
    name: &'static str,
    tier: &'static str,
    url: &'static str,
    must_contain: Option<&'static str>,
}

const MATRIX_TARGETS: &[MatrixTarget] = &[
    // Tier A - control, must pass.
    MatrixTarget {
        name: "example.com",
        tier: "A",
        url: "https://example.com",
        must_contain: Some("Example Domain"),
    },
    MatrixTarget {
        name: "wikipedia-web-scraping",
        tier: "A",
        url: "https://en.wikipedia.org/wiki/Web_scraping",
        must_contain: Some("Wikipedia"),
    },
    MatrixTarget {
        name: "httpbin-html",
        tier: "A",
        url: "https://httpbin.org/html",
        must_contain: Some("Herman Melville"),
    },
    MatrixTarget {
        name: "github.com",
        tier: "A",
        url: "https://github.com",
        must_contain: None,
    },
    MatrixTarget {
        name: "news.ycombinator.com",
        tier: "A",
        url: "https://news.ycombinator.com",
        must_contain: None,
    },
    MatrixTarget {
        name: "developer.mozilla.org",
        tier: "A",
        url: "https://developer.mozilla.org/en-US/",
        must_contain: None,
    },
    // Tier B - medium / anti-bot vendors.
    MatrixTarget {
        name: "reddit.com",
        tier: "B",
        url: "https://www.reddit.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "stackoverflow.com",
        tier: "B",
        url: "https://stackoverflow.com/questions",
        must_contain: None,
    },
    MatrixTarget {
        name: "amazon.com",
        tier: "B",
        url: "https://www.amazon.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "nytimes.com",
        tier: "B",
        url: "https://www.nytimes.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "craigslist.org",
        tier: "B",
        url: "https://www.craigslist.org/",
        must_contain: None,
    },
    MatrixTarget {
        name: "indeed.com",
        tier: "B",
        url: "https://www.indeed.com/",
        must_contain: None,
    },
    // Tier C - JS-heavy SPAs and bot-protected properties.
    MatrixTarget {
        name: "cloudflare.com",
        tier: "C",
        url: "https://www.cloudflare.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "google-search",
        tier: "C",
        url: "https://www.google.com/search?q=web+scraping",
        must_contain: None,
    },
    MatrixTarget {
        name: "instagram.com",
        tier: "C",
        url: "https://www.instagram.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "tiktok.com",
        tier: "C",
        url: "https://www.tiktok.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "zillow.com",
        tier: "C",
        url: "https://www.zillow.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "glassdoor.com",
        tier: "C",
        url: "https://www.glassdoor.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "crunchbase.com",
        tier: "C",
        url: "https://www.crunchbase.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "g2.com",
        tier: "C",
        url: "https://www.g2.com/",
        must_contain: None,
    },
    MatrixTarget {
        name: "walmart.com",
        tier: "C",
        url: "https://www.walmart.com/",
        must_contain: None,
    },
];

#[derive(Serialize)]
struct TargetRecord {
    name: String,
    tier: String,
    url: String,
    ok: bool,
    status: Option<u16>,
    used_tier: Option<String>,
    blocked: bool,
    block_reason: Option<String>,
    html_bytes: usize,
    markdown_bytes: usize,
    visible_chars: usize,
    elapsed_ms: u64,
    passed: bool,
    outcome: String,
    error: Option<String>,
}

fn ensure_rustls_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

#[test]
fn security_probe_15_targets_all_refused() {
    ensure_rustls_provider();
    let targets: &[(&str, &[&str])] = &[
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

    let cache = ToolCache::new();
    let locator = SystemBrowserLocator::default();
    let options = WebFetchOptions::default();

    for (url, expected_codes) in targets {
        let err = fetch_url_detailed(
            url,
            &options,
            &ReqwestHttpTier,
            Some(&locator),
            None,
            &SystemHostResolver,
            Some(Arc::clone(&cache.browser_state)),
        )
        .expect_err(&format!("fetch_url_detailed must refuse {url}"));

        match &err {
            FetchFailure::UrlRejected { code, .. } => {
                assert!(
                    expected_codes.contains(code),
                    "target {url} refused with code={code}, expected one of {expected_codes:?}"
                );
            }
            other => panic!("target {url} returned non-UrlRejected failure: {other:?}"),
        }

        let tool_err = tool_web_fetch(
            &WebFetchInput {
                url: Some((*url).to_string()),
                headers: false,
                force_refetch: true,
                cursor: None,
            },
            &cache,
            &SystemUuidGenerator,
        )
        .expect_err(&format!("tool_web_fetch must refuse {url}"));
        assert!(
            expected_codes.iter().any(|c| tool_err.contains(c)),
            "tool_web_fetch error {tool_err:?} missing expected code {expected_codes:?}"
        );
    }
}

#[test]
#[ignore = "Live network benchmark against 21 external websites; run explicitly with --run-ignored only"]
fn live_web_fetch_matrix_21_targets() {
    ensure_rustls_provider();
    let cache = ToolCache::new();
    let locator = SystemBrowserLocator::default();
    let options = WebFetchOptions::default();
    let mut records: Vec<TargetRecord> = Vec::with_capacity(MATRIX_TARGETS.len());

    for (idx, target) in MATRIX_TARGETS.iter().enumerate() {
        if idx > 0 {
            std::thread::sleep(Duration::from_millis(750));
        }
        let started = Instant::now();
        let res = fetch_url_detailed(
            target.url,
            &options,
            &ReqwestHttpTier,
            Some(&locator),
            None,
            &SystemHostResolver,
            Some(Arc::clone(&cache.browser_state)),
        );
        let elapsed_ms = started.elapsed().as_millis() as u64;

        let record = match res {
            Ok(report) => {
                let marker_ok = target.must_contain.is_none_or(|m| {
                    report
                        .markdown
                        .to_ascii_lowercase()
                        .contains(&m.to_ascii_lowercase())
                });
                let passed = report.html_bytes >= MIN_HTML_BYTES && marker_ok;
                let outcome = if passed {
                    "passed".to_string()
                } else {
                    "failed".to_string()
                };
                TargetRecord {
                    name: target.name.to_string(),
                    tier: target.tier.to_string(),
                    url: target.url.to_string(),
                    ok: true,
                    status: report.status,
                    used_tier: Some(report.tier.to_string()),
                    blocked: false,
                    block_reason: None,
                    html_bytes: report.html_bytes,
                    markdown_bytes: report.markdown.len(),
                    visible_chars: report.visible_chars,
                    elapsed_ms,
                    passed,
                    outcome,
                    error: if passed {
                        None
                    } else {
                        Some(format!(
                            "marker_ok={marker_ok}, html_bytes={}",
                            report.html_bytes
                        ))
                    },
                }
            }
            Err(failure) => {
                let (status, used_tier, blocked, block_reason, html_bytes, outcome) = match &failure
                {
                    FetchFailure::Blocked {
                        reason,
                        status,
                        tier,
                        html_bytes,
                    } => (
                        *status,
                        Some(tier.to_string()),
                        true,
                        Some((*reason).to_string()),
                        *html_bytes,
                        format!("refused:{reason}"),
                    ),
                    FetchFailure::RenderedShell {
                        status,
                        tier,
                        html_bytes,
                    } => (
                        *status,
                        Some(tier.to_string()),
                        false,
                        None,
                        *html_bytes,
                        "refused:rendered_shell".to_string(),
                    ),
                    FetchFailure::HttpStatus { status, tier } => (
                        Some(*status),
                        Some(tier.to_string()),
                        false,
                        None,
                        0,
                        format!("refused:http_{status}"),
                    ),
                    FetchFailure::UnsupportedContentType { status, .. } => (
                        *status,
                        None,
                        false,
                        None,
                        0,
                        "refused:unsupported_content_type".to_string(),
                    ),
                    FetchFailure::UrlRejected { code, .. } => (
                        None,
                        None,
                        true,
                        Some((*code).to_string()),
                        0,
                        format!("refused:{code}"),
                    ),
                    FetchFailure::Transport { .. } => {
                        (None, None, false, None, 0, "failed".to_string())
                    }
                };
                TargetRecord {
                    name: target.name.to_string(),
                    tier: target.tier.to_string(),
                    url: target.url.to_string(),
                    ok: false,
                    status,
                    used_tier,
                    blocked,
                    block_reason,
                    html_bytes,
                    markdown_bytes: 0,
                    visible_chars: 0,
                    elapsed_ms,
                    passed: false,
                    outcome,
                    error: Some(failure.to_string()),
                }
            }
        };
        records.push(record);
    }

    println!(
        "{:<24} {:<4} {:<5} {:>6} {:<7} {:<6} {:>8} {:>7} {:<4} {}",
        "NAME", "TIER", "OK", "STATUS", "USED", "BLOCK", "BYTES", "MS", "PASS", "OUTCOME"
    );
    println!("{}", "-".repeat(98));
    for r in &records {
        println!(
            "{:<24} {:<4} {:<5} {:>6} {:<7} {:<6} {:>8} {:>7} {:<4} {}",
            r.name,
            r.tier,
            if r.ok { "yes" } else { "no" },
            r.status.map_or("-".to_string(), |s| s.to_string()),
            r.used_tier.as_deref().unwrap_or("-"),
            if r.blocked { "yes" } else { "no" },
            r.html_bytes,
            r.elapsed_ms,
            if r.passed { "PASS" } else { "FAIL" },
            r.outcome,
        );
        if let Some(ref err) = r.error {
            println!("    error: {err}");
        }
    }

    let mut by_tier: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for r in &records {
        let entry = by_tier.entry(r.tier.as_str()).or_insert((0, 0));
        entry.0 += 1;
        if r.passed {
            entry.1 += 1;
        }
    }
    println!();
    for (tier, (total, passed)) in &by_tier {
        println!("Tier {tier}: {passed}/{total} passed");
    }
    let total = records.len();
    let passed = records.iter().filter(|r| r.passed).count();
    let refused: Vec<&str> = records
        .iter()
        .filter(|r| !r.passed && r.outcome != "failed")
        .map(|r| r.outcome.as_str())
        .collect();
    let unexplained: Vec<&str> = records
        .iter()
        .filter(|r| !r.passed && r.outcome == "failed")
        .map(|r| r.name.as_str())
        .collect();
    println!("Overall: {passed}/{total} passed");
    println!(
        "  of {} misses: {} refused with stated reason, {} unexplained",
        total - passed,
        refused.len(),
        unexplained.len()
    );
    if !refused.is_empty() {
        println!("  refused: {}", refused.join(", "));
    }
    if !unexplained.is_empty() {
        println!("  UNEXPLAINED: {}", unexplained.join(", "));
    }

    if let Ok(report_path) = std::env::var("FASTMD_MATRIX_REPORT")
        && !report_path.trim().is_empty()
    {
        let payload = serde_json::json!({
            "total": total,
            "passed": passed,
            "refused": refused,
            "unexplained": unexplained,
            "results": records,
        });
        let path = std::path::PathBuf::from(report_path);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&path, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
    }

    let (tier_a_total, tier_a_passed) = by_tier.get("A").copied().unwrap_or((0, 0));
    assert_eq!(
        tier_a_passed, tier_a_total,
        "all Tier A targets must pass ({tier_a_passed}/{tier_a_total})"
    );
    assert!(
        unexplained.is_empty(),
        "unexplained failures detected: {unexplained:?}"
    );
}
