//! Unit and `wiremock` HTTP tests for the OpenAI Responses API translator, SSE parser, and transport (`agent::llm::responses_api`).

use super::*;
use crate::llm_client::parse_usage_block;
use serde_json::json;
use wiremock::matchers::{body_json, header, headers, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_exported_constants() {
    assert_eq!(
        DEFAULT_CHATGPT_RESPONSES_URL,
        "https://chatgpt.com/backend-api/codex/responses"
    );
    assert_eq!(
        DEFAULT_OPENAI_RESPONSES_URL,
        "https://api.openai.com/v1/responses"
    );
    assert_eq!(ERR_CODE_RESPONSES_HTTP, "LLM-RESP-4001");
    assert_eq!(ERR_CODE_RESPONSES_PARSE, "LLM-RESP-4002");
    assert_eq!(ERR_CODE_RESPONSES_STREAM, "LLM-RESP-4003");
}

// ─────────────────────────────────────────────────────────────────────────────
// Request translation (build_responses_request)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_build_request_multi_turn_system_user_assistant_tool() {
    let messages = vec![
        json!({ "role": "system", "content": "You are FastMD." }),
        json!({ "role": "system", "content": "Always be concise." }),
        json!({ "role": "user", "content": "Read note a.md" }),
        json!({
            "role": "assistant",
            "content": "Let me check that note.",
            "tool_calls": [
                {
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "read_note",
                        "arguments": "{\"path\":\"a.md\"}"
                    }
                }
            ]
        }),
        json!({
            "role": "tool",
            "tool_call_id": "call_1",
            "content": "Note contents here"
        }),
        json!({ "role": "system", "content": "Reminder: cite filenames." }),
        json!({ "role": "user", "content": "Summarize it." }),
    ];

    let tools = json!([
        {
            "type": "function",
            "function": {
                "name": "read_note",
                "description": "Reads a markdown note",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" }
                    },
                    "required": ["path"]
                }
            }
        }
    ]);

    let req = build_responses_request("gpt-5", &messages, &tools, 4096, true);

    assert_eq!(req["model"], "gpt-5");
    assert_eq!(req["instructions"], "You are FastMD.\n\nAlways be concise.");
    assert_eq!(req["store"], false);
    assert_eq!(req["stream"], true);
    assert_eq!(req["max_output_tokens"], 4096);
    assert_eq!(req["tool_choice"], "auto");

    // Flattened tool schema
    let out_tools = req["tools"].as_array().expect("tools array");
    assert_eq!(out_tools.len(), 1);
    assert_eq!(out_tools[0]["type"], "function");
    assert_eq!(out_tools[0]["name"], "read_note");
    assert_eq!(out_tools[0]["description"], "Reads a markdown note");
    assert_eq!(out_tools[0]["parameters"]["required"], json!(["path"]));
    assert!(out_tools[0].get("function").is_none());

    // Translated input items
    let input = req["input"].as_array().expect("input array");
    assert_eq!(input.len(), 6);

    // 0: user
    assert_eq!(
        input[0],
        json!({
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": "Read note a.md" }]
        })
    );
    // 1: assistant text
    assert_eq!(
        input[1],
        json!({
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "Let me check that note." }]
        })
    );
    // 2: assistant function_call
    assert_eq!(
        input[2],
        json!({
            "type": "function_call",
            "call_id": "call_1",
            "name": "read_note",
            "arguments": "{\"path\":\"a.md\"}"
        })
    );
    // 3: tool output
    assert_eq!(
        input[3],
        json!({
            "type": "function_call_output",
            "call_id": "call_1",
            "output": "Note contents here"
        })
    );
    // 4: late system message converted to developer
    assert_eq!(
        input[4],
        json!({
            "type": "message",
            "role": "developer",
            "content": [{ "type": "input_text", "text": "Reminder: cite filenames." }]
        })
    );
    // 5: second user message
    assert_eq!(
        input[5],
        json!({
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": "Summarize it." }]
        })
    );
}

