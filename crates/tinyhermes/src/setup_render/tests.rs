//! The wizard renderer's host-side checks: each screen's row shape, the
//! ten-row cap, and a smoke draw that keeps the bars inside the panel.

use super::*;
use tinyhermes_core::setup::{Peer, Setup, SetupConfig, Step, Tailnet, TestResult};
use tinyhermes_panel::theme;

fn peer(host: &str, os: &str, online: bool, dns: &str) -> Peer {
    Peer {
        host_name: host.to_string(),
        os: os.to_string(),
        online,
        dns_name: dns.to_string(),
    }
}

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
        peers: vec![peer("gw", "linux", true, "gw.lmao-dark.ts.net")],
    };
    let t = texts(&s);
    assert!(
        t.iter().any(|l| l.contains("computer running Hermes")),
        "{t:?}"
    );
    assert!(
        t.iter().any(|l| l.contains("reachable over your network")),
        "{t:?}"
    );
    assert!(t.iter().any(|l| l.contains("asks for a gateway host")), "{t:?}");
    assert!(t.iter().any(|l| l == "Tailnet: lmao-dark · 1 peers"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("lmao-dark")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Ctrl+C")), "{t:?}");
    assert!(t.len() <= MAX_LINES);
}

#[test]
fn network_shows_the_login_url_and_sudo_command_without_running_it() {
    let mut s = wizard();
    s.step = Step::Network;
    s.tailnet = Tailnet::NeedsLogin {
        auth_url: "https://login.tailscale.com/a/abc123".to_string(),
    };
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("login: https://login.tailscale.com")), "{t:?}");
    assert!(t.iter().any(|l| l == "run: sudo tailscale up"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Settings → Tailscale")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("r: re-check")), "{t:?}");
}

#[test]
fn a_stopped_tailnet_still_offers_the_lan_path() {
    let mut s = wizard();
    s.step = Step::Network;
    s.tailnet = Tailnet::Stopped {
        state: "Stopped".to_string(),
    };
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("same network only")), "{t:?}");
    assert!(
        t.iter().any(|l| l == "n: no tailnet — use the LAN"),
        "the LAN-only choice is a visible row: {t:?}"
    );
    assert!(!t.iter().any(|l| l.contains("run:")), "{t:?}");
}

#[test]
fn gateway_lists_peers_online_first_and_marks_the_selection() {
    let mut s = wizard();
    s.step = Step::Gateway;
    s.tailnet = Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: vec![
            peer("online-box", "linux", true, "online-box.lmao-dark.ts.net"),
            peer("offline-box", "macOS", false, "offline-box.lmao-dark.ts.net"),
        ],
    };
    s.peer_sel = Some(1);
    s.hosts = vec!["gw.tailnet.ts.net".to_string(), "192.168.50.153".to_string()];
    s.host_sel = Some(1);
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("online-box · linux · online")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("› offline-box · macOS · offline")), "{t:?}");
    assert!(t.iter().any(|l| l == "• gw.tailnet.ts.net"), "{t:?}");
    assert!(t.iter().any(|l| l == "› 192.168.50.153"), "{t:?}");
    assert!(t.iter().any(|l| l == "type an address…"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: pick/continue")), "{t:?}");
    assert!(t.len() <= MAX_LINES);
}

#[test]
fn gateway_keeps_its_hint_with_four_hosts_and_more_than_three_peers() {
    // Header + 3 peers + `+N more` + 4 hosts + the typed-address row + the
    // hint is 11 rows; the hint must survive MAX_LINES (the `+N` row
    // yields instead).
    let mut s = wizard();
    s.step = Step::Gateway;
    s.hosts = vec![
        "gw-one.tailnet.ts.net".to_string(),
        "gw-two.tailnet.ts.net".to_string(),
        "gw-three.tailnet.ts.net".to_string(),
        "192.168.50.153".to_string(),
    ];
    s.tailnet = Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: (0..5)
            .map(|i| {
                peer(
                    &format!("peer-{i}"),
                    "linux",
                    true,
                    &format!("peer-{i}.lmao-dark.ts.net"),
                )
            })
            .collect(),
    };
    let t = texts(&s);
    assert!(t.len() <= MAX_LINES, "{t:?}");
    assert!(t.iter().any(|l| l == "type an address…"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: pick/continue")), "{t:?}");
    assert!(!t.iter().any(|l| l.contains("more peer")), "{t:?}");
    // With room (three hosts) the `+N more` row is kept beside the hint.
    s.hosts.truncate(3);
    let t = texts(&s);
    assert!(t.len() <= MAX_LINES, "{t:?}");
    assert!(t.iter().any(|l| l.contains("+2 more peer")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: pick/continue")), "{t:?}");
}

#[test]
fn credential_shows_the_exact_authorized_keys_command_and_the_check() {
    let mut s = wizard();
    s.step = Step::Credential;
    s.credential_ok = Some(false);
    s.credential_detail = "Permission denied (publickey,password)".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l == "run on the gateway:"), "{t:?}");
    let joined = t.join("");
    assert!(joined.contains("mkdir -p ~/.ssh && echo 'ssh-ed25519"), "{t:?}");
    assert!(joined.contains(">> ~/.ssh/authorized_keys"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("check: failed")), "{t:?}");
    assert!(t.iter().any(|l| l == "Enter: re-check."), "{t:?}");
    s.credential_ok = Some(true);
    s.credential_detail = "key authorized".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("check: ok")), "{t:?}");
    assert!(t.iter().any(|l| l == "Enter: continue."), "{t:?}");
}

