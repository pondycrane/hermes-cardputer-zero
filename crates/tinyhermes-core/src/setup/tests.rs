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
        peers: 3,
    }));
    assert!(s.tailnet.describe().contains("lmao-dark"));
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Gateway);
}

#[test]
fn a_stopped_tailnet_shows_the_command_and_still_advances() {
    let mut s = wizard();
    s.step = Step::Network;
    s.apply(Event::Tailnet(Tailnet::Stopped {
        state: "NeedsLogin".to_string(),
        command: "tailscale up".to_string(),
    }));
    assert_eq!(s.tailnet.command().as_deref(), Some("tailscale up"));
    assert!(s.tailnet.describe().contains("NeedsLogin"));
    assert_eq!(s.key("KEY_ENTER", None), Action::None);
    assert_eq!(s.step, Step::Gateway);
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
fn gateway_rejects_spaces_duplicates_and_too_many_hosts() {
    let mut s = wizard();
    s.step = Step::Gateway;
    type_str(&mut s, "bad host");
    s.key("KEY_ENTER", None);
    assert!(s.hosts.is_empty());
    assert!(s.error.as_deref().unwrap().contains("spaces"));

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
    s.apply(Event::Credential {
        ok: false,
        detail: "Permission denied (publickey,password)".to_string(),
    });
    assert_eq!(s.credential_ok, Some(false));
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeCredential);
    assert_eq!(s.step, Step::Credential);
    s.apply(Event::Credential {
        ok: true,
        detail: "key authorized".to_string(),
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
        Action::RunTest(c) => {
            assert_eq!(c.hosts, vec!["gw".to_string()]);
            assert_eq!(c.user, "pondycrane");
            assert_eq!(c.hermes, "hermes");
        }
        other => panic!("expected RunTest, got {other:?}"),
    }
    assert_eq!(s.step, Step::Test);
    assert!(s.test_running);
}

fn pass(s: &mut Setup) {
    for step in [TestStep::Ssh, TestStep::Hermes, TestStep::Attach, TestStep::Ws] {
        s.apply(Event::Test {
            step,
            result: TestResult {
                ok: true,
                detail: "ok".to_string(),
            },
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
        step: TestStep::Ssh,
        result: TestResult {
            ok: false,
            detail: "Permission denied".to_string(),
        },
    });
    s.apply(Event::Test {
        step: TestStep::Hermes,
        result: TestResult {
            ok: true,
            detail: "ok".to_string(),
        },
    });
    s.apply(Event::Test {
        step: TestStep::Attach,
        result: TestResult {
            ok: true,
            detail: "ok".to_string(),
        },
    });
    s.apply(Event::Test {
        step: TestStep::Ws,
        result: TestResult {
            ok: true,
            detail: "ok".to_string(),
        },
    });
    assert_eq!(s.first_failure(), Some(TestStep::Ssh));
    // The credential was probed before the test, so the retry re-probes
    // the key rather than repeating the keyless rung.
    s.credential_ok = Some(false);
    s.tried_keyless = true;
    assert_eq!(s.key("KEY_ENTER", None), Action::ProbeCredential);
    assert_eq!(s.step, Step::Credential);
}

#[test]
fn a_failed_attach_or_ws_step_routes_back_to_hermes() {
    for step in [TestStep::Attach, TestStep::Ws] {
        let mut s = wizard();
        s.step = Step::Test;
        pass(&mut s);
        s.apply(Event::Test {
            step,
            result: TestResult {
                ok: false,
                detail: "gateway said no".to_string(),
            },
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
