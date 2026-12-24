//! User-facing text for the agent crate: page copy the user reads in a browser
//! and error messages the application surfaces, kept out of the modules that
//! render or raise them.
//!
//! Scope is deliberately narrow — text a human reads. Log messages, `tracing`
//! field values, tool JSON-schema descriptions and NFR-004 error codes are not
//! user-facing and stay with the code that emits them.
//!
//! Unit tests live in the sibling `strings_tests.rs` sidecar.

/// Status-line reason phrase for a successful OAuth callback page.
pub const REASON_OK: &str = "OK";

/// Status-line reason phrase for a callback request using an unsupported method.
pub const REASON_METHOD_NOT_ALLOWED: &str = "Method Not Allowed";

/// Status-line reason phrase for a callback request to an unknown path.
pub const REASON_NOT_FOUND: &str = "Not Found";

/// Status-line reason phrase for a callback request the listener cannot serve.
pub const REASON_BAD_REQUEST: &str = "Bad Request";

/// Body copy shown once the OAuth callback has been captured successfully.
pub const MESSAGE_SUCCESS: &str = "You may now close this window and return to the application.";

/// Body copy shown when the callback listener receives a method it does not serve.
pub const MESSAGE_METHOD_REQUIRED: &str = "GET or POST required";

/// Body copy shown while the callback listener is still waiting for the provider.
pub const MESSAGE_WAITING_FOR_CALLBACK: &str = "waiting for OAuth callback";

/// Body copy shown when the provider redirect carried no authorization code.
pub const MESSAGE_MISSING_CODE: &str = "missing 'code' parameter on redirect";

/// Body copy shown when the provider redirect carried no state parameter.
pub const MESSAGE_MISSING_STATE: &str = "missing 'state' parameter on redirect";

/// Shown when model selection is asked to choose but no models are configured.
pub const ERR_NO_MODELS_CONFIGURED: &str = "No LLM models are configured.";

/// Shown when the selected model has no usable API key.
pub const ERR_API_KEY_INVALID: &str = "API key not set or invalid.";

/// Prefix for the JMAP error that reports a JSON parse failure together with the
/// parser message and a clipped excerpt of the offending body. The matching
/// `tracing` message is deliberately *not* catalogued here: log text is not
/// user-facing.
pub const ERR_JMAP_JSON_PARSE_PREFIX: &str = "Failed to parse response as JSON";

/// Shown when an OAuth-backed request is attempted with no stored session.
pub const ERR_OAUTH_NOT_SIGNED_IN: &str = "Not signed in (no OAuth session stored).";

/// Shown when a ChatGPT OAuth model is used before the user has signed in.
pub const ERR_CHATGPT_NOT_SIGNED_IN: &str =
    "Not signed in to ChatGPT. Sign in with your ChatGPT account to use this model.";

/// Shown when a ChatGPT OAuth session has expired and refreshing failed.
pub const ERR_CHATGPT_AUTH_EXPIRED: &str =
    "Your ChatGPT session has expired. Please sign in again.";

/// Shown when a ChatGPT OAuth session has expired and no refresh token is stored.
pub const ERR_CHATGPT_NO_REFRESH_TOKEN: &str =
    "Your ChatGPT session has expired and cannot be refreshed automatically. Please sign in again.";

/// Shown when ChatGPT OAuth or API endpoints return HTTP 429 rate limiting.
pub const ERR_CHATGPT_RATE_LIMITED: &str =
    "ChatGPT rate limit exceeded. Please wait a moment and try again.";

/// Shown when the interactive ChatGPT OAuth sign-in flow cannot complete.
pub const ERR_CHATGPT_SIGN_IN_FAILED: &str = "ChatGPT sign-in failed. Please try signing in again.";

/// Prefix rendered in the browser loopback page when the OAuth server returns an `error` parameter.
pub const MESSAGE_OAUTH_SERVER_ERROR_PREFIX: &str = "Authorization server returned error";

/// Label rendered before the `error_description` value on the browser OAuth error page.
pub const MESSAGE_OAUTH_SERVER_ERROR_DESC_LABEL: &str = "description";

/// Prefix returned when a tool call is blocked by the configured approval policy.
pub const ERR_TOOL_APPROVAL_DENIED_POLICY: &str = "Tool call denied by approval policy";

/// Prefix returned when a tool call is rejected by a human or approval gate.
pub const ERR_TOOL_APPROVAL_DENIED_USER: &str = "Tool call denied by user";

/// Returned when a tool call is skipped because the session was cancelled.
pub const ERR_TOOL_APPROVAL_CANCELLED: &str = "Tool call cancelled by user";

/// Returned when waiting for human approval times out (fail-closed).
pub const ERR_TOOL_APPROVAL_TIMEOUT: &str = "Approval request timed out";

/// Returned when the approval gate channel is closed or unanswered (fail-closed).
pub const ERR_TOOL_APPROVAL_CHANNEL_CLOSED: &str = "Approval channel closed before decision";

/// Returned when the user cancels an `ask_questions` prompt.
pub const ERR_ASK_QUESTIONS_CANCELLED: &str = "User cancelled the question prompt";

/// Returned when waiting for the user to answer `ask_questions` times out.
pub const ERR_ASK_QUESTIONS_TIMEOUT: &str = "Timed out waiting for user answers";

/// Returned when the `ask_questions` delivery or response channel closes unexpectedly.
pub const ERR_ASK_QUESTIONS_CHANNEL_CLOSED: &str =
    "Question prompt channel closed before the user responded";

/// Returned when `ask_questions` is invoked without a connected interactive question gate.
pub const ERR_ASK_QUESTIONS_UNAVAILABLE: &str =
    "Interactive user questions are not available in this session";

#[cfg(test)]
#[path = "strings_tests.rs"]
mod strings_tests;
