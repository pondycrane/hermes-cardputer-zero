use super::*;

#[test]
fn scrub_replaces_the_ticket_secret() {
    let t = "T0KEN1234567890abcdef";
    let s = format!("websocket: connect error on ws://127.0.0.1:48630/?ticket={}", t);
    assert!(!scrub(&s, Some(t)).contains(t));
    assert!(scrub(&s, Some(t)).contains("[ticket]"));
}

#[test]
fn scrubs_ticket_shaped_text_without_a_secret() {
    assert!(scrub("ticket=Abc123456789012345", None).contains("[redacted]"));
    assert!(scrub("ticket: Abc123456789012345 is single-use", None).contains("[redacted]"));
    // zeroagent's `[=:]\s*`: the token may also follow directly after the
    // colon, or after whitespace following the equals.
    assert!(scrub("ticket:Abc123456789012345", None).contains("[redacted]"));
    assert!(scrub("ticket= Abc123456789012345", None).contains("[redacted]"));
    // a short token run is left alone (it may be prose)
    assert!(scrub("ticket=abc", None).contains("ticket=abc"));
    assert!(scrub("ticket: abc", None).contains("ticket: abc"));
}

#[test]
fn scrubs_long_query_strings() {
    let s = "websocket: bad handshake on ws://h/p?skjdhf8asdf9usdf98asdf";
    let out = scrub(s, None);
    assert!(out.contains("?[redacted]"));
    assert!(!out.contains("skjdhf8asdf9usdf98asdf"));
    // short queries stay readable
    let short = "url?ab";
    assert!(scrub(short, None).contains("?ab"));
}

#[test]
fn urlsplit_and_urljoin_roundtrip_the_gateway_url() {
    let (scheme, netloc, path, query, fragment) =
        urlsplit("ws://127.0.0.1:48629/ws?ticket=x&t=1#frag").expect("parses");
    assert_eq!(scheme, "ws");
    assert_eq!(netloc, "127.0.0.1:48629");
    assert_eq!(path, "/ws");
    assert_eq!(query, "ticket=x&t=1");
    assert_eq!(fragment, "frag");
    assert_eq!(
        urljoin("ws", "127.0.0.1:48630", "/ws", "ticket=x&t=1", "frag"),
        "ws://127.0.0.1:48630/ws?ticket=x&t=1#frag"
    );
}

#[test]
fn urlsplit_rejects_hostnameless_urls() {
    assert!(urlsplit("ws:///ws").is_none());
    assert!(urlsplit("no-scheme-here").is_none());
}

#[test]
fn urlsplit_handles_bare_paths() {
    let (scheme, netloc, path, query, fragment) = urlsplit("ws://host").expect("parses");
    assert_eq!(scheme, "ws");
    assert_eq!(netloc, "host");
    assert_eq!(path, "");
    assert_eq!(query, "");
    assert_eq!(fragment, "");
}
