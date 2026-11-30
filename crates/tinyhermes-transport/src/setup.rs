//! The first-run wizard's side effects (issue #19): the tailnet probe, the
//! ssh / hermes / attach / ws connectivity test, and the atomic 0600 config
//! writer. The model lives in `tinyhermes-core::setup`; this module is the
//! half that is allowed to touch the filesystem and spawn processes.
//!
//! Nothing here is a secret: the writer stores the key *path*, never the key;
//! the gateway ticket stays in memory (minted by `hermes gateway attach`).

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::Sender;

use serde_json::Value;

use crate::config::{expanduser, GatewayConfig};
use crate::rpc::Gateway;
use crate::tunnel::Tunnel;

/// What `tailscale status --json` said. The wizard never runs `tailscale up`
/// itself: joining a tailnet is the human's action (issue #19 §2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TailnetInfo {
    Running { name: String, peers: usize },
    Stopped { state: String, command: String },
    Unavailable { detail: String },
}

/// The connectivity test's steps, in the order the gateway path needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestStep {
    Ssh,
    Hermes,
    Attach,
    Ws,
}

/// One step's outcome, sent back to the wizard thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReport {
    pub step: TestStep,
    pub ok: bool,
    pub detail: String,
}

/// The wizard's config path: `$ZERO_CONFIG` when set, else the per-user
/// file the loader prefers.
pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("ZERO_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    match std::env::var_os("HOME") {
        Some(home) => Path::new(&home).join(".config/tinyhermes/config.toml"),
        None => PathBuf::from(".config/tinyhermes/config.toml"),
    }
}

/// Probe the tailnet. A missing `tailscale` binary is "unavailable", not a
/// failure: the wizard still lets the human continue (the gateway may be on
/// the LAN).
pub fn tailnet_status() -> TailnetInfo {
    match Command::new("tailscale")
        .args(["status", "--json"])
        .output()
    {
        Ok(out) if out.status.success() => {
            parse_tailnet(&String::from_utf8_lossy(&out.stdout))
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            TailnetInfo::Unavailable {
                detail: one_line(if err.trim().is_empty() {
                    "tailscale status failed"
                } else {
                    &err
                }),
            }
        }
        Err(e) => TailnetInfo::Unavailable {
            detail: e.to_string(),
        },
    }
}

/// Parse the subset of `tailscale status --json` the wizard shows.
pub fn parse_tailnet(text: &str) -> TailnetInfo {
    let v: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return TailnetInfo::Unavailable {
                detail: format!("bad tailscale json: {e}"),
            }
        }
    };
    let state = v
        .get("BackendState")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if state == "Running" {
        let name = v
            .pointer("/Self/DNSName")
            .and_then(Value::as_str)
            .or_else(|| v.pointer("/Self/HostName").and_then(Value::as_str))
            .unwrap_or("this device")
            .trim_end_matches('.')
            .to_string();
        let peers = v
            .get("Peer")
            .and_then(Value::as_object)
            .map(|o| o.len())
            .unwrap_or(0);
        TailnetInfo::Running { name, peers }
    } else {
        TailnetInfo::Stopped {
            state: state.to_string(),
            command: "tailscale up".to_string(),
        }
    }
}

/// Probe `ssh user@host true`. `keyless` omits `-i`, the Tailscale SSH path;
/// otherwise the configured key is used, exactly as the tunnel does.
pub fn probe_ssh(cfg: &GatewayConfig, keyless: bool) -> (bool, String) {
    let Some(host) = cfg.hosts.first() else {
        return (false, "no gateway host".to_string());
    };
    let mut cmd = ssh_command(cfg, host);
    if keyless {
        // A true keyless probe: no identity, so only Tailscale SSH can
        // authorize it. Without this ssh would offer the default key and
        // "keyless" would silently be the key path.
        cmd.arg("-i")
            .arg("/dev/null")
            .arg("-o")
            .arg("IdentitiesOnly=yes");
    } else {
        cmd.arg("-i").arg(expanduser(&cfg.ssh_key));
    }
    cmd.arg("true");
    match cmd.output() {
        Ok(out) if out.status.success() => (
            true,
            if keyless {
                format!("ssh {host} ok (keyless)")
            } else {
                format!("ssh {host} ok")
            },
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            // `ssh -i /dev/null` prints a key-load error before the real
            // refusal; keep the auth reason, not the probe's own noise.
            let relevant: Vec<&str> = err
                .lines()
                .filter(|l| !l.contains("Load key \"/dev/null\""))
                .filter(|l| !l.trim().is_empty())
                .collect();
            (
                false,
                if relevant.is_empty() {
                    "ssh failed".to_string()
                } else {
                    one_line(&relevant.join(" "))
                },
            )
        }
        Err(e) => (false, format!("ssh: {e}")),
    }
}

/// Probe `command -v <hermes>` over the same ssh path the tunnel uses.
pub fn probe_hermes(cfg: &GatewayConfig) -> (bool, String) {
    let Some(host) = cfg.hosts.first() else {
        return (false, "no gateway host".to_string());
    };
    let mut cmd = ssh_command(cfg, host);
    add_identity(&mut cmd, cfg);
    let remote = format!("sh -lc {}", shell_quote(&format!("command -v {}", cfg.hermes)));
    cmd.arg(remote);
    match cmd.output() {
        Ok(out) if out.status.success() => {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            (true, format!("hermes at {}", one_line(&path)))
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            (
                false,
                one_line(if err.trim().is_empty() {
                    "hermes not found"
                } else {
                    &err
                }),
            )
        }
        Err(e) => (false, format!("ssh: {e}")),
    }
}

