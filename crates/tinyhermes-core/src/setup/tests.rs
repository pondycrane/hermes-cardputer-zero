//! The wizard model's unit tests: every screen's transition, the gateway
//! list's rules, the credential ladder and the test's failure routing. No
//! filesystem, no process, no panel — this is the pure half issue #19 asks
//! for.

use super::*;

fn cfg() -> SetupConfig {
    SetupConfig {
        hosts: Vec::new(),
        user: String::new(),
        ssh_key: "~/.ssh/tinyhermes_ed25519".to_string(),
        hermes: "hermes".to_string(),
    }
}

fn wizard() -> Setup {
    Setup::new(
        cfg(),
        "~/.ssh/tinyhermes_ed25519".to_string(),
        "ssh-ed25519 AAAAC3Nza test".to_string(),
        false,
    )
}

fn type_str(s: &mut Setup, text: &str) {
    for c in text.chars() {
        s.key("", Some(c));
    }
}

fn peer(host: &str, os: &str, online: bool, dns: &str) -> Peer {
    Peer {
        host_name: host.to_string(),
        os: os.to_string(),
        online,
        dns_name: dns.to_string(),
    }
}

#[test]
fn first_run_starts_at_welcome_with_no_hosts() {
    let s = wizard();
    assert_eq!(s.step, Step::Welcome);
    assert!(s.hosts.is_empty());
    assert_eq!(s.user, "");
    assert_eq!(s.hermes, "hermes");
    assert_eq!(s.config().hosts, Vec::<String>::new());
}

#[test]
fn welcome_enters_network_and_asks_for_the_tailnet() {
    let mut s = wizard();
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeTailnet);
    assert_eq!(s.step, Step::Network);
    s.apply(Event::Tailnet(Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: vec![peer("gateway", "linux", true, "gateway.lmao-dark.ts.net")],
    }));
    assert!(s.tailnet.describe().contains("lmao-dark"));
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Gateway);
}

#[test]
fn a_login_needed_tailnet_shows_the_auth_url_and_sudo_command() {
    let mut s = wizard();
    s.step = Step::Network;
    s.apply(Event::Tailnet(Tailnet::NeedsLogin {
        auth_url: "https://login.tailscale.com/a/abc123".to_string(),
    }));
    assert_eq!(s.tailnet.command(), Some("sudo tailscale up"));
    assert_eq!(
        s.tailnet.auth_url(),
        Some("https://login.tailscale.com/a/abc123")
    );
    assert!(s.tailnet.describe().contains("login needed"));
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Gateway);
}

#[test]
fn a_stopped_or_absent_tailnet_says_same_network_only_and_advances() {
    for tailnet in [
        Tailnet::Stopped {
            state: "NeedsLogin".to_string(),
        },
        Tailnet::Unavailable {
            detail: "tailscale: command not found".to_string(),
        },
    ] {
        let mut s = wizard();
        s.step = Step::Network;
        s.apply(Event::Tailnet(tailnet));
        assert!(s.tailnet.describe().contains("same network only"));
        assert_eq!(s.tailnet.command(), None);
        assert_eq!(s.key("KEY_ENTER", None), Action::None);
        assert_eq!(s.step, Step::Gateway);
    }
}

#[test]
fn the_lan_only_choice_is_reachable_without_a_tailnet() {
    // Issue #29 §1/§5(b): `n` is the explicit LAN-only choice on the
    // Network screen, and it advances exactly like Enter when the tailnet
    // is absent or stopped.
    for tailnet in [
        Tailnet::Unavailable {
            detail: "tailscale: command not found".to_string(),
        },
        Tailnet::Stopped {
            state: "Stopped".to_string(),
        },
    ] {
        let mut s = wizard();
        s.step = Step::Network;
        s.apply(Event::Tailnet(tailnet));
        assert_eq!(s.key("", Some('n')), Action::None);
        assert_eq!(s.step, Step::Gateway);
    }
}

#[test]
fn the_lan_only_key_does_not_skip_a_running_tailnet() {
    let mut s = wizard();
    s.step = Step::Network;
    s.apply(Event::Tailnet(Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: Vec::new(),
    }));
    assert_eq!(s.key("", Some('n')), Action::None);
    assert_eq!(s.step, Step::Network);
}

