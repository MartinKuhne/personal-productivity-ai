//! PKCE (RFC 7636) and `state` parameter generation for OAuth 2.1
//! authorization flows.
//!
//! OAuth 2.1 mandates PKCE with `S256`; the `state` parameter binds the
//! authorization request to the redirect callback and MUST be verified
//! on receipt.
//!
//! Verifier entropy is 32 bytes (256 bits), the same as the typical
//! `S256` recommendation. `state` entropy is 32 bytes as well so CSRF
//! guesses are infeasible.
//!
//! We use `ring::rand` for CSPRNG entropy and `ring::digest::SHA256`
//! for the S256 challenge.
//! Unit tests live in the sibling `pkce_tests.rs` sidecar.

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::digest::{SHA256, digest};
use ring::rand::SystemRandom;

use super::types::OAuthError;

/// Placeholder used when redacting PKCE/state secrets in [`fmt::Debug`] output (`[NFR-009]`).
const REDACTED: &str = "[REDACTED]";

/// PKCE code-verifier / code-challenge pair.
#[derive(Clone)]
pub struct PkcePair {
    /// The plaintext verifier sent on the token request.
    pub verifier: String,
    /// The S256 challenge sent on the authorization request.
    pub challenge: String,
    /// The challenge method (`"S256"`).
    pub method: &'static str,
}

impl fmt::Debug for PkcePair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkcePair")
            .field("verifier", &REDACTED)
            .field("challenge", &self.challenge)
            .field("method", &self.method)
            .finish()
    }
}

impl PkcePair {
    /// Generate a fresh PKCE pair using the system CSPRNG.
    pub fn generate() -> Self {
        Self::generate_with(&SystemRandom::new())
    }

    /// Generate a PKCE pair using the supplied CSPRNG. Used by tests
    /// to inject a deterministic source.
    pub fn generate_with(rng: &dyn ring::rand::SecureRandom) -> Self {
        // 32 random bytes, base64url-no-pad, 43 chars.
        let mut buf = [0u8; 32];
        rng.fill(&mut buf)
            .expect("system CSPRNG failed; cannot proceed with PKCE generation");
        let verifier = URL_SAFE_NO_PAD.encode(buf);
        let challenge = s256(&verifier);
        Self {
            verifier,
            challenge,
            method: "S256",
        }
    }
}

/// Random `state` value. Used to bind the authorization request
/// to the redirect callback so a malicious page can't swap in its
/// own code.
#[derive(Clone)]
pub struct State {
    value: String,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("State").field(&REDACTED).finish()
    }
}

impl State {
    /// Generate a fresh `state` value with 32 bytes of entropy.
    pub fn generate() -> Self {
        Self::generate_with(&SystemRandom::new())
    }

    /// Generate a `state` value from the supplied CSPRNG.
    pub fn generate_with(rng: &dyn ring::rand::SecureRandom) -> Self {
        let mut buf = [0u8; 32];
        rng.fill(&mut buf)
            .expect("system CSPRNG failed; cannot proceed with state generation");
        Self {
            value: URL_SAFE_NO_PAD.encode(buf),
        }
    }

    /// Borrow the raw state value.
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

/// Compute the S256 PKCE challenge for a verifier per RFC 7636 §4.2.
pub fn s256(verifier: &str) -> String {
    let hash = digest(&SHA256, verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(hash.as_ref())
}

// ---------------------------------------------------------------------------
// Authorization URL builder
// ---------------------------------------------------------------------------

/// Inputs to the authorization request URL builder. Only the
/// `client_id`, `authorization_endpoint`, `redirect_uri`, and
/// `state` are strictly required. The remaining fields are the
/// standard OAuth 2.1 parameters and SHOULD be populated when
/// the caller has them.
#[derive(Clone)]
pub struct AuthorizationUrlInputs<'a> {
    /// The AS metadata's `authorization_endpoint`.
    pub authorization_endpoint: &'a str,
    /// Client ID.
    pub client_id: &'a str,
    /// Loopback redirect URI (`http://127.0.0.1:<port>/callback`).
    pub redirect_uri: &'a str,
    /// `state` value to bind request and callback.
    pub state: &'a str,
    /// PKCE challenge + method.
    pub pkce: &'a PkcePair,
    /// Space-separated scope string.
    pub scope: Option<&'a str>,
    /// Canonical URI of the target resource (RFC 8707 `resource` parameter).
    pub resource: &'a str,
}

impl fmt::Debug for AuthorizationUrlInputs<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthorizationUrlInputs")
            .field(
                "authorization_endpoint",
                &super::redirect::sanitize_url_for_log(self.authorization_endpoint),
            )
            .field("client_id", &self.client_id)
            .field("redirect_uri", &self.redirect_uri)
            .field("state", &REDACTED)
            .field("pkce", &self.pkce)
            .field("scope", &self.scope)
            .field(
                "resource",
                &super::redirect::sanitize_url_for_log(self.resource),
            )
            .finish()
    }
}

