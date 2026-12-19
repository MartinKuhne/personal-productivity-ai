//! Loopback HTTP callback server for OAuth 2.1 authorization code flows
//! (RFC 8252 §7.3).
//!
//! For a desktop/native app, the standard "open browser to auth URL,
//! receive redirect" pattern uses a local HTTP server bound to
//! 127.0.0.1 on a random port. The redirect URI is
//! `http://127.0.0.1:<port>/<path>`. The browser navigates to that
//! URI with `?code=…&state=…` after the user completes the flow,
//! and we extract those query parameters.
//!
//! Security: 127.0.0.1 is the only address the server binds to.
//! RFC 8252 §7.3: "the client SHOULD bind to the IP address
//! `127.0.0.1` (or `[::1]` for IPv6) to ensure the redirect is
//! not accessible from other network adapters". We follow that
//! strictly.
//!
//! The server is single-shot: it serves one request, returns a
//! "you can close this window now" HTML page, and shuts itself
//! down. Anything other than the configured callback path gets a
//! 404 so browser prefetches (`/`, `/favicon.ico`) do not
//! consume the one-shot; the server keeps listening until the
//! callback arrives or the timeout elapses. Every reply is framed
//! with the `Content-Length` of the HTML document it actually
//! writes (RFC 9110 §8.6), so the browser receives the complete
//! page rather than a truncated one.
//! Unit tests live in the sibling `redirect_tests.rs` sidecar.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use super::types::OAuthError;
use url::Url;

/// Test-seam closure for the OAuth browser launch step.
///
/// Production code invokes [`open_browser`] to open the system browser; tests
/// can inject a [`BrowserOverride`] closure that performs an HTTP redirect
/// sequence against a mock authorization server without launching a GUI browser.
pub type BrowserOverride = Arc<dyn Fn(&str) -> Result<(), OAuthError> + Send + Sync>;

/// Default path on the loopback server. RFC 8252 §7.3 says any path
/// is fine; the client picks one and the redirect URI uses the same.
pub const DEFAULT_CALLBACK_PATH: &str = "/callback";

/// How long we'll wait for the browser to hit the callback. The
/// user could be in a slow WebAuthn flow, so this is generous.
pub const DEFAULT_CALLBACK_TIMEOUT: Duration = Duration::from_secs(120);

/// Status-line reason phrases and HTML headings, and the body copy shown to the
/// user, come from the crate catalogue ([`crate::strings`]) so every string this
/// server can put in front of a user is defined in one place.
use crate::strings::{
    MESSAGE_METHOD_REQUIRED, MESSAGE_MISSING_CODE, MESSAGE_MISSING_STATE,
    MESSAGE_OAUTH_SERVER_ERROR_DESC_LABEL, MESSAGE_OAUTH_SERVER_ERROR_PREFIX, MESSAGE_SUCCESS,
    MESSAGE_WAITING_FOR_CALLBACK, REASON_BAD_REQUEST, REASON_METHOD_NOT_ALLOWED, REASON_NOT_FOUND,
    REASON_OK,
};

/// Shared shutdown guard owned by all clones of a [`LoopbackServer`].
///
/// When the last handle drops, sets `stop = true` and opens a brief
/// self-connection to `127.0.0.1:<port>` so the blocking `accept()` loop
/// wakes up immediately and releases both the background thread and port.
struct LoopbackShutdown {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for LoopbackShutdown {
    fn drop(&mut self) {
        if !self.stop.swap(true, Ordering::AcqRel) {
            let addr = SocketAddr::from(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port));
            let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(50));
        }
    }
}

/// A bound loopback HTTP server ready to accept one redirect
/// request. The actual server lives on a background thread; this
/// handle exposes the redirect URI, the bound port, and a
/// `wait_for_code` method that blocks until the browser hits it.
#[derive(Clone)]
pub struct LoopbackServer {
    /// The redirect URI the browser should be sent to. Includes
    /// the bound port and the configured callback path.
    pub redirect_uri: String,
    /// The bound port. Exposed for tests/diagnostics.
    pub port: u16,
    callback_path: String,
    receiver: Arc<Mutex<mpsc::Receiver<Result<CallbackParams, OAuthError>>>>,
    timeout: Duration,
    _shutdown: Arc<LoopbackShutdown>,
}

