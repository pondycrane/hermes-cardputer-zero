use super::{expanduser, is_neutral, parse_gateway_table, GatewayConfig};

fn sample_config() -> &'static str {
    // The tracked config.example.toml, verbatim shape.
    r#"[device]
fb      = "/dev/fb0"
keypad  = "/dev/input/by-path/platform-3f804000.i2c-event"
ctl_sock = "/tmp/tinyhermes.sock"

[gateway]
# The Pi's tailnet name first, LAN address as fallback.
hosts       = ["selfhost.tailab9655.ts.net", "192.168.50.153"]
user        = "pondycrane"
ssh_key     = "~/.ssh/id_ed25519"
hermes      = "/home/pondycrane/.local/bin/hermes"
local_port  = 48630
remote_port = 48629
ssh_ctl     = "/tmp/tinyhermes-ssh.sock"

[remote]
host    = "192.168.50.132"
"#
}

#[test]
fn parses_the_gateway_table_of_the_example_config() {
    let cfg = GatewayConfig::default();
    let table = parse_gateway_table(sample_config()).expect("gateway table found");
    assert_eq!(table.len(), 7);
    let applied = {
        let mut c = cfg.clone();
        for (k, v) in &table {
            match (k.as_str(), v) {
                ("hosts", super::TomlValue::List(items)) => c.hosts = items.clone(),
                ("user", super::TomlValue::Str(s)) => c.user = s.clone(),
                ("ssh_key", super::TomlValue::Str(s)) => c.ssh_key = expanduser(s),
                ("hermes", super::TomlValue::Str(s)) => c.hermes = s.clone(),
                ("local_port", super::TomlValue::Int(i)) => c.local_port = *i as u16,
                ("remote_port", super::TomlValue::Int(i)) => c.remote_port = *i as u16,
                ("ssh_ctl", super::TomlValue::Str(s)) => c.ssh_ctl = s.clone(),
                _ => {}
            }
        }
        c
    };
    assert_eq!(applied.hosts, vec![
        "selfhost.tailab9655.ts.net".to_string(),
        "192.168.50.153".to_string()
    ]);
    assert_eq!(applied.user, "pondycrane");
    assert_eq!(applied.ssh_key, expanduser("~/.ssh/id_ed25519"));
    assert_eq!(applied.hermes, "/home/pondycrane/.local/bin/hermes");
    assert_eq!(applied.local_port, 48630);
    assert_eq!(applied.remote_port, 48629);
    assert_eq!(applied.ssh_ctl, "/tmp/tinyhermes-ssh.sock");
}

#[test]
fn no_gateway_table_parses_to_none() {
    assert!(parse_gateway_table("only [device] here\nfb = \"/dev/fb0\"\n").is_none());
    assert!(parse_gateway_table("").is_none());
}

#[test]
fn malformed_lines_are_skipped_not_fatal() {
    let text = "[gateway]\nno equals sign here\nuser = \"pondycrane\"\nbroken \"\n";
    let table = parse_gateway_table(text).expect("table with one good row");
    assert_eq!(table.len(), 1);
    assert_eq!(table[0].0, "user");
}

#[test]
fn defaults_are_neutral_for_a_first_run() {
    let cfg = GatewayConfig::default();
    assert_eq!(cfg.local_port, 48630);
    assert_eq!(cfg.remote_port, 48629);
    assert_eq!(cfg.ssh_ctl, "/tmp/tinyhermes-ssh.sock");
    assert!(cfg.hosts.is_empty());
    assert_eq!(cfg.user, "");
    assert_eq!(cfg.hermes, "hermes");
    assert!(!cfg.configured);
    assert!(is_neutral(&cfg));
}

#[test]
fn a_deployment_table_is_configured() {
    let mut cfg = GatewayConfig::default();
    let table = parse_gateway_table(sample_config()).expect("gateway table found");
    super::apply_table(&mut cfg, &table);
    assert!(!is_neutral(&cfg));
    assert_eq!(cfg.user, "pondycrane");
}

#[test]
fn a_file_that_only_changes_ports_is_still_unconfigured() {
    let text = "[gateway]\nlocal_port = 48630\nremote_port = 48629\n";
    let mut cfg = GatewayConfig::default();
    super::apply_table(&mut cfg, &parse_gateway_table(text).expect("table"));
    assert!(is_neutral(&cfg));
}

#[test]
fn forward_spec_and_err_path_follow_the_control_socket() {
    let cfg = GatewayConfig {
        ssh_ctl: "/tmp/zeroagent-ssh.sock".to_string(),
        ..GatewayConfig::default()
    };
    assert_eq!(cfg.forward_spec(), "48630:127.0.0.1:48629");
    assert_eq!(cfg.ssh_err_path().to_string_lossy(), "/tmp/zeroagent-ssh.err");
    let bare = GatewayConfig {
        ssh_ctl: "/tmp/ctl".to_string(),
        ..GatewayConfig::default()
    };
    assert_eq!(bare.ssh_err_path().to_string_lossy(), "/tmp/ctl.err");
}

#[test]
fn expanduser_leaves_absolute_paths_alone() {
    assert_eq!(expanduser("~/.ssh/id_ed25519"), expanduser("~/.ssh/id_ed25519"));
    assert!(expanduser("/absolute/path") == "/absolute/path");
    assert!(expanduser("relative") == "relative");
}
