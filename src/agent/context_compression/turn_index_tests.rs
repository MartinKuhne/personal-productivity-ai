//! Unit tests for `context_compression::turn_index`.

use super::*;
use serde_json::json;

fn assistant_with_calls(calls: Vec<(&str, &str, Value)>) -> Value {
    let tc: Vec<Value> = calls
        .into_iter()
        .map(|(id, name, args)| {
            json!({
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": args.to_string(),
                }
            })
        })
        .collect();
    json!({
        "role": "assistant",
        "content": Value::Null,
        "tool_calls": tc,
    })
}

fn tool_msg(call_id: &str, content: &str) -> Value {
    json!({
        "role": "tool",
        "tool_call_id": call_id,
        "content": content,
    })
}

#[test]
fn empty_history_has_no_compressible_turns() {
    let idx = HistoryTurnIndex::analyze(&[], 0);
    assert!(!idx.is_compressible_turn(0));
    assert!(idx.origin_for_tool_call("call_1").is_none());
}

#[test]
fn system_and_user_only_have_no_compressible_turns() {
    let msgs = vec![
        json!({"role": "system", "content": "sys"}),
        json!({"role": "user", "content": "hi"}),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(!idx.is_compressible_turn(0));
    assert!(!idx.is_compressible_turn(1));
}

#[test]
fn single_unread_tool_turn_is_never_compressible() {
    let msgs = vec![
        json!({"role": "system", "content": "sys"}),
        json!({"role": "user", "content": "fetch"}),
        assistant_with_calls(vec![("c1", "web_fetch", json!({"url": "https://a.test"}))]),
        tool_msg("c1", "page a"),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(!idx.is_compressible_turn(3));
    let origin = idx.origin_for_tool_call("c1").expect("origin recorded");
    assert_eq!(origin.name, "web_fetch");
    assert_eq!(origin.arguments["url"], "https://a.test");
    assert_eq!(origin.tool_turn_index, 0);
}

#[test]
fn parallel_unread_tool_calls_remain_protected() {
    let msgs = vec![
        json!({"role": "user", "content": "fetch both"}),
        assistant_with_calls(vec![
            ("c1", "web_fetch", json!({"url": "https://a.test"})),
            ("c2", "web_fetch", json!({"url": "https://b.test"})),
        ]),
        tool_msg("c1", "page a"),
        tool_msg("c2", "page b"),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(!idx.is_compressible_turn(2));
    assert!(!idx.is_compressible_turn(3));
}

#[test]
fn sequential_tool_turns_mark_previous_turn_compressible_and_protect_active_turn() {
    let msgs = vec![
        json!({"role": "user", "content": "compare"}),
        assistant_with_calls(vec![("c1", "web_fetch", json!({"url": "https://a.test"}))]),
        tool_msg("c1", "page a"),
        assistant_with_calls(vec![("c2", "web_fetch", json!({"url": "https://b.test"}))]),
        tool_msg("c2", "page b"),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(
        idx.is_compressible_turn(2),
        "turn 1 tool result is completed"
    );
    assert!(
        !idx.is_compressible_turn(4),
        "turn 2 tool result is active and unread"
    );
    assert_eq!(idx.origin_for_tool_call("c1").unwrap().tool_turn_index, 0);
    assert_eq!(idx.origin_for_tool_call("c2").unwrap().tool_turn_index, 1);
}

#[test]
fn completed_tool_turn_followed_by_assistant_and_continuation_user_is_compressible() {
    let msgs = vec![
        json!({"role": "user", "content": "first"}),
        assistant_with_calls(vec![("c1", "web_fetch", json!({"url": "https://a.test"}))]),
        tool_msg("c1", "page a"),
        json!({"role": "assistant", "content": "done"}),
        json!({"role": "user", "content": "follow-up"}),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(idx.is_compressible_turn(2));
}

#[test]
fn preserve_recent_tool_turns_retains_newest_completed_groups() {
    let msgs = vec![
        json!({"role": "user", "content": "q"}),
        assistant_with_calls(vec![("c1", "web_fetch", json!({"url": "https://1.test"}))]),
        tool_msg("c1", "p1"),
        assistant_with_calls(vec![("c2", "web_fetch", json!({"url": "https://2.test"}))]),
        tool_msg("c2", "p2"),
        assistant_with_calls(vec![("c3", "web_fetch", json!({"url": "https://3.test"}))]),
        tool_msg("c3", "p3"),
        json!({"role": "assistant", "content": "final"}),
    ];

    let keep_one = HistoryTurnIndex::analyze(&msgs, 1);
    assert!(keep_one.is_compressible_turn(2));
    assert!(keep_one.is_compressible_turn(4));
    assert!(!keep_one.is_compressible_turn(6));

    let keep_two = HistoryTurnIndex::analyze(&msgs, 2);
    assert!(keep_two.is_compressible_turn(2));
    assert!(!keep_two.is_compressible_turn(4));
    assert!(!keep_two.is_compressible_turn(6));
}

#[test]
fn handles_object_and_malformed_tool_call_arguments() {
    let msgs = vec![
        json!({
            "role": "assistant",
            "content": null,
            "tool_calls": [
                {
                    "id": "obj_call",
                    "type": "function",
                    "function": {"name": "web_fetch", "arguments": {"url": "https://obj.test"}}
                },
                {
                    "id": "bad_json",
                    "type": "function",
                    "function": {"name": "web_fetch", "arguments": "{not-json"}
                },
                {
                    "id": "missing_args",
                    "type": "function",
                    "function": {"name": "web_fetch"}
                }
            ]
        }),
        tool_msg("obj_call", "1"),
        tool_msg("bad_json", "2"),
        tool_msg("missing_args", "3"),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert_eq!(
        idx.origin_for_tool_call("obj_call").unwrap().arguments["url"],
        "https://obj.test"
    );
    assert_eq!(
        idx.origin_for_tool_call("bad_json").unwrap().arguments,
        Value::Null
    );
    assert_eq!(
        idx.origin_for_tool_call("missing_args").unwrap().arguments,
        Value::Null
    );
}

#[test]
fn trailing_tool_message_followed_only_by_system_message_is_not_marked_completed() {
    let msgs = vec![
        json!({"role": "user", "content": "q"}),
        assistant_with_calls(vec![("c1", "web_fetch", json!({"url": "https://a.test"}))]),
        tool_msg("c1", "page a"),
        json!({"role": "system", "content": "reminder"}),
    ];
    let idx = HistoryTurnIndex::analyze(&msgs, 0);
    assert!(!idx.is_compressible_turn(2));
}
