//! Tier 2 CDP-backed Chromium retrieval with passive challenge polling, cookie reuse, and shadow-DOM flattening.
//!
//! Unit tests live in the sibling `browser_tier_tests.rs` sidecar.

use super::classify::{
    BlockInfo, JS_SHELL_VISIBLE_FLOOR, classify_str, looks_like_js_shell, visible_len,
};
use super::http_tier::DEFAULT_MAX_BYTES;
use super::security::{SystemHostResolver, UnsafeUrlError, validate_url};
use super::telemetry::{BrowserDiagnostics, emit_browser_diagnostics};
use crate::tools::browser_runner::{BrowserError, BrowserRunner, RenderedDocument};
use headless_chrome::Browser;
use headless_chrome::browser::LaunchOptions;
use headless_chrome::protocol::cdp::types::Event;
use headless_chrome::protocol::cdp::{Fetch, Network, Page, Runtime, Target};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Maximum per-fetch wall-clock budget for Tier 2 Chromium retrieval.
pub const MAX_FETCH_MS: u64 = 60_000;

/// Minimum time held back after navigation for DOM extraction and cleanup.
pub const NAV_RESERVE_MS: u64 = 1_500;

/// Maximum time spent passively polling an active challenge page.
pub const CHALLENGE_MAX_WAIT_MS: u64 = 20_000;

/// Polling cadence while waiting for a passive challenge to clear.
pub const CHALLENGE_POLL_MS: u64 = 500;

/// Stability duration before concluding a challenge page is a static refusal.
pub const CHALLENGE_STABLE_MS: u64 = 8_000;

/// Consecutive static refusals from an origin before shortening the watch window.
pub const STATIC_WALL_AFTER: usize = 2;

/// Memory TTL for static-wall origin optimization (15 minutes).
pub const STATIC_WALL_TTL_SECS: u64 = 900;

/// Shortened stability window used after an origin repeatedly returns static walls.
pub const STATIC_WALL_STABLE_MS: u64 = 1_500;

/// Finalization reserve subtracted from challenge polling deadlines.
pub const FINALIZE_RESERVE_MS: u64 = 400;

/// Maximum time spent waiting for a thin 200 SPA document to settle.
pub const IDLE_MAX_WAIT_MS: u64 = 8_000;

/// Polling cadence during DOM stability settlement.
pub const IDLE_POLL_MS: u64 = 350;

/// Stability window once an SPA has rendered substantial visible text.
pub const IDLE_STABLE_MS: u64 = 1_200;

/// Visible character count required to treat a challenge/SPA page as settled.
pub const SETTLED_MIN_CHARS: usize = 1_500;

/// Minimum remaining budget required to attempt a post-clearance reload.
pub const RELOAD_MIN_MS: u64 = 4_000;

/// Maximum number of origins retained in the in-memory browser state LRU.
pub const STORAGE_MAX: usize = 64;

/// Default TTL for per-origin earned clearance cookies (15 minutes).
pub const DEFAULT_COOKIE_TTL_SECS: u64 = 900;

/// Number of completed fetches after which the persistent Chromium instance recycles when idle.
pub const RECYCLE_AFTER: usize = 50;

const CLEARANCE_COOKIES: &[&str] = &["cf_clearance", "bm_s", "bm_so", "bm_sv", "ak_bmsc"];

const CHALLENGE_REASONS: &[&str] = &[
    "cloudflare_challenge",
    "datadome",
    "perimeterx",
    "akamai",
    "imperva",
    "aws_waf",
    "js_required",
];

const INIT_SCRIPT_JS: &str = r#"
(() => {
  try {
    Object.defineProperty(navigator, 'webdriver', {
      get: () => undefined,
      configurable: true,
    });
  } catch (e) {}
  try {
    if (!window.chrome) {
      window.chrome = { runtime: {} };
    }
  } catch (e) {}
})();
"#;