#[test]
fn test_build_request_multimodal_vision_translation() {
    let messages = vec![json!({
        "role": "user",
        "content": [
            {
                "type": "text",
                "text": "Describe this image in detailed Markdown."
            },
            {
                "type": "image_url",
                "image_url": {
                    "url": "data:image/png;base64,iVBORw0KGgo="
                }
            },
            {
                "type": "image_url",
                "image_url": {
                    "url": "https://example.com/diagram.webp",
                    "detail": "high"
                }
            }
        ]
    })];

    let req = build_responses_request("gpt-5", &messages, &Value::Null, 0, false);

    assert!(req.get("instructions").is_none());
    assert!(req.get("max_output_tokens").is_none());
    assert!(req.get("tools").is_none());
    assert!(req.get("tool_choice").is_none());
    assert_eq!(req["stream"], false);

    let input = req["input"].as_array().unwrap();
    assert_eq!(input.len(), 1);
    assert_eq!(
        input[0],
        json!({
            "type": "message",
            "role": "user",
            "content": [
                { "type": "input_text", "text": "Describe this image in detailed Markdown." },
                { "type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo=" },
                { "type": "input_image", "image_url": "https://example.com/diagram.webp", "detail": "high" }
            ]
        })
    );
}

#[test]
fn test_build_request_assistant_tool_calls_only_and_object_arguments() {
    let messages = vec![json!({
        "role": "assistant",
        "content": "",
        "tool_calls": [
            {
                "id": "call_obj",
                "type": "function",
                "function": {
                    "name": "search_notes",
                    "arguments": { "query": "rust", "limit": 5 }
                }
            },
            {
                "id": "call_null",
                "type": "function",
                "function": {
                    "name": "list_notes",
                    "arguments": null
                }
            }
        ]
    })];

    let req = build_responses_request("gpt-5", &messages, &json!([]), 1024, false);
    assert!(req.get("tools").is_none());
    assert!(req.get("tool_choice").is_none());

    let input = req["input"].as_array().unwrap();
    // Empty assistant content must NOT emit a message item; only the two function_calls.
    assert_eq!(input.len(), 2);
    assert_eq!(input[0]["type"], "function_call");
    assert_eq!(input[0]["call_id"], "call_obj");
    assert_eq!(input[0]["name"], "search_notes");
    let parsed_args: Value = serde_json::from_str(input[0]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(parsed_args, json!({ "query": "rust", "limit": 5 }));

    assert_eq!(input[1]["call_id"], "call_null");
    assert_eq!(input[1]["arguments"], "{}");
}

#[test]
fn test_build_request_already_flat_tools_preserved_and_empty_omitted() {
    let flat_tools = json!([
        {
            "type": "function",
            "name": "ping",
            "description": "Ping service",
            "parameters": { "type": "object" }
        }
    ]);
    let req = build_responses_request("gpt-5", &[], &flat_tools, 512, false);
    assert_eq!(req["tools"], flat_tools);
    assert_eq!(req["tool_choice"], "auto");

    let req_empty = build_responses_request("gpt-5", &[], &json!([]), 512, false);
    assert!(req_empty.get("tools").is_none());
    assert!(req_empty.get("tool_choice").is_none());
}

// ─────────────────────────────────────────────────────────────────────────────
// Non-streaming JSON parsing (parse_responses_json)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_parse_responses_json_text_reasoning_tool_calls_and_usage() {
    let payload = json!({
        "id": "resp_123",
        "status": "completed",
        "output": [
            {
                "type": "reasoning",
                "id": "rs_1",
                "summary": [
                    { "type": "summary_text", "text": "Step 1: inspect files. " },
                    { "type": "summary_text", "text": "Step 2: call tools." }
                ]
            },
            {
                "type": "message",
                "id": "msg_1",
                "role": "assistant",
                "content": [
                    { "type": "output_text", "text": "Checking two notes. " },
                    { "type": "output_text", "text": "One moment." }
                ]
            },
            {
                "type": "function_call",
                "id": "fc_item_1",
                "call_id": "call_a",
                "name": "read_note",
                "arguments": "{\"path\":\"a.md\"}"
            },
            {
                "type": "function_call",
                "id": "fc_fallback_id",
                "name": "read_note",
                "arguments": { "path": "b.md" }
            }
        ],
        "usage": {
            "input_tokens": 120,
            "output_tokens": 45,
            "total_tokens": 165,
            "input_tokens_details": { "cached_tokens": 30 },
            "output_tokens_details": { "reasoning_tokens": 12 }
        }
    });

    let canonical = parse_responses_json(&payload).expect("should parse");
    let choice = &canonical["choices"][0];
    assert_eq!(choice["index"], 0);
    assert_eq!(choice["finish_reason"], "tool_calls");

    let msg = &choice["message"];
    assert_eq!(msg["role"], "assistant");
    assert_eq!(msg["content"], "Checking two notes. One moment.");
    assert_eq!(
        msg["reasoning_content"],
        "Step 1: inspect files. Step 2: call tools."
    );

    let tool_calls = msg["tool_calls"].as_array().unwrap();
    assert_eq!(tool_calls.len(), 2);
    assert_eq!(tool_calls[0]["id"], "call_a");
    assert_eq!(tool_calls[0]["type"], "function");
    assert_eq!(tool_calls[0]["function"]["name"], "read_note");
    assert_eq!(
        tool_calls[0]["function"]["arguments"],
        "{\"path\":\"a.md\"}"
    );

    assert_eq!(tool_calls[1]["id"], "fc_fallback_id");
    assert_eq!(
        tool_calls[1]["function"]["arguments"],
        "{\"path\":\"b.md\"}"
    );

    // Verify usage integrates cleanly with llm_client::parse_usage_block.
    let usage_info = parse_usage_block(&canonical["usage"]).expect("usage block must parse");
    assert_eq!(usage_info.prompt_tokens, 120);
    assert_eq!(usage_info.completion_tokens, 45);
    assert_eq!(usage_info.total_tokens, 165);
    assert_eq!(usage_info.cached_tokens, Some(30));
    assert_eq!(usage_info.reasoning_tokens, Some(12));
}

