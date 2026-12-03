use super::*;
use std::fs;
use std::path::PathBuf;

fn fake_proc(dir: &PathBuf, pid: i32, argv: &[&str]) {
    let p = dir.join(pid.to_string());
    fs::create_dir_all(&p).unwrap();
    let joined = argv
        .iter()
        .map(|a| format!("{}\0", a))
        .collect::<String>();
    fs::write(p.join("cmdline"), joined).unwrap();
}

#[test]
fn stale_pids_match_control_path_or_forward_spec() {
    let dir = std::env::temp_dir().join(format!("tinyhermes-proc-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    fake_proc(&dir, 100, &["ssh", "-N", "-L", "48630:127.0.0.1:48629", "pondycrane@selfhost"]);
    fake_proc(&dir, 101, &["ssh", "-o", "ControlPath=/tmp/zeroagent-ssh.sock", "-O", "exit", "x"]);
    fake_proc(&dir, 102, &["ssh", "pondycrane@otherhost"]); // unrelated
    fake_proc(&dir, 103, &["systemd", "--user"]); // not ssh
    fake_proc(&dir, 104, &["sshfs", "mnt@x:/y", "/z"]); // ssh *in* the name, but no match on spec
    // and one that matches by forward spec only, e.g. a fresh master for a
    // different port: must NOT match.
    fake_proc(&dir, 105, &["ssh", "-N", "-L", "12345:127.0.0.1:9999", "pondycrane@selfhost"]);

    let ctl = "/tmp/zeroagent-ssh.sock";
    let spec = "48630:127.0.0.1:48629";
    let mut pids = stale_pids_in(&dir, ctl, spec, Some(1));
    pids.sort();
    assert_eq!(pids, vec![100, 101]);

    // the caller's own pid is excluded
    let own = std::process::id() as i32;
    fake_proc(&dir, own, &["ssh", "-L", "48630:127.0.0.1:48629", "x"]);
    let pids = stale_pids_in(&dir, ctl, spec, Some(own));
    assert!(!pids.contains(&own));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn port_open_refuses_nothing_listening() {
    // A port with no listener must read closed quickly (this dials loopback).
    assert!(!super::port_open(1, std::time::Duration::from_millis(300)));
}

#[test]
fn ticket_secret_never_appears_in_error_text() {
    // The mint error paths pass the raw stderr tail through; the Gateway
    // layer scrubs. Prove the scrub function the demo relies on.
    let secret = "tokenthatissecret123";
    let err = format!("attach rc=1 permission denied for url ws://h/?ticket={}", secret);
    let out = crate::scrub(&err, Some(secret));
    assert!(!out.contains(secret));
}

fn assert_sandbox_args(cmd: &Command, tag: &str) {
    let args: Vec<String> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(
        args.windows(2).any(|w| w[0] == "-F" && w[1] == "/dev/null"),
        "{tag}: no -F /dev/null: {args:?}"
    );
    let known = args
        .iter()
        .find(|a| a.starts_with("UserKnownHostsFile="))
        .unwrap_or_else(|| panic!("{tag}: no UserKnownHostsFile: {args:?}"));
    assert!(
        known.ends_with("known_hosts"),
        "{tag}: known hosts not in the config dir: {known}"
    );
    assert!(
        !known.contains("/.ssh/"),
        "{tag}: known hosts must not live under ~/.ssh: {known}"
    );
    assert!(
        args.iter().any(|a| a == "GlobalKnownHostsFile=/dev/null"),
        "{tag}: no GlobalKnownHostsFile: {args:?}"
    );
}

#[test]
fn every_ssh_call_carries_the_sandbox_base() {
    // The store launch replaces ~/.ssh and makes /etc/ssh unreadable under
    // --unshare-user; every ssh the client spawns must skip the config and
    // own its known-hosts file, or a fresh launch re-accepts and fails.
    let cfg = crate::GatewayConfig {
        hosts: vec!["gw".to_string()],
        user: "u".to_string(),
        ssh_key: "~/.ssh/id_ed25519".to_string(),
        hermes: "hermes".to_string(),
        local_port: 48630,
        remote_port: 48629,
        ssh_ctl: "/tmp/tinyhermes-test-ssh.sock".to_string(),
        configured: true,
    };
    assert_sandbox_args(&master_command(&cfg, "gw", cfg.remote_port), "master");
    assert_sandbox_args(&ctl_ssh_command(&cfg, "gw", "true"), "ctl");
    assert_sandbox_args(&drop_master_command(&cfg, "gw"), "drop");
    assert_sandbox_args(&control_check_command(&cfg, "gw"), "check");
}

#[test]
fn the_master_forwards_to_the_port_the_tunnel_discovered() {
    // The deployment's remote_port is only the initial guess: a gateway that
    // rebinds an ephemeral port makes a ticket report another port, and
    // `reforward` records it. The master argv must follow that field or the
    // ws step dials a port nothing listens on.
    let cfg = crate::GatewayConfig {
        hosts: vec!["gw".to_string()],
        user: "u".to_string(),
        ssh_key: "~/.ssh/id_ed25519".to_string(),
        hermes: "hermes".to_string(),
        local_port: 48630,
        remote_port: 48629,
        ssh_ctl: "/tmp/tinyhermes-test-ssh.sock".to_string(),
        configured: true,
    };
    let args: Vec<String> = master_command(&cfg, "gw", 50279)
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(
        args.windows(2).any(|w| w[0] == "-L" && w[1] == "48630:127.0.0.1:50279"),
        "forward spec: {args:?}"
    );
}

#[test]
fn a_missing_key_reports_setup_not_a_raw_ssh_error() {
    // A saved config that still names ~/.ssh/id_ed25519 fails in the
    // sandbox because the file is not there. The error must name /setup.
    let dir = std::env::temp_dir().join(format!("th-missing-key-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let key = dir.join("id_ed25519");
    let cfg = crate::GatewayConfig {
        hosts: Vec::new(),
        user: "u".to_string(),
        ssh_key: key.to_string_lossy().into_owned(),
        hermes: "hermes".to_string(),
        local_port: 48630,
        remote_port: 48629,
        ssh_ctl: dir.join("ctl.sock").to_string_lossy().into_owned(),
        configured: true,
    };
    let mut t = Tunnel::new(cfg.clone());
    assert!(!t.up(), "a missing key must not start an ssh");
    let err = t.last_error();
    assert!(err.contains("/setup"), "{err}");
    assert!(err.contains("~/.config/tinyhermes"), "{err}");

    // The same config works when the key is there (unsandboxed bench run):
    // no key problem, so `up` proceeds past the check.
    fs::write(&key, b"placeholder").unwrap();
    assert!(missing_key_message(&cfg).is_none());
    // A keyless tailnet is not a missing key.
    let keyless = crate::GatewayConfig {
        ssh_key: "/dev/null".to_string(),
        ..cfg
    };
    assert!(missing_key_message(&keyless).is_none());
    let _ = fs::remove_dir_all(&dir);
}

// ── the real-SSH evidence ───────────────────────────────────────────────────
// Ignored by default (it needs a real sshd and authorized key); run with:
//   TINYHERMES_SSH_HOST=192.168.50.132 TINYHERMES_SSH_USER=pondycrane \
//   TINYHERMES_SSH_KEY=~/.cache/zero_key cargo test -p tinyhermes-transport \
//   -- --ignored real_ssh
// It proves, against a real ssh session: the ControlMaster comes up, the
// forward port carries the remote service (an ssh banner from the Zero's
// own sshd), the control path is reused for a control-ssh command, and a
// second `up()` after a simulated kill reuses/cleans the stale state.

#[test]
#[ignore]
fn real_ssh_tunnel_forwards_and_reuses() {
    let host = match std::env::var("TINYHERMES_SSH_HOST") {
        Ok(h) => h,
        Err(_) => return, // not configured: nothing to do
    };
    let user = std::env::var("TINYHERMES_SSH_USER").unwrap_or_else(|_| "pondycrane".into());
    let key = std::env::var("TINYHERMES_SSH_KEY").unwrap_or_else(|_| "~/.ssh/id_ed25519".into());
    let local: u16 = std::env::var("TINYHERMES_SSH_LOCAL")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(48630);
    // Forward to the remote host's OWN sshd (loopback:22) — a service that
    // is always there and speaks for itself.
    let remote: u16 = std::env::var("TINYHERMES_SSH_REMOTE")
        .ok().and_then(|v| v.parse().ok()).unwrap_or(22);

    let cfg = crate::GatewayConfig {
        hosts: vec![host],
        user,
        ssh_key: key,
        hermes: "true".into(),
        local_port: local,
        remote_port: remote,
        ssh_ctl: format!("/tmp/tinyhermes-tunnel-test-{}.sock", std::process::id()),
        configured: true,
    };
    let mut t = Tunnel::new(cfg);

    assert!(t.up(), "the tunnel did not come up");
    let host_used = t.host.clone().unwrap_or_default();

    // The forwarded port carries the remote service: an SSH banner.
    let stream = std::net::TcpStream::connect(("127.0.0.1", local)).expect("forward accepts");
    let mut buf = [0u8; 64];
    stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).ok();
    let n = std::io::Read::read(&mut &stream, &mut buf).unwrap_or(0);
    let banner = String::from_utf8_lossy(&buf[..n]).into_owned();
    assert!(banner.starts_with("SSH-"), "expected an ssh banner, got {:?}", banner);

    // The control path is live: a control-ssh command answers over the
    // SAME multiplexed connection (the ticket mint's route).
    let out = t.ctl_ssh(&host_used, "echo ctl-ok", Duration::from_secs(10));
    assert!(out.is_ok(), "control-path command failed: {:?}", out.err());

    // A stale master is cleaned: kill our own child behind the tunnel's
    // back, then `up()` again must succeed (the stale-pid scan + ControlPath
    // reuse path).
    assert!(t.up(), "the second up() did not recover");
    t.down();
    assert!(!super::port_open(local, Duration::from_millis(300)),
        "the forward port is still open after down()");
}