const SHADOW_FLATTEN_JS: &str = r#"
(() => {
  const VOID = new Set(['area','base','br','col','embed','hr','img','input','link',
                        'meta','param','source','track','wbr']);
  const SKIP = new Set(['script','style','noscript','template']);
  const LIMIT = 8000000;
  const escText = (s) => String(s == null ? '' : s)
      .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  const escAttr = (s) => String(s == null ? '' : s)
      .replace(/&/g, '&amp;').replace(/"/g, '&quot;');
  let budget = LIMIT;
  function serAll(parent) {
    let s = '';
    for (const c of (parent.childNodes || [])) s += ser(c);
    return s;
  }
  function ser(node) {
    if (budget <= 0) return '';
    const t = node.nodeType;
    if (t === 3 || t === 4) {
      const d = escText(node.data);
      budget -= d.length;
      return d;
    }
    if (t !== 1 && t !== 10) return '';
    const tag = (node.localName || node.nodeName || '').toLowerCase();
    if (SKIP.has(tag)) return '';
    let attrs = '';
    for (const a of (node.attributes || [])) {
      attrs += ' ' + a.name + '="' + escAttr(a.value) + '"';
    }
    let inner = '';
    if (node.shadowRoot) inner += serAll(node.shadowRoot);
    inner += serAll(node);
    budget -= inner.length;
    if (VOID.has(tag)) return '<' + tag + attrs + '>';
    return '<' + tag + attrs + '>' + inner + '</' + tag + '>';
  }
  if (!document.documentElement) return '';
  return '<!DOCTYPE html>' + serAll(document.documentElement);
})()
"#;

/// Cookie snapshot persisted in memory per origin across browser fetches.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredCookie {
    /// Cookie name.
    pub name: String,
    /// Cookie value.
    pub value: String,
    /// Cookie domain.
    pub domain: String,
    /// Cookie path.
    pub path: String,
    /// Whether the cookie requires HTTPS.
    pub secure: bool,
    /// Whether the cookie is HttpOnly.
    pub http_only: bool,
}

#[derive(Clone, Debug)]
struct OriginCookieEntry {
    fetched_at: Instant,
    cookies: Vec<StoredCookie>,
}

#[derive(Clone, Copy, Debug)]
struct StaticWallEntry {
    hits: usize,
    seen_at: Instant,
}

/// Bounded in-memory per-origin cookie jar and static-wall tracker.
#[derive(Debug)]
pub struct BrowserStateStore {
    persist_cookies: bool,
    cookie_ttl: Duration,
    origins: HashMap<String, OriginCookieEntry>,
    origin_order: VecDeque<String>,
    static_walls: HashMap<String, StaticWallEntry>,
    static_wall_order: VecDeque<String>,
}

impl Default for BrowserStateStore {
    fn default() -> Self {
        Self::new(true, Duration::from_secs(DEFAULT_COOKIE_TTL_SECS))
    }
}

impl BrowserStateStore {
    /// Creates a new in-memory [`BrowserStateStore`] with the given persistence toggle and TTL.
    pub fn new(persist_cookies: bool, cookie_ttl: Duration) -> Self {
        Self {
            persist_cookies,
            cookie_ttl,
            origins: HashMap::new(),
            origin_order: VecDeque::new(),
            static_walls: HashMap::new(),
            static_wall_order: VecDeque::new(),
        }
    }

    /// Returns cached cookies for `origin` if persistence is enabled and the entry has not expired.
    pub fn stored_cookies(&mut self, origin: &str, now: Instant) -> Option<Vec<StoredCookie>> {
        if !self.persist_cookies || origin.is_empty() {
            return None;
        }
        let expired = self
            .origins
            .get(origin)
            .is_some_and(|entry| now.saturating_duration_since(entry.fetched_at) > self.cookie_ttl);
        if expired {
            self.origins.remove(origin);
            self.origin_order.retain(|o| o != origin);
            return None;
        }
        self.origins.get(origin).map(|e| e.cookies.clone())
    }

    /// Stores non-empty cookies for `origin`, evicting the oldest entry if above [`STORAGE_MAX`].
    pub fn remember_cookies(&mut self, origin: &str, cookies: Vec<StoredCookie>, now: Instant) {
        if !self.persist_cookies || origin.is_empty() || cookies.is_empty() {
            return;
        }
        self.origin_order.retain(|o| o != origin);
        self.origin_order.push_back(origin.to_string());
        self.origins.insert(
            origin.to_string(),
            OriginCookieEntry {
                fetched_at: now,
                cookies,
            },
        );
        while self.origin_order.len() > STORAGE_MAX {
            if let Some(evicted) = self.origin_order.pop_front() {
                self.origins.remove(&evicted);
            }
        }
    }

    /// Returns the number of recent consecutive static-wall refusals recorded for `origin`.
    pub fn static_wall_hits(&mut self, origin: &str, now: Instant) -> usize {
        if origin.is_empty() {
            return 0;
        }
        let ttl = Duration::from_secs(STATIC_WALL_TTL_SECS);
        if let Some(entry) = self.static_walls.get(origin).copied() {
            if now.saturating_duration_since(entry.seen_at) < ttl {
                return entry.hits;
            }
            self.static_walls.remove(origin);
            self.static_wall_order.retain(|o| o != origin);
        }
        0
    }

    /// Records a proven-static challenge refusal for `origin`.
    pub fn record_static_wall(&mut self, origin: &str, now: Instant) {
        if origin.is_empty() {
            return;
        }
        let hits = self.static_wall_hits(origin, now) + 1;
        if !self.static_walls.contains_key(origin) {
            while self.static_wall_order.len() >= STORAGE_MAX {
                if let Some(evicted) = self.static_wall_order.pop_front() {
                    self.static_walls.remove(&evicted);
                }
            }
            self.static_wall_order.push_back(origin.to_string());
        }
        self.static_walls
            .insert(origin.to_string(), StaticWallEntry { hits, seen_at: now });
    }