#[test]
fn the_network_screens_r_key_re_runs_the_tailnet_probe() {
    let mut s = wizard();
    s.step = Step::Network;
    s.apply(Event::Tailnet(Tailnet::NeedsLogin {
        auth_url: "https://login.tailscale.com/a/abc".to_string(),
    }));
    assert_eq!(s.key("", Some('r')), Action::ProbeTailnet);
    assert_eq!(s.tailnet, Tailnet::Unknown);
    assert_eq!(s.step, Step::Network);
}

#[test]
fn gateway_requires_at_least_one_host() {
    let mut s = wizard();
    s.step = Step::Gateway;
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Gateway);
    assert!(s.error.as_deref().unwrap().contains("at least one"));
}

#[test]
fn gateway_adds_a_typed_host_and_advances_on_an_empty_input() {
    let mut s = wizard();
    s.step = Step::Gateway;
    type_str(&mut s, "gateway.tailnet.ts.net");
    assert_eq!(s.host_input, "gateway.tailnet.ts.net");
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.hosts, vec!["gateway.tailnet.ts.net".to_string()]);
    assert_eq!(s.host_input, "");
    assert_eq!(s.step, Step::Gateway, "adding a host stays on the screen");
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::User);
}

#[test]
fn gateway_rejects_spaces_schemes_slashes_duplicates_and_too_many_hosts() {
    let mut s = wizard();
    s.step = Step::Gateway;
    type_str(&mut s, "bad host");
    s.key("KEY_ENTER", None);
    assert!(s.hosts.is_empty());
    assert!(s.error.as_deref().unwrap().contains("spaces"));

    s.host_input = "ssh://gw.example".to_string();
    s.key("KEY_ENTER", None);
    assert!(s.hosts.is_empty());
    assert!(s.error.as_deref().unwrap().contains("scheme"));

    s.host_input = "gw.example/path".to_string();
    s.key("KEY_ENTER", None);
    assert!(s.hosts.is_empty());
    assert!(s.error.as_deref().unwrap().contains('/'));

    s.host_input = "gw.example".to_string();
    s.key("KEY_ENTER", None);
    s.host_input = "gw.example".to_string();
    s.key("KEY_ENTER", None);
    assert_eq!(s.hosts.len(), 1);
    assert!(s.error.as_deref().unwrap().contains("already"));

    s.host_input.clear();
    for i in 0..MAX_HOSTS {
        s.host_input = format!("gw{i}.example");
        s.key("KEY_ENTER", None);
    }
    assert_eq!(s.hosts.len(), MAX_HOSTS);
    s.host_input = "extra.example".to_string();
    s.key("KEY_ENTER", None);
    assert_eq!(s.hosts.len(), MAX_HOSTS);
    assert!(s.error.as_deref().unwrap().contains("at most"));
}

#[test]
fn the_loaded_host_list_is_truncated_to_the_picker_budget() {
    let mut cfg = cfg();
    cfg.hosts = (0..8).map(|i| format!("gw{i}.example")).collect();
    let mut s = Setup::new(cfg, "~/.ssh/id_ed25519".to_string(), String::new(), false);
    s.step = Step::Gateway;
    assert_eq!(s.hosts.len(), MAX_HOSTS);
    assert_eq!(s.status(), "4 host(s) · 0 left");
}

#[test]
fn the_gateway_picker_stores_a_peers_magic_dns_name() {
    let mut s = wizard();
    s.step = Step::Gateway;
    s.apply(Event::Tailnet(Tailnet::Running {
        name: "lmao-dark".to_string(),
        peers: vec![
            peer("online", "linux", true, "online.lmao-dark.ts.net"),
            peer("offline", "macOS", false, "offline.lmao-dark.ts.net"),
        ],
    }));
    assert_eq!(s.selected_peer(), None);
    s.key("KEY_DOWN", None);
    assert_eq!(s.selected_peer().unwrap().host_name, "online");
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.hosts, vec!["online.lmao-dark.ts.net".to_string()]);
    assert_eq!(s.peer_sel, None);
    assert_eq!(s.host_sel, Some(0));
    // With no input and no peer selected, Esc removes the confirmed host.
    s.key("KEY_ESC", None);
    assert!(s.hosts.is_empty());
    assert_eq!(s.step, Step::Gateway);
}

