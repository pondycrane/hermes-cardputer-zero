//! The ported session-flow suite, runnable: `session_flow` prints the
//! harness output the way `python3 tools/test-session-flow.py` did —
//! `ok <scenario>` per check and a `harness: N checks, M failed` tail —
//! and exits 0 only when everything passed.
//!
//! `bazel test //crates/tinyhermes-core:session_flow_test` runs the same
//! function as a test; this binary exists so the output can be pasted into
//! the PR and diffed by eye against the Python harness's.

use std::io::Write;

fn main() {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "session-flow: the ported tools/test-session-flow.py scenarios");
    let _ = writeln!(out, "(App + a fake transport Link, real session-identity rules)");
    let _ = writeln!(out);
    let (checks, failed) = tinyhermes_core::app::flow::run(&mut out);
    let _ = checks;
    let _ = out.flush();
    std::process::exit(if failed == 0 { 0 } else { 1 });
}

// The suite as a real CI test: the binary's `main` is ignored by the test
// harness (which is why the target reported `running 0 tests` before), so
// the run itself lives in a #[test] and `bazel test` executes the 52 checks
// the same way `bazel run` does.
#[cfg(test)]
mod ci {
    #[test]
    fn the_ported_suite_passes() {
        let mut sink = Vec::new();
        let (checks, failed) = tinyhermes_core::app::flow::run(&mut sink);
        assert_eq!(
            failed,
            0,
            "{checks} checks; output:\n{}",
            String::from_utf8_lossy(&sink)
        );
        assert!(checks >= 49, "the suite should carry at least the ported checks");
    }
}
