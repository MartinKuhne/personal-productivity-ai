//! Unit tests for `tools/web/browser_tier.rs` (port of `test_browser_state.py`).

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn sample_cookies(names: &[&str]) -> Vec<StoredCookie> {
    names
        .iter()
        .map(|name| StoredCookie {
            name: (*name).to_string(),
            value: "abc".to_string(),
            domain: "example.com".to_string(),
            path: "/".to_string(),
            secure: true,
            http_only: true,
        })
        .collect()
}

#[test]
fn test_origin_of_keeps_scheme_host_and_non_default_port() {
    assert_eq!(
        origin_of("https://stackoverflow.com/questions?x=1"),
        "https://stackoverflow.com"
    );
    assert_eq!(
        origin_of("http://example.com:8080/a"),
        "http://example.com:8080"
    );
    assert_eq!(origin_of("https://example.com"), "https://example.com");
    assert_eq!(
        origin_of("https://example.com:443/a"),
        "https://example.com"
    );
    assert_eq!(origin_of("not-a-url"), "");
}

#[test]
fn test_state_roundtrip_and_isolation() {
    let mut store = BrowserStateStore::new(true, Duration::from_secs(3_600));
    let now = Instant::now();
    assert!(store.stored_cookies("https://a.example", now).is_none());

    store.remember_cookies("https://a.example", sample_cookies(&["cf_clearance"]), now);
    assert_eq!(
        store
            .stored_cookies("https://a.example", now)
            .unwrap()
            .len(),
        1
    );
    assert!(store.stored_cookies("https://b.example", now).is_none());
}

#[test]
fn test_state_without_cookies_or_disabled_is_not_stored() {
    let now = Instant::now();
    let mut store = BrowserStateStore::new(true, Duration::from_secs(3_600));
    store.remember_cookies("https://a.example", Vec::new(), now);
    assert!(store.stored_cookies("https://a.example", now).is_none());

    let mut disabled = BrowserStateStore::new(false, Duration::from_secs(3_600));
    disabled.remember_cookies("https://a.example", sample_cookies(&["cf_clearance"]), now);
    assert!(disabled.stored_cookies("https://a.example", now).is_none());
}

#[test]
fn test_state_expires_and_cache_is_bounded() {
    let t0 = Instant::now();
    let mut store = BrowserStateStore::new(true, Duration::from_secs(1));
    store.remember_cookies("https://a.example", sample_cookies(&["cf_clearance"]), t0);
    assert!(store.stored_cookies("https://a.example", t0).is_some());
    assert!(
        store
            .stored_cookies("https://a.example", t0 + Duration::from_secs(10))
            .is_none()
    );

    let mut bounded = BrowserStateStore::new(true, Duration::from_secs(3_600));
    for i in 0..(STORAGE_MAX + 10) {
        bounded.remember_cookies(
            &format!("https://host{i}.example"),
            sample_cookies(&["cf_clearance"]),
            t0,
        );
    }
    assert_eq!(bounded.cached_origin_count(), STORAGE_MAX);
    assert!(
        bounded
            .stored_cookies("https://host0.example", t0)
            .is_none()
    );
    assert!(
        bounded
            .stored_cookies(&format!("https://host{}.example", STORAGE_MAX + 9), t0)
            .is_some()
    );
}

#[test]
fn test_clearance_cookies_vs_akamai_sensor_cookies() {
    let empty: HashSet<String> = HashSet::new();
    assert!(has_new_clearance_cookie(&["bm_s", "bm_so"], &empty));
    assert!(has_new_clearance_cookie(&["cf_clearance"], &empty));
    assert!(!has_new_clearance_cookie(&["_abck", "bm_sz"], &empty));

    let prior: HashSet<String> = ["bm_s".to_string()].into_iter().collect();
    assert!(!has_new_clearance_cookie(&["bm_s"], &prior));
}