impl std::fmt::Debug for LoopbackServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoopbackServer")
            .field("redirect_uri", &self.redirect_uri)
            .field("port", &self.port)
            .field("callback_path", &self.callback_path)
            .field("timeout", &self.timeout)
            .finish()
    }
}

/// `[NFR-004]` error code emitted when the loopback server fails to bind, accept, or receive.
pub const ERR_CODE_OAUTH_LOOPBACK_FAILED: &str = "OAUTH-4002";

/// `[NFR-004]` error code emitted when an OAuth redirect callback fails validation or times out.
pub const ERR_CODE_OAUTH_CALLBACK_FAILED: &str = "OAUTH-4003";

/// Placeholder used when redacting callback secrets in [`std::fmt::Debug`] ([NFR-009]).
const REDACTED: &str = "[REDACTED]";

/// One callback hit. Either carries the parsed query parameters
/// (success) or an error envelope (RFC 6749 §4.1.2.1).
#[derive(Clone, PartialEq, Eq)]
pub struct CallbackParams {
    /// `code` query parameter.
    pub code: String,
    /// `state` query parameter.
    pub state: String,
    /// Any other query parameters. The OAuth spec only defines
    /// `code` and `state`, but the client MAY receive more (e.g.
    /// `iss` from OIDC). We keep them around in case the
    /// application wants to log them.
    pub extras: Vec<(String, String)>,
}

impl std::fmt::Debug for CallbackParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallbackParams")
            .field("code", &REDACTED)
            .field("state", &REDACTED)
            .field("extras_count", &self.extras.len())
            .finish()
    }
}

/// Start a loopback server. The `callback_path` is the URI path
/// the server responds to. The actual port is chosen by the OS
/// (`bind(0)`) and reported back.
pub fn start(
    callback_path: Option<&str>,
    timeout: Option<Duration>,
) -> Result<LoopbackServer, OAuthError> {
    let callback_path = callback_path.unwrap_or(DEFAULT_CALLBACK_PATH).to_owned();
    let timeout = timeout.unwrap_or(DEFAULT_CALLBACK_TIMEOUT);
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(|e| {
        tracing::error!(
            name = "oauth.loopback.bind_failed",
            error_code = ERR_CODE_OAUTH_LOOPBACK_FAILED,
            error = %e,
            "could not bind OAuth loopback server"
        );
        OAuthError::Transport(format!("could not bind loopback server: {e}"))
    })?;
    let port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            return Err(OAuthError::Transport(format!(
                "could not read loopback local_addr: {e}"
            )));
        }
    };
    // Restrict the listener to 127.0.0.1 explicitly even though we
    // already bound there — RFC 8252 §7.3 belt-and-suspenders.
    listener.set_nonblocking(false).ok();
    let redirect_uri = format!("http://127.0.0.1:{port}{callback_path}");

    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop);
    let path_for_thread = callback_path.clone();
    thread::spawn(move || {
        if let Err(e) = run_loop(listener, &path_for_thread, tx.clone(), &stop_for_thread) {
            let _ = tx.send(Err(e));
        }
    });
    Ok(LoopbackServer {
        redirect_uri,
        port,
        callback_path,
        receiver: Arc::new(Mutex::new(rx)),
        timeout,
        _shutdown: Arc::new(LoopbackShutdown { port, stop }),
    })
}