    /// Clears static-wall memory for `origin` once a challenge clears.
    pub fn clear_static_wall(&mut self, origin: &str) {
        self.static_walls.remove(origin);
        self.static_wall_order.retain(|o| o != origin);
    }

    /// Returns the current number of cached origins (exposed for tests).
    pub fn cached_origin_count(&self) -> usize {
        self.origins.len()
    }
}

/// Extracts `scheme://host[:non_default_port]` from `raw`, returning `""` for invalid URLs.
pub fn origin_of(raw: &str) -> String {
    let Ok(parsed) = url::Url::parse(raw) else {
        return String::new();
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return String::new();
    }
    let Some(host) = parsed.host_str() else {
        return String::new();
    };
    match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    }
}

/// Returns `true` when `current_names` contains a newly granted clearance cookie absent from `prior`.
pub fn has_new_clearance_cookie(current_names: &[&str], prior: &HashSet<String>) -> bool {
    current_names
        .iter()
        .any(|name| !prior.contains(*name) && CLEARANCE_COOKIES.contains(name))
}

/// Returns `true` when the initial browser document looks like an unresolved challenge interstitial.
pub fn worth_watching(status: Option<u16>, html: &str, info: &BlockInfo) -> bool {
    if info.blocked
        && info
            .reason
            .is_some_and(|reason| CHALLENGE_REASONS.contains(&reason))
    {
        return true;
    }
    if matches!(status, Some(403 | 429 | 503)) && !html.is_empty() {
        return looks_like_js_shell(Some(html), None, Some("text/html"));
    }
    false
}

/// Outcome of passively observing a challenge page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChallengeWatch {
    /// `true` when rendered text reached [`SETTLED_MIN_CHARS`].
    pub cleared: bool,
    /// `true` when `(chars, url)` remained unchanged for the full stability window.
    pub static_wall: bool,
}

/// Abstraction over live DOM inspection during challenge polling and SPA settlement.
pub trait PageProbe {
    /// Returns `document.body.innerText.length`, or `None` if the frame is temporarily unavailable.
    fn visible_chars(&self) -> Option<usize>;
    /// Returns the current page URL, or `None` if unavailable.
    fn current_url(&self) -> Option<String>;
}

/// Passively polls `probe` until content arrives (`cleared = true`) or the interstitial stops changing.
pub fn wait_for_challenge_resolution(
    probe: &dyn PageProbe,
    deadline: Instant,
    stable_dur: Duration,
    poll_interval: Duration,
) -> ChallengeWatch {
    let reserve = Duration::from_millis(FINALIZE_RESERVE_MS);
    let now = Instant::now();
    let max_deadline = now + Duration::from_millis(CHALLENGE_MAX_WAIT_MS);
    let end = deadline
        .checked_sub(reserve)
        .unwrap_or(now)
        .min(max_deadline);
    if end <= now {
        return ChallengeWatch {
            cleared: false,
            static_wall: false,
        };
    }

    let mut last_shape: Option<(usize, String)> = None;
    let mut changed_at = Instant::now();

    loop {
        let now = Instant::now();
        if now >= end {
            return ChallengeWatch {
                cleared: false,
                static_wall: false,
            };
        }
        std::thread::sleep(poll_interval.min(end - now));

        let Some(chars) = probe.visible_chars() else {
            return ChallengeWatch {
                cleared: false,
                static_wall: false,
            };
        };
        if chars >= SETTLED_MIN_CHARS {
            tracing::info!("challenge cleared without interaction");
            return ChallengeWatch {
                cleared: true,
                static_wall: false,
            };
        }
        let Some(url) = probe.current_url() else {
            return ChallengeWatch {
                cleared: false,
                static_wall: false,
            };
        };
        let shape = (chars, url);
        if last_shape.as_ref() != Some(&shape) {
            last_shape = Some(shape);
            changed_at = Instant::now();
        } else if changed_at.elapsed() >= stable_dur {
            tracing::info!(
                stable_ms = stable_dur.as_millis() as u64,
                chars,
                "challenge page unchanged; giving up early"
            );
            return ChallengeWatch {
                cleared: false,
                static_wall: true,
            };
        }
    }
}

