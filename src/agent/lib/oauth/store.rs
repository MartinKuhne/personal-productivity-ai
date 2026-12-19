//! Secure token store for OAuth 2.1 access / refresh tokens and small
//! provider metadata entries.
//!
//! Tokens are kept in two layers:
//!
//! 1. **In-memory cache**, keyed by a canonical resource URI or provider key.
//!    Thread-safe via a single `Mutex<Inner>`. The hot path (`get`) only
//!    touches this layer.
//! 2. **Disk persistence** as a JSON file in a caller-injected directory
//!    (`RUST-024`, `RUST-006`). The file is written atomically via a sibling
//!    temp file and with restrictive OS permissions (`0600` on POSIX;
//!    best-effort ACL on Windows).
//!
//! Tokens carry their own expiry (RFC 6749 §5.1 `expires_in`). The store
//! applies a small skew window (default 30s) so callers can refresh
//! proactively before the server rejects the token. Tokens with no expiry
//! are treated as long-lived and are only refreshed after a 401.
//! Unit tests live in the sibling `store_tests.rs` sidecar.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::types::{OAuthError, TokenResponse};

/// Placeholder used when redacting token values in [`fmt::Debug`] output (`[NFR-009]`).
const REDACTED: &str = "[REDACTED]";

/// How long before the advertised expiry we treat the token as
/// already expired. Lets us refresh proactively without racing the
/// resource server's clock.
pub const DEFAULT_EXPIRY_SKEW: Duration = Duration::from_secs(30);

/// Default file name used for the on-disk MCP token store, written under
/// the directory supplied to [`TokenStore::open`].
pub const TOKEN_STORE_FILE_NAME: &str = "mcp-oauth-tokens.json";

/// `[NFR-004]` error code emitted when reading/parsing the on-disk OAuth token store fails.
pub const ERR_CODE_OAUTH_STORE_READ_FAILED: &str = "OAUTH-4004";

/// `[NFR-004]` error code emitted when flushing the OAuth token store on drop fails.
pub const ERR_CODE_OAUTH_STORE_WRITE_FAILED: &str = "OAUTH-4005";

/// Schema version of the on-disk file. Bumped if we ever change
/// the on-disk representation. We refuse to read unknown future
/// versions rather than risk silently misinterpreting them.
pub const STORE_SCHEMA_VERSION: u32 = 1;

/// One persisted token entry.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredToken {
    /// The access token.
    pub access_token: String,
    /// The token type, typically `"Bearer"`. We only ever act on
    /// bearer tokens today.
    pub token_type: String,
    /// Expiry timestamp (epoch seconds) as reported by the server,
    /// or `None` for tokens that don't expire. We translate
    /// `expires_in` to this at write time so the on-disk format
    /// is unambiguous.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Refresh token, if the server issued one.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Scopes the token is scoped to.
    #[serde(default)]
    pub scope: Vec<String>,
    /// Client ID used to mint this token. Needed for refresh
    /// (the client may have re-registered between tokens).
    #[serde(default)]
    pub client_id: Option<String>,
    /// Authorization server issuer URL this token came from.
    /// Together with `client_id` this fully identifies the
    /// `(AS, client, resource)` triple the refresh must use.
    #[serde(default)]
    pub issuer: Option<String>,
}

impl fmt::Debug for StoredToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoredToken")
            .field("access_token", &REDACTED)
            .field("token_type", &self.token_type)
            .field("expires_at", &self.expires_at)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| REDACTED),
            )
            .field("scope", &self.scope)
            .field("client_id", &self.client_id)
            .field("issuer", &self.issuer)
            .finish()
    }
}

impl StoredToken {
    /// Build a [`StoredToken`] from a fresh [`TokenResponse`].
    /// `now` is the wall-clock at which the response was received;
    /// it lets tests inject a deterministic clock.
    pub fn from_response(
        response: &TokenResponse,
        now: std::time::SystemTime,
        client_id: Option<String>,
        issuer: Option<String>,
    ) -> Self {
        let expires_at = response.expires_in.and_then(|secs| {
            now.checked_add(Duration::from_secs(secs))
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
        });
        Self {
            access_token: response.access_token.clone(),
            token_type: response.token_type.clone(),
            expires_at,
            refresh_token: response.refresh_token.clone(),
            scope: response.scope.clone(),
            client_id,
            issuer,
        }
    }

