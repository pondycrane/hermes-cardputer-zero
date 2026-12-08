//! The first-run wizard's side effects (issue #19): the tailnet probe, the
//! ssh / hermes / attach / ws connectivity test, and the atomic 0600 config
//! writer. The model lives in `tinyhermes-core::setup`; this module is the
//! half that is allowed to touch the filesystem and spawn processes.
//!
//! Nothing here is a secret: the writer stores the key *path*, never the key;
//! the gateway ticket stays in memory (minted by `hermes gateway attach`).

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::{
    apply_table, expanduser, is_neutral, parse_gateway_table, GatewayConfig, TomlValue,
};
use crate::rpc::Gateway;
use crate::tunnel::Tunnel;

/// How long a tailnet probe may take before the child is killed (§3.3).
const TAILNET_TIMEOUT: Duration = Duration::from_secs(5);
/// How long an ssh probe may take: `ConnectTimeout=8` plus the auth exchange.
const PROBE_TIMEOUT: Duration = Duration::from_secs(12);
/// Every probe gets one retry after a timeout or a failed exit (§3.3).
const PROBE_ATTEMPTS: usize = 2;

/// One tailnet peer, as the Gateway picker shows it. `host_name` + `os` are
/// the row's text, `online` orders and marks it, and `dns_name` is the
/// MagicDNS name stored when the peer is picked (§3.2.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub host_name: String,
    pub os: String,
    pub online: bool,
    pub dns_name: String,
}

/// What `tailscale status --json` said. The wizard never runs `tailscale up`
/// itself: joining a tailnet is the human's action (issue #19 §2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TailnetInfo {
    Running { name: String, peers: Vec<Peer> },
    NeedsLogin { auth_url: String },
    Stopped { state: String },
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
    /// A short likely fix when the step failed (§3.2.7).
    pub fix: Option<String>,
    /// The command the probe resolved to (the hermes fallback path).
    pub resolved: Option<String>,
}

/// What the writer did, so Done can report a mode tightening (§3.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveReport {
    /// The previous mode when it was not already 0600.
    pub tightened_from: Option<u32>,
}

/// The wizard's config path: `$ZERO_CONFIG` when set, else the per-user
/// file the loader prefers. Shared with the transport so `known_hosts` sits
/// beside it.
pub use crate::config::config_path;

/// The wizard's own config directory: the loader's preferred
/// `~/.config/tinyhermes`, regardless of `$ZERO_CONFIG`. [`write_config`]
/// only tightens this directory (or one it created); an explicit
/// `$ZERO_CONFIG` parent is the deployment's.
fn wizard_config_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) => Path::new(&home).join(".config/tinyhermes"),
        None => PathBuf::from(".config/tinyhermes"),
    }
}

/// Whether [`write_config`] may tighten `dir`: the wizard's own directory,
/// or one the writer created. An existing explicit `$ZERO_CONFIG` parent
/// (`/tmp`, `$HOME`) belongs to the deployment, not the wizard.
fn tighten_dir(dir: &Path, existed: bool) -> bool {
    !existed || wizard_config_dir() == dir
}

