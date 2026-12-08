//! The ssh ControlMaster tunnel, `hermes gateway attach` ticket mint, the
//! hand-rolled WebSocket client and JSON-RPC correlation, the 10 s watchdog
//! and reconnect — phase P3 of issue #10. The gateway protocol is unchanged
//! from the Python client: this crate ports zeroagent's `Tunnel` and
//! `Gateway` layers (plus the tiny URL split its ticket path does with
//! `urllib.parse`), with `serde_json` for JSON and only `ssh` for SSH.
//!
//! Security shape: the ticket is a credential. It lives in memory only,
//! rides inside the subprotocol list, and is scrubbed from any text that
//! could reach the panel or a log (`scrub`).

pub mod config;
pub mod rpc;
pub mod setup;
pub mod signal;
pub mod tunnel;
pub mod ws;

#[cfg(test)]
mod tests {
    // The per-module test files live next to their modules; this exists so
    // the crate-level assertions always compile with the library.
    #[test]
    fn crate_version_is_stable() {
        assert!(!crate::VERSION.is_empty());
    }
}

pub use config::GatewayConfig;
pub use rpc::{Event, Gateway, Reconnect, Reply, RESUME_TIMEOUT};
pub use tunnel::{Ticket, Tunnel};

/// The current process id, for the stale-pid scan.
pub fn pid() -> i32 {
    unsafe { libc::getpid() }
}

/// Remove a ticket (or anything ticket-shaped) from text that may reach the
/// panel or the log (zeroagent `scrub`). An exception's text can carry a
/// full URI — including the ticket in its query.
pub fn scrub(s: &str, secret: Option<&str>) -> String {
    let mut out = s.to_string();
    if let Some(sec) = secret {
        if !sec.is_empty() {
            out = out.replace(sec, "[ticket]");
        }
    }
    out = scrub_named(
        &out,
        // zeroagent's `(ticket[=:]\s*)[A-Za-z0-9_\-\.]{8,}`: the token may
        // follow the `=`/`:` directly or after whitespace.
        &["ticket=", "ticket: ", "ticket= ", "ticket:"],
        "[redacted]",
    );
    scrub_query(&out)
}

/// Replace every `needle<token-run of 8+>` with `replacement`.
fn scrub_named(s: &str, needles: &[&str], replacement: &str) -> String {
    let mut out = s.to_string();
    for needle in needles {
        let mut result = String::new();
        let mut rest: &str = &out;
        while let Some(pos) = rest.find(needle) {
            result.push_str(&rest[..pos + needle.len()]);
            let after = &rest[pos + needle.len()..];
            let take: usize = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                .map(|c| c.len_utf8())
                .take(512)
                .sum();
            let run = &after[..take];
            if run.chars().count() >= 8 {
                result.push_str(replacement);
            } else {
                result.push_str(run);
            }
            rest = &after[take..];
        }
        result.push_str(rest);
        out = result;
    }
    out
}

/// Replace `?<8+ chars up to whitespace or a quote>` with `?[redacted]`.
fn scrub_query(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(pos) = rest.find('?') {
        out.push_str(&rest[..=pos]);
        let after = &rest[pos + 1..];
        let take: usize = after
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '\'' && *c != '"')
            .map(|c| c.len_utf8())
            .take(512)
            .sum();
        if take >= 8 {
            out.push_str("[redacted]");
        } else {
            out.push_str(&after[..take]);
        }
        rest = &after[take..];
    }
    out.push_str(rest);
    out
}

/// `urllib.parse.urlsplit` for the one shape the gateway emits:
/// `scheme://host[:port]/path?query#fragment`. Returns
/// `(scheme, netloc, path, query, fragment)` or `None`.
pub fn urlsplit(url: &str) -> Option<(String, String, String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    let (netloc_path, fragment) = match rest.split_once('#') {
        Some((a, f)) => (a, f.to_string()),
        None => (rest, String::new()),
    };
    let (netloc, path) = match netloc_path.find('/') {
        Some(i) => (netloc_path[..i].to_string(), netloc_path[i..].to_string()),
        None => (netloc_path.to_string(), String::new()),
    };
    if netloc.is_empty() {
        return None;
    }
    // The Python client asserts a hostname is present.
    let host = netloc.rsplit_once('@').map(|(_, h)| h).unwrap_or(&netloc);
    let bare = host.split(':').next().unwrap_or("");
    if bare.is_empty() {
        return None;
    }
    let (path, query) = match path.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (path, String::new()),
    };
    Some((scheme.to_string(), netloc, path, query, fragment))
}

/// The inverse of [`urlsplit`] for the parts the ticket path rewrites.
pub fn urljoin(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut out = format!("{}://{}{}", scheme, netloc, path);
    if !query.is_empty() {
        out.push('?');
        out.push_str(query);
    }
    if !fragment.is_empty() {
        out.push('#');
        out.push_str(fragment);
    }
    out
}

/// The crate's version, for logs.
pub const VERSION: &str = "0.1.1";
