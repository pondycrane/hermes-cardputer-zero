//! The first-run wizard's frame (issue #19 §3.2): the status bar names the
//! step, the body carries ten 14 px rows, and the input strip edits the
//! active field with a horizontally scrolled caret. It reuses the chat
//! renderer's [`Line`] and the panel's existing primitives — no new font,
//! layout or screen code.

use tinyhermes_core::setup::{Credential, Setup, Step, Tailnet, CREDENTIAL_ROWS, PEER_ROWS};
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
            push(
                "TinyHermes needs a computer running Hermes,".to_string(),
                FG,
                Role::Prose,
            );
            push(
                "reachable over your network.".to_string(),
                FG,
                Role::Prose,
            );
            push(
                "It asks for a gateway host, SSH user, key, then tests it.".to_string(),
                DIM,
                Role::Small,
            );
            push(
                format!("Tailnet: {}", setup.tailnet.summary()),
                if matches!(setup.tailnet, Tailnet::Running { .. }) {
                    GREEN
                } else {
                    AMBER
                },
                Role::Small,
            );
            if matches!(
                setup.tailnet,
                Tailnet::Unavailable { .. } | Tailnet::Stopped { .. }
            ) {
                push(
                    "Works over your LAN with no Tailscale.".to_string(),
                    TEAL,
                    Role::Small,
                );
            }
            if let Some(host) = &setup.carry_over {
                push(
                    format!("kept the gateway this device was using: {host}"),
                    TEAL,
                    Role::Tiny,
                );
            }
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
                if setup.tailnet.is_running() {
                    GREEN
                } else {
                    AMBER
                },
                Role::Small,
            );
            if let Some(url) = setup.tailnet.auth_url() {
                push(
                    format!("login: {}", fit(url, &tiny, text_w - 7)),
                    TEAL,
                    Role::Tiny,
                );
            }
            if let Some(cmd) = setup.tailnet.command() {
                push(format!("run: {cmd}"), TEAL, Role::Mono);
                push(
                    "in Terminal, or Settings → Tailscale".to_string(),
                    DIM,
                    Role::Small,
                );
            }
            if let Some(detail) = setup.tailnet.detail() {
                push(
                    format!("state: {}", fit(detail, &tiny, text_w - 7)),
                    DIM,
                    Role::Small,
                );
            }
            if setup.tailnet.is_running() {
                push(
                    format!("{} peer(s) below; never joins it", setup.tailnet.peers().len()),
                    DIM,
                    Role::Small,
                );
            } else if matches!(setup.tailnet, Tailnet::Unknown) {
                push("Checking `tailscale status --json`…".to_string(), DIM, Role::Small);
                push("n: use the LAN only".to_string(), TEAL, Role::Small);
            } else if matches!(setup.tailnet, Tailnet::NeedsLogin { .. }) {
                push("n: skip login — use the LAN".to_string(), TEAL, Role::Small);
            } else {
                push("n: no tailnet — use the LAN".to_string(), TEAL, Role::Small);
            }
            push(
                if setup.tailnet.is_running() {
                    "r: re-check · Enter: continue.".to_string()
                } else {
                    "r: re-check · Enter/n: use the LAN".to_string()
                },
                DIM,
                Role::Small,
            );
        }
        Step::Gateway => {
            let peers = setup.tailnet.peers();
            let peers_shown = peers.len().min(PEER_ROWS);
            let hosts_shown = setup.hosts.len();
            // The header, the typed-address row and the key hint are fixed;
            // peers, `+N more` and hosts share the rest. With four hosts and
            // more than PEER_ROWS peers, `+N more` would push the hint past
            // MAX_LINES, so it is the row that yields (the hosts are the
            // more useful list).
            let budget = MAX_LINES.saturating_sub(3);
            let more = peers.len() > peers_shown
                && peers_shown + hosts_shown + 1 <= budget;
            push(
                if peers.is_empty() {
                    "Type the gateway's address.".to_string()
                } else {
                    "Type the gateway's address, or pick a peer.".to_string()
                },
                FG,
                Role::Small,
            );
            for (i, p) in peers.iter().take(peers_shown).enumerate() {
                let selected = setup.peer_sel == Some(i);
                push(
                    format!(
                        "{} {} · {} · {}",
                        if selected { "›" } else { "•" },
                        fit(&p.host_name, &tiny, text_w - 100),
                        fit(&p.os, &tiny, 40),
                        if p.online { "online" } else { "offline" }
                    ),
                    if selected {
                        TEAL
                    } else if p.online {
                        FG
                    } else {
                        DIM
                    },
                    Role::Small,
                );
            }
            if more {
                push(
                    format!(
                        "+{} more peer(s) — type an address",
                        peers.len() - peers_shown
                    ),
                    DIM,
                    Role::Small,
                );
            }
            for (i, host) in setup.hosts.iter().enumerate() {
                let selected = setup.host_sel == Some(i);
                push(
                    format!("{} {}", if selected { "›" } else { "•" }, fit(host, &tiny, text_w)),
                    if selected { TEAL } else { FG },
                    Role::Mono,
                );
            }
            push("type an address…".to_string(), DIM, Role::Small);
            push(
                "Enter: pick/continue · Esc: remove · Up/Down".to_string(),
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
                // The exact line, in a scrollable view: one shell command,
                // display-wrapped into panel-sized chunks (§3.2.5.3).
                let lines = setup.credential_command_lines();
                let start = setup.credential_scroll.min(setup.credential_scroll_max());
                push("run on the gateway:".to_string(), FG, Role::Small);
                for line in lines.iter().skip(start).take(CREDENTIAL_ROWS) {
                    push(line.clone(), TEAL, Role::Tiny);
                }
                if setup.credential_scroll_max() > 0 {
                    push(
                        format!(
                            "{}/{} · Up/Down scroll",
                            start + 1,
                            setup.credential_scroll_max() + 1
                        ),
                        DIM,
                        Role::Small,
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
                push("Enter: re-check.".to_string(), DIM, Role::Small);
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
            push(
                "falls back to ~/.local/bin/hermes on the gateway".to_string(),
                DIM,
                Role::Small,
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
            if let Some((step, r)) = setup
                .tests
                .iter()
                .find_map(|(s, r)| r.as_ref().filter(|r| !r.ok).map(|r| (s, r)))
            {
                if let Some(fix) = &r.fix {
                    push(
                        format!("fix {}: {}", step.label(), fit(fix, &tiny, text_w - 8)),
                        AMBER,
                        Role::Small,
                    );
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
                format!("config: {}", fit(&setup.config_path, &tiny, text_w - 8)),
                FG,
                Role::Tiny,
            );
            push(format!("mode: {}", setup.config_mode_text()), FG, Role::Small);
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
            Step::Network => {
                if setup.tailnet.is_running() {
                    "r: re-check · Enter: continue"
                } else {
                    "r: re-check · n: LAN only"
                }
            }
            Step::Gateway => "pick, or type an address",
            Step::User => "type the ssh user",
            Step::Credential => "Enter: re-check / continue",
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