    /// `true` if this token is past its expiry (with the supplied
    /// skew applied). Tokens with no expiry are never considered
    /// expired by this method — callers still respond to 401/403 from
    /// the resource server.
    pub fn is_expired(&self, now: std::time::SystemTime, skew: Duration) -> bool {
        match self.expires_at {
            Some(exp) => match now.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => d.as_secs() as i64 >= exp - skew.as_secs() as i64,
                Err(_) => false,
            },
            None => false,
        }
    }
}

/// On-disk envelope. Keeps a schema version so we can detect and
/// refuse to read a future format.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct OnDiskStore {
    schema_version: u32,
    /// Keyed by the canonical resource URI or provider key.
    tokens: HashMap<String, StoredToken>,
    /// Optional non-secret string metadata persisted alongside tokens
    /// (for example a stable `ext_agent_host_id` URN).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    metadata: HashMap<String, String>,
}

/// Thread-safe in-memory + on-disk token store.
pub struct TokenStore {
    inner: Mutex<Inner>,
    /// Serializes disk writes so concurrent `flush()` calls never race on
    /// temp-file writes/renames or clear `dirty` out of order.
    flush_lock: Mutex<()>,
    path: Option<PathBuf>,
    skew: Duration,
}

impl fmt::Debug for TokenStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token_count = self.inner.lock().map(|i| i.tokens.len()).unwrap_or(0);
        f.debug_struct("TokenStore")
            .field("path", &self.path)
            .field("skew", &self.skew)
            .field("token_count", &token_count)
            .finish()
    }
}

struct Inner {
    tokens: HashMap<String, StoredToken>,
    metadata: HashMap<String, String>,
    dirty: bool,
    /// Monotonically incremented on every mutation so `flush()` only clears
    /// `dirty` when no newer mutation landed while disk I/O was in flight.
    generation: u64,
}

impl TokenStore {
    /// Open (or create) a token store rooted at `dir` using the default
    /// [`TOKEN_STORE_FILE_NAME`]. Tokens are persisted lazily on [`Self::flush`]
    /// or drop.
    pub fn open(dir: &Path) -> Result<Self, OAuthError> {
        Self::open_named(dir, TOKEN_STORE_FILE_NAME)
    }

    /// Open (or create) a token store stored at `dir.join(file_name)`.
    ///
    /// If the existing file is unreadable or corrupt, the store degrades to
    /// empty (logging a warning) so application startup is never blocked.
    pub fn open_named(dir: &Path, file_name: &str) -> Result<Self, OAuthError> {
        let path = dir.join(file_name);
        let (tokens, metadata) = if path.exists() {
            match Self::read_disk(&path) {
                Ok(parsed) => (parsed.tokens, parsed.metadata),
                Err(e) => {
                    // Treat an unreadable store as "no tokens"; the
                    // user would rather log in again than see the
                    // app fail to start. Log at ERROR with [NFR-004]
                    // code and omit full user path per [NFR-009].
                    tracing::error!(
                        name = "oauth.store.read_failed",
                        error_code = ERR_CODE_OAUTH_STORE_READ_FAILED,
                        file = %file_name,
                        error = %e,
                        "could not read OAuth token store; starting empty"
                    );
                    (HashMap::new(), HashMap::new())
                }
            }
        } else {
            (HashMap::new(), HashMap::new())
        };
        Ok(Self {
            inner: Mutex::new(Inner {
                tokens,
                metadata,
                dirty: false,
                generation: 0,
            }),
            flush_lock: Mutex::new(()),
            path: Some(path),
            skew: DEFAULT_EXPIRY_SKEW,
        })
    }

