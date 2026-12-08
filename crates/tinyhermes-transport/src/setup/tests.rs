//! The transport setup half's unit tests: tailnet JSON, the atomic 0600
//! writer, its preservation of the other tables, and the quoting helpers.
//! The probes themselves need a gateway and are exercised on the device.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use super::*;
use crate::config::{apply_table, parse_gateway_table, GatewayConfig};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "tinyhermes-setup-{}-{}-{}",
        std::process::id(),
        line!(),
        tag
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn cfg() -> GatewayConfig {
    GatewayConfig {
        hosts: vec!["gw.tailnet.ts.net".to_string(), "192.168.1.2".to_string()],
        user: "pondycrane".to_string(),
        ssh_key: "~/.ssh/id_ed25519".to_string(),
        hermes: "hermes".to_string(),
        ..GatewayConfig::default()
    }
}

#[test]
fn running_tailnet_reports_its_current_tailnet_name_and_peers() {
    let json = r#"{
        "BackendState": "Running",
        "CurrentTailnet": {"Name": "lmao-dark", "MagicDNSSuffix": "tailab9655.ts.net"},
        "Self": {"DNSName": "self.tailab9655.ts.net."},
        "Peer": {
            "a": {"HostName": "offline-box", "OS": "macOS", "Online": false,
                  "DNSName": "offline-box.tailab9655.ts.net."},
            "b": {"HostName": "gateway", "OS": "linux", "Online": true,
                  "DNSName": "gateway.tailab9655.ts.net."}
        }
    }"#;
    assert_eq!(
        parse_tailnet(json),
        TailnetInfo::Running {
            name: "lmao-dark".to_string(),
            peers: vec![
                Peer {
                    host_name: "gateway".to_string(),
                    os: "linux".to_string(),
                    online: true,
                    dns_name: "gateway.tailab9655.ts.net".to_string(),
                },
                Peer {
                    host_name: "offline-box".to_string(),
                    os: "macOS".to_string(),
                    online: false,
                    dns_name: "offline-box.tailab9655.ts.net".to_string(),
                },
            ],
        }
    );
}

#[test]
fn a_logged_out_tailnet_shows_the_auth_url() {
    let json = r#"{"BackendState": "NeedsLogin", "AuthURL": "https://login.example"}"#;
    assert_eq!(
        parse_tailnet(json),
        TailnetInfo::NeedsLogin {
            auth_url: "https://login.example".to_string(),
        }
    );
}

#[test]
fn a_stopped_tailnet_is_not_a_login_prompt() {
    let json = r#"{"BackendState": "Stopped"}"#;
    assert_eq!(
        parse_tailnet(json),
        TailnetInfo::Stopped {
            state: "Stopped".to_string(),
        }
    );
}

