//! The first-run wizard's frame (issue #19 §3.2): the status bar names the
//! step, the body carries ten 14 px rows, and the input strip edits the
//! active field with a horizontally scrolled caret. It reuses the chat
//! renderer's [`Line`] and the panel's existing primitives — no new font,
//! layout or screen code.

use tinyhermes_core::setup::{Credential, Setup, Step, Tailnet};
use tinyhermes_panel::canvas::Canvas;
use tinyhermes_panel::font::{FontStore, BOLD_PX, MONO_PX, PROSE_PX, SMALL_PX, TINY_PX};
use tinyhermes_panel::layout::fit;
use tinyhermes_panel::metrics::Metrics;
use tinyhermes_panel::theme::*;
use tinyhermes_panel::{PANEL_H, PANEL_W};

use crate::render::{Line, Role, MAX_LINES};

/// Compose the wizard's body rows, at most [`MAX_LINES`].
pub fn setup_lines(setup: &Setup, fonts: &FontStore, text_w: i32) -> Vec<Line> {
    let small = fonts.small.px(SMALL_PX);
    let tiny = fonts.tiny.px(TINY_PX);
    let mut out: Vec<Line> = Vec::new();

    let mut push = |text: String, color: u16, face: Role| {
        if out.len() < MAX_LINES {
            out.push(Line { text, color, face });
        }
    };

    match setup.step {
        Step::Welcome => {
            push("TinyHermes needs a gateway to talk to.".to_string(), FG, Role::Prose);
            push(
                "This wizard writes ~/.config/tinyhermes/config.toml.".to_string(),
                DIM,
                Role::Small,
            );
            push(
                format!("Tailnet: {}", setup.tailnet.describe()),
                if matches!(setup.tailnet, Tailnet::Running { .. }) {
                    GREEN
                } else {
                    AMBER
                },
                Role::Small,
            );
            push(
                if setup.from_chat {
                    "Esc: back to chat without saving.".to_string()
                } else {
                    "Enter: begin. Ctrl+C: quit.".to_string()
                },
                DIM,
                Role::Small,
            );
        }
        Step::Network => {
            push("Tailnet".to_string(), FG, Role::Small);
            push(
                setup.tailnet.describe(),
                if matches!(setup.tailnet, Tailnet::Running { .. }) {
                    GREEN
                } else {
                    AMBER
                },
                Role::Small,
            );
            if let Some(cmd) = setup.tailnet.command() {
                push(format!("run: {cmd}"), TEAL, Role::Mono);
            }
            push(
                "The wizard never joins the tailnet itself.".to_string(),
                DIM,
                Role::Small,
            );
            push(
                "The gateway may also be reachable over the LAN.".to_string(),
                DIM,
                Role::Small,
            );
        }
        Step::Gateway => {
            push("Gateway hosts, tried in order.".to_string(), FG, Role::Small);
            if setup.hosts.is_empty() {
                push("no hosts yet — type one below".to_string(), DIM, Role::Small);
            }
            for (i, host) in setup.hosts.iter().enumerate() {
                let selected = setup.host_sel == Some(i);
                push(
                    format!("{} {}", if selected { "›" } else { "•" }, fit(host, &tiny, text_w)),
                    if selected { TEAL } else { FG },
                    Role::Mono,
                );
            }
            push(
                "Enter adds the typed host; empty Enter continues.".to_string(),
                DIM,
                Role::Small,
            );
            push(
                "Up/Down select; Esc removes the selected host.".to_string(),
                DIM,
                Role::Small,
            );
        }
        Step::User => {
            push("The SSH user on the gateway.".to_string(), FG, Role::Small);
            let host = setup.hosts.first().map(String::as_str).unwrap_or("the gateway");
            push(
                format!("{}@{}", setup.user, host),
                TEAL,
                Role::Mono,
            );
            push("Enter: continue.".to_string(), DIM, Role::Small);
        }
        Step::Credential => {
            let (auth, col) = match setup.credential {
                Credential::Keyless => ("tailscale ssh (keyless)", GREEN),
                Credential::Key => ("public key", TEAL),
                Credential::Unknown => ("checking…", AMBER),
            };
            push(format!("auth: {auth}"), col, Role::Small);
            push(
                format!("key: {}", fit(&setup.key_path, &tiny, text_w - 5)),
                FG,
                Role::Tiny,
            );
            if !setup.pubkey.is_empty() {
                // The public half is ~80 chars; wrap it in fixed chunks so
                // the whole key is readable on the panel, not just its head.
                let text = format!("pubkey: {}", setup.pubkey);
                for chunk in text.as_bytes().chunks(52) {
                    push(
                        String::from_utf8_lossy(chunk).to_string(),
                        DIM,
                        Role::Tiny,
                    );
                }
            }
            match setup.credential_ok {
                Some(true) => push(
                    format!("check: ok — {}", fit(&setup.credential_detail, &tiny, text_w - 12)),
                    GREEN,
                    Role::Small,
                ),
                Some(false) => push(
                    format!("check: failed — {}", fit(&setup.credential_detail, &tiny, text_w - 16)),
                    RED,
                    Role::Small,
                ),
                None => push("check: not run".to_string(), AMBER, Role::Small),
            }
            if setup.credential_ok == Some(true) {
                push("Enter: continue.".to_string(), DIM, Role::Small);
            } else {
                push(
                    "Authorize the key on the gateway, then Enter.".to_string(),
                    DIM,
                    Role::Small,
                );
            }
        }
        Step::Hermes => {
            push("The hermes CLI on the gateway.".to_string(), FG, Role::Small);
            let host = setup.hosts.first().map(String::as_str).unwrap_or("the gateway");
            push(
                format!("ssh {host} sh -lc 'command -v {}'", fit(&setup.hermes, &tiny, text_w - 30)),
                TEAL,
                Role::Mono,
            );
            push("Enter: run the test.".to_string(), DIM, Role::Small);
        }
        Step::Test => {
            push(
                if setup.test_running {
                    "Testing the gateway path…".to_string()
                } else if setup.all_ok() {
                    "All four steps pass.".to_string()
                } else {
                    "A step failed.".to_string()
                },
                if setup.all_ok() {
                    GREEN
                } else if setup.test_running {
                    AMBER
                } else {
                    RED
                },
                Role::Small,
            );
            for (step, result) in &setup.tests {
                let label = step.label();
                match result {
                    Some(r) if r.ok => push(format!("● {label} ok"), GREEN, Role::Small),
                    Some(r) => push(
                        format!("✗ {label} — {}", fit(&r.detail, &tiny, text_w - 12)),
                        RED,
                        Role::Small,
                    ),
                    None => push(
                        format!("{} {label} …", if setup.test_running { "◌" } else { "·" }),
                        DIM,
                        Role::Small,
                    ),
                }
            }
            push(
                if setup.test_running {
                    "waiting…".to_string()
                } else if setup.all_ok() {
                    "Enter: done.".to_string()
                } else {
                    "Enter: go back to the failing field.".to_string()
                },
                DIM,
                Role::Small,
            );
        }
        Step::Done => {
            push("Ready.".to_string(), GREEN, Role::Small);
            push(
                format!("hosts: {}", fit(&setup.hosts.join(", "), &small, text_w - 7)),
                FG,
                Role::Small,
            );
            push(format!("user: {}", setup.user), FG, Role::Small);
            push(
                format!("hermes: {}", fit(&setup.hermes, &tiny, text_w - 8)),
                FG,
                Role::Small,
            );
            push(
                format!("key: {}", fit(&setup.key_path, &tiny, text_w - 5)),
                DIM,
                Role::Tiny,
            );
            push("Enter: save and enter the chat.".to_string(), TEAL, Role::Small);
        }
    }

    out
}

