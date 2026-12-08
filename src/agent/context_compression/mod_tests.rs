//! Unit tests for `context_compression::mod`.

use super::*;
use crate::datamark::wrap_tool_result;
use serde_json::json;

fn large_web_fetch_payload(heading: &str) -> String {
    let mut body = format!("# {heading}\n\n");
    for i in 0..30 {
        body.push_str(&format!(
            "Line {i}: Comprehensive reference prose used to verify context compression ratios.\n"
        ));
    }
    let raw = json!({
        "status": "success",
        "data": {
            "content": body,
            "count": 32,
            "total_lines": 100,
            "cursor": "c-1",
            "from_cache": false
        }
    })
    .to_string();
    wrap_tool_result("web_fetch", &raw)
}

fn assistant_call(id: &str, name: &str, args: Value) -> Value {
    json!({
        "role": "assistant",
        "content": Value::Null,
        "tool_calls": [{
            "id": id,
            "type": "function",
            "function": {
                "name": name,
                "arguments": args.to_string()
            }
        }]
    })
}

fn tool_result(id: &str, content: &str) -> Value {
    json!({
        "role": "tool",
        "tool_call_id": id,
        "content": content
    })
}

#[test]
fn disabled_policy_borrows_slice_without_cloning() {
    let msgs = vec![
        json!({"role": "user", "content": "hi"}),
        assistant_call("c1", "web_fetch", json!({"url": "https://a.test"})),
        tool_result("c1", &large_web_fetch_payload("Page A")),
        json!({"role": "assistant", "content": "ok"}),
    ];
    let compressor = ContextCompressor::new(CompressionPolicy {
        enabled: false,
        ..Default::default()
    });
    let out = compressor.compress(&msgs);
    assert!(matches!(out.messages, Cow::Borrowed(_)));
    assert_eq!(out.report, CompressionReport::default());
}

#[test]
fn uncompressible_history_borrows_zero_copy() {
    let msgs = vec![
        json!({"role": "user", "content": "hi"}),
        assistant_call("c1", "web_fetch", json!({"url": "https://a.test"})),
        tool_result("c1", &large_web_fetch_payload("Active Turn Page")),
    ];
    let compressor = ContextCompressor::default();
    let out = compressor.compress(&msgs);
    assert!(
        matches!(out.messages, Cow::Borrowed(_)),
        "active turn only must not allocate"
    );
    assert_eq!(out.report.compressed_messages, 0);
}

#[test]
fn mixed_tools_compress_only_previous_web_fetch_results() {
    let read_note_content = wrap_tool_result(
        "read_note",
        &json!({"status": "success", "data": {"content": "x".repeat(2000)}}).to_string(),
    );
    let search_content = wrap_tool_result(
        "web_search",
        &json!({"status": "success", "data": {"results": "y".repeat(2000)}}).to_string(),
    );
    let msgs = vec![
        json!({"role": "user", "content": "research"}),
        json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [
                {
                    "id": "wf_old",
                    "type": "function",
                    "function": {"name": "web_fetch", "arguments": "{\"url\":\"https://old.test\"}"}
                },
                {
                    "id": "rn_old",
                    "type": "function",
                    "function": {"name": "read_note", "arguments": "{\"path\":\"a.md\"}"}
                },
                {
                    "id": "ws_old",
                    "type": "function",
                    "function": {"name": "web_search", "arguments": "{\"query\":\"rust\"}"}
                }
            ]
        }),
        tool_result("wf_old", &large_web_fetch_payload("Old Web Page")),
        tool_result("rn_old", &read_note_content),
        tool_result("ws_old", &search_content),
        assistant_call("wf_new", "web_fetch", json!({"url": "https://new.test"})),
        tool_result("wf_new", &large_web_fetch_payload("Active Web Page")),
    ];

    let compressor = ContextCompressor::default();
    let out = compressor.compress(&msgs);
    assert!(matches!(out.messages, Cow::Owned(_)));
    assert_eq!(out.report.compressed_messages, 1);
    assert!(out.report.bytes_saved() > 1500);

    let wf_old_content = out.messages[2]["content"].as_str().unwrap();
    assert!(wf_old_content.contains("\"compressed\":true"));
    assert!(wf_old_content.contains("https://old.test"));
    assert_eq!(
        out.messages[3]["content"].as_str().unwrap(),
        read_note_content
    );
    assert_eq!(out.messages[4]["content"].as_str().unwrap(), search_content);
    assert!(
        out.messages[6]["content"]
            .as_str()
            .unwrap()
            .contains("Line 20:")
    );
}

#[test]
fn compression_is_idempotent_across_passes() {
    let msgs = vec![
        json!({"role": "user", "content": "hi"}),
        assistant_call("c1", "web_fetch", json!({"url": "https://a.test"})),
        tool_result("c1", &large_web_fetch_payload("Page A")),
        json!({"role": "assistant", "content": "summary"}),
    ];
    let compressor = ContextCompressor::default();
    let first = compressor.compress(&msgs);
    assert_eq!(first.report.compressed_messages, 1);

    let second = compressor.compress(first.messages.as_ref());
    assert!(matches!(second.messages, Cow::Borrowed(_)));
    assert_eq!(second.report.compressed_messages, 0);
    assert_eq!(second.messages.as_ref(), first.messages.as_ref());
}

#[test]
fn orphan_tool_message_falls_back_to_datamark_provenance() {
    let msgs = vec![
        json!({"role": "user", "content": "hi"}),
        tool_result("unmatched_id", &large_web_fetch_payload("Orphan Page")),
        json!({"role": "assistant", "content": "done"}),
    ];
    let compressor = ContextCompressor::default();
    let out = compressor.compress(&msgs);
    assert_eq!(out.report.compressed_messages, 1);
    let content = out.messages[1]["content"].as_str().unwrap();
    assert!(content.contains("\"compressed\":true"));
    assert!(content.contains("Orphan Page"));
}

#[test]
fn custom_rule_via_with_rules_is_invoked() {
    struct StubRule;
    impl ToolResultCompressor for StubRule {
        fn tool_name(&self) -> &'static str {
            "custom_tool"
        }
        fn compress_tool_content(&self, raw: &str, _args: Option<&Value>) -> Option<String> {
            if raw.len() > 20 {
                Some("[stub]".to_string())
            } else {
                None
            }
        }
    }

    let msgs = vec![
        json!({"role": "user", "content": "go"}),
        assistant_call("c1", "custom_tool", json!({})),
        tool_result("c1", &"z".repeat(100)),
        json!({"role": "assistant", "content": "ok"}),
    ];
    let compressor =
        ContextCompressor::with_rules(CompressionPolicy::default(), vec![Arc::new(StubRule)]);
    let out = compressor.compress(&msgs);
    assert_eq!(out.report.compressed_messages, 1);
    assert_eq!(out.messages[2]["content"], "[stub]");
}