/// Waits for a thin 200 SPA page to stabilize its rendered text length within `budget`.
pub fn settle_until_arrived(probe: &dyn PageProbe, budget: Duration, poll_interval: Duration) {
    let end = Instant::now() + budget;
    let mut last = probe.visible_chars();
    let mut changed_at = Instant::now();
    let base_stable = Duration::from_millis(IDLE_STABLE_MS);

    loop {
        let now = Instant::now();
        if now >= end {
            return;
        }
        std::thread::sleep(poll_interval.min(end - now));

        let current = probe.visible_chars();
        if current != last {
            last = current;
            changed_at = Instant::now();
            continue;
        }
        if let Some(chars) = current
            && chars > 0
        {
            let needed = if chars >= SETTLED_MIN_CHARS {
                base_stable
            } else {
                base_stable * 3
            };
            if changed_at.elapsed() >= needed {
                return;
            }
        }
    }
}

/// Truncates `text` to at most `max_bytes` along a valid UTF-8 character boundary.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

struct ManagedBrowser {
    executable_path: PathBuf,
    browser: Browser,
    user_agent: String,
    completed: usize,
    active: usize,
}

static SHARED_BROWSER: OnceLock<Mutex<Option<ManagedBrowser>>> = OnceLock::new();

fn shared_browser_slot() -> &'static Mutex<Option<ManagedBrowser>> {
    SHARED_BROWSER.get_or_init(|| Mutex::new(None))
}

fn launch_chromium(executable_path: &Path) -> Result<(Browser, String), BrowserError> {
    let try_launch = |enable_gpu: bool| -> Result<Browser, BrowserError> {
        let mut builder = LaunchOptions::default_builder();
        builder
            .path(Some(executable_path.to_path_buf()))
            .headless(false)
            .sandbox(true)
            .enable_gpu(enable_gpu)
            .window_size(Some((1366, 768)))
            .idle_browser_timeout(Duration::from_secs(3_600))
            .ignore_default_args(vec![OsStr::new("--enable-automation")])
            .args(vec![
                OsStr::new("--headless=new"),
                OsStr::new("--mute-audio"),
            ]);
        let options = builder
            .build()
            .map_err(|e| BrowserError::Launch(format!("invalid browser launch options: {e}")))?;
        Browser::new(options)
            .map_err(|e| BrowserError::Launch(format!("failed to launch Chromium CDP: {e}")))
    };

    let browser = match try_launch(true) {
        Ok(b) => b,
        Err(first_err) => {
            tracing::warn!(
                error = %first_err,
                "GPU-enabled headless Chromium launch failed; retrying with --disable-gpu"
            );
            try_launch(false)?
        }
    };

    let ua = browser
        .get_version()
        .map(|v| v.user_agent.replace("HeadlessChrome", "Chrome"))
        .unwrap_or_default();
    Ok((browser, ua))
}

fn acquire_browser(executable_path: &Path) -> Result<(Browser, String), BrowserError> {
    let mut guard = shared_browser_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let needs_relaunch = match guard.as_ref() {
        None => true,
        Some(m) => {
            m.executable_path != executable_path || (m.completed >= RECYCLE_AFTER && m.active == 0)
        }
    };
    if needs_relaunch {
        *guard = None;
        let (browser, user_agent) = launch_chromium(executable_path)?;
        *guard = Some(ManagedBrowser {
            executable_path: executable_path.to_path_buf(),
            browser,
            user_agent,
            completed: 0,
            active: 0,
        });
    }
    let managed = guard.as_mut().expect("managed browser initialized");
    managed.active += 1;
    Ok((managed.browser.clone(), managed.user_agent.clone()))
}

fn release_browser(relaunch_needed: bool) {
    let mut guard = shared_browser_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(managed) = guard.as_mut() {
        managed.active = managed.active.saturating_sub(1);
        managed.completed += 1;
    }
    if relaunch_needed {
        *guard = None;
    }
}

struct TabGuard<'a> {
    tab: &'a headless_chrome::Tab,
    context_id: String,
}

impl Drop for TabGuard<'_> {
    fn drop(&mut self) {
        let _ = self.tab.disable_fetch();
        let _ = self.tab.close(false);
        let _ = self.tab.call_method(Target::DisposeBrowserContext {
            browser_context_id: self.context_id.clone(),
        });
    }
}

struct CdpTabProbe<'a> {
    tab: &'a headless_chrome::Tab,
}

impl PageProbe for CdpTabProbe<'_> {
    fn visible_chars(&self) -> Option<usize> {
        let val = eval_json(
            self.tab,
            "document.body ? document.body.innerText.length : 0",
        )?;
        val.as_u64().map(|n| n as usize)
    }

    fn current_url(&self) -> Option<String> {
        eval_json(self.tab, "window.location.href").and_then(|v| v.as_str().map(str::to_string))
    }
}