/// Draw the wizard frame: status bar with the step name, the body rows and
/// the input strip.
pub fn draw_setup(
    canvas: &mut Canvas,
    setup: &Setup,
    fonts: &FontStore,
    lines: &[Line],
    blink: bool,
) {
    let (w, h) = (PANEL_W, PANEL_H);
    canvas.fill_rect(0, 0, w - 1, h - 1, BG);

    // ── status bar ─────────────────────────────────────────────────────
    canvas.fill_rect(0, 0, w - 1, TOP_H - 1, PANEL);
    let dot = if setup.error.is_some() || setup.note.is_some() {
        RED
    } else if setup.test_running {
        AMBER
    } else {
        TEAL
    };
    canvas.fill_ellipse(3, 5, 8, 10, dot);
    let bold = fonts.bold.px(BOLD_PX);
    let tiny = fonts.tiny.px(TINY_PX);
    canvas.draw_text(11, 1, "setup", &bold, TEAL);
    let mx = 11 + bold.width("setup") as i32 + 6;
    canvas.draw_text(mx, 2, setup.step.title(), &tiny, DIM);
    let (status, status_col) = if let Some(err) = &setup.error {
        (format!("! {err}"), RED)
    } else if let Some(note) = &setup.note {
        (note.clone(), AMBER)
    } else {
        (setup.status(), DIM)
    };
    let rw = tiny.width(&status) as i32;
    canvas.draw_text(
        w - rw - 3,
        2,
        &fit(&status, &tiny, (w - 6).max(0)),
        &tiny,
        status_col,
    );
    canvas.hline(0, w - 1, TOP_H, RULE);

    // ── body ───────────────────────────────────────────────────────────
    let prose = fonts.prose.px(PROSE_PX);
    let mono = fonts.mono.px(MONO_PX);
    let small = fonts.small.px(SMALL_PX);
    let mut y = BODY_Y;
    for line in lines.iter().take(MAX_LINES) {
        let face = match line.face {
            Role::Prose => &prose,
            Role::Mono => &mono,
            Role::Small => &small,
            Role::Tiny => &tiny,
            Role::Bold => &bold,
        };
        canvas.draw_text(PAD_X, y, &line.text, face, line.color);
        y += LINE_H;
    }

    // ── input strip ────────────────────────────────────────────────────
    canvas.hline(0, w - 1, h - INPUT_H - 1, RULE);
    canvas.fill_rect(0, h - INPUT_H, w - 1, h - 1, PANEL);
    canvas.draw_text(PAD_X, h - INPUT_H + 1, "›", &bold, TEAL);
    let x0 = PAD_X + 12;
    let field = setup.field();
    if !field.is_empty() {
        let limit = w - x0 - 8;
        let mut shown = field.to_string();
        while !shown.is_empty() && prose.width(&shown) as i32 > limit {
            shown.remove(0);
        }
        canvas.draw_text(x0, h - INPUT_H + 1, &shown, &prose, FG);
        let cx = x0 + prose.width(&shown) as i32;
        if blink {
            canvas.fill_rect(cx + 1, h - INPUT_H + 2, cx + 3, h - 4, TEAL);
        }
    } else {
        let hint = match setup.step {
            Step::Welcome => "Enter: begin",
            Step::Network => "Enter: continue",
            Step::Gateway => "type a host, Enter adds",
            Step::User => "type the ssh user",
            Step::Credential => "Enter: check / continue",
            Step::Hermes => "Enter: run the test",
            Step::Test => {
                if setup.all_ok() {
                    "Enter: done"
                } else {
                    "Enter: fix"
                }
            }
            Step::Done => "Enter: save",
        };
        canvas.draw_text(x0, h - INPUT_H + 1, hint, &prose, DIM);
    }
}

#[cfg(test)]
mod tests;