/// Run the four-step test, reporting each step as it finishes. The tunnel is
/// opened for `attach` and kept for `ws`, then closed.
pub fn run_test(cfg: &GatewayConfig, tx: Sender<TestReport>) {
    let (ok, detail) = probe_ssh(cfg, cfg.ssh_key == "/dev/null");
    let _ = tx.send(TestReport {
        step: TestStep::Ssh,
        ok,
        detail,
    });

    let (ok, detail) = probe_hermes(cfg);
    let _ = tx.send(TestReport {
        step: TestStep::Hermes,
        ok,
        detail,
    });

    let mut tunnel = Tunnel::new(cfg.clone());
    let attach = if tunnel.up() {
        match tunnel.ticket() {
            Ok(ticket) => (true, format!("ticket on port {}", ticket.remote_port)),
            Err(e) => (false, one_line(&e)),
        }
    } else {
        (false, one_line(&tunnel.last_error()))
    };
    let attach_ok = attach.0;
    let _ = tx.send(TestReport {
        step: TestStep::Attach,
        ok: attach.0,
        detail: attach.1,
    });

    let ws = if attach_ok {
        let (gw, _events) = Gateway::new();
        let result = match gw.connect(&mut tunnel, None) {
            Ok(()) => (true, "websocket + session.create ok".to_string()),
            Err(e) => (false, one_line(&e)),
        };
        gw.close();
        result
    } else {
        (false, "skipped: no attach".to_string())
    };
    let _ = tx.send(TestReport {
        step: TestStep::Ws,
        ok: ws.0,
        detail: ws.1,
    });

    tunnel.down();
}

fn ssh_command(cfg: &GatewayConfig, host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    cmd.arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ConnectTimeout=8")
        .arg("-o")
        .arg("StrictHostKeyChecking=accept-new")
        .arg("-o")
        .arg("LogLevel=ERROR")
        .arg(format!("{}@{}", cfg.user, host));
    cmd
}

/// The identity the saved config means: `/dev/null` + `IdentitiesOnly` for a
/// keyless tailnet, the key path otherwise.
fn add_identity(cmd: &mut Command, cfg: &GatewayConfig) {
    if cfg.ssh_key == "/dev/null" {
        cmd.arg("-i")
            .arg("/dev/null")
            .arg("-o")
            .arg("IdentitiesOnly=yes");
    } else {
        cmd.arg("-i").arg(expanduser(&cfg.ssh_key));
    }
}

/// Write the `[gateway]` table atomically, mode 0600, preserving the other
/// tables an existing config carries. The key is a path, never the key text.
pub fn write_config(cfg: &GatewayConfig, path: &Path) -> Result<(), String> {
    if cfg.hosts.is_empty() {
        return Err("no gateway host".to_string());
    }
    if cfg.user.trim().is_empty() {
        return Err("no ssh user".to_string());
    }
    if cfg.hermes.trim().is_empty() {
        return Err("no hermes command".to_string());
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));

    let existing = fs::read_to_string(path).unwrap_or_default();
    let mut out = without_gateway_table(&existing);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
    out.push_str(&gateway_table(cfg));

    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.toml".to_string());
    let tmp = dir.join(format!(".{file}.tmp"));
    let _ = fs::remove_file(&tmp);
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("create {}: {e}", tmp.display()))?;
    if let Err(e) = f
        .write_all(out.as_bytes())
        .and_then(|_| f.sync_all())
    {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    drop(f);
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename {}: {e}", path.display())
    })?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

fn gateway_table(cfg: &GatewayConfig) -> String {
    let hosts = cfg
        .hosts
        .iter()
        .map(|h| toml_quote(h))
        .collect::<Vec<_>>()
        .join(", ");
    let mut s = String::from("[gateway]\n");
    s.push_str(&format!("hosts       = [{hosts}]\n"));
    s.push_str(&format!("user        = {}\n", toml_quote(&cfg.user)));
    s.push_str(&format!("ssh_key     = {}\n", toml_quote(&cfg.ssh_key)));
    s.push_str(&format!("hermes      = {}\n", toml_quote(&cfg.hermes)));
    s.push_str(&format!("local_port  = {}\n", cfg.local_port));
    s.push_str(&format!("remote_port = {}\n", cfg.remote_port));
    s.push_str(&format!("ssh_ctl     = {}\n", toml_quote(&cfg.ssh_ctl)));
    s
}

/// Drop the existing `[gateway]` table but keep every other table and its
/// comments, so a device's `[device]` and `[remote]` sections survive.
fn without_gateway_table(text: &str) -> String {
    let mut out = String::new();
    let mut in_gateway = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_gateway = t == "[gateway]";
            if in_gateway {
                continue;
            }
        }
        if in_gateway {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn toml_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Quote one argument for the remote shell (`sh -lc`).
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