fn eval_json(tab: &headless_chrome::Tab, expression: &str) -> Option<serde_json::Value> {
    tab.call_method(Runtime::Evaluate {
        expression: expression.to_string(),
        object_group: None,
        include_command_line_api: Some(false),
        silent: Some(true),
        context_id: None,
        return_by_value: Some(true),
        generate_preview: Some(false),
        user_gesture: Some(false),
        await_promise: Some(false),
        throw_on_side_effect: None,
        timeout: Some(2_000.0),
        disable_breaks: None,
        repl_mode: None,
        allow_unsafe_eval_blocked_by_csp: None,
        unique_context_id: None,
        serialization_options: None,
    })
    .ok()
    .and_then(|res| res.result.value)
}

fn read_tab_html(tab: &headless_chrome::Tab) -> String {
    eval_json(
        tab,
        "(() => { let r = ''; if (document.doctype) r = new XMLSerializer().serializeToString(document.doctype); if (document.documentElement) r += document.documentElement.outerHTML; return r; })()",
    )
    .and_then(|v| v.as_str().map(str::to_string))
    .unwrap_or_default()
}

fn extract_headers_map(headers: &Network::Headers) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(serde_json::Value::Object(map)) = &headers.0 {
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                out.insert(k.to_ascii_lowercase(), s.to_string());
            }
        }
    }
    out
}

fn cookie_names(tab: &headless_chrome::Tab) -> Vec<String> {
    tab.get_cookies()
        .unwrap_or_default()
        .into_iter()
        .map(|c| c.name)
        .collect()
}

fn store_tab_cookies(
    tab: &headless_chrome::Tab,
    state_store: &Mutex<BrowserStateStore>,
    origin: &str,
) -> usize {
    if let Ok(cookies) = tab.get_cookies() {
        let count = cookies.len();
        let stored: Vec<StoredCookie> = cookies
            .into_iter()
            .map(|c| StoredCookie {
                name: c.name,
                value: c.value,
                domain: c.domain,
                path: c.path,
                secure: c.secure,
                http_only: c.http_only,
            })
            .collect();
        if let Ok(mut guard) = state_store.lock() {
            guard.remember_cookies(origin, stored, Instant::now());
        }
        return count;
    }
    0
}

fn wait_nav_signal(signal: &(Mutex<bool>, Condvar), timeout: Duration) {
    let (lock, cvar) = signal;
    let deadline = Instant::now() + timeout;
    let mut ready = lock.lock().unwrap_or_else(|e| e.into_inner());
    while !*ready {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let (guard, res) = cvar
            .wait_timeout(ready, deadline - now)
            .unwrap_or_else(|e| e.into_inner());
        ready = guard;
        if res.timed_out() {
            break;
        }
    }
}

fn document_received(final_url: &str, status: Option<u16>, html: &str) -> bool {
    if status.is_some() {
        return true;
    }
    if final_url.is_empty()
        || final_url == "about:blank"
        || final_url.starts_with("chrome-error://")
    {
        return false;
    }
    let compact: String = html
        .split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase();
    !matches!(
        compact.as_str(),
        "" | "<html><head></head><body></body></html>" | "<html><body></body></html>"
    )
}

/// CDP-backed [`BrowserRunner`] utilizing a lazily recycled host Chromium binary.
#[derive(Clone, Debug)]
pub struct CdpBrowserRunner {
    executable_path: PathBuf,
    state_store: Arc<Mutex<BrowserStateStore>>,
    max_bytes: usize,
}

impl CdpBrowserRunner {
    /// Creates a new CDP runner targeting `executable_path` with an isolated state store.
    pub fn new(executable_path: PathBuf) -> Self {
        Self {
            executable_path,
            state_store: Arc::new(Mutex::new(BrowserStateStore::default())),
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }

    /// Attaches a shared [`BrowserStateStore`] (e.g. from `ToolCache`) for in-memory cookie reuse.
    pub fn with_state_store(mut self, state_store: Arc<Mutex<BrowserStateStore>>) -> Self {
        self.state_store = state_store;
        self
    }

    /// Overrides the maximum returned HTML byte cap.
    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = max_bytes;
        self
    }