#[test]
fn the_credential_command_wraps_so_the_whole_key_is_reachable() {
    let mut s = wizard();
    s.step = Step::Credential;
    s.pubkey = format!("ssh-ed25519 {} tinyhermes", "A".repeat(200));
    assert!(s.credential_scroll_max() > 0);
    let t = texts(&s);
    let joined = t.join("");
    assert!(joined.contains("ssh-ed25519"), "the command head is visible: {t:?}");
    assert!(t.iter().any(|l| l.contains("Up/Down scroll")), "{t:?}");
    // Scrolling to the end shows the command's tail.
    s.credential_scroll = s.credential_scroll_max();
    let t = texts(&s);
    assert!(
        t.join("").contains(">> ~/.ssh/authorized_keys"),
        "the command tail is reachable: {t:?}"
    );
}

#[test]
fn test_rows_show_each_step_and_the_likely_fix() {
    let mut s = wizard();
    s.step = Step::Test;
    s.tests[0].1 = Some(TestResult::new(true, "ok".to_string()));
    s.tests[1].1 = Some(TestResult::failed(
        "hermes not found".to_string(),
        "set the hermes path".to_string(),
    ));
    let t = texts(&s);
    assert!(t.iter().any(|l| l == "● ssh ok"), "{t:?}");
    assert!(t.iter().any(|l| l.contains("✗ hermes — hermes not found")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("fix hermes: set the hermes path")), "{t:?}");
    assert!(t.iter().any(|l| l.contains("Enter: go back")), "{t:?}");
}

#[test]
fn done_summarises_the_config_path_and_mode() {
    let mut s = wizard();
    s.step = Step::Done;
    s.config_path = "/home/x/.config/tinyhermes/config.toml".to_string();
    s.config_mode = Some(0o664);
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    let t = texts(&s);
    assert!(t.iter().any(|l| l.contains("config: /home/x/.config")), "{t:?}");
    assert!(t.iter().any(|l| l == "mode: 0664 → 0600 on save"), "{t:?}");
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

#[test]
fn welcome_says_the_lan_works_without_tailscale_only_when_it_is_down() {
    // Issue #29 §2: one conditional line, for Unavailable and Stopped only.
    for tailnet in [
        Tailnet::Unavailable {
            detail: "tailscale: command not found".to_string(),
        },
        Tailnet::Stopped {
            state: "Stopped".to_string(),
        },
    ] {
        let mut s = wizard();
        s.tailnet = tailnet;
        let t = texts(&s);
        assert!(
            t.iter().any(|l| l == "Works over your LAN with no Tailscale."),
            "{t:?}"
        );
    }
    for tailnet in [
        Tailnet::Running {
            name: "lmao-dark".to_string(),
            peers: Vec::new(),
        },
        Tailnet::NeedsLogin {
            auth_url: "https://login.example".to_string(),
        },
    ] {
        let mut s = wizard();
        s.tailnet = tailnet;
        let t = texts(&s);
        assert!(!t.iter().any(|l| l.contains("no Tailscale")), "{t:?}");
    }
}

#[test]
fn welcome_shows_the_adopted_gateway() {
    let mut s = wizard();
    s.carry_over = Some("192.168.50.153".to_string());
    let t = texts(&s);
    assert!(
        t.iter()
            .any(|l| l == "kept the gateway this device was using: 192.168.50.153"),
        "{t:?}"
    );
}

#[test]
fn gateway_without_peers_asks_for_the_address_and_names_no_peer() {
    // Issue #29 §1/§5(a): with no peers the header is the address
    // instruction, not a demand for a tailnet peer.
    let mut s = wizard();
    s.step = Step::Gateway;
    s.tailnet = Tailnet::Unavailable {
        detail: "tailscale: command not found".to_string(),
    };
    let t = texts(&s);
    assert_eq!(
        t.first().map(String::as_str),
        Some("Type the gateway's address."),
        "{t:?}"
    );
    assert!(!t.iter().any(|l| l.contains("peer")), "{t:?}");
}

#[test]
fn gateway_with_peers_still_offers_the_pick() {
    let mut s = wizard();
    s.step = Step::Gateway;
    s.tailnet = Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: vec![peer("gw", "linux", true, "gw.lmao-dark.ts.net")],
    };
    let t = texts(&s);
    assert_eq!(
        t.first().map(String::as_str),
        Some("Type the gateway's address, or pick a peer."),
        "{t:?}"
    );
}