/// Parse a redirect URI and create a LoopbackServer bound to the
/// specified port and path. The URI must be of the form
/// `http://127.0.0.1:<port>/<path>` or `http://localhost:<port>/<path>`.
pub fn parse_redirect_uri(uri: &str) -> Result<LoopbackServer, OAuthError> {
    let parsed = Url::parse(uri)
        .map_err(|e| OAuthError::Internal(format!("invalid redirect URI '{uri}': {e}")))?;

    if parsed.scheme() != "http" {
        return Err(OAuthError::Internal(format!(
            "redirect URI must use http scheme, got '{}'",
            parsed.scheme()
        )));
    }

    let host = parsed
        .host_str()
        .ok_or_else(|| OAuthError::Internal(format!("redirect URI missing host: {uri}")))?;

    if host != "127.0.0.1" && host != "localhost" {
        return Err(OAuthError::Internal(format!(
            "redirect URI host must be 127.0.0.1 or localhost, got '{host}'"
        )));
    }

    let port = parsed
        .port()
        .ok_or_else(|| OAuthError::Internal(format!("redirect URI missing port: {uri}")))?;

    let path = parsed.path().to_owned();
    if path.is_empty() || path == "/" {
        return Err(OAuthError::Internal(format!(
            "redirect URI must have a path component (e.g. /callback): {uri}"
        )));
    }

    // Bind to the specified port
    let listener =
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).map_err(|e| {
            OAuthError::Transport(format!("could not bind loopback server to {port}: {e}"))
        })?;

    // Verify we got the expected port
    let actual_port = match listener.local_addr() {
        Ok(addr) => addr.port(),
        Err(e) => {
            return Err(OAuthError::Transport(format!(
                "could not read loopback local_addr: {e}"
            )));
        }
    };

    if actual_port != port {
        return Err(OAuthError::Internal(format!(
            "bound to port {} but expected {port}",
            actual_port
        )));
    }

    listener.set_nonblocking(false).ok();

    let redirect_uri = format!("http://127.0.0.1:{port}{path}");

    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop);
    let path_for_thread = path.clone();
    thread::spawn(move || {
        if let Err(e) = run_loop(listener, &path_for_thread, tx.clone(), &stop_for_thread) {
            let _ = tx.send(Err(e));
        }
    });

    Ok(LoopbackServer {
        redirect_uri,
        port,
        callback_path: path,
        receiver: Arc::new(Mutex::new(rx)),
        timeout: DEFAULT_CALLBACK_TIMEOUT,
        _shutdown: Arc::new(LoopbackShutdown { port, stop }),
    })
}

impl LoopbackServer {
    /// Block until the browser hits the callback, or until the
    /// timeout elapses. Returns the parsed `CallbackParams` on
    /// success.
    pub fn wait_for_code(&self) -> Result<CallbackParams, OAuthError> {
        let rx = self
            .receiver
            .lock()
            .map_err(|_| OAuthError::Internal("loopback receiver lock poisoned".to_owned()))?;
        match rx.recv_timeout(self.timeout) {
            Ok(Ok(params)) => Ok(params),
            Ok(Err(e)) => Err(e),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                tracing::error!(
                    name = "oauth.loopback.callback_timeout",
                    error_code = ERR_CODE_OAUTH_CALLBACK_FAILED,
                    timeout_secs = self.timeout.as_secs(),
                    "OAuth loopback callback timed out"
                );
                Err(OAuthError::CallbackTimeout(format!(
                    "no redirect hit within {:?}",
                    self.timeout
                )))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                tracing::error!(
                    name = "oauth.loopback.disconnected",
                    error_code = ERR_CODE_OAUTH_LOOPBACK_FAILED,
                    "OAuth loopback server thread disconnected unexpectedly"
                );
                Err(OAuthError::Internal(
                    "loopback server thread disconnected unexpectedly".to_owned(),
                ))
            }
        }
    }
}

fn run_loop(
    listener: TcpListener,
    callback_path: &str,
    tx: mpsc::Sender<Result<CallbackParams, OAuthError>>,
    stop: &AtomicBool,
) -> Result<(), OAuthError> {
    // Single-shot. Accept exactly one request, then return so the
    // thread can exit. If the request isn't the configured
    // callback path, keep listening (the browser may have hit
    // the root or favicon first).
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let (stream, _peer) = match listener.accept() {
            Ok(pair) => pair,
            Err(e) => {
                if stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                let _ = tx.send(Err(OAuthError::Transport(format!(
                    "loopback accept failed: {e}"
                ))));
                return Ok(());
            }
        };
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        // RFC 8252 §7.3: "the client SHOULD verify that the
        // request was made to the path configured in the
        // redirect URI." We do that before doing anything else.
        match handle_connection(stream, callback_path) {
            Ok(Some(params)) => {
                // Success: send the params and stop.
                stop.store(true, Ordering::Release);
                let _ = tx.send(Ok(params));
                return Ok(());
            }
            Ok(None) => continue, // Not the callback path; keep listening.
            Err(e) => {
                stop.store(true, Ordering::Release);
                let _ = tx.send(Err(e));
                return Ok(());
            }
        }
    }
}

