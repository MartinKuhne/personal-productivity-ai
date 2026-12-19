//! LLM wire-protocol modules — request/response translation and HTTP transports for LLM backends.

pub mod responses_api;

pub use responses_api::{
    DEFAULT_CHATGPT_RESPONSES_URL, DEFAULT_OPENAI_RESPONSES_URL, ERR_CODE_RESPONSES_HTTP,
    ERR_CODE_RESPONSES_PARSE, ERR_CODE_RESPONSES_STREAM, build_responses_request,
    parse_responses_json, parse_responses_sse, send_responses_request,
};
