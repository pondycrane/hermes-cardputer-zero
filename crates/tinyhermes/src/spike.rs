//! The P0 spike: a one-line page drawn through the `gh0st-app` SDK, then the
//! app leaves. This is the evidence the SDK question (issue #10, §4) needs:
//! does the frame layer run on the stock panel without a gh0st shell, with
//! the OS top bar drawn by the SDK?
//!
//! The page starts, sets one timer, quits on it. The SDK renders and flushes
//! the frame before the event loop's first poll, so the panel shows the line
//! even though the process is gone ~300 ms later.

use gh0st_app::prelude::*;

/// One page, one line, then quit.
pub struct Spike {
    title: &'static str,
    line: &'static str,
}

impl Spike {
    pub fn new(title: &'static str, line: &'static str) -> Spike {
        Spike { title, line }
    }
}

impl Page for Spike {
    fn title(&self) -> &str {
        self.title
    }

    fn start(&mut self, cx: &mut Cx) {
        cx.after(250);
    }

    fn timer(&mut self, _timer: Timer, cx: &mut Cx) {
        cx.quit();
    }

    fn draw(&self, ui: &mut Ui) {
        ui.text(self.line);
    }
}

/// Draws the page and exits through [`gh0st_app::run`], the SDK's own event
/// loop: framebuffer through `gh0st-ui`, keyboard through `gh0st-core`, the
/// OS top bar through the SDK.
pub fn run(title: &'static str, line: &'static str) -> ! {
    gh0st_app::run(Spike::new(title, line))
}
