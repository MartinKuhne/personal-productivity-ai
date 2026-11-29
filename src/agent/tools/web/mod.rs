//! Web-fetching tools — fetch a URL and convert HTML to markdown, search via SearXNG, and delegate web research.

pub mod browser_tier;
pub mod classify;
pub mod data_uri;
pub mod delegate;
pub mod fetch;
pub mod http_tier;
pub mod search;
pub mod security;
pub mod telemetry;

pub use data_uri::{
    IMAGE_PLACEHOLDER_EMPTY, IMAGE_PLACEHOLDER_PREFIX, IMAGE_PLACEHOLDER_SUFFIX,
    replace_inline_image_data_uris,
};
pub use delegate::tool_web_delegate;
pub use fetch::{
    FetchFailure, FetchReport, FetchTier, WebFetchOptions, doc_quality, fetch_url_detailed,
    tier1_share_ms, tool_web_fetch, tool_web_fetch_with_config, tool_web_fetch_with_locator,
    tool_web_fetch_with_runner, tool_web_fetch_with_tiers,
};
pub use search::tool_web_search;
pub use telemetry::{BrowserDiagnostics, FetchTelemetry, sanitize_url_for_log};