    fn render_once(
        &self,
        url: &str,
        timeout: Duration,
        allow_private: bool,
        browser: &Browser,
        ua: &str,
    ) -> Result<RenderedDocument, BrowserError> {
        let render_started = Instant::now();
        let mut diag = BrowserDiagnostics::default();
        let budget = timeout.clamp(
            Duration::from_millis(1_000),
            Duration::from_millis(MAX_FETCH_MS),
        );
        let deadline = Instant::now() + budget;

        let origin = origin_of(url);
        let fail_with_diag = |diag: &BrowserDiagnostics, err: BrowserError| -> BrowserError {
            emit_browser_diagnostics(
                url,
                &origin,
                render_started.elapsed().as_millis() as u64,
                Some(&err.to_string()),
                diag,
            );
            err
        };

        let context = browser.new_context().map_err(|e| {
            fail_with_diag(
                &diag,
                BrowserError::Launch(format!("failed to create browser context: {e}")),
            )
        })?;
        let context_id = context.get_id().to_string();
        let tab = context.new_tab().map_err(|e| {
            fail_with_diag(
                &diag,
                BrowserError::Launch(format!("failed to open browser tab: {e}")),
            )
        })?;
        let _guard = TabGuard {
            tab: &tab,
            context_id,
        };

        tab.set_default_timeout(budget.min(Duration::from_secs(15)));
        if !ua.is_empty() {
            let _ = tab.set_user_agent(ua, Some("en-US,en;q=0.9"), None);
        }
        let _ = tab.call_method(Page::AddScriptToEvaluateOnNewDocument {
            source: INIT_SCRIPT_JS.to_string(),
            world_name: None,
            include_command_line_api: None,
            run_immediately: None,
        });

        let stored_cookies = self
            .state_store
            .lock()
            .ok()
            .and_then(|mut s| s.stored_cookies(&origin, Instant::now()));
        let mut prior_cookie_names: HashSet<String> = HashSet::new();
        if let Some(cookies) = stored_cookies {
            diag.cookies_replayed = cookies.len();
            let mut params = Vec::with_capacity(cookies.len());
            for c in cookies {
                prior_cookie_names.insert(c.name.clone());
                params.push(Network::CookieParam {
                    name: c.name,
                    value: c.value,
                    url: Some(url.to_string()),
                    domain: if c.domain.is_empty() {
                        None
                    } else {
                        Some(c.domain)
                    },
                    path: if c.path.is_empty() {
                        None
                    } else {
                        Some(c.path)
                    },
                    secure: Some(c.secure),
                    http_only: Some(c.http_only),
                    same_site: None,
                    expires: None,
                    priority: None,
                    same_party: None,
                    source_scheme: None,
                    source_port: None,
                    partition_key: None,
                });
            }
            let _ = tab.set_cookies(params);
        }

        let _ = tab.call_method(Network::Enable {
            max_total_buffer_size: None,
            max_resource_buffer_size: None,
            max_post_data_size: None,
            report_direct_socket_traffic: None,
            enable_durable_messages: None,
        });

        let main_frame_id = tab
            .call_method(Page::GetFrameTree(None))
            .ok()
            .map(|ft| ft.frame_tree.frame.id);

        #[derive(Default)]
        struct ResponseMeta {
            status: Option<u16>,
            headers: HashMap<String, String>,
            final_url: Option<String>,
        }
        let response_meta = Arc::new(Mutex::new(ResponseMeta::default()));
        let nav_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let ssrf_blocked: Arc<Mutex<Option<UnsafeUrlError>>> = Arc::new(Mutex::new(None));

        let meta_listener = Arc::clone(&response_meta);
        let nav_listener = Arc::clone(&nav_signal);
        let frame_filter = main_frame_id.clone();
        let _listener_guard = tab
            .add_event_listener(Arc::new(move |event: &Event| match event {
                Event::NetworkResponseReceived(ev) => {
                    if ev.params.Type == Network::ResourceType::Document {
                        let matches_main = frame_filter.as_ref().is_none_or(|fid| {
                            ev.params.frame_id.as_ref().is_none_or(|ef| ef == fid)
                        });
                        if matches_main && let Ok(mut meta) = meta_listener.lock() {
                            meta.status = Some(ev.params.response.status as u16);
                            meta.headers = extract_headers_map(&ev.params.response.headers);
                            meta.final_url = Some(ev.params.response.url.clone());
                        }
                    }
                }
                Event::PageLifecycleEvent(ev) => {
                    let matches_main = frame_filter
                        .as_ref()
                        .is_none_or(|fid| &ev.params.frame_id == fid);
                    if matches_main
                        && matches!(
                            ev.params.name.as_str(),
                            "DOMContentLoaded" | "load" | "networkAlmostIdle"
                        )
                    {
                        let (lock, cvar) = &*nav_listener;
                        if let Ok(mut ready) = lock.lock() {
                            *ready = true;
                            cvar.notify_all();
                        }
                    }
                }
                _ => {}
            }))
            .map_err(|e| BrowserError::Io(format!("failed to attach CDP listener: {e}")))?;

        let patterns = [
            Fetch::RequestPattern {
                url_pattern: None,
                resource_Type: Some(Network::ResourceType::Media),
                request_stage: Some(Fetch::RequestStage::Request),
            },
            Fetch::RequestPattern {
                url_pattern: None,
                resource_Type: Some(Network::ResourceType::Font),
                request_stage: Some(Fetch::RequestStage::Request),
            },
            Fetch::RequestPattern {
                url_pattern: None,
                resource_Type: Some(Network::ResourceType::Document),
                request_stage: Some(Fetch::RequestStage::Request),
            },
        ];
        let _ = tab.enable_fetch(Some(&patterns), None);
        let ssrf_intercept = Arc::clone(&ssrf_blocked);
        let _ = tab.enable_request_interception(Arc::new(
            move |_transport, _session_id, event: Fetch::events::RequestPausedEvent| {
                let rtype = event.params.resource_Type;
                if matches!(
                    rtype,
                    Network::ResourceType::Media | Network::ResourceType::Font
                ) {
                    return headless_chrome::browser::tab::RequestPausedDecision::Fail(
                        Fetch::FailRequest {
                            request_id: event.params.request_id,
                            error_reason: Network::ErrorReason::BlockedByClient,
                        },
                    );
                }
                if rtype == Network::ResourceType::Document {
                    let req_url = &event.params.request.url;
                    if (req_url.starts_with("http://") || req_url.starts_with("https://"))
                        && let Err(err) = validate_url(req_url, allow_private, &SystemHostResolver)
                    {
                        if let Ok(mut slot) = ssrf_intercept.lock() {
                            *slot = Some(err);
                        }
                        return headless_chrome::browser::tab::RequestPausedDecision::Fail(
                            Fetch::FailRequest {
                                request_id: event.params.request_id,
                                error_reason: Network::ErrorReason::BlockedByClient,
                            },
                        );
                    }
                }
                headless_chrome::browser::tab::RequestPausedDecision::Continue(None)
            },
        ));

        let goto_timeout = budget.saturating_sub(Duration::from_millis(NAV_RESERVE_MS));
        let nav_result = tab.navigate_to(url);
        if nav_result.is_ok() {
            wait_nav_signal(&nav_signal, goto_timeout.max(Duration::from_millis(500)));
        }

        if let Some(err) = ssrf_blocked.lock().ok().and_then(|mut g| g.take()) {
            return Err(fail_with_diag(
                &diag,
                BrowserError::UnsafeRedirect(err.to_string()),
            ));
        }

        let probe = CdpTabProbe { tab: &tab };
        let mut html = read_tab_html(&tab);
        let (mut status, mut headers, mut final_url) = {
            let meta = response_meta.lock().unwrap_or_else(|e| e.into_inner());
            (
                meta.status,
                meta.headers.clone(),
                meta.final_url
                    .clone()
                    .or_else(|| probe.current_url())
                    .unwrap_or_else(|| url.to_string()),
            )
        };

        if !document_received(&final_url, status, &html) {
            let detail = nav_result
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| "no document received".to_string());
            return Err(fail_with_diag(&diag, BrowserError::Io(detail)));
        }