#[test]
fn test_parse_responses_json_refusal_and_omitted_optional_fields() {
    let payload = json!({
        "status": "completed",
        "output": [
            {
                "type": "message",
                "role": "assistant",
                "content": [
                    { "type": "refusal", "refusal": "I cannot comply with that request." }
                ]
            }
        ]
    });

    let canonical = parse_responses_json(&payload).expect("should parse refusal");
    let choice = &canonical["choices"][0];
    assert_eq!(choice["finish_reason"], "stop");
    assert_eq!(
        choice["message"]["content"],
        "I cannot comply with that request."
    );
    assert!(choice["message"].get("reasoning_content").is_none());
    assert!(choice["message"].get("tool_calls").is_none());
    assert!(canonical.get("usage").is_none());
}

#[test]
fn test_parse_responses_json_incomplete_finish_reasons() {
    let max_tok = json!({
        "status": "incomplete",
        "incomplete_details": { "reason": "max_output_tokens" },
        "output": [
            {
                "type": "message",
                "content": [{ "type": "output_text", "text": "Truncated" }]
            }
        ]
    });
    let parsed_len = parse_responses_json(&max_tok).unwrap();
    assert_eq!(parsed_len["choices"][0]["finish_reason"], "length");

    let filtered = json!({
        "status": "incomplete",
        "incomplete_details": { "reason": "content_filter" },
        "output": []
    });
    let parsed_filter = parse_responses_json(&filtered).unwrap();
    assert_eq!(
        parsed_filter["choices"][0]["finish_reason"],
        "content_filter"
    );
}

#[test]
fn test_parse_responses_json_errors_and_invalid_schema() {
    // Non-object
    let err = parse_responses_json(&json!("not-an-object")).unwrap_err();
    assert!(matches!(err, AgentError::InvalidResponseSchema(_)));

    // Missing output array
    let err = parse_responses_json(&json!({ "id": "resp_1" })).unwrap_err();
    assert!(matches!(err, AgentError::InvalidResponseSchema(_)));

    // status == "failed"
    let err = parse_responses_json(&json!({
        "status": "failed",
        "error": { "code": "server_error", "message": "upstream failure" }
    }))
    .unwrap_err();
    assert!(matches!(err, AgentError::RuntimeError(ref m) if m.contains("upstream failure")));

    // Top-level error payload without output
    let err = parse_responses_json(&json!({
        "error": { "code": "invalid_request", "message": "bad model" }
    }))
    .unwrap_err();
    assert!(matches!(err, AgentError::RuntimeError(ref m) if m.contains("bad model")));
}

// ─────────────────────────────────────────────────────────────────────────────
// SSE streaming parsing (parse_responses_sse)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn test_parse_responses_sse_completed_with_deltas_not_duplicated() {
    let sse = concat!(
        ": keep-alive comment\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello \"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"world!\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello world!\"}]}],\"usage\":{\"input_tokens\":10,\"output_tokens\":2,\"total_tokens\":12}}}\n\n",
        "data: [DONE]\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("should parse completed SSE");
    assert_eq!(parsed["choices"][0]["message"]["content"], "Hello world!");
    assert_eq!(parsed["choices"][0]["finish_reason"], "stop");
    let usage = parse_usage_block(&parsed["usage"]).unwrap();
    assert_eq!(usage.prompt_tokens, 10);
    assert_eq!(usage.completion_tokens, 2);
    assert_eq!(usage.total_tokens, 12);
}

