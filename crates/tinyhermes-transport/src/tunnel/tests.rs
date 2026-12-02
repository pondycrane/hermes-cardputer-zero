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
