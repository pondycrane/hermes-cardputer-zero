//! The block-model tests: the payload reducers' contract cases, straight
//! from `zeroagent`'s docstrings and the shapes the live gateway emits.

use super::*;
use serde_json::json;

#[test]
fn tool_failed_from_the_contract_payload() {
    // a failed terminal command, encoded inside result as a JSON string
    let pl = json!({"result": "{\"output\": \"\", \"exit_code\": 1}"});
    assert!(tool_failed(&pl));
    // a clean one is not
    let pl = json!({"result": "{\"output\": \"aarch64\", \"exit_code\": 0}"});
    assert!(!tool_failed(&pl));
    // an error object inside the parsed result
    let pl = json!({"result": "{\"error\": \"no such file\"}"});
    assert!(tool_failed(&pl));
    // a dict result carries the error directly
    let pl = json!({"result": {"error": "timed out"}});
    assert!(tool_failed(&pl));
    // a falsy error (null / "" / 0) is not a failure, like Python's truthiness
    for e in [Value::Null, json!(""), json!(0), json!(false)] {
        let pl = json!({"result": {"error": e}});
        assert!(!tool_failed(&pl));
    }
    // non-JSON string results and plain misses are not failures
    assert!(!tool_failed(&json!({"result": "plain text"})));
    assert!(!tool_failed(&json!({})));
    // a summary whose first 40 chars mention an error
    assert!(tool_failed(&json!({"summary": "Error: disk full"})));
    assert!(!tool_failed(&json!({"summary": "all good"})));
    // exit_code non-int is ignored, like Python's isinstance check
    assert!(!tool_failed(&json!({"result": {"exit_code": "1"}})));
}

#[test]
fn tool_result_text_reduces_to_one_line() {
    // summary wins first
    let pl = json!({"summary": "found  3 files\nhere", "result": "ignored"});
    assert_eq!(tool_result_text(&pl), "found 3 files here");
    // result_text next
    let pl = json!({"result_text": "the one line", "result": "x"});
    assert_eq!(tool_result_text(&pl), "the one line");
    // terminal tool: JSON string with output / exit_code
    let pl = json!({"result": "{\"output\": \"aarch64\\n\", \"exit_code\": 0}"});
    assert_eq!(tool_result_text(&pl), "aarch64");
    let pl = json!({"result": "{\"output\": \"\", \"exit_code\": 2}"});
    assert_eq!(tool_result_text(&pl), "exit 2");
    // the error inside the string result beats the output
    let pl = json!({"result": "{\"output\": \"\", \"error\": \"boom\", \"exit_code\": 1}"});
    assert_eq!(tool_result_text(&pl), "boom");
    // a dict result: error, then output, then the dump
    let pl = json!({"result": {"error": "nope"}});
    assert_eq!(tool_result_text(&pl), "nope");
    let pl = json!({"result": {"output": "ok"}});
    assert_eq!(tool_result_text(&pl), "ok");
    let pl = json!({"result": {"exit_code": 0}});
    assert_eq!(tool_result_text(&pl), "{\"exit_code\": 0}");
    // numbers and lists
    assert_eq!(tool_result_text(&json!({"result": 5})), "5");
    assert_eq!(tool_result_text(&json!({"result": [1, 2]})), "[1, 2]");
    // nothing useful: empty
    assert_eq!(tool_result_text(&json!({})), "");
    assert_eq!(tool_result_text(&json!({"result": ""})), "");
}

#[test]
fn block_text_is_capped_and_streamed() {
    let mut b = Block::new(Kind::Agent);
    b.add_chunk("hel");
    b.add_chunk("lo");
    assert_eq!(b.text(), "hello");
    b.set_text("replaced");
    assert_eq!(b.text(), "replaced");
    let mut big = Block::new(Kind::Tool);
    big.add_chunk(&"x".repeat(MAX_BLOCK_CHARS + 100));
    assert_eq!(big.text().chars().count(), MAX_BLOCK_CHARS + 2); // " …"
}

#[test]
fn tool_payload_text_helpers_coerce() {
    assert_eq!(field_text(&json!({"text": "hi"}), "text"), "hi");
    assert_eq!(field_text(&json!({}), "text"), "");
    assert_eq!(field_text(&json!({"text": null}), "text"), "");
    // a list payload prints as json.dumps, never a crash
    assert_eq!(as_text(&json!(["part-a", "part-b"])), "[\"part-a\", \"part-b\"]");
    assert_eq!(as_text(&Value::Null), "");
    assert_eq!(as_text(&json!(2)), "2");
}