#[test]
fn test_parse_responses_sse_completed_backfills_missing_streamed_deltas() {
    let sse = concat!(
        "event: response.reasoning_summary_text.delta\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Thinking...\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Final \"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"answer.\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[],\"usage\":{\"input_tokens\":5,\"output_tokens\":3}}}\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("should backfill deltas");
    let msg = &parsed["choices"][0]["message"];
    assert_eq!(msg["content"], "Final answer.");
    assert_eq!(msg["reasoning_content"], "Thinking...");
    assert_eq!(parsed["usage"]["total_tokens"], 8);
}

#[test]
fn test_parse_responses_sse_delta_only_fallback_text_reasoning_and_tools() {
    let sse = concat!(
        "event: response.reasoning_summary_text.delta\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Plan A\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Calling tool\"}\n\n",
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"read_note\"}}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{\\\"path\\\":\"}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"\\\"x.md\\\"}\"}\n\n",
        "event: response.function_call_arguments.done\n",
        "data: {\"type\":\"response.function_call_arguments.done\",\"item_id\":\"fc_1\",\"output_index\":0,\"arguments\":\"{\\\"path\\\":\\\"x.md\\\"}\"}\n\n",
        "event: response.output_item.done\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_2\",\"call_id\":\"call_2\",\"name\":\"list_notes\",\"arguments\":\"{}\"}}\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("should assemble incremental SSE");
    assert_eq!(parsed["choices"][0]["finish_reason"], "tool_calls");
    let msg = &parsed["choices"][0]["message"];
    assert_eq!(msg["content"], "Calling tool");
    assert_eq!(msg["reasoning_content"], "Plan A");
    let calls = msg["tool_calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["id"], "call_1");
    assert_eq!(calls[0]["function"]["name"], "read_note");
    assert_eq!(calls[0]["function"]["arguments"], "{\"path\":\"x.md\"}");
    assert_eq!(calls[1]["id"], "call_2");
    assert_eq!(calls[1]["function"]["name"], "list_notes");
    assert_eq!(calls[1]["function"]["arguments"], "{}");
}

#[test]
fn test_parse_responses_sse_crlf_and_multiline_data() {
    let sse = concat!(
        "event: response.output_text.delta\r\n",
        "data: {\r\n",
        "data:   \"type\": \"response.output_text.delta\",\r\n",
        "data:   \"delta\": \"CRLF OK\"\r\n",
        "data: }\r\n",
        "\r\n",
        "data: [DONE]\r\n\r\n"
    );

    let parsed = parse_responses_sse(sse).expect("CRLF and multi-line data must parse");
    assert_eq!(parsed["choices"][0]["message"]["content"], "CRLF OK");
}

#[test]
fn test_parse_responses_sse_error_and_failed_events() {
    let err_sse = concat!(
        "event: error\n",
        "data: {\"type\":\"error\",\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"Slow down\",\"status\":429}}\n\n"
    );
    let err = parse_responses_sse(err_sse).unwrap_err();
    assert!(matches!(
        err,
        AgentError::HttpError { status: 429, ref body } if body.contains("Slow down")
    ));

    let failed_sse = concat!(
        "event: response.failed\n",
        "data: {\"type\":\"response.failed\",\"response\":{\"status\":\"failed\",\"error\":{\"code\":\"model_error\",\"message\":\"Context window exceeded\"}}}\n\n"
    );
    let err = parse_responses_sse(failed_sse).unwrap_err();
    assert!(matches!(
        err,
        AgentError::RuntimeError(ref msg) if msg.contains("Context window exceeded")
    ));
}

#[test]
fn test_parse_responses_sse_malformed_json_and_empty_stream() {
    let bad = "event: response.output_text.delta\ndata: {not-valid-json}\n\n";
    let err = parse_responses_sse(bad).unwrap_err();
    assert!(matches!(err, AgentError::JsonParseError(_)));

    let empty = ": just a comment\n\ndata: [DONE]\n\n";
    let err = parse_responses_sse(empty).unwrap_err();
    assert!(matches!(err, AgentError::InvalidResponseSchema(_)));
}

// ─────────────────────────────────────────────────────────────────────────────
// Async HTTP Transport (wiremock)
// ─────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn test_send_responses_request_200_json() {
    let server = MockServer::start().await;
    let req_body = build_responses_request(
        "gpt-5",
        &[json!({ "role": "user", "content": "Hello" })],
        &Value::Null,
        256,
        false,
    );

    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer secret-oauth-token"))
        .and(headers(
            "accept",
            vec!["text/event-stream", "application/json"],
        ))
        .and(body_json(&req_body))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "completed",
            "output": [
                {
                    "type": "message",
                    "content": [{ "type": "output_text", "text": "Hi there!" }]
                }
            ],
            "usage": {
                "input_tokens": 8,
                "output_tokens": 4,
                "total_tokens": 12
            }
        })))
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let url = format!("{}/v1/responses", server.uri());
    let result = send_responses_request(&client, &url, "secret-oauth-token", &req_body)
        .await
        .expect("200 JSON should succeed");

    assert_eq!(result["choices"][0]["message"]["content"], "Hi there!");
    assert_eq!(result["usage"]["prompt_tokens"], 8);
    assert_eq!(result["usage"]["completion_tokens"], 4);
}

