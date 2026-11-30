//! The transport setup half's unit tests: tailnet JSON, the atomic 0600
//! writer, its preservation of the other tables, and the quoting helpers.
//! The probes themselves need a gateway and are exercised on the device.

use std::fs;
use std::os::unix::fs::PermissionsExt;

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
fn running_tailnet_reports_its_name_and_peer_count() {
    let json = r#"{
        "BackendState": "Running",
        "Self": {"DNSName": "lmao-dark.tailab9655.ts.net."},
        "Peer": {"a": {}, "b": {}}
    }"#;
    assert_eq!(
        parse_tailnet(json),
        TailnetInfo::Running {
            name: "lmao-dark.tailab9655.ts.net".to_string(),
            peers: 2,
        }
    );
}

#[test]
fn a_logged_out_tailnet_shows_tailscale_up() {
    let json = r#"{"BackendState": "NeedsLogin", "AuthURL": "https://login.example"}"#;
    assert_eq!(
        parse_tailnet(json),
        TailnetInfo::Stopped {
            state: "NeedsLogin".to_string(),
            command: "tailscale up".to_string(),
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