    /// Construct an in-memory-only store (no on-disk persistence).
    /// Used by tests and by callers that have not yet wired up a
    /// data dir.
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(Inner {
                tokens: HashMap::new(),
                metadata: HashMap::new(),
                dirty: false,
                generation: 0,
            }),
            flush_lock: Mutex::new(()),
            path: None,
            skew: DEFAULT_EXPIRY_SKEW,
        }
    }

    /// Set the expiry skew used by [`StoredToken::is_expired`]. Default
    /// is [`DEFAULT_EXPIRY_SKEW`]. Tests can shorten or lengthen it.
    pub fn set_skew(&mut self, skew: Duration) {
        self.skew = skew;
    }

    /// Return the expiry skew currently configured on this store.
    pub fn skew(&self) -> Duration {
        self.skew
    }

    /// Look up the token for a given resource URL or provider key.
    /// Returns `None` if there is no token.
    pub fn get(&self, resource: &str) -> Option<StoredToken> {
        self.inner.lock().ok()?.tokens.get(resource).cloned()
    }

    /// Returns `true` if the token for `resource` is present and
    /// not yet within the expiry skew window.
    pub fn is_fresh(&self, resource: &str) -> bool {
        let now = std::time::SystemTime::now();
        match self.get(resource) {
            Some(t) => !t.is_expired(now, self.skew),
            None => false,
        }
    }

    /// Store a token for the given resource URL or provider key. Marks
    /// the store dirty; the next call to [`Self::flush`] (or
    /// drop) writes to disk.
    pub fn put(&self, resource: &str, token: StoredToken) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.tokens.insert(resource.to_owned(), token);
            inner.dirty = true;
            inner.generation = inner.generation.wrapping_add(1);
        }
    }

    /// Remove the token for the given key in memory. Marks the store dirty if
    /// an entry was present.
    pub fn invalidate(&self, resource: &str) {
        if let Ok(mut inner) = self.inner.lock()
            && inner.tokens.remove(resource).is_some()
        {
            inner.dirty = true;
            inner.generation = inner.generation.wrapping_add(1);
        }
    }

    /// Remove the token for `key` and persist the change immediately to disk.
    ///
    /// Idempotent: removing a missing key succeeds without rewriting disk.
    pub fn remove(&self, key: &str) -> Result<(), OAuthError> {
        self.invalidate(key);
        self.flush()
    }

    /// Forget every token. Used when the user signs out or the
    /// app is reset.
    pub fn clear(&self) {
        if let Ok(mut inner) = self.inner.lock()
            && !inner.tokens.is_empty()
        {
            inner.tokens.clear();
            inner.dirty = true;
            inner.generation = inner.generation.wrapping_add(1);
        }
    }

    /// Read a persisted non-secret metadata value by key.
    pub fn get_metadata(&self, key: &str) -> Option<String> {
        self.inner.lock().ok()?.metadata.get(key).cloned()
    }

    /// Set a non-secret metadata value in memory and mark the store dirty.
    pub fn set_metadata(&self, key: &str, value: String) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.metadata.insert(key.to_owned(), value);
            inner.dirty = true;
            inner.generation = inner.generation.wrapping_add(1);
        }
    }

    /// Return an existing metadata value for `key`, or compute, store, and
    /// persist a new one via `make_value`.
    pub fn get_or_create_metadata<F>(&self, key: &str, make_value: F) -> Result<String, OAuthError>
    where
        F: FnOnce() -> String,
    {
        let (value, created) = {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| OAuthError::Internal("token store lock poisoned".to_owned()))?;
            if let Some(existing) = inner.metadata.get(key) {
                (existing.clone(), false)
            } else {
                let generated = make_value();
                inner.metadata.insert(key.to_owned(), generated.clone());
                inner.dirty = true;
                inner.generation = inner.generation.wrapping_add(1);
                (generated, true)
            }
        };
        if created {
            self.flush()?;
        }
        Ok(value)
    }

    /// Write the current state to disk if anything has changed.
    /// No-op for an in-memory store.
    #[tracing::instrument(skip_all, name = "oauth.store.flush")]
    pub fn flush(&self) -> Result<(), OAuthError> {
        let path = match &self.path {
            Some(p) => p.clone(),
            None => return Ok(()),
        };
        let _flush_guard = self
            .flush_lock
            .lock()
            .map_err(|_| OAuthError::Internal("token store flush lock poisoned".to_owned()))?;
        let (snapshotted_gen, snapshot) = {
            let inner = self
                .inner
                .lock()
                .map_err(|_| OAuthError::Internal("token store lock poisoned".to_owned()))?;
            if !inner.dirty {
                return Ok(());
            }
            (
                inner.generation,
                OnDiskStore {
                    schema_version: STORE_SCHEMA_VERSION,
                    tokens: inner.tokens.clone(),
                    metadata: inner.metadata.clone(),
                },
            )
        };
        write_disk(&path, &snapshot)?;
        if let Ok(mut inner) = self.inner.lock()
            && inner.generation == snapshotted_gen
        {
            inner.dirty = false;
        }
        Ok(())
    }

    #[tracing::instrument(skip_all, name = "oauth.store.read_disk")]
    fn read_disk(path: &Path) -> Result<OnDiskStore, OAuthError> {
        let body = std::fs::read_to_string(path)
            .map_err(|e| OAuthError::Transport(format!("read token store: {e}")))?;
        let parsed: OnDiskStore = serde_json::from_str(&body)
            .map_err(|e| OAuthError::Protocol(format!("parse token store: {e}")))?;
        if parsed.schema_version != STORE_SCHEMA_VERSION {
            return Err(OAuthError::Protocol(format!(
                "unknown token store schema version {} (expected {})",
                parsed.schema_version, STORE_SCHEMA_VERSION
            )));
        }
        Ok(parsed)
    }
}