#[tokio::test]
async fn test_send_responses_request_200_sse_header_and_fallback_detection() {
    let server = MockServer::start().await;
    let sse_payload = concat!(
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Streamed!\"}\n\n",
        "data: [DONE]\n\n"
    );

    // Explicit text/event-stream Content-Type
    Mock::given(method("POST"))
        .and(path("/sse"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream; charset=utf-8")
                .set_body_string(sse_payload),
        )
        .mount(&server)
        .await;

    // Missing event-stream header -> detected by body shape
    Mock::given(method("POST"))
        .and(path("/sse-plain"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/plain")
                .set_body_string(sse_payload),
        )
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let body = json!({ "model": "gpt-5", "input": [], "stream": true });

    let res1 = send_responses_request(&client, &format!("{}/sse", server.uri()), "tok", &body)
        .await
        .expect("SSE with header should succeed");
    assert_eq!(res1["choices"][0]["message"]["content"], "Streamed!");

    let res2 = send_responses_request(
        &client,
        &format!("{}/sse-plain", server.uri()),
        "tok",
        &body,
    )
    .await
    .expect("SSE detected via body shape should succeed");
    assert_eq!(res2["choices"][0]["message"]["content"], "Streamed!");
}

#[tokio::test]
async fn test_send_responses_request_401_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(401).set_body_string("token expired"))
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let err = send_responses_request(
        &client,
        &format!("{}/v1/responses", server.uri()),
        "expired-tok",
        &json!({}),
    )
    .await
    .unwrap_err();

    assert!(matches!(
        err,
        AgentError::HttpError { status: 401, ref body } if body.contains("token expired")
    ));
    assert!(!err.is_retryable());
}

#[tokio::test]
async fn test_send_responses_request_429_with_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/rate-limit"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "42")
                .set_body_string("Too many requests"),
        )
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/rate-limit-empty"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "15"))
        .mount(&server)
        .await;

    let client = reqwest::Client::new();

    let err = send_responses_request(
        &client,
        &format!("{}/rate-limit", server.uri()),
        "tok",
        &json!({}),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        AgentError::HttpError { status: 429, ref body }
            if body.contains("Too many requests") && body.contains("Retry-After: 42")
    ));
    assert!(err.is_retryable());

    let err_empty = send_responses_request(
        &client,
        &format!("{}/rate-limit-empty", server.uri()),
        "tok",
        &json!({}),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err_empty,
        AgentError::HttpError { status: 429, ref body } if body.contains("Retry-After: 15")
    ));
}

#[tokio::test]
async fn test_send_responses_request_500_internal_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal error"))
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let err = send_responses_request(
        &client,
        &format!("{}/v1/responses", server.uri()),
        "tok",
        &json!({}),
    )
    .await
    .unwrap_err();

    assert!(matches!(
        err,
        AgentError::HttpError { status: 500, ref body } if body.contains("internal error")
    ));
    assert!(err.is_retryable());
}