/// Build the authorization request URL. Per RFC 6749 §3.1 the
/// parameters are query-encoded with the same rules as
/// `application/x-www-form-urlencoded`.
pub fn build_authorization_url(input: &AuthorizationUrlInputs<'_>) -> Result<String, String> {
    build_authorization_url_with_extra_params(input, &[]).map_err(|e| e.to_string())
}

/// Build an authorization request URL with additional provider-specific
/// query parameters appended after the standard OAuth 2.1 parameters.
///
/// Used by providers such as OpenAI's `dynamic_agent_client` flow to attach
/// parameters like `agent_name_hint` and `ext_agent_host_id`.
pub fn build_authorization_url_with_extra_params(
    inputs: &AuthorizationUrlInputs<'_>,
    extra_params: &[(&str, &str)],
) -> Result<String, OAuthError> {
    if inputs.authorization_endpoint.trim().is_empty() {
        return Err(OAuthError::Internal(
            "authorization_endpoint must not be empty".to_owned(),
        ));
    }
    let mut url = inputs.authorization_endpoint.to_owned();
    // Append parameters; if the endpoint already has a query string,
    // use '&', otherwise '?'.
    let joiner = if url.contains('?') { '&' } else { '?' };
    url.push(joiner);
    let mut sep = "";
    for (k, v) in authorization_params(inputs) {
        url.push_str(sep);
        url.push_str(&percent_encode(k));
        url.push('=');
        url.push_str(&percent_encode(&v));
        sep = "&";
    }
    for &(k, v) in extra_params {
        if k.trim().is_empty() {
            continue;
        }
        url.push_str(sep);
        url.push_str(&percent_encode(k));
        url.push('=');
        url.push_str(&percent_encode(v));
        sep = "&";
    }
    Ok(url)
}

fn authorization_params<'a>(input: &'a AuthorizationUrlInputs<'a>) -> Vec<(&'a str, String)> {
    let mut params: Vec<(&str, String)> = Vec::with_capacity(8);
    params.push(("response_type", "code".to_owned()));
    params.push(("client_id", input.client_id.to_owned()));
    params.push(("redirect_uri", input.redirect_uri.to_owned()));
    params.push(("state", input.state.to_owned()));
    params.push(("code_challenge", input.pkce.challenge.clone()));
    params.push(("code_challenge_method", input.pkce.method.to_owned()));
    if !input.resource.trim().is_empty() {
        params.push(("resource", input.resource.to_owned()));
    }
    if let Some(scope) = input.scope
        && !scope.trim().is_empty()
    {
        params.push(("scope", scope.to_owned()));
    }
    params
}

/// `application/x-www-form-urlencoded` percent-encoding, preserving
/// the unreserved character set from RFC 3986. Spaces become `+`
/// (the form encoding) rather than `%20`.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        match *b {
            // Unreserved: A-Z / a-z / 0-9 / `-` / `_` / `.` / `~`
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(hex_nibble(b >> 4));
                out.push(hex_nibble(b & 0x0f));
            }
        }
    }
    out
}

fn hex_nibble(b: u8) -> char {
    match b & 0x0f {
        0..=9 => (b'0' + (b & 0x0f)) as char,
        10..=15 => (b'A' + ((b & 0x0f) - 10)) as char,
        _ => '0',
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "pkce_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "pkce_proptests.rs"]
mod pkce_proptests;
