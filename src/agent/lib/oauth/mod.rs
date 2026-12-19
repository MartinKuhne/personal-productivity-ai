//! Shared OAuth 2.1 primitives used by MCP and LLM provider authorization flows.
//!
//! Provides reusable RFC 7636 PKCE (`S256`) and CSRF `state` helpers,
//! RFC 8252 loopback redirect capture, persisted token storage, RFC 7591
//! client resolution, and RFC 6749/6750/8414/9728 protocol types.

pub mod client;
pub mod pkce;
pub mod redirect;
pub mod store;
pub mod types;

pub use client::{ERR_CODE_OAUTH_CLIENT_REG_FAILED, OAuthClient, PreRegisteredClient};
pub use pkce::{
    AuthorizationUrlInputs, PkcePair, State, build_authorization_url,
    build_authorization_url_with_extra_params, percent_encode, s256,
};
pub use redirect::{
    BrowserOverride, CallbackParams, DEFAULT_CALLBACK_PATH, DEFAULT_CALLBACK_TIMEOUT,
    ERR_CODE_OAUTH_CALLBACK_FAILED, ERR_CODE_OAUTH_LOOPBACK_FAILED, LoopbackServer, open_browser,
    parse_redirect_uri, sanitize_url_for_log, start as start_loopback,
};
pub use store::{
    DEFAULT_EXPIRY_SKEW, ERR_CODE_OAUTH_STORE_READ_FAILED, ERR_CODE_OAUTH_STORE_WRITE_FAILED,
    STORE_SCHEMA_VERSION, StoredToken, TOKEN_STORE_FILE_NAME, TokenStore,
};
pub use types::{
    AuthorizationServerMetadata, ClientRegistrationRequest, ClientRegistrationResponse, OAuthError,
    OAuthErrorBody, ProtectedResourceMetadata, TokenResponse, WwwAuthenticateChallenge,
    parse_bearer_challenge,
};
