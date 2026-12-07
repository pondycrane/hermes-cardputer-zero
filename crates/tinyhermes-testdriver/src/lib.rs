//! Scripted key/event injection and frame diff, as gh0st's test driver does,
//! over `tinyhermes-sim`. P0 is the workspace skeleton (issue #10, §4).
//!
//! The first scenario is issue #27's slash completion: a scripted `/re`,
//! Enter to accept, then Enter to run `/resume` — asserting the first Enter
//! changed the input without sending anything, and the second one sent the
//! `session.list` the picker waits on. It drives the real [`App`] through the
//! same [`key`](App::key) entry point the keypad and control socket use, with
//! the core flow suite's [`FakeLink`] standing in for the gateway.

use std::path::PathBuf;

use tinyhermes_core::app::flow::FakeLink;
use tinyhermes_core::app::{App, Session};

/// A scripted session: the real model, a fake send half, and key injection.
pub struct Scenario {
    pub app: App,
    pub link: FakeLink,
}

impl Scenario {
    /// A fresh model with `last_session` under a caller-chosen path.
    pub fn new(last_session: PathBuf) -> Scenario {
        Scenario {
            app: App::new(last_session),
            link: FakeLink::new(),
        }
    }

    /// Feed one key the way the keypad does: a name, and the char the sym
    /// layer resolved for it (if any).
    pub fn key(&mut self, name: &str, ch: Option<char>) {
        self.app.key(name, ch, &mut self.link);
    }

    /// Type printable characters one key at a time.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.key("", Some(ch));
        }
    }

    /// The methods sent so far, in order.
    pub fn sent_methods(&self) -> Vec<&str> {
        self.link.sent.iter().map(|(_, m, _)| m.as_str()).collect()
    }
}

/// The slash-menu acceptance scenario from issue #27's definition of done:
/// type `/re`, Enter completes to `/resume` and sends nothing, Enter again
/// runs `/resume` (the picker's `session.list` goes out).
#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        let tag = std::thread::current().name().unwrap_or("t").replace("::", "-");
        let tag = format!(
            "{tag}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(format!(
            "tinyhermes-testdriver-{}-{tag}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slash_prefix_accepts_without_sending_then_enter_runs_resume() {
        let mut s = Scenario::new(dir().join("last_session"));
        s.app.session = Session {
            sid: Some("runtime-live".to_owned()),
            stored_sid: Some("store-live".to_owned()),
            ready: true,
            ..Default::default()
        };

        s.type_text("/re");
        assert_eq!(
            s.app.menu.as_ref().map(|m| m.candidates.clone()),
            Some(vec!["/resume"])
        );
        assert!(s.sent_methods().is_empty());

        s.key("KEY_ENTER", None);
        assert_eq!(s.app.input, "/resume", "Enter completes the command");
        assert!(s.app.menu.is_none(), "accepting closes the menu");
        assert!(
            s.sent_methods().is_empty(),
            "the accepting Enter must not submit: {:?}",
            s.sent_methods()
        );

        s.key("KEY_ENTER", None);
        assert_eq!(
            s.sent_methods(),
            vec!["session.list"],
            "the second Enter runs /resume"
        );
        assert!(s.app.await_list, "the picker's list request is armed");
    }
}