        let info = classify_str(status, Some(&html), Some(&headers));
        let mut known_static = false;
        if worth_watching(status, &html, &info) {
            diag.challenge_watched = true;
            diag.challenge_initial_reason = info.reason.map(str::to_string);
            let hits = self
                .state_store
                .lock()
                .map(|mut s| s.static_wall_hits(&origin, Instant::now()))
                .unwrap_or(0);
            diag.static_wall_prior_hits = hits;
            let stable_dur = if hits >= STATIC_WALL_AFTER {
                Duration::from_millis(STATIC_WALL_STABLE_MS)
            } else {
                Duration::from_millis(CHALLENGE_STABLE_MS)
            };
            let watch_started = Instant::now();
            let watch = wait_for_challenge_resolution(
                &probe,
                deadline,
                stable_dur,
                Duration::from_millis(CHALLENGE_POLL_MS),
            );
            diag.challenge_waited_ms = watch_started.elapsed().as_millis() as u64;
            diag.challenge_cleared = watch.cleared;
            diag.challenge_static_wall = watch.static_wall;
            known_static = watch.static_wall;
            if let Ok(mut s) = self.state_store.lock() {
                if watch.static_wall {
                    s.record_static_wall(&origin, Instant::now());
                } else if watch.cleared {
                    s.clear_static_wall(&origin);
                }
            }
            html = read_tab_html(&tab);
            if let Ok(meta) = response_meta.lock() {
                status = meta.status;
                headers = meta.headers.clone();
                if let Some(ref f) = meta.final_url {
                    final_url = f.clone();
                }
            }

            let names = cookie_names(&tab);
            let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
            if classify_str(status, Some(&html), Some(&headers)).blocked
                && has_new_clearance_cookie(&name_refs, &prior_cookie_names)
            {
                let left = deadline.saturating_duration_since(Instant::now());
                if left > Duration::from_millis(RELOAD_MIN_MS + FINALIZE_RESERVE_MS) {
                    if let Ok(mut ready) = nav_signal.0.lock() {
                        *ready = false;
                    }
                    if tab.reload(false, None).is_ok() {
                        diag.clearance_reloaded = true;
                        wait_nav_signal(
                            &nav_signal,
                            left.saturating_sub(Duration::from_millis(FINALIZE_RESERVE_MS)),
                        );
                        if let Some(err) = ssrf_blocked.lock().ok().and_then(|mut g| g.take()) {
                            return Err(fail_with_diag(
                                &diag,
                                BrowserError::UnsafeRedirect(err.to_string()),
                            ));
                        }
                        html = read_tab_html(&tab);
                        if let Ok(meta) = response_meta.lock() {
                            status = meta.status;
                            headers = meta.headers.clone();
                            if let Some(ref f) = meta.final_url {
                                final_url = f.clone();
                            }
                        }
                    }
                }
            }
        }