#[test]
fn gateway_esc_clears_the_input_then_removes_the_selected_host() {
    let mut s = wizard();
    s.hosts = vec!["a.example".to_string(), "b.example".to_string()];
    s.step = Step::Gateway;
    s.host_input = "typing".to_string();
    s.key("KEY_ESC", None);
    assert_eq!(s.host_input, "");
    assert_eq!(s.hosts.len(), 2);
    s.key("KEY_UP", None);
    assert_eq!(s.host_sel, Some(1));
    s.key("KEY_ESC", None);
    assert_eq!(s.hosts, vec!["a.example".to_string()]);
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Network);
}

#[test]
fn ssh_user_is_required() {
    let mut s = wizard();
    s.hosts = vec!["gw".to_string()];
    s.step = Step::User;
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert!(s.error.as_deref().unwrap().contains("required"));
    type_str(&mut s, "pondycrane");
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeKeyless);
    assert_eq!(s.step, Step::Credential);
}

#[test]
fn a_missing_key_is_requested_before_the_credential_probe() {
    let mut s = Setup::new(cfg(), "~/.ssh/tinyhermes_ed25519".to_string(), String::new(), false);
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    s.step = Step::User;
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeKeyless);
    assert_eq!(s.step, Step::Credential);
    // The keyless rung fails first; the retry generates a key.
    s.apply(Event::Credential {
        ok: false,
        detail: "Permission denied (publickey,password)".to_string(),
        keyless: false,
    });
    assert_eq!(s.key("KEY_ENTER", None), Action::EnsureKey);
    assert_eq!(
        s.apply(Event::KeyReady {
            path: "~/.ssh/tinyhermes_ed25519".to_string(),
            pubkey: "ssh-ed25519 AAAA".to_string(),
        }),
        Action::ProbeCredential
    );
    assert_eq!(s.key_path, "~/.ssh/tinyhermes_ed25519");
}

#[test]
fn the_ladder_tries_keyless_before_the_key() {
    let mut s = wizard();
    s.step = Step::Credential;
    assert_eq!(s.on_enter(), Action::ProbeKeyless);
    s.apply(Event::Credential {
        ok: false,
        detail: "Permission denied (publickey,password)".to_string(),
        keyless: false,
    });
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeCredential);
}

#[test]
fn a_key_generation_failure_is_shown() {
    let mut s = wizard();
    s.step = Step::Credential;
    assert_eq!(
        s.apply(Event::KeyFailed("ssh-keygen: no such file".to_string())),
        Action::None
    );
    assert!(s.error.as_deref().unwrap().contains("ssh-keygen"));
}

#[test]
fn a_failed_credential_stays_until_it_passes() {
    let mut s = wizard();
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    s.step = Step::Credential;
    // Enter first runs the keyless rung, as the ladder does on entry.
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeKeyless);
    s.apply(Event::Credential {
        ok: false,
        detail: "Permission denied (publickey,password)".to_string(),
        keyless: false,
    });
    assert_eq!(s.credential_ok, Some(false));
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeCredential);
    assert_eq!(s.step, Step::Credential);
    s.apply(Event::Credential {
        ok: true,
        detail: "key authorized".to_string(),
        keyless: false,
    });
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Hermes);
}

#[test]
fn keyless_tailscale_ssh_is_recognised() {
    let mut s = wizard();
    s.step = Step::Credential;
    s.apply(Event::Credential {
        ok: true,
        detail: "tailscale ssh (keyless)".to_string(),
        keyless: true,
    });
    assert_eq!(s.credential, Credential::Keyless);
    assert_eq!(s.credential_ok, Some(true));
    assert_eq!(s.config().ssh_key, "/dev/null");
}

