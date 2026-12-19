//! OAuth client registration strategies (RFC 7591 / MCP spec §4.4).
//!
//! Resolves OAuth client credentials in priority order:
//!
//! 1. **Pre-registered** — caller supplies a `client_id` (and optionally a
//!    `client_secret`) out of band.
//! 2. **Client ID Metadata Documents (CIDM)** — reserved slot for hosted
//!    metadata documents.
//! 3. **Dynamic Client Registration (RFC 7591)** — POSTs a registration
//!    request to the server's `registration_endpoint`.
//! 4. **Manual** — returns a clear [`OAuthError::ClientRegistration`] error.
//!
//! Unit tests live in the sibling `client_tests.rs` sidecar.

use std::collections::HashMap;
use std::fmt;

use super::types::{
    AuthorizationServerMetadata, ClientRegistrationRequest, ClientRegistrationResponse, OAuthError,
};

/// Placeholder used when redacting client secrets in [`fmt::Debug`] output (`[NFR-009]`).
const REDACTED: &str = "[REDACTED]";

/// Software identifier sent during RFC 7591 Dynamic Client Registration.
const CLIENT_NAME: &str = "fastmd";

/// Human-readable client title sent during RFC 7591 Dynamic Client Registration.
const CLIENT_TITLE: &str = "FastMD";

/// Crate version sent during RFC 7591 Dynamic Client Registration.
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Pre-registered OAuth client credentials supplied out of band.
#[derive(Clone, PartialEq, Eq)]
pub struct PreRegisteredClient {
    /// Pre-registered OAuth `client_id`.
    pub client_id: String,
    /// Optional OAuth `client_secret` for confidential clients.
    pub client_secret: Option<String>,
}

impl fmt::Debug for PreRegisteredClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreRegisteredClient")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| REDACTED),
            )
            .finish()
    }
}

/// Resolved OAuth client ready to use. `client_id` is passed on the
/// authorization and token requests. `client_secret` is only present
/// for confidential clients. `extra_headers` carries any per-client
/// headers the caller should attach to the token request.
#[derive(Clone)]
pub struct OAuthClient {
    /// Resolved OAuth `client_id`.
    pub client_id: String,
    /// Optional OAuth `client_secret` for confidential clients.
    pub client_secret: Option<String>,
    /// Extra HTTP headers to attach to token endpoint requests.
    pub extra_headers: HashMap<String, String>,
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClient")
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| REDACTED),
            )
            .field("extra_header_count", &self.extra_headers.len())
            .finish()
    }
}

impl OAuthClient {
    /// Resolve the client to use for an authorization flow, per
    /// the priority order in spec §4.4.
    pub fn resolve(
        pre_registered: Option<&PreRegisteredClient>,
        as_metadata: &AuthorizationServerMetadata,
        resource: &str,
    ) -> Result<Self, OAuthError> {
        // 1. Pre-registered.
        if let Some(p) = pre_registered {
            return Ok(Self {
                client_id: p.client_id.clone(),
                client_secret: p.client_secret.clone(),
                extra_headers: HashMap::new(),
            });
        }
        // 2. Client ID Metadata Document (future).
        // 3. Dynamic Client Registration.
        if as_metadata.registration_endpoint.is_some() {
            return register_dynamic(as_metadata, resource);
        }
        // 4. No path left.
        Err(OAuthError::ClientRegistration(format!(
            "no usable client registration strategy for issuer '{}' \
             (server does not advertise a registration_endpoint; supply a \
             pre-registered client_id in config or implement CIDM hosting)",
            as_metadata.issuer
        )))
    }

    /// Construct a client for a refresh-token request. We use
    /// the existing client_id from the stored token rather than
    /// re-resolving, because the registration is stable.
    pub fn from_stored(
        client_id: String,
        _issuer: String,
        _as_metadata: &AuthorizationServerMetadata,
        pre_registered: Option<&PreRegisteredClient>,
    ) -> Result<Self, OAuthError> {
        if let Some(p) = pre_registered
            && p.client_id == client_id
        {
            return Ok(Self {
                client_id: p.client_id.clone(),
                client_secret: p.client_secret.clone(),
                extra_headers: HashMap::new(),
            });
        }
        Ok(Self {
            client_id,
            client_secret: None,
            extra_headers: HashMap::new(),
        })
    }
}

/// `[NFR-004]` error code emitted when Dynamic Client Registration fails.
pub const ERR_CODE_OAUTH_CLIENT_REG_FAILED: &str = "OAUTH-4001";