        let content_type = headers.get("content-type").cloned();
        if looks_like_js_shell(Some(&html), status, content_type.as_deref()) && !known_static {
            let left = deadline
                .saturating_duration_since(Instant::now())
                .saturating_sub(Duration::from_millis(FINALIZE_RESERVE_MS));
            if left > Duration::from_millis(1_500) {
                diag.settle_ran = true;
                diag.settle_chars_before = visible_len(&html);
                let settle_started = Instant::now();
                settle_until_arrived(
                    &probe,
                    left.min(Duration::from_millis(IDLE_MAX_WAIT_MS)),
                    Duration::from_millis(IDLE_POLL_MS),
                );
                diag.settle_waited_ms = settle_started.elapsed().as_millis() as u64;
                let settled = read_tab_html(&tab);
                if settled.len() > html.len() {
                    html = settled;
                }
                diag.settle_chars_after = visible_len(&html);
            }
        }

        if looks_like_js_shell(Some(&html), status, content_type.as_deref()) {
            diag.shadow_flatten_ran = true;
            let before = visible_len(&html);
            diag.shadow_chars_before = before;
            if let Some(flat) =
                eval_json(&tab, SHADOW_FLATTEN_JS).and_then(|v| v.as_str().map(str::to_string))
            {
                let after = visible_len(&flat);
                diag.shadow_chars_after = after;
                if !flat.is_empty() && after > before && after >= JS_SHELL_VISIBLE_FLOOR {
                    html = flat;
                    diag.shadow_flatten_used = true;
                }
            }
        }

        if let Some(live_url) = probe.current_url()
            && !live_url.is_empty()
            && live_url != "about:blank"
        {
            final_url = live_url;
        }

        diag.cookies_stored = store_tab_cookies(&tab, &self.state_store, &origin);
        diag.truncated = html.len() > self.max_bytes;
        emit_browser_diagnostics(
            url,
            &origin,
            render_started.elapsed().as_millis() as u64,
            None,
            &diag,
        );

        Ok(RenderedDocument {
            status,
            final_url,
            content_type,
            html_body: truncate_utf8(&html, self.max_bytes),
            headers,
            diagnostics: diag,
        })
    }
}

impl BrowserRunner for CdpBrowserRunner {
    fn render_url(&self, url: &str, timeout: Duration) -> Result<RenderedDocument, BrowserError> {
        self.render_url_with_options(url, timeout, false)
    }

    fn render_url_with_options(
        &self,
        url: &str,
        timeout: Duration,
        allow_private: bool,
    ) -> Result<RenderedDocument, BrowserError> {
        let (browser, ua) = acquire_browser(&self.executable_path)?;
        let res = self.render_once(url, timeout, allow_private, &browser, &ua);
        match res {
            Ok(doc) => {
                release_browser(false);
                Ok(doc)
            }
            Err(BrowserError::UnsafeRedirect(msg)) => {
                release_browser(false);
                Err(BrowserError::UnsafeRedirect(msg))
            }
            Err(err) => {
                let err_str = err.to_string().to_ascii_lowercase();
                let dead = err_str.contains("closed")
                    || err_str.contains("connection")
                    || err_str.contains("context");
                release_browser(dead);
                if dead {
                    let (fresh_browser, fresh_ua) = acquire_browser(&self.executable_path)?;
                    let retry =
                        self.render_once(url, timeout, allow_private, &fresh_browser, &fresh_ua);
                    release_browser(retry.is_err());
                    retry.map(|mut doc| {
                        doc.diagnostics.browser_retried = true;
                        doc
                    })
                } else {
                    Err(err)
                }
            }
        }
    }

    fn user_agent(&self) -> Option<String> {
        let guard = shared_browser_slot().lock().ok()?;
        guard
            .as_ref()
            .filter(|m| m.executable_path == self.executable_path && !m.user_agent.is_empty())
            .map(|m| m.user_agent.clone())
    }
}

#[cfg(test)]
#[path = "browser_tier_tests.rs"]
mod tests;