#[test]
fn hermes_command_enters_the_test_and_starts_it() {
    let mut s = wizard();
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    s.step = Step::Hermes;
    s.hermes.clear();
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert!(s.error.as_deref().unwrap().contains("required"));
    s.hermes = "hermes".to_string();
    let action = s.key("KEY_ENTER", None);
    match action {
        Action::RunTest(c, gen) => {
            assert_eq!(c.hosts, vec!["gw".to_string()]);
            assert_eq!(c.user, "pondycrane");
            assert_eq!(c.hermes, "hermes");
            assert_eq!(gen, 1, "the first run's token is 1");
        }
        other => panic!("expected RunTest, got {other:?}"),
    }
    assert_eq!(s.step, Step::Test);
    assert!(s.test_running);
}

fn pass(s: &mut Setup) {
    for step in [TestStep::Ssh, TestStep::Hermes, TestStep::Attach, TestStep::Ws] {
        s.apply(Event::Test {
            gen: s.run_gen,
            step,
            result: TestResult::new(true, "ok".to_string()),
        });
    }
}

#[test]
fn all_four_test_steps_must_pass_before_done() {
    let mut s = wizard();
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    s.hermes = "hermes".to_string();
    s.step = Step::Hermes;
    s.key("KEY_ENTER", None);
    assert_eq!(s.key("KEY_ENTER", None), Action::None, "test still running");
    assert_eq!(s.step, Step::Test);
    pass(&mut s);
    assert!(!s.test_running);
    assert!(s.all_ok());
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Done);
    match s.key("KEY_ENTER", None) {
        Action::Save(c) => {
            assert_eq!(c.hosts, vec!["gw".to_string()]);
            assert_eq!(c.user, "pondycrane");
            assert_eq!(c.ssh_key, "~/.ssh/tinyhermes_ed25519");
            assert_eq!(c.hermes, "hermes");
        }
        other => panic!("expected Save, got {other:?}"),
    }
}

#[test]
fn a_failed_ssh_step_routes_back_to_the_credential() {
    let mut s = wizard();
    s.step = Step::Test;
    s.apply(Event::Test {
        gen: 0,
        step: TestStep::Ssh,
        result: TestResult::failed(
            "Permission denied".to_string(),
            "check the SSH user and the key".to_string(),
        ),
    });
    s.apply(Event::Test {
        gen: 0,
        step: TestStep::Hermes,
        result: TestResult::new(true, "ok".to_string()),
    });
    s.apply(Event::Test {
        gen: 0,
        step: TestStep::Attach,
        result: TestResult::new(true, "ok".to_string()),
    });
    s.apply(Event::Test {
        gen: 0,
        step: TestStep::Ws,
        result: TestResult::new(true, "ok".to_string()),
    });
    assert_eq!(s.first_failure(), Some(TestStep::Ssh));
    // The test's ssh failure forgets the earlier probe so the ladder
    // re-runs from the keyless rung rather than trusting a stale success.
    s.credential_ok = Some(true);
    s.tried_keyless = true;
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeKeyless);
    assert_eq!(s.step, Step::Credential);
    assert_eq!(s.credential_ok, None);
    assert_eq!(s.credential, Credential::Unknown);
}

#[test]
fn a_failed_attach_or_ws_step_routes_back_to_hermes() {
    for step in [TestStep::Attach, TestStep::Ws] {
        let mut s = wizard();
        s.step = Step::Test;
        pass(&mut s);
        s.apply(Event::Test {
            gen: s.run_gen,
            step,
            result: TestResult::failed(
                "gateway said no".to_string(),
                "check `hermes gateway attach`".to_string(),
            ),
        });
        assert_eq!(s.first_failure(), Some(step));
        assert_eq!(s.key("KEY_ENTER", None), Action::None);
        assert_eq!(s.step, Step::Hermes);
    }
}

#[test]
fn esc_backs_out_of_each_screen() {
    let mut s = wizard();
    s.step = Step::Done;
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Test);
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Hermes);
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Credential);
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::User);
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Gateway);
}

#[test]
fn first_run_esc_at_welcome_is_not_an_exit() {
    let mut s = wizard();
    assert_eq!(s.key("KEY_ESC", None), Action::None);
    assert_eq!(s.step, Step::Welcome);
    assert!(s.note.as_deref().unwrap().contains("Ctrl+C"));
}