#[tokio::test]
async fn test_send_responses_request_200_invalid_json() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/json")
                .set_body_string("not valid json {{{"),
        )
        .mount(&server)
        .await;

    let client = reqwest::Client::new();
    let err = send_responses_request(
        &client,
        &format!("{}/v1/responses", server.uri()),
        "tok",
        &json!({}),
    )
    .await
    .unwrap_err();

    assert!(matches!(err, AgentError::JsonParseError(_)));
    assert!(!err.is_retryable());
}

#[test]
fn test_sanitize_endpoint_for_log_strips_secrets_and_query() {
    assert_eq!(
        sanitize_endpoint_for_log("https://user:secret@api.openai.com/v1/responses?api_key=abc#f"),
        "https://api.openai.com/v1/responses"
    );
    assert_eq!(sanitize_endpoint_for_log("not a url"), "<invalid-url>");
}

#[test]
fn test_build_request_edge_cases_system_array_developer_and_structured_tool_output() {
    let messages = vec![
        json!({
            "role": "system",
            "content": [
                { "type": "text", "text": "Line 1" },
                { "type": "text", "text": "Line 2" }
            ]
        }),
        json!({ "role": "developer", "content": "Dev instruction" }),
        json!({
            "role": "user",
            "content": [
                { "type": "input_text", "text": "Already translated" },
                { "type": "input_image", "image_url": "https://example.com/a.png" },
                { "type": "image_url", "image_url": "https://example.com/b.png" }
            ]
        }),
        json!({
            "role": "assistant",
            "content": [
                { "type": "output_text", "text": "Assistant array text" }
            ]
        }),
        json!({
            "role": "tool",
            "tool_call_id": "call_json",
            "content": { "ok": true, "count": 3 }
        }),
    ];

    let req = build_responses_request("gpt-5", &messages, &Value::Null, 0, false);
    assert_eq!(req["instructions"], "Line 1\nLine 2\n\nDev instruction");

    let input = req["input"].as_array().unwrap();
    assert_eq!(input.len(), 3);
    assert_eq!(input[0]["content"].as_array().unwrap().len(), 3);
    assert_eq!(
        input[0]["content"][2],
        json!({ "type": "input_image", "image_url": "https://example.com/b.png" })
    );
    assert_eq!(input[1]["role"], "assistant");
    assert_eq!(input[1]["content"][0]["text"], "Assistant array text");
    assert_eq!(input[2]["type"], "function_call_output");
    assert_eq!(input[2]["call_id"], "call_json");
    let parsed_output: Value = serde_json::from_str(input[2]["output"].as_str().unwrap()).unwrap();
    assert_eq!(parsed_output, json!({ "ok": true, "count": 3 }));
}

#[test]
fn test_parse_responses_sse_done_events_and_eof_without_trailing_newline() {
    let sse = concat!(
        "event: response.reasoning_summary_text.done\n",
        "data: {\"type\":\"response.reasoning_summary_text.done\",\"text\":\"Summary done\"}\n\n",
        "event: response.output_text.done\n",
        "data: {\"type\":\"response.output_text.done\",\"text\":\"Text done\"}\n\n",
        "event: response.refusal.done\n",
        "data: {\"type\":\"response.refusal.done\",\"refusal\":\" (refusal)\"}"
    );

    let parsed = parse_responses_sse(sse).expect("done events and EOF flush must parse");
    assert_eq!(
        parsed["choices"][0]["message"]["content"],
        "Text done (refusal)"
    );
    assert_eq!(
        parsed["choices"][0]["message"]["reasoning_content"],
        "Summary done"
    );
}

#[test]
fn test_parse_responses_sse_completed_backfills_streamed_tool_calls() {
    let sse = concat!(
        "event: response.output_item.done\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_9\",\"call_id\":\"call_9\",\"name\":\"ping\",\"arguments\":\"{}\"}}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"status\":\"completed\",\"output\":[]}}\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("should backfill tool calls");
    assert_eq!(parsed["choices"][0]["finish_reason"], "tool_calls");
    let calls = parsed["choices"][0]["message"]["tool_calls"]
        .as_array()
        .unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["id"], "call_9");
    assert_eq!(calls[0]["function"]["name"], "ping");
}

#[test]
fn test_parse_responses_sse_error_without_http_status_returns_runtime_error() {
    let sse = concat!(
        "event: error\n",
        "data: {\"type\":\"error\",\"error\":{\"code\":\"server_error\",\"message\":\"Transient glitch\"}}\n\n"
    );
    let err = parse_responses_sse(sse).unwrap_err();
    assert!(matches!(
        err,
        AgentError::RuntimeError(ref msg)
            if msg.contains("server_error") && msg.contains("Transient glitch")
    ));
}