#[test]
fn test_worth_watching_rules() {
    let stub_403 = "<html><head><title>Just a moment</title></head><body></body><script>x</script>";
    let info = classify_str(Some(403), Some(stub_403), None);
    assert!(worth_watching(Some(403), stub_403, &info));

    let rich_403 = format!(
        "<html><body>{}</body></html>",
        "<p>Access to this resource is denied for your account.</p>".repeat(90)
    );
    assert!(!worth_watching(
        Some(403),
        &rich_403,
        &BlockInfo::wall("http_403")
    ));

    let cf_403 = "<html><head><title>Just a moment...</title></head><body>cf-chl</body></html>";
    let cf_info = classify_str(Some(403), Some(cf_403), None);
    assert_eq!(cf_info.reason, Some("cloudflare_challenge"));
    assert!(worth_watching(Some(403), cf_403, &cf_info));

    assert!(!worth_watching(
        Some(200),
        "<html><body></body><script>x</script>",
        &BlockInfo::clean()
    ));
}

struct StubProbe {
    chars: AtomicUsize,
    grows_by: usize,
    url: String,
    flip_after: Option<(Instant, usize)>,
}

impl StubProbe {
    fn static_chars(chars: usize) -> Self {
        Self {
            chars: AtomicUsize::new(chars),
            grows_by: 0,
            url: "https://wall.example/".to_string(),
            flip_after: None,
        }
    }

    fn growing(start: usize, step: usize) -> Self {
        Self {
            chars: AtomicUsize::new(start),
            grows_by: step,
            url: "https://spa.example/".to_string(),
            flip_after: None,
        }
    }
}

impl PageProbe for StubProbe {
    fn visible_chars(&self) -> Option<usize> {
        if let Some((when, target)) = self.flip_after
            && Instant::now() >= when
        {
            return Some(target);
        }
        if self.grows_by > 0 {
            Some(self.chars.fetch_add(self.grows_by, Ordering::SeqCst) + self.grows_by)
        } else {
            Some(self.chars.load(Ordering::SeqCst))
        }
    }

    fn current_url(&self) -> Option<String> {
        Some(self.url.clone())
    }
}

#[test]
fn test_static_interstitial_stops_watch_early_and_changing_page_keeps_watching() {
    let static_probe = StubProbe::static_chars(380);
    let started = Instant::now();
    let watch = wait_for_challenge_resolution(
        &static_probe,
        Instant::now() + Duration::from_secs(20),
        Duration::from_millis(120),
        Duration::from_millis(20),
    );
    assert!(!watch.cleared);
    assert!(watch.static_wall);
    assert!(started.elapsed() < Duration::from_secs(2));

    let changing_probe = StubProbe::growing(380, 1);
    let started2 = Instant::now();
    let watch2 = wait_for_challenge_resolution(
        &changing_probe,
        Instant::now() + Duration::from_millis(650),
        Duration::from_millis(120),
        Duration::from_millis(20),
    );
    assert!(!watch2.cleared);
    assert!(!watch2.static_wall);
    assert!(started2.elapsed() >= Duration::from_millis(180));
}

#[test]
fn test_arrived_content_ends_watch_immediately() {
    let probe = StubProbe::static_chars(4_000);
    let started = Instant::now();
    let watch = wait_for_challenge_resolution(
        &probe,
        Instant::now() + Duration::from_secs(20),
        Duration::from_secs(8),
        Duration::from_millis(20),
    );
    assert!(watch.cleared);
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn test_settle_until_arrived_handles_empty_late_and_growing_pages() {
    let late_probe = StubProbe {
        chars: AtomicUsize::new(0),
        grows_by: 0,
        url: "https://spa.example/".to_string(),
        flip_after: Some((Instant::now() + Duration::from_millis(100), 3_000)),
    };
    settle_until_arrived(
        &late_probe,
        Duration::from_millis(300),
        Duration::from_millis(20),
    );
    assert_eq!(late_probe.visible_chars(), Some(3_000));

    let growing = StubProbe::growing(200, 40);
    let started = Instant::now();
    settle_until_arrived(
        &growing,
        Duration::from_millis(200),
        Duration::from_millis(20),
    );
    assert!(started.elapsed() >= Duration::from_millis(160));
}

#[test]
fn test_truncate_utf8_respects_multibyte_boundaries() {
    let s = "héllo";
    assert_eq!(truncate_utf8(s, 0), "");
    assert_eq!(truncate_utf8(s, 2), "h");
    assert_eq!(truncate_utf8(s, 3), "hé");
    assert_eq!(truncate_utf8(s, 100), "héllo");
}