#[test]
fn reconfigure_esc_at_welcome_returns_to_the_chat() {
    let mut s = Setup::new(
        SetupConfig {
            hosts: vec!["gw".to_string()],
            user: "pondycrane".to_string(),
            ssh_key: "~/.ssh/id_ed25519".to_string(),
            hermes: "/home/pondycrane/.local/bin/hermes".to_string(),
        },
        "~/.ssh/id_ed25519".to_string(),
        "ssh-ed25519 AAAA".to_string(),
        true,
    );
    assert_eq!(s.step, Step::Welcome);
    assert_eq!(s.key("KEY_ESC", None), Action::EnterChat);
}

#[test]
fn reconfigure_prefills_the_existing_values() {
    let s = Setup::new(
        SetupConfig {
            hosts: vec!["gw".to_string(), "gw.lan".to_string()],
            user: "pondycrane".to_string(),
            ssh_key: "~/.ssh/id_ed25519".to_string(),
            hermes: "/home/pondycrane/.local/bin/hermes".to_string(),
        },
        "~/.ssh/id_ed25519".to_string(),
        "ssh-ed25519 AAAA".to_string(),
        true,
    );
    assert_eq!(s.hosts.len(), 2);
    assert_eq!(s.user, "pondycrane");
    assert_eq!(s.hermes, "/home/pondycrane/.local/bin/hermes");
}

#[test]
fn a_save_failure_is_shown_and_stays_on_done() {
    let mut s = wizard();
    s.step = Step::Done;
    s.apply(Event::SaveFailed("disk full".to_string()));
    assert_eq!(s.step, Step::Done);
    assert_eq!(s.note.as_deref(), Some("disk full"));
}

#[test]
fn the_input_strip_tracks_the_active_field() {
    let mut s = wizard();
    s.step = Step::User;
    type_str(&mut s, "pondy");
    assert_eq!(s.field(), "pondy");
    assert_eq!(s.field_label(), "ssh user");
    s.step = Step::Gateway;
    type_str(&mut s, "gw");
    assert_eq!(s.field(), "gw");
    assert_eq!(s.field_label(), "add host");
    s.step = Step::Hermes;
    assert_eq!(s.field(), "hermes");
}

#[test]
fn fields_are_bounded() {
    let mut s = wizard();
    s.step = Step::User;
    for _ in 0..200 {
        s.key("", Some('x'));
    }
    assert_eq!(s.user.chars().count(), MAX_USER_CHARS);
}

#[test]
fn the_credential_view_shows_the_exact_authorized_keys_command() {
    let mut s = wizard();
    s.pubkey = "ssh-ed25519 AAAAC3Nza test".to_string();
    let cmd = s.authorized_keys_command();
    assert_eq!(
        cmd,
        "mkdir -p ~/.ssh && echo 'ssh-ed25519 AAAAC3Nza test' >> ~/.ssh/authorized_keys"
    );
    // The chunks are only a display wrap: joined they are the exact line.
    assert_eq!(s.credential_command_lines().concat(), cmd);
    assert_eq!(
        s.credential_scroll_max(),
        s.credential_command_lines()
            .len()
            .saturating_sub(CREDENTIAL_ROWS)
    );
}

#[test]
fn the_credential_view_scrolls_with_up_and_down() {
    let mut s = wizard();
    s.step = Step::Credential;
    s.pubkey = format!("ssh-ed25519 {} tinyhermes", "A".repeat(200));
    assert!(s.credential_scroll_max() > 0);
    s.key("KEY_DOWN", None);
    assert_eq!(s.credential_scroll, 1);
    for _ in 0..10 {
        s.key("KEY_DOWN", None);
    }
    assert_eq!(s.credential_scroll, s.credential_scroll_max());
    s.key("KEY_UP", None);
    assert_eq!(s.credential_scroll, s.credential_scroll_max() - 1);
}

#[test]
fn done_reports_the_config_path_and_mode() {
    let mut s = wizard();
    s.config_path = "/home/x/.config/tinyhermes/config.toml".to_string();
    assert_eq!(s.config_mode_text(), "0600 (new file)");
    s.config_mode = Some(0o600);
    assert_eq!(s.config_mode_text(), "0600");
    s.config_mode = Some(0o664);
    assert_eq!(s.config_mode_text(), "0664 → 0600 on save");
}