#[test]
fn malformed_tailnet_json_is_unavailable_not_fatal() {
    match parse_tailnet("not json") {
        TailnetInfo::Unavailable { detail } => assert!(detail.contains("bad tailscale json")),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

#[test]
fn the_writer_is_0600_and_round_trips() {
    let dir = temp_dir("roundtrip");
    let path = dir.join("config.toml");
    write_config(&cfg(), &path).unwrap();
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "config must be 0600");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("[gateway]"));
    assert!(text.contains("hosts       = [\"gw.tailnet.ts.net\", \"192.168.1.2\"]"));
    assert!(text.contains("user        = \"pondycrane\""));
    assert!(text.contains("hermes      = \"hermes\""));
    assert!(text.contains("ssh_key     = \"~/.ssh/id_ed25519\""));
    assert!(!text.to_lowercase().contains("private key"));

    let mut loaded = GatewayConfig::default();
    apply_table(&mut loaded, &parse_gateway_table(&text).expect("table"));
    assert_eq!(loaded.hosts, cfg().hosts);
    assert_eq!(loaded.user, "pondycrane");
    assert_eq!(loaded.hermes, "hermes");
    assert_eq!(loaded.local_port, 48630);
    assert_eq!(loaded.remote_port, 48629);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_writer_preserves_the_other_tables() {
    let dir = temp_dir("preserve");
    let path = dir.join("config.toml");
    fs::write(
        &path,
        "[device]\nfb = \"/dev/fb0\"\n\n[gateway]\nhosts = [\"old\"]\nuser = \"old\"\n\n[remote]\nhost = \"192.168.50.132\"\n",
    )
    .unwrap();
    write_config(&cfg(), &path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("[device]"));
    assert!(text.contains("fb = \"/dev/fb0\""));
    assert!(text.contains("[remote]"));
    assert!(text.contains("host = \"192.168.50.132\""));
    assert!(!text.contains("\"old\""));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_writer_refuses_an_incomplete_config() {
    let dir = temp_dir("incomplete");
    let path = dir.join("config.toml");
    fs::write(&path, "[gateway]\nhosts = [\"kept\"]\n").unwrap();
    let mut c = cfg();
    c.hosts.clear();
    assert!(write_config(&c, &path).is_err());
    let mut c = cfg();
    c.user.clear();
    assert!(write_config(&c, &path).is_err());
    let mut c = cfg();
    c.hermes.clear();
    assert!(write_config(&c, &path).is_err());
    // A refused write must leave the working file untouched (temp + rename).
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "[gateway]\nhosts = [\"kept\"]\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn toml_quote_escapes_the_string_metacharacters() {
    assert_eq!(toml_quote("plain"), "\"plain\"");
    assert_eq!(toml_quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    assert_eq!(toml_quote("a\nb"), "\"a\\nb\"");
}

#[test]
fn shell_quote_handles_a_single_quote() {
    assert_eq!(shell_quote("command -v hermes"), "'command -v hermes'");
    assert_eq!(shell_quote("a'b"), "'a'\\''b'");
}

#[test]
fn the_config_path_honours_zero_config() {
    // The test process's environment is shared; only assert the default
    // shape when ZERO_CONFIG is absent.
    if std::env::var("ZERO_CONFIG").is_err() {
        let p = config_path();
        assert!(p.ends_with(".config/tinyhermes/config.toml"));
    }
}

#[test]
fn known_hosts_lives_beside_the_config_not_in_ssh() {
    let kh = crate::config::known_hosts_path();
    assert_eq!(kh, crate::config::config_dir().join("known_hosts"));
    assert!(!kh.to_string_lossy().contains("/.ssh/"), "{kh:?}");
}

#[test]
fn every_probe_ssh_command_carries_the_sandbox_base() {
    // Both probes (the credential check and the hermes path) go through
    // `ssh_command`, which must skip /etc/ssh and own its known-hosts file
    // so a sandboxed store launch can run them.
    let cmd = ssh_command();
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(
        args.windows(2).any(|w| w[0] == "-F" && w[1] == "/dev/null"),
        "no -F /dev/null: {args:?}"
    );
    let known = args
        .iter()
        .find(|a| a.starts_with("UserKnownHostsFile="))
        .unwrap_or_else(|| panic!("no UserKnownHostsFile: {args:?}"));
    assert!(known.ends_with("known_hosts"), "{known}");
    assert!(!known.contains("/.ssh/"), "{known}");
    assert!(
        args.iter().any(|a| a == "GlobalKnownHostsFile=/dev/null"),
        "no GlobalKnownHostsFile: {args:?}"
    );
}

#[test]
fn the_writer_replaces_a_commented_or_array_gateway_header() {
    for header in ["[gateway] # old", "[[gateway]]", "[ gateway ]"] {
        let dir = temp_dir("gateway-header");
        let path = dir.join("config.toml");
        fs::write(
            &path,
            format!("[device]\nfb = \"/dev/fb0\"\n\n{header}\nhosts = [\"old\"]\n\n[remote]\nhost = \"x\"\n"),
        )
        .unwrap();
        write_config(&cfg(), &path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("[gateway]").count(), 1, "{header}: {text}");
        assert!(!text.contains("[\"old\"]"), "{header}: {text}");
        assert!(text.contains("[device]") && text.contains("[remote]"));
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn the_writer_reports_a_tightened_mode() {
    let dir = temp_dir("tighten");
    let path = dir.join("config.toml");
    fs::write(&path, "[device]\nfb = \"/dev/fb0\"\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    let report = write_config(&cfg(), &path).unwrap();
    assert_eq!(report.tightened_from, Some(0o664));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // A second write over the now-0600 file reports no tightening.
    let report = write_config(&cfg(), &path).unwrap();
    assert_eq!(report.tightened_from, None);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_test_tunnel_uses_a_private_control_path_and_port() {
    let c = cfg();
    let t = test_tunnel_config(&c, 7);
    assert_ne!(t.ssh_ctl, c.ssh_ctl);
    assert!(t.ssh_ctl.ends_with(".setup-7"));
    assert_ne!(t.local_port, c.local_port);
    assert_ne!(t.local_port, 0);
    // Everything else is the chat config, so the same host/key is tested.
    assert_eq!(t.hosts, c.hosts);
    assert_eq!(t.user, c.user);
    assert_eq!(t.ssh_key, c.ssh_key);
    assert_eq!(t.remote_port, c.remote_port);
}

#[test]
fn each_test_run_gets_its_own_control_path() {
    let c = cfg();
    let a = test_tunnel_config(&c, 1);
    let b = test_tunnel_config(&c, 2);
    assert_ne!(a.ssh_ctl, b.ssh_ctl);
    assert!(a.ssh_ctl.ends_with(".setup-1"));
    assert!(b.ssh_ctl.ends_with(".setup-2"));
}

#[test]
fn a_cancelled_run_reports_nothing() {
    let (tx, rx) = channel();
    let cancel = AtomicBool::new(true);
    run_test_cancellable(&cfg(), tx, 3, &cancel);
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_wedged_probe_is_killed_at_the_deadline() {
    let mut cmd = Command::new("sleep");
    cmd.arg("5");
    let started = Instant::now();
    let err = run_bounded(&mut cmd, Duration::from_millis(150)).unwrap_err();
    assert_eq!(err, "probe timed out");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_failed_probe_is_retried_once() {
    let dir = temp_dir("retry");
    let counter = dir.join("count");
    let mut cmd = Command::new("sh");
    cmd.arg("-c")
        .arg(format!("echo x >> {}; exit 1", counter.display()));
    let out = run_probe(&mut cmd, Duration::from_secs(2)).unwrap();
    assert_eq!(out.code, 1);
    assert_eq!(
        fs::read_to_string(&counter).unwrap().lines().count(),
        PROBE_ATTEMPTS
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_writer_leaves_an_existing_explicit_config_parent_alone() {
    // `$ZERO_CONFIG=/tmp/x.toml` must not chmod `/tmp` (the review's
    // finding): an existing parent that is not the wizard's own is left
    // with its mode.
    let dir = temp_dir("parent-scope");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let path = dir.join("config.toml");
    write_config(&cfg(), &path).unwrap();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_writer_tightens_a_directory_it_creates() {
    let base = temp_dir("created-scope");
    let dir = base.join("nested");
    let path = dir.join("config.toml");
    write_config(&cfg(), &path).unwrap();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn the_writer_only_tightens_its_own_or_a_new_directory() {
    let dir = temp_dir("tighten-rule");
    assert!(tighten_dir(&dir, false), "a directory the writer created");
    assert!(!tighten_dir(&dir, true), "an existing explicit parent");
    let own = wizard_config_dir();
    assert!(tighten_dir(&own, true), "the wizard's own directory");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_legacy_gateway_is_adopted_before_configured_is_decided() {
    // Issue #29 §4: a neutral config plus the previous client's deployment
    // file must end up configured, with the adopted table written 0600. An
    // absent legacy key falls back to the sandbox-legal default (§3), so the
    // adopted config and `/setup`'s advice name the same path.
    let dir = temp_dir("adopt");
    let ours = dir.join("tinyhermes/config.toml");
    let legacy = dir.join("zeroagent/config.toml");
    // The legacy key's real location, under a temporary home: absent here.
    let absent_key = dir.join("home/.ssh/id_ed25519");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(
        &legacy,
        format!(
            "[gateway]\nhosts = [\"192.168.50.153\"]\nuser = \"pondycrane\"\nssh_key = \"{}\"\nhermes = \"/home/pondycrane/.local/bin/hermes\"\n",
            absent_key.display()
        ),
    )
    .unwrap();
    let host = adopt_legacy_gateway(&ours, &legacy).expect("adopted");
    assert_eq!(host, "192.168.50.153");
    assert_eq!(
        fs::metadata(&ours).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let text = fs::read_to_string(&ours).unwrap();
    assert!(text.contains("[gateway]"), "{text}");
    assert!(
        text.contains(&format!(
            "ssh_key     = \"{}\"",
            GatewayConfig::default().ssh_key
        )),
        "an absent legacy key falls back to the sandbox-legal default: {text}"
    );
    assert!(!text.contains(absent_key.to_str().unwrap()), "{text}");
    let loaded = GatewayConfig::load_from(Some(ours.to_str().unwrap()));
    assert!(loaded.configured, "{loaded:?}");
    assert_eq!(loaded.hosts, vec!["192.168.50.153".to_string()]);
    assert_eq!(loaded.user, "pondycrane");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_existing_legacy_key_is_kept_when_adopting() {
    // Issue #29 §3: an unsandboxed device that still has its legacy key keeps
    // using it; adoption must not replace a path that exists.
    let dir = temp_dir("adopt-key");
    let ours = dir.join("tinyhermes/config.toml");
    let legacy = dir.join("zeroagent/config.toml");
    let present_key = dir.join("home/.ssh/id_ed25519");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::create_dir_all(present_key.parent().unwrap()).unwrap();
    fs::write(&present_key, "fixture, not a real key").unwrap();
    fs::write(
        &legacy,
        format!(
            "[gateway]\nhosts = [\"192.168.50.153\"]\nuser = \"pondycrane\"\nssh_key = \"{}\"\nhermes = \"hermes\"\n",
            present_key.display()
        ),
    )
    .unwrap();
    let host = adopt_legacy_gateway(&ours, &legacy).expect("adopted");
    assert_eq!(host, "192.168.50.153");
    let text = fs::read_to_string(&ours).unwrap();
    assert!(
        text.contains(&format!("ssh_key     = \"{}\"", present_key.display())),
        "an existing legacy key is kept: {text}"
    );
    let loaded = GatewayConfig::load_from(Some(ours.to_str().unwrap()));
    assert!(loaded.configured, "{loaded:?}");
    assert_eq!(loaded.ssh_key, present_key.to_str().unwrap());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_keyless_legacy_config_stays_keyless_when_adopting() {
    // `/dev/null` is the keyless rung and exists; adoption must not replace it
    // with the default key path.
    let dir = temp_dir("adopt-keyless");
    let ours = dir.join("tinyhermes/config.toml");
    let legacy = dir.join("zeroagent/config.toml");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(
        &legacy,
        "[gateway]\nhosts = [\"192.168.50.153\"]\nuser = \"pondycrane\"\nssh_key = \"/dev/null\"\nhermes = \"hermes\"\n",
    )
    .unwrap();
    assert_eq!(
        adopt_legacy_gateway(&ours, &legacy).expect("adopted"),
        "192.168.50.153"
    );
    let text = fs::read_to_string(&ours).unwrap();
    assert!(
        text.contains("ssh_key     = \"/dev/null\""),
        "the keyless rung survives: {text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn adoption_never_overwrites_an_existing_config() {
    let dir = temp_dir("adopt-existing");
    let ours = dir.join("config.toml");
    fs::write(
        &ours,
        "[gateway]\nhosts = [\"mine\"]\nuser = \"me\"\nhermes = \"hermes\"\n",
    )
    .unwrap();
    let legacy = dir.join("legacy.toml");
    fs::write(
        &legacy,
        "[gateway]\nhosts = [\"old\"]\nuser = \"pondycrane\"\nhermes = \"hermes\"\n",
    )
    .unwrap();
    assert_eq!(adopt_legacy_gateway(&ours, &legacy), None);
    assert!(fs::read_to_string(&ours).unwrap().contains("mine"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_neutral_legacy_table_is_not_adopted() {
    let dir = temp_dir("adopt-neutral");
    let ours = dir.join("config.toml");
    let legacy = dir.join("legacy.toml");
    fs::write(
        &legacy,
        "[gateway]\nhosts = []\nuser = \"\"\nhermes = \"hermes\"\n",
    )
    .unwrap();
    assert_eq!(adopt_legacy_gateway(&ours, &legacy), None);
    assert!(!ours.exists());
    let _ = fs::remove_dir_all(&dir);
}