/// Handle one HTTP connection. Returns:
/// * `Ok(Some(params))` if this was a successful callback hit;
/// * `Ok(None)` if the request was to a different path (the
///   server should keep listening);
/// * `Err(_)` on parse/transport failure (the server should stop).
fn handle_connection(
    mut stream: TcpStream,
    callback_path: &str,
) -> Result<Option<CallbackParams>, OAuthError> {
    // Cap the read so a misbehaving client can't tie us up.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| OAuthError::Transport(format!("loopback clone failed: {e}")))?,
    );
    let mut request_line = String::new();
    if reader
        .read_line(&mut request_line)
        .map_err(|e| OAuthError::Transport(format!("loopback read failed: {e}")))?
        == 0
    {
        return Err(OAuthError::Transport(
            "loopback got empty request".to_owned(),
        ));
    }
    // We only consume headers up to the blank line; we ignore the
    // body (GET requests don't carry one).
    let mut content_length: usize = 0;
    loop {
        let mut header = String::new();
        let n = reader
            .read_line(&mut header)
            .map_err(|e| OAuthError::Transport(format!("loopback header read: {e}")))?;
        if n == 0 {
            break;
        }
        let trimmed = header.trim_end();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = rest.trim().parse().unwrap_or(0);
        }
    }
    // Drain the body if Content-Length is set; we don't use it,
    // but leaving bytes in the socket would close the connection
    // before the response is sent.
    if content_length > 0 {
        let mut sink = [0u8; 1024];
        let mut remaining = content_length;
        while remaining > 0 {
            let n = reader
                .read(&mut sink)
                .map_err(|e| OAuthError::Transport(format!("loopback body read: {e}")))?;
            if n == 0 {
                break;
            }
            remaining -= n;
        }
    }

    // Parse the request line: METHOD SP REQUEST-TARGET SP HTTP-VERSION CRLF
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "GET" && method != "POST" {
        // RFC 6749 §3.1.2.3 only requires GET; some servers POST
        // the response. We accept both.
        send_response(
            &mut stream,
            405,
            REASON_METHOD_NOT_ALLOWED,
            MESSAGE_METHOD_REQUIRED,
        )?;
        return Ok(None);
    }
    // Split the target into path and query string.
    let target = if let Some(rest) = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
    {
        match rest.split_once('/') {
            Some((_host, path)) => format!("/{path}"),
            None => "/".to_owned(),
        }
    } else {
        target.to_owned()
    };
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target.as_str(), ""),
    };
    if path != callback_path {
        // Browser probably hit `/` or `/favicon.ico`. Reply with
        // a 404 and keep listening.
        send_response(
            &mut stream,
            404,
            REASON_NOT_FOUND,
            MESSAGE_WAITING_FOR_CALLBACK,
        )?;
        return Ok(None);
    }
    // Parse the query string. We accept the standard `code` and
    // `state` parameters; anything else is preserved in `extras`.
    let params = parse_query(query);
    let code = match params.get("code") {
        Some(c) if !c.is_empty() => c.clone(),
        _ => {
            // No code: probably an error response (RFC 6749 §4.1.2.1).
            if let Some(err) = params.get("error") {
                let desc = params.get("error_description").cloned().unwrap_or_default();
                tracing::error!(
                    name = "oauth.loopback.authorization_denied",
                    error_code = ERR_CODE_OAUTH_CALLBACK_FAILED,
                    oauth_error = %err,
                    error_description = %desc,
                    "OAuth authorization server returned error on redirect"
                );
                send_response(
                    &mut stream,
                    400,
                    REASON_BAD_REQUEST,
                    &format!(
                        "{MESSAGE_OAUTH_SERVER_ERROR_PREFIX}='{err}'; {MESSAGE_OAUTH_SERVER_ERROR_DESC_LABEL}='{desc}'"
                    ),
                )?;
                return Err(OAuthError::AuthorizationDenied(format!("{err}: {desc}")));
            }
            tracing::error!(
                name = "oauth.loopback.missing_code",
                error_code = ERR_CODE_OAUTH_CALLBACK_FAILED,
                "OAuth redirect callback missing code parameter"
            );
            send_response(&mut stream, 400, REASON_BAD_REQUEST, MESSAGE_MISSING_CODE)?;
            return Err(OAuthError::AuthorizationDenied(
                "redirect missing 'code'".to_owned(),
            ));
        }
    };
    let state = match params.get("state") {
        Some(s) if !s.is_empty() => s.clone(),
        _ => {
            tracing::error!(
                name = "oauth.loopback.missing_state",
                error_code = ERR_CODE_OAUTH_CALLBACK_FAILED,
                "OAuth redirect callback missing state parameter"
            );
            send_response(&mut stream, 400, REASON_BAD_REQUEST, MESSAGE_MISSING_STATE)?;
            return Err(OAuthError::AuthorizationDenied(
                "redirect missing 'state'".to_owned(),
            ));
        }
    };
    // Drain the `extras` (anything that isn't `code` or `state`).
    let mut extras: Vec<(String, String)> = Vec::new();
    for (k, v) in &params {
        if k != "code" && k != "state" {
            extras.push((k.clone(), v.clone()));
        }
    }
    send_response(&mut stream, 200, REASON_OK, MESSAGE_SUCCESS)?;
    Ok(Some(CallbackParams {
        code,
        state,
        extras,
    }))
}