/// Timeout for RFC 7591 Dynamic Client Registration HTTP requests.
const DCR_HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// POST a Dynamic Client Registration request to the server's
/// `registration_endpoint` per RFC 7591.
#[tracing::instrument(
    skip_all,
    name = "oauth.client.register_dynamic",
    fields(
        endpoint = tracing::field::Empty,
        http.status_code = tracing::field::Empty,
        elapsed_ms = tracing::field::Empty
    )
)]
fn register_dynamic(
    as_metadata: &AuthorizationServerMetadata,
    resource: &str,
) -> Result<OAuthClient, OAuthError> {
    let started = std::time::Instant::now();
    let endpoint = as_metadata
        .registration_endpoint
        .as_deref()
        .ok_or_else(|| {
            tracing::error!(
                name = "oauth.client.registration_failed",
                error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                "authorization server metadata missing registration_endpoint"
            );
            OAuthError::ClientRegistration("no registration_endpoint".to_owned())
        })?;
    let safe_endpoint = super::redirect::sanitize_url_for_log(endpoint);
    tracing::Span::current().record("endpoint", safe_endpoint.as_str());
    if !endpoint.starts_with("https://")
        && !endpoint.starts_with("http://127.0.0.1:")
        && !endpoint.starts_with("http://localhost:")
    {
        tracing::error!(
            name = "oauth.client.registration_failed",
            error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
            endpoint = %safe_endpoint,
            "registration endpoint does not use https://"
        );
        return Err(OAuthError::SpecViolation(format!(
            "registration endpoint {safe_endpoint} is not https://"
        )));
    }
    let loopback_uri = "http://127.0.0.1/callback";
    let request = ClientRegistrationRequest {
        redirect_uris: vec![loopback_uri.to_owned()],
        client_name: Some(CLIENT_TITLE.to_owned()),
        client_uri: Some("https://github.com/MartinKuhne/personal-productivity-ai".to_string()),
        logo_uri: None,
        token_endpoint_auth_method: Some("none".to_owned()),
        grant_types: Some(vec![
            "authorization_code".to_owned(),
            "refresh_token".to_owned(),
        ]),
        response_types: Some(vec!["code".to_owned()]),
        scope: None,
        software_id: Some(CLIENT_NAME.to_owned()),
        software_version: Some(CLIENT_VERSION.to_owned()),
    };
    let body = serde_json::to_string(&request).map_err(|e| {
        tracing::error!(
            name = "oauth.client.registration_failed",
            error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
            error = %e,
            "failed to serialize dynamic client registration request"
        );
        OAuthError::Internal(format!("serialize registration request: {e}"))
    })?;
    let http = reqwest::blocking::Client::builder()
        .timeout(DCR_HTTP_TIMEOUT)
        .build()
        .map_err(|e| {
            tracing::error!(
                name = "oauth.client.registration_failed",
                error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                error = %e,
                "failed to build HTTP client for dynamic client registration"
            );
            OAuthError::Transport(format!("build registration http client: {e}"))
        })?;
    let resp = http
        .post(endpoint)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .body(body)
        .send();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    tracing::Span::current().record("elapsed_ms", elapsed_ms);
    let response: ClientRegistrationResponse = match resp {
        Ok(r) => {
            let status = r.status().as_u16();
            tracing::Span::current().record("http.status_code", status);
            if status >= 400 {
                let body = r.text().unwrap_or_default();
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body)
                    && let Some(err) = super::types::OAuthErrorBody::from_json(&value)
                {
                    tracing::error!(
                        name = "oauth.client.registration_failed",
                        error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                        status = status,
                        oauth_error = %err.error,
                        error_description = err.error_description.as_deref().unwrap_or(""),
                        "dynamic client registration rejected with OAuth error"
                    );
                    return Err(OAuthError::OAuth {
                        endpoint: "registration",
                        body: err,
                    });
                }
                tracing::error!(
                    name = "oauth.client.registration_failed",
                    error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                    status = status,
                    "dynamic client registration endpoint returned HTTP error"
                );
                return Err(OAuthError::ClientRegistration(format!(
                    "registration endpoint returned HTTP {status}"
                )));
            }
            let body = r.text().map_err(|e| {
                tracing::error!(
                    name = "oauth.client.registration_failed",
                    error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                    status = status,
                    error = %e,
                    "failed to read dynamic client registration response body"
                );
                OAuthError::Transport(format!("registration response read: {e}"))
            })?;
            let value: serde_json::Value = serde_json::from_str(&body).map_err(|e| {
                tracing::error!(
                    name = "oauth.client.registration_failed",
                    error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                    status = status,
                    body_len = body.len(),
                    error = %e,
                    "dynamic client registration response was malformed JSON"
                );
                OAuthError::Protocol(format!("registration response json: {e}"))
            })?;
            if let Some(err) = super::types::OAuthErrorBody::from_json(&value) {
                tracing::error!(
                    name = "oauth.client.registration_failed",
                    error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                    status = status,
                    oauth_error = %err.error,
                    error_description = err.error_description.as_deref().unwrap_or(""),
                    "dynamic client registration returned OAuth error envelope"
                );
                return Err(OAuthError::OAuth {
                    endpoint: "registration",
                    body: err,
                });
            }
            serde_json::from_value(value).map_err(|e| {
                tracing::error!(
                    name = "oauth.client.registration_failed",
                    error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                    status = status,
                    error = %e,
                    "dynamic client registration response had unexpected shape"
                );
                OAuthError::Protocol(format!("registration response shape: {e}"))
            })?
        }
        Err(e) => {
            tracing::error!(
                name = "oauth.client.registration_failed",
                error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
                endpoint = %safe_endpoint,
                error = %e,
                "dynamic client registration HTTP request failed"
            );
            return Err(OAuthError::ClientRegistration(format!(
                "registration request failed: {e}"
            )));
        }
    };
    if response.client_id.is_empty() {
        tracing::error!(
            name = "oauth.client.registration_failed",
            error_code = ERR_CODE_OAUTH_CLIENT_REG_FAILED,
            "dynamic client registration response missing client_id"
        );
        return Err(OAuthError::ClientRegistration(
            "registration response missing client_id".to_owned(),
        ));
    }
    let _ = resource; // Suppress unused; we may include it in future revisions.
    Ok(OAuthClient {
        client_id: response.client_id,
        client_secret: response.client_secret,
        extra_headers: HashMap::new(),
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