#[tokio::test]
async fn test_send_responses_request_error_logs_nfr004_code_and_redacts_bearer_token() {
    use std::io;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone)]
    struct BufWriter(Arc<Mutex<Vec<u8>>>);

    struct Guard(Arc<Mutex<Vec<u8>>>);
    impl io::Write for Guard {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for BufWriter {
        type Writer = Guard;
        fn make_writer(&'a self) -> Self::Writer {
            Guard(self.0.clone())
        }
    }

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/secret-check"))
        .respond_with(ResponseTemplate::new(401).set_body_string("unauthorized"))
        .mount(&server)
        .await;

    let buf = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .with_writer(BufWriter(buf.clone()))
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let secret_token = "sk-super-secret-bearer-token-do-not-log";
    let client = reqwest::Client::new();
    let url = format!("{}/secret-check?api_key=leak_me_not", server.uri());
    let err = send_responses_request(&client, &url, secret_token, &json!({}))
        .await
        .unwrap_err();
    assert!(matches!(err, AgentError::HttpError { status: 401, .. }));

    let logs = String::from_utf8_lossy(&buf.lock().unwrap()).into_owned();
    assert!(
        logs.contains(ERR_CODE_RESPONSES_HTTP),
        "expected NFR-004 error code in logs, got: {logs}"
    );
    assert!(
        !logs.contains(secret_token),
        "bearer token MUST NEVER appear in logs (NFR-009): {logs}"
    );
    assert!(
        !logs.contains("leak_me_not"),
        "URL query params MUST be stripped before logging (NFR-009): {logs}"
    );
}

#[tokio::test]
async fn test_send_responses_request_timeout_returns_timeout_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/slow"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(250))
                .set_body_json(json!({"output": []})),
        )
        .mount(&server)
        .await;

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(40))
        .build()
        .unwrap();
    let url = format!("{}/slow", server.uri());
    let err = send_responses_request(&client, &url, "tok", &json!({}))
        .await
        .unwrap_err();
    assert!(matches!(err, AgentError::Timeout), "got {err:?}");
}

#[test]
fn test_parse_responses_sse_distinct_tool_call_ids_sharing_output_index_do_not_merge() {
    let sse = concat!(
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"list_notes\",\"arguments\":\"\"}}\n\n",
        "event: response.function_call_arguments.done\n",
        "data: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_1\",\"call_id\":\"call_1\",\"arguments\":\"{\\\"dir\\\":\\\"a\\\"}\"}\n\n",
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_2\",\"type\":\"function_call\",\"call_id\":\"call_2\",\"name\":\"read_note\",\"arguments\":\"\"}}\n\n",
        "event: response.function_call_arguments.done\n",
        "data: {\"type\":\"response.function_call_arguments.done\",\"output_index\":0,\"item_id\":\"fc_2\",\"call_id\":\"call_2\",\"arguments\":\"{\\\"path\\\":\\\"b.md\\\"}\"}\n\n",
        "data: [DONE]\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("must parse distinct calls");
    let tool_calls = parsed["choices"][0]["message"]["tool_calls"]
        .as_array()
        .expect("tool_calls array");
    assert_eq!(
        tool_calls.len(),
        2,
        "distinct item_id/call_id must not falsely merge even if output_index collides"
    );
    assert_eq!(tool_calls[0]["id"], "call_1");
    assert_eq!(tool_calls[1]["id"], "call_2");
}

#[test]
fn test_parse_responses_sse_incomplete_and_refusal_delta_events() {
    let sse = concat!(
        "event: response.refusal.delta\n",
        "data: {\"type\":\"response.refusal.delta\",\"delta\":\"Cannot comply\"}\n\n",
        "event: response.incomplete\n",
        "data: {\"type\":\"response.incomplete\",\"response\":{\"status\":\"incomplete\",\"incomplete_details\":{\"reason\":\"max_output_tokens\"},\"output\":[]}}\n\n"
    );

    let parsed = parse_responses_sse(sse).expect("must parse incomplete + refusal SSE");
    assert_eq!(parsed["choices"][0]["message"]["content"], "Cannot comply");
    assert_eq!(parsed["choices"][0]["finish_reason"], "length");
}
