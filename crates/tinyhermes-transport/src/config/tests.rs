use super::{
    config_dir, ensure_config_dir, expanduser, is_neutral, parse_gateway_table, GatewayConfig,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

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
    // Issue #29 §3: the wizard's own key lives where the store launch keeps
    // `~/.ssh` writable.
    assert_eq!(cfg.ssh_key, "~/.config/tinyhermes/id_ed25519");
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

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "tinyhermes-config-{}-{}-{}",
        std::process::id(),
        line!(),
        tag
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ensure_config_dir_leaves_an_existing_explicit_parent_alone() {
    let dir = temp_dir("config-parent-scope");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let path = dir.join("config.toml");
    // Re-exec the test binary with `$ZERO_CONFIG` pointing into the 0755
    // directory, so the process-global environment is not mutated in the
    // parent test run.
    let exe = std::env::current_exe().expect("test binary");
    let status = std::process::Command::new(exe)
        .arg("--exact")
        .arg("config::tests::ensure_config_dir_child")
        .arg("--nocapture")
        .env("ZERO_CONFIG", &path)
        .env("TH_CONFIG_DIR_CHILD", "1")
        .status()
        .expect("run the child test");
    assert!(status.success(), "child test failed");
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755,
        "an existing $ZERO_CONFIG parent must keep its mode"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ensure_config_dir_child() {
    // Runs only in the child process the test above re-execs; a normal test
    // run has no TH_CONFIG_DIR_CHILD and skips it.
    if std::env::var_os("TH_CONFIG_DIR_CHILD").is_none() {
        return;
    }
    let dir = config_dir();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(ensure_config_dir(), dir);
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o755
    );
}

#[test]
fn a_legacy_ssh_key_is_still_read_when_it_exists() {
    // Issue #29 §3: only the untouched default falls back to the old
    // `~/.ssh/id_ed25519`; run it under a temp `$HOME` so the real one does
    // not make the result depend on the test host.
    let dir = temp_dir("legacy-key");
    let home = dir.join("home");
    fs::create_dir_all(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/id_ed25519"), "fixture").unwrap();
    let config = dir.join("config.toml");
    fs::write(
        &config,
        "[gateway]\nhosts = [\"gw\"]\nuser = \"me\"\nhermes = \"hermes\"\n",
    )
    .unwrap();
    let exe = std::env::current_exe().expect("test binary");
    let status = std::process::Command::new(exe)
        .arg("--exact")
        .arg("config::tests::legacy_ssh_key_child")
        .arg("--nocapture")
        .env("HOME", &home)
        .env("TH_LEGACY_KEY_CHILD", "1")
        .env("TH_CONFIG_PATH", &config)
        .status()
        .expect("run the child test");
    assert!(status.success(), "child test failed");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_ssh_key_child() {
    if std::env::var_os("TH_LEGACY_KEY_CHILD").is_none() {
        return;
    }
    let path = std::env::var("TH_CONFIG_PATH").expect("config path");
    let cfg = GatewayConfig::load_from(Some(path.as_str()));
    assert_eq!(cfg.ssh_key, "~/.ssh/id_ed25519");
}