impl Drop for TokenStore {
    fn drop(&mut self) {
        if let Err(e) = self.flush() {
            tracing::error!(
                name = "oauth.store.drop_flush_failed",
                error_code = ERR_CODE_OAUTH_STORE_WRITE_FAILED,
                error = %e,
                "failed to flush OAuth token store on drop"
            );
        }
    }
}

/// Process-wide sequence number for unique atomic temp filenames.
static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_disk(path: &Path, store: &OnDiskStore) -> Result<(), OAuthError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| OAuthError::Transport(format!("create token store dir: {e}")))?;
    }
    let body = serde_json::to_string_pretty(store)
        .map_err(|e| OAuthError::Internal(format!("serialize token store: {e}")))?;
    // Write to a unique sibling temp file and atomically rename, so a
    // crash mid-write doesn't leave a truncated JSON file behind and
    // concurrent writers never collide on a fixed `.json.tmp` path.
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("oauth-tokens.json");
    let tmp = path.with_file_name(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, body)
        .map_err(|e| OAuthError::Transport(format!("write token store: {e}")))?;
    // Set restrictive permissions on the temp file before renaming into place.
    // On Windows, same-directory rename preserves the ACL already set on `&tmp`,
    // avoiding a redundant second `icacls` subprocess spawn per flush.
    set_owner_only_permissions(&tmp)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(OAuthError::Transport(format!("rename token store: {e}")));
    }
    #[cfg(not(windows))]
    set_owner_only_permissions(path)?;
    Ok(())
}

/// Set restrictive file permissions. POSIX: `0600`. Windows: best-effort
/// owner-only Full Control ACL via `icacls` without flashing a console window.
fn set_owner_only_permissions(path: &Path) -> Result<(), OAuthError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(path, perms).map_err(|e| {
            OAuthError::Transport(format!("set permissions on {}: {e}", path.display()))
        })?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        /// Windows process creation flag preventing a transient console window in GUI builds.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let path_str = match path.to_str() {
            Some(s) => s,
            None => return Ok(()),
        };
        let username = match std::env::var("USERNAME") {
            Ok(u) if !u.trim().is_empty() => u,
            _ => return Ok(()),
        };
        // Grant Full Control `(F)` to the current owner while removing inherited
        // ACLs for other users so subsequent flushes/refreshes can still replace
        // the file cleanly.
        let _ = std::process::Command::new("icacls")
            .arg(path_str)
            .arg("/inheritance:r")
            .arg("/grant:r")
            .arg(format!("{username}:(F)"))
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