/// Probe the tailnet. A missing `tailscale` binary is "unavailable", not a
/// failure: the wizard still lets the human continue (the gateway may be on
/// the LAN). The child is killed at [`TAILNET_TIMEOUT`] and retried once.
pub fn tailnet_status() -> TailnetInfo {
    let mut cmd = Command::new("tailscale");
    cmd.args(["status", "--json"]);
    match run_probe(&mut cmd, TAILNET_TIMEOUT) {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            // `tailscale status` exits non-zero on some logged-out builds
            // while still printing the JSON that carries `AuthURL`; parse
            // that rather than lose the NeedsLogin screen.
            if out.code == 0 || stdout.trim_start().starts_with('{') {
                parse_tailnet(&stdout)
            } else {
                let err = String::from_utf8_lossy(&out.stderr);
                TailnetInfo::Unavailable {
                    detail: one_line(if err.trim().is_empty() {
                        "tailscale status failed"
                    } else {
                        &err
                    }),
                }
            }
        }
        Err(e) => TailnetInfo::Unavailable {
            // A missing binary is a normal LAN-only install, not an error
            // to show raw; keep the Network screen's line human (§3.2.2).
            detail: if e.contains("No such file") || e.contains("not found") {
                "tailscale is not installed".to_string()
            } else {
                one_line(&e)
            },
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
    match state {
        "Running" => {
            // §3.2.2 names the tailnet from `CurrentTailnet.Name`; the
            // device's own DNS name is only a fallback.
            let name = v
                .pointer("/CurrentTailnet/Name")
                .and_then(Value::as_str)
                .or_else(|| v.pointer("/Self/DNSName").and_then(Value::as_str))
                .or_else(|| v.pointer("/Self/HostName").and_then(Value::as_str))
                .unwrap_or("this device")
                .trim_end_matches('.')
                .to_string();
            let mut peers: Vec<Peer> = v
                .get("Peer")
                .and_then(Value::as_object)
                .map(|o| o.values().filter_map(parse_peer).collect())
                .unwrap_or_default();
            // Online first, then by host name, so the picker's first row is
            // the likely gateway (§3.2.3). Offline peers stay visible.
            peers.sort_by(|a, b| {
                b.online
                    .cmp(&a.online)
                    .then_with(|| a.host_name.cmp(&b.host_name))
            });
            TailnetInfo::Running { name, peers }
        }
        "NeedsLogin" | "NeedsMachineAuth" => TailnetInfo::NeedsLogin {
            auth_url: v
                .get("AuthURL")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        },
        other => TailnetInfo::Stopped {
            state: other.to_string(),
        },
    }
}

fn parse_peer(v: &Value) -> Option<Peer> {
    let host_name = v.get("HostName").and_then(Value::as_str)?.to_string();
    let os = v
        .get("OS")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let online = v.get("Online").and_then(Value::as_bool).unwrap_or(false);
    let dns_name = v
        .get("DNSName")
        .and_then(Value::as_str)
        .map(|s| s.trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| host_name.clone());
    Some(Peer {
        host_name,
        os,
        online,
        dns_name,
    })
}

/// Probe `ssh user@host true`. The keyless rung adds `-i /dev/null` and
/// `IdentitiesOnly=yes` so only Tailscale SSH can authorize it; otherwise
/// the configured key is used, exactly as the tunnel does.
pub fn probe_ssh(cfg: &GatewayConfig, keyless: bool) -> (bool, String) {
    let Some(host) = cfg.hosts.first() else {
        return (false, "no gateway host".to_string());
    };
    crate::config::ensure_config_dir();
    let mut cmd = ssh_command();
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
    // The destination comes after every option, and the remote command
    // after the destination: `ssh` treats anything after it as that command.
    cmd.arg(format!("{}@{}", cfg.user, host));
    cmd.arg("true");
    match run_probe(&mut cmd, PROBE_TIMEOUT) {
        Ok(out) if out.code == 0 => (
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

/// Probe the hermes command over the same ssh path the tunnel uses. When
/// `command -v <hermes>` fails, `~/.local/bin/hermes` on the gateway is the
/// fallback (§3.2.6); the returned path is what the config must store.
pub fn probe_hermes(cfg: &GatewayConfig) -> (bool, String, Option<String>) {
    let Some(host) = cfg.hosts.first() else {
        return (false, "no gateway host".to_string(), None);
    };
    crate::config::ensure_config_dir();
    let mut cmd = ssh_command();
    add_identity(&mut cmd, cfg);
    let h = shell_quote(&cfg.hermes);
    let script = format!(
        "if command -v {h} >/dev/null 2>&1; then command -v {h}; \
         elif [ -x \"$HOME/.local/bin/hermes\" ]; then printf '%s\\n' \"$HOME/.local/bin/hermes\"; \
         else exit 127; fi"
    );
    cmd.arg(format!("{}@{}", cfg.user, host));
    cmd.arg(format!("sh -lc {}", shell_quote(&script)));
    match run_probe(&mut cmd, PROBE_TIMEOUT) {
        Ok(out) if out.code == 0 => {
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if path.is_empty() {
                (false, "hermes probe returned no path".to_string(), None)
            } else if path == cfg.hermes {
                (true, format!("hermes at {}", one_line(&path)), None)
            } else {
                (
                    true,
                    format!("hermes at {} (fallback)", one_line(&path)),
                    Some(path),
                )
            }
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            (
                false,
                if err.trim().is_empty() {
                    "hermes not found (also tried ~/.local/bin/hermes)".to_string()
                } else {
                    one_line(&err)
                },
                None,
            )
        }
        Err(e) => (false, format!("hermes probe: {e}"), None),
    }
}

/// The config the connectivity test's private tunnel uses: a different
/// control path (per run, so a restarted test cannot tear down the new run's
/// master) and forward port, so a `/setup` over a live chat never downs the
/// chat's tunnel (§3.3).
pub fn test_tunnel_config(cfg: &GatewayConfig, gen: u64) -> GatewayConfig {
    let mut c = cfg.clone();
    c.ssh_ctl = format!("{}.setup-{}", cfg.ssh_ctl, gen);
    c.local_port = free_local_port();
    c
}

fn free_local_port() -> u16 {
    for _ in 0..8 {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) {
            if let Ok(addr) = listener.local_addr() {
                return addr.port();
            }
        }
    }
    // A last-resort port the tunnel will still try; a collision surfaces as
    // the attach step's failure rather than a panic.
    48631
}

/// Run the four-step test, reporting each step as it finishes. The tunnel is
/// opened on the test's private control path/port for `attach` and kept for
/// `ws`, then closed.
pub fn run_test(cfg: &GatewayConfig, tx: Sender<TestReport>, gen: u64) {
    run_test_cancellable(cfg, tx, gen, &AtomicBool::new(false));
}

/// [`run_test`] with a cancellation flag: a restarted run sets the old run's
/// flag, and the old run stops between steps instead of racing the new one.
/// The flag cannot interrupt a probe already in flight; that probe's own
/// deadline bounds it, and the per-run control path keeps its teardown away
/// from the new run's master.
pub fn run_test_cancellable(
    cfg: &GatewayConfig,
    tx: Sender<TestReport>,
    gen: u64,
    cancel: &AtomicBool,
) {
    let cancelled = || cancel.load(Ordering::SeqCst);
    let keyless = cfg.ssh_key == "/dev/null";
    if cancelled() {
        return;
    }
    let (ssh_ok, ssh_detail) = probe_ssh(cfg, keyless);
    if cancelled() {
        return;
    }
    let _ = tx.send(TestReport {
        step: TestStep::Ssh,
        ok: ssh_ok,
        detail: ssh_detail,
        fix: (!ssh_ok).then(|| {
            if keyless {
                "check the SSH user; Tailscale SSH may need a tag".to_string()
            } else {
                "check the SSH user and the authorized key".to_string()
            }
        }),
        resolved: None,
    });

    if cancelled() {
        return;
    }
    let (hermes_ok, hermes_detail, resolved) = probe_hermes(cfg);
    if cancelled() {
        return;
    }
    let _ = tx.send(TestReport {
        step: TestStep::Hermes,
        ok: hermes_ok,
        detail: hermes_detail,
        fix: (!hermes_ok).then(|| "set the hermes path (try ~/.local/bin/hermes)".to_string()),
        resolved: resolved.clone(),
    });

    let mut test_cfg = test_tunnel_config(cfg, gen);
    if let Some(path) = &resolved {
        test_cfg.hermes = path.clone();
    }
    if cancelled() {
        return;
    }
    let mut tunnel = Tunnel::new(test_cfg);
    let attach = if tunnel.up() {
        match tunnel.ticket() {
            Ok(ticket) => (true, format!("ticket on port {}", ticket.remote_port)),
            Err(e) => (false, one_line(&e)),
        }
    } else {
        (false, one_line(&tunnel.last_error()))
    };
    let attach_ok = attach.0;
    if cancelled() {
        return;
    }
    let _ = tx.send(TestReport {
        step: TestStep::Attach,
        ok: attach.0,
        detail: attach.1,
        fix: (!attach.0)
            .then(|| "check the hermes command and `hermes gateway attach`".to_string()),
        resolved: None,
    });

    let ws = if attach_ok {
        if cancelled() {
            return;
        }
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
    if cancelled() {
        return;
    }
    let _ = tx.send(TestReport {
        step: TestStep::Ws,
        ok: ws.0,
        detail: ws.1,
        fix: (!ws.0).then(|| "check the gateway port and that attach is serving".to_string()),
        resolved: None,
    });

    tunnel.down();
}

fn ssh_command() -> Command {
    let mut cmd = Command::new("ssh");
    crate::config::ssh_sandbox_args(&mut cmd);
    cmd.arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg("ConnectTimeout=8")
        .arg("-o")
        .arg("StrictHostKeyChecking=accept-new")
        .arg("-o")
        .arg("LogLevel=ERROR");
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

/// Adopt the previous client's `[gateway]` into this client's config on
/// first run (issue #29 §4). A store build must recover the gateway the
/// device has been using instead of reading as lost settings; the write is
/// the same atomic 0600 file the wizard saves. Never overwrites an existing
/// config, and returns the adopted LAN/fallback host so Welcome can name it.
pub fn adopt_legacy_gateway(ours: &Path, legacy: &Path) -> Option<String> {
    if ours.exists() {
        return None;
    }
    let text = fs::read_to_string(legacy).ok()?;
    let table = parse_gateway_table(&text)?;
    let mut cfg = GatewayConfig::default();
    apply_table(&mut cfg, &table);
    if is_neutral(&cfg)
        || cfg.hosts.is_empty()
        || cfg.user.trim().is_empty()
        || cfg.hermes.trim().is_empty()
    {
        return None;
    }
    // `apply_table` expands the key for use; the file keeps the portable
    // `~/...` form the previous client wrote. The previous client's key may
    // name `~/.ssh/id_ed25519`, which a store launch replaces with a tmpfs;
    // only carry it when it exists, else write the sandbox-legal default so
    // the adopted config and `/setup`'s advice name the same path (issue #29
    // §3). `/dev/null` (keyless) exists and stays.
    if let Some((_, TomlValue::Str(raw))) = table.iter().find(|(k, _)| k == "ssh_key") {
        cfg.ssh_key = if Path::new(&expanduser(raw)).exists() {
            raw.clone()
        } else {
            GatewayConfig::default().ssh_key
        };
    }
    write_config(&cfg, ours).ok()?;
    // The hosts list is "tailnet name first, LAN fallback"; the last host is
    // the one a LAN-only device actually uses, which is what Welcome names.
    cfg.hosts.last().cloned()
}

/// Write the `[gateway]` table atomically, mode 0600, preserving the other
/// tables an existing config carries. The key is a path, never the key text.
/// The report says whether an existing looser mode was tightened (§3.4).
pub fn write_config(cfg: &GatewayConfig, path: &Path) -> Result<SaveReport, String> {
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
    let existed = dir.exists();
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    if tighten_dir(dir, existed) {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }

    let previous_mode = fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777);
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
    Ok(SaveReport {
        tightened_from: previous_mode.filter(|m| *m != 0o600),
    })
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

/// True for `[gateway]` and `[[gateway]]`, with optional inner whitespace and
/// a trailing `# comment`. A key/value line never matches, so a value that
/// contains the header text survives.
fn is_gateway_header(line: &str) -> bool {
    let t = line.trim();
    let t = t.split('#').next().unwrap_or("").trim();
    let inner = if let Some(rest) = t.strip_prefix("[[") {
        rest.strip_suffix("]]")
    } else if let Some(rest) = t.strip_prefix('[') {
        rest.strip_suffix(']')
    } else {
        return false;
    };
    let Some(inner) = inner else { return false };
    inner.trim() == "gateway"
}

/// Drop the existing `[gateway]` table but keep every other table and its
/// comments, so a device's `[device]` and `[remote]` sections survive.
fn without_gateway_table(text: &str) -> String {
    let mut out = String::new();
    let mut in_gateway = false;
    for line in text.lines() {
        if is_gateway_header(line) {
            in_gateway = true;
            continue;
        }
        if line.trim_start().starts_with('[') {
            in_gateway = false;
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

/// A bounded probe result: the child is killed at `timeout`, so a wedged
/// `tailscale`/`ssh` can never hang the wizard.
#[derive(Debug)]
struct ProbeOutput {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_bounded(cmd: &mut Command, timeout: Duration) -> Result<ProbeOutput, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;

    // Drain both pipes on their own threads: a full pipe blocks ssh, and
    // the deadline below must not depend on the child's output volume.
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();
    let out_t = thread::spawn(move || read_pipe(out_pipe));
    let err_t = thread::spawn(move || read_pipe(err_pipe));

    let deadline = Instant::now() + timeout;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = out_t.join();
                    let _ = err_t.join();
                    return Err("probe timed out".to_string());
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_t.join();
                let _ = err_t.join();
                return Err(e.to_string());
            }
        }
    };
    Ok(ProbeOutput {
        code,
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
    })
}

fn read_pipe(pipe: Option<impl Read>) -> Vec<u8> {
    let mut buf = Vec::new();
    if let Some(mut p) = pipe {
        let _ = p.read_to_end(&mut buf);
    }
    buf
}

/// One probe with a bounded deadline and a single retry (§3.3). A failed
/// exit is retried too: a transient `tailscale`/ssh failure should not
/// become a screen's final answer.
fn run_probe(cmd: &mut Command, timeout: Duration) -> Result<ProbeOutput, String> {
    let mut last = String::new();
    for attempt in 0..PROBE_ATTEMPTS {
        match run_bounded(cmd, timeout) {
            Ok(out) if out.code == 0 || attempt + 1 == PROBE_ATTEMPTS => return Ok(out),
            Ok(out) => last = format!("exit {}", out.code),
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests;