#[test]
fn a_resolved_hermes_fallback_is_written_to_the_config() {
    let mut s = wizard();
    s.step = Step::Test;
    let mut r = TestResult::new(true, "hermes at /home/u/.local/bin/hermes".to_string());
    r.resolved = Some("/home/u/.local/bin/hermes".to_string());
    s.apply(Event::Test {
        gen: 0,
        step: TestStep::Hermes,
        result: r,
    });
    assert_eq!(s.hermes, "/home/u/.local/bin/hermes");
}

#[test]
fn a_keyless_config_does_not_keygen_dev_null() {
    // A keyless config keeps `/dev/null` as its marker while Tailscale SSH
    // works; re-entering the Credential screen must not start a keygen for
    // it (the `/dev/null` dead end the review found).
    let mut s = Setup::new(
        cfg(),
        "/dev/null".to_string(),
        String::new(),
        false,
    );
    s.fallback_key = "~/.ssh/id_ed25519".to_string();
    s.step = Step::Credential;
    s.credential = Credential::Keyless;
    s.credential_ok = Some(true);
    s.tried_keyless = true;
    assert_eq!(s.on_enter(), Action::None);
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Hermes);
    assert_eq!(s.config().ssh_key, "/dev/null");
    // The keygen fallback is the device's key, never `/dev/null`.
    assert_eq!(s.ensure_key_path(), "~/.ssh/id_ed25519");
}

#[test]
fn a_failed_keyless_probe_falls_back_to_the_key() {
    let mut s = Setup::new(
        cfg(),
        "/dev/null".to_string(),
        String::new(),
        false,
    );
    s.fallback_key = "~/.ssh/id_ed25519".to_string();
    s.step = Step::Credential;
    assert_eq!(s.on_enter(), Action::ProbeKeyless);
    s.apply(Event::Credential {
        ok: false,
        detail: "Permission denied (publickey,password)".to_string(),
        keyless: false,
    });
    assert_eq!(s.key("KEY_ENTER", None), Action::EnsureKey);
    assert_eq!(s.ensure_key_path(), "~/.ssh/id_ed25519");
    assert_eq!(
        s.apply(Event::KeyReady {
            path: "~/.ssh/id_ed25519".to_string(),
            pubkey: "ssh-ed25519 AAAA".to_string(),
        }),
        Action::ProbeCredential
    );
    // The saved config uses the key the fallback generated, not `/dev/null`.
    assert_eq!(s.key_path, "~/.ssh/id_ed25519");
    assert_eq!(s.config().ssh_key, "~/.ssh/id_ed25519");
}

#[test]
fn a_restarted_test_ignores_the_old_runs_reports() {
    let mut s = wizard();
    s.hosts = vec!["gw".to_string()];
    s.user = "pondycrane".to_string();
    s.hermes = "hermes".to_string();
    s.step = Step::Hermes;
    assert!(matches!(s.key("KEY_ENTER", None), Action::RunTest(_, 1)));
    // Esc leaves the Test screen while the first run keeps reporting; the
    // escape bumps the generation so the old run's reports are stale even
    // before the test is restarted.
    s.key("KEY_ESC", None);
    assert_eq!(s.step, Step::Hermes);
    assert_eq!(s.run_gen, 2);
    // Enter restarts the test: a new token and empty slots.
    assert!(matches!(s.key("KEY_ENTER", None), Action::RunTest(_, 3)));
    assert_eq!(s.run_gen, 3);
    assert!(s.test_running);
    assert!(s.tests.iter().all(|(_, r)| r.is_none()));
    // The first run's late reports are stale: they must not fill the new
    // slots or end the run early.
    for step in [TestStep::Ssh, TestStep::Hermes, TestStep::Attach, TestStep::Ws] {
        s.apply(Event::Test {
            gen: 1,
            step,
            result: TestResult::new(true, "ok".to_string()),
        });
    }
    assert!(s.tests.iter().all(|(_, r)| r.is_none()));
    assert!(s.test_running);
    // The second run's reports do count.
    pass(&mut s);
    assert!(!s.test_running);
    assert!(s.all_ok());
}
