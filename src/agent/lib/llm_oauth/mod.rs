//! OAuth 2.0 + PKCE providers for LLM subscription backends.
//!
//! Currently provides the OpenAI / ChatGPT consumer subscription OAuth client
//! ([`ChatGptOAuthClient`]) built on top of the shared primitives in
//! [`crate::lib::oauth`].

pub mod openai;

pub use openai::{
    ChatGptOAuthClient, ChatGptOAuthConfig, DEFAULT_OPENAI_AGENT_NAME_HINT,
    DEFAULT_OPENAI_AUTH_ENDPOINT, DEFAULT_OPENAI_CLIENT_ID, DEFAULT_OPENAI_RESOURCE,
    DEFAULT_OPENAI_SCOPES, DEFAULT_OPENAI_TOKEN_ENDPOINT, ERR_CODE_OAUTH_NOT_SIGNED_IN,
    ERR_CODE_OAUTH_REFRESH_FAILED, ERR_CODE_OAUTH_SIGN_IN_FAILED, ERR_CODE_OAUTH_STORE_FAILED,
    ERR_CODE_OAUTH_TOKEN_EXCHANGE_FAILED, LLM_TOKEN_STORE_FILE_NAME, LlmAuthStatus,
    OPENAI_CHATGPT_PROVIDER_KEY,
};