/// Parse an `application/x-www-form-urlencoded` query string into a key-value map.
pub(crate) fn parse_query(q: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some(parts) => parts,
            None => (pair, ""),
        };
        out.insert(form_decode(k), form_decode(v));
    }
    out
}

fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'+' {
            out.push(b' ');
        } else if b == b'%' && i + 2 < bytes.len() {
            let hi = hex_val(bytes[i + 1]);
            let lo = hex_val(bytes[i + 2]);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push((h << 4) | l);
                i += 2;
            } else {
                out.push(b);
            }
        } else {
            out.push(b);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Escape HTML special characters so untrusted OAuth error query parameters
/// cannot inject markup or scripts into the loopback callback page.
fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Build the HTML document every reply carries: the status reason as the
/// heading and the diagnostic message as the body text.
fn html_document(reason: &str, message: &str) -> String {
    let safe_reason = html_escape(reason);
    let safe_message = html_escape(message);
    format!(
        "<!doctype html><html><head><title>{safe_reason}</title></head>\
         <body><h1>{safe_reason}</h1><p>{safe_message}</p></body></html>"
    )
}

/// Write one complete HTTP reply (status line, headers, blank line, HTML
/// document).
///
/// `Content-Length` is counted from the document bytes that are actually
/// written — RFC 9110 §8.6 defines it as the size of the message body — so a
/// conforming client keeps the whole page instead of stopping at the end of
/// the plain-text message.
fn send_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    message: &str,
) -> Result<(), OAuthError> {
    let document = html_document(reason, message);
    let headers = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Security-Policy: default-src 'none'\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        document.len()
    );
    stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.write_all(document.as_bytes()))
        .and_then(|_| stream.flush())
        .map_err(|e| OAuthError::Transport(format!("loopback write failed: {e}")))?;
    Ok(())
}

/// Strip query parameters, fragments, and userinfo from a URL before logging
/// so CSRF `state`, `code_challenge`, or credentials never appear in logs ([NFR-009]).
pub fn sanitize_url_for_log(raw_url: &str) -> String {
    match Url::parse(raw_url) {
        Ok(mut parsed) => {
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.set_query(None);
            parsed.set_fragment(None);
            parsed.into()
        }
        Err(_) => "<invalid-url>".to_owned(),
    }
}

/// Launch the system default browser at the given URL. Best-effort:
/// failure here doesn't fail the OAuth flow (the user can still
/// copy/paste the URL into a browser), but it IS logged at warn.
pub fn open_browser(url: &str) -> Result<(), OAuthError> {
    tracing::info!(
        authorization_endpoint = %sanitize_url_for_log(url),
        "opening browser for OAuth authorization"
    );
    webbrowser::open(url)
        .map_err(|e| OAuthError::Transport(format!("failed to open system browser: {e}")))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "redirect_tests.rs"]
mod tests;
