//! The wizard renderer's host-side checks: each screen's row shape, the
//! ten-row cap, and a smoke draw that keeps the bars inside the panel.

use super::*;
use tinyhermes_core::setup::{Setup, SetupConfig, Step, Tailnet, TestResult};
use tinyhermes_panel::theme;

fn wizard() -> Setup {
    Setup::new(
        SetupConfig {
            hosts: Vec::new(),
            user: String::new(),
            ssh_key: "~/.ssh/id_ed25519".to_string(),
            hermes: "hermes".to_string(),
        },
        "~/.ssh/id_ed25519".to_string(),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIExampleExampleExampleExampleExampleExample tinyhermes"
            .to_string(),
        false,
    )
}

fn texts(s: &Setup) -> Vec<String> {
    let fonts = FontStore::load();
    setup_lines(s, &fonts, theme::TEXT_W)
        .into_iter()
        .map(|l| l.text)
        .collect()
}

#[test]
fn welcome_names_the_wizard_and_the_tailnet() {
    let mut s = wizard();
    s.tailnet = Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: 2,
    };
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("needs a gateway")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("config.toml")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("lmao-dark")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Ctrl+C")), "{t:?}");
    assert!(t.len() <= MAX_LINES);
}

#[test]
fn network_shows_the_join_command_without_running_it() {
    let mut s = wizard();
    s.step = Step::Network;
    s.tailnet = Tailnet::Stopped {
        state: "NeedsLogin".to_string(),
        command: "tailscale up".to_string(),
    };
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("run: tailscale up")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("never joins")), "{t:?}");
}

#[test]
fn gateway_lists_hosts_and_marks_the_selection() {
    let mut s = wizard();
    s.step = Step::Gateway;
    s.hosts = vec!["gw.tailnet.ts.net".to_string(), "192.168.50.153".to_string()];
    s.host_sel = Some(1);
    let t = texts(&s);
    assert!(t.iter().any(|l| l == "• gw.tailnet.ts.net"), "{t:?}");
    assert!(t.iter().any(|l| l == "› 192.168.50.153"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("empty Enter continues")), "{t:?}");
}

#[test]
fn credential_shows_the_key_and_the_check() {
    let mut s = wizard();
    s.step = Step::Credential;
    s.credential_ok = Some(false);
    s.credential_detail = "Permission denied (publickey,password)".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("pubkey:")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("check: failed")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Authorize the key")), "{t:?}");
    s.credential_ok = Some(true);
    s.credential_detail = "key authorized".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("check: ok")), "{t:?}");
    assert!(t.iter().any(|l| l == "Enter: continue."), "{t:?}");
}

#[test]
fn the_public_key_wraps_so_the_whole_key_is_visible() {
    let mut s = wizard();
    s.step = Step::Credential;
    let full = s.pubkey.clone();
    let t = texts(&s);
    // The chunks are consecutive rows; joining them must preserve the key.
    let joined = t.join("");
    assert!(joined.contains(&full), "key was truncated: {t:?}");
    assert!(t.len() >= 5, "the credential screen kept its rows: {t:?}");
}

#[test]
fn test_rows_show_each_step_and_the_failure_reason() {
    let mut s = wizard();
    s.step = Step::Test;
    s.tests[0].1 = Some(TestResult {
        ok: true,
        detail: "ok".to_string(),
    });
    s.tests[1].1 = Some(TestResult {
        ok: false,
        detail: "hermes not found".to_string(),
    });
    let t = texts(&s);
    assert!(t.iter().any(|l| l == "● ssh ok"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("✗ hermes — hermes not found")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: go back")), "{t:?}");
}

#[test]
fn done_summarises_the_config() {
    let mut s = wizard();
    s.step = Step::Done;
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("hosts: gw")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("user: pondycrane")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: save")), "{t:?}");
}

#[test]
fn draw_setup_paints_the_bars_and_stays_in_bounds() {
    let fonts = FontStore::load();
    let mut s = wizard();
    s.step = Step::Gateway;
    s.hosts = vec!["gw".to_string()];
    let ls = setup_lines(&s, &fonts, theme::TEXT_W);
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, BG);
    draw_setup(&mut canvas, &s, &fonts, &ls, true);
    assert_eq!(canvas.get(0, 0), PANEL);
    assert_eq!(canvas.get(0, PANEL_H - 1), PANEL);
    assert_eq!(canvas.get(0, TOP_H), RULE);
    assert_eq!(canvas.get(0, PANEL_H - INPUT_H - 1), RULE);
}
