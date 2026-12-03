//! The SSH ControlMaster tunnel and the `hermes gateway attach` ticket mint —
//! the port of zeroagent's `Tunnel` (issue #10 §P3).
//!
//! The gateway listens on loopback only, so the WebSocket is reached through
//! an SSH forward. ControlMaster keeps ONE ssh connection carrying both the
//! tunnel and every ticket mint, so a reconnect costs one round trip. Only
//! the `ssh` binary is used — no `russh`, no new dependency.

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::config::GatewayConfig;

/// How long `up()` waits for the forward port to start accepting (zeroagent: 15 s).
const UP_TIMEOUT: Duration = Duration::from_secs(15);
/// Connect timeout for every dial to the forwarded port (zeroagent: 1 s inside
/// `up` and `alive`, 0.5 s in `_drop_master`'s wait).
const PORT_DIAL_TIMEOUT: Duration = Duration::from_secs(1);
/// ConnectTimeout for every ssh session (zeroagent: 8 s).
const SSH_CONNECT_TIMEOUT: u32 = 8;
/// Timeout for a control-path ticket mint (zeroagent: 25 s).
const CTL_TIMEOUT: Duration = Duration::from_secs(25);
/// How long `down()` waits for stale ssh processes before escalating (zeroagent: 0.8 s),
/// and how long `up()`'s failure path waits for a terminating ssh (5 s).
const DOWN_WAIT: Duration = Duration::from_millis(800);
/// How long `_drop_master` waits for the freed port (zeroagent: 5 s).
const DROP_WAIT: Duration = Duration::from_secs(5);

/// One minted single-use WebSocket ticket. The secret string lives only in
/// memory and is carried inside `protocols` — never logged, never persisted.
#[derive(Debug, Clone)]
pub struct Ticket {
    /// The gateway URL rewritten to the forwarded loopback port.
    pub url: String,
    /// The port the gateway itself is serving (from the minted URL, before
    /// the rewrite to the forwarded loopback port).
    pub remote_port: u16,
    /// The subprotocols to offer; one carries the ticket.
    pub protocols: Vec<String>,
    /// The ticket string itself, for scrubbing it out of error text.
    pub secret: String,
}

/// The SSH tunnel + ticket minter.
pub struct Tunnel {
    cfg: GatewayConfig,
    /// The host this master is attached to.
    pub host: Option<String>,
    child: Option<Child>,
    err_path: PathBuf,
    /// The remote port the CURRENT master forwards to. The deployment's
    /// `remote_port` is the initial guess; the gateway's own port is
    /// discovered from every minted ticket (see `reforward`).
    remote: u16,
}

impl Tunnel {
    pub fn new(cfg: GatewayConfig) -> Tunnel {
        let err_path = cfg.ssh_err_path();
        let remote = cfg.remote_port;
        Tunnel {
            cfg,
            host: None,
            child: None,
            err_path,
            remote,
        }
    }

    /// The forward spec for the port the CURRENT master targets.
    fn forward_spec(&self) -> String {
        format!("{}:127.0.0.1:{}", self.cfg.local_port, self.remote)
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.cfg
    }

    /// One ssh command over the ControlMaster control path (zeroagent
    /// `_ctl_ssh`): used for the ticket mint and for closing the master.
    /// Enforced by a deadline like zeroagent's `subprocess.run(timeout=...)`:
    /// on expiry the child is killed and an `Err` comes back.
    fn ctl_ssh(&self, host: &str, remote_cmd: &str, timeout: Duration) -> Result<StdOutErr, String> {
        crate::config::ensure_config_dir();
        let mut cmd = ctl_ssh_command(&self.cfg, host, remote_cmd);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("{}", e))?;

        // Drain both pipes on their own threads: a full pipe blocks ssh, and
        // the deadline below must not depend on the child's output volume.
        let out_pipe = child.stdout.take();
        let err_pipe = child.stderr.take();
        let out_t = thread::spawn(move || {
            out_pipe
                .map(|mut p| {
                    let mut b = Vec::new();
                    let _ = io::Read::read_to_end(&mut p, &mut b);
                    b
                })
                .unwrap_or_default()
        });
        let err_t = thread::spawn(move || {
            err_pipe
                .map(|mut p| {
                    let mut b = Vec::new();
                    let _ = io::Read::read_to_end(&mut p, &mut b);
                    b
                })
                .unwrap_or_default()
        });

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
                        return Err("attach failed: TimeoutExpired".to_string());
                    }
                    thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(format!("attach failed: {}", e)),
            }
        };
        let stdout = String::from_utf8_lossy(&out_t.join().unwrap_or_default()).into_owned();
        let stderr = String::from_utf8_lossy(&err_t.join().unwrap_or_default()).into_owned();
        Ok(StdOutErr { stdout, stderr, code })
    }

    /// PIDs of ssh processes holding OUR control path or forward port
    /// (zeroagent `_stale_pids`). Matching on both the private ControlPath
    /// and the exact `-L` spec keeps this from touching an unrelated ssh.
    pub fn stale_pids(&self) -> Vec<i32> {
        let mut pids = stale_pids_in(Path::new("/proc"), &self.cfg.ssh_ctl, &self.forward_spec(), None);
        pids.retain(|p| Some(*p) != Some(crate::pid()));
        pids
    }

    /// Close a master left by a previous crash so its forward port frees
    /// (zeroagent `_drop_master`).
    fn drop_master(&mut self) {
        let host = self
            .host
            .clone()
            .or_else(|| self.cfg.hosts.first().cloned())
            .unwrap_or_default();
        let _ = drop_master_command(&self.cfg, &host).output();
        for pid in self.stale_pids() {
            crate::signal::kill_term(pid);
        }
        // Wait for the forward port to free before moving on.
        let deadline = Instant::now() + DROP_WAIT;
        while Instant::now() < deadline {
            if !port_open(self.cfg.local_port, Duration::from_millis(500)) {
                break;
            }
            thread::sleep(Duration::from_millis(200));
        }
        let _ = fs::remove_file(&self.cfg.ssh_ctl);
    }

    /// Bring the tunnel up (zeroagent `up`): clean a stale master, then try
    /// every configured host until one forwards. stderr goes to a file, not
    /// a pipe — an undrained PIPE blocks ssh.
    pub fn up(&mut self) -> bool {
        // A configured key the sandbox cannot see fails here with the one
        // action that fixes it, not a raw ssh "No such file or directory".
        if let Some(reason) = missing_key_message(&self.cfg) {
            let _ = fs::write(&self.err_path, format!("{reason}\n"));
            return false;
        }
        self.drop_master();
        crate::config::ensure_config_dir();
        for host in self.cfg.hosts.clone() {
            self.host = Some(host.clone());
            // stderr to a file, not a pipe: an undrained PIPE blocks ssh.
            let err_file = match fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&self.err_path)
            {
                Ok(f) => f,
                Err(_) => match fs::File::create("/dev/null") {
                    Ok(f) => f,
                    Err(_) => return false,
                },
            };
            let mut cmd = master_command(&self.cfg, &host, self.remote);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(err_file));
            let child = cmd.spawn();

            let mut child = match child {
                Ok(c) => c,
                Err(_) => continue,
            };
            let deadline = Instant::now() + UP_TIMEOUT;
            loop {
                // zeroagent trusts the listener only when it is our own live
                // ssh child. This deployment's ssh (OpenSSH 10.x on both the
                // gateway host and the device) has a second lifecycle: with
                // ControlPersist, depending on how it is spawned, ssh forks
                // the master to the background and the parent exits 0 — the
                // forward and the control path keep working without it (the
                // child-alive check alone would read a perfectly good
                // tunnel as dead). So the listener is ours when our child
                // is alive, OR the child has gone but OUR control-path
                // master answers `ssh -O check`.
                if port_open(self.cfg.local_port, PORT_DIAL_TIMEOUT) {
                    if matches!(child.try_wait(), Ok(None)) {
                        self.child = Some(child);
                        return true;
                    }
                    if self.control_master_alive(&host) {
                        self.child = Some(child);
                        return true;
                    }
                    // The port is open but neither our child nor our
                    // control path answers: not ours — fall through.
                }
                if matches!(child.try_wait(), Ok(Some(_))) && !self.control_master_alive(&host) {
                    break; // ssh exited and left no working master
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(250));
            }
            // zeroagent: terminate, wait up to 5 s, then move to the next host.
            terminate_child(&mut child, Duration::from_secs(5));
        }
        false
    }

    /// True when the control-path master THIS tunnel owns answers
    /// `ssh -O check` against the host. `ssh -O check` exits 0 only for a
    /// live master on our private socket path — an unrelated process cannot
    /// sit on it, so this keeps the "only trust our own listener" safety.
    fn control_master_alive(&self, host: &str) -> bool {
        if !Path::new(&self.cfg.ssh_ctl).exists() {
            return false;
        }
        control_check_command(&self.cfg, host)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// True when the tunnel forwards: our own ssh child is running and the
    /// forward accepts (zeroagent `alive`), or the ControlPersist master
    /// detached and answers through the control path (see `up`).
    pub fn alive(&mut self) -> bool {
        let running = match &mut self.child {
            Some(c) => matches!(c.try_wait(), Ok(None)),
            None => false,
        };
        if !port_open(self.cfg.local_port, PORT_DIAL_TIMEOUT) {
            return false;
        }
        if running {
            return true;
        }
        self.host
            .as_deref()
            .map(|h| self.control_master_alive(h))
            .unwrap_or(false)
    }

    /// Re-establish the forward if it died (zeroagent `ensure`); a reconnect
    /// needs the tunnel as much as it needs a fresh ticket.
    pub fn ensure(&mut self) -> bool {
        if self.alive() {
            return true;
        }
        self.up()
    }

    /// Re-aim the forward at `remote` and bring the master back up.
    ///
    /// The gateway serves its WebSocket on a port only `gateway attach`
    /// reveals (the deployment's `remote_port` is a guess that this
    /// deployment's restarts invalidate: the service comes back on a new
    /// ephemeral port). The mint rides the control path, which no -L change
    /// disturbs, so: drop the master, start one forwarding to the
    /// discovered port, and the next mint over the SAME ControlMaster
    /// carries it.
    pub fn reforward(&mut self, remote: u16) -> bool {
        if self.remote == remote && self.alive() {
            return true;
        }
        self.remote = remote;
        self.up()
    }

    /// The remote port the current master forwards to.
    pub fn forwarded_remote(&self) -> u16 {
        self.remote
    }

    /// The tail of the ssh stderr file, for a human-readable "why" (zeroagent `last_error`).
    pub fn last_error(&self) -> String {
        fs::read(&self.err_path)
            .map(|b| {
                let start = b.len().saturating_sub(400);
                String::from_utf8_lossy(&b[start..]).trim().to_string()
            })
            .unwrap_or_default()
    }

    /// Mint one single-use WS ticket over the tunnel's own ControlMaster
    /// (zeroagent `ticket`). Never persisted; never logged. `--start` makes
    /// the gateway come up when none is serving, and a non-zero exit still
    /// carries a JSON verdict worth surfacing.
    pub fn ticket(&self) -> Result<Ticket, String> {
        let host = self
            .host
            .clone()
            .ok_or_else(|| "tunnel not up".to_string())?;
        let cmd = format!("{} gateway attach --start --timeout 60", self.cfg.hermes);
        let out = self.ctl_ssh(&host, &cmd, CTL_TIMEOUT)?;
        let stdout = out.stdout.trim().to_string();
        let info: Value = match serde_json::from_str(&stdout) {
            Ok(v) => v,
            Err(_) => {
                let tail: Vec<&str> = if !out.stderr.trim().is_empty() {
                    out.stderr.trim().lines().collect()
                } else {
                    stdout.lines().collect()
                };
                let last = tail.last().copied().unwrap_or("").chars().take(160).collect::<String>();
                return Err(format!("attach rc={} {}", out.code, last));
            }
        };
        if out.code != 0 {
            let verdict = info
                .get("message")
                .or_else(|| info.get("reason_code"))
                .and_then(|v| v.as_str())
                .unwrap_or("no url")
                .to_string();
            return Err(format!("gateway absent: {}", &verdict[..verdict.len().min(160)]));
        }
        let url = match info.get("url").and_then(|v| v.as_str()) {
            Some(u) if !u.is_empty() => u.to_string(),
            _ => return Err("gateway absent: no url".to_string()),
        };
        let (scheme, hostport, path, query, fragment) = match crate::urlsplit(&url) {
            Some(p) => p,
            None => return Err("bad gateway url".to_string()),
        };
        let original_port: u16 = hostport
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse().ok())
            .unwrap_or(80);
        if scheme != "ws" && scheme != "wss" {
            return Err("bad gateway url".to_string());
        }
        let protocols: Vec<String> = info
            .get("protocols")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|p| p.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        // The ticket rides inside the subprotocol list; that is the only auth
        // channel, so a ticket that is not there is a hard error.
        let secret = info
            .get("ticket")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if !secret.is_empty() && !protocols.iter().any(|p| p.contains(&secret)) {
            return Err("gateway ticket is not carried in the subprotocols".to_string());
        }
        Ok(Ticket {
            remote_port: original_port,
            url: crate::urljoin(
                &scheme,
                &format!("127.0.0.1:{}", self.cfg.local_port),
                &path,
                &query,
                &fragment,
            ),
            protocols,
            secret,
        })
    }

    /// Close the master and leave no ssh behind (zeroagent `down`).
    /// ControlPersist lets the master outlive the child, so stopping that
    /// child alone can strand `ssh -N -L` holding the forward port. This
    /// runs on the hold-Esc exit path, where a slow close invites the
    /// shell's SIGKILL fallback — brief, and no long graceful wait.
    pub fn down(&mut self) {
        if let Some(mut c) = self.child.take() {
            // zeroagent: terminate, wait 0.8 s, then kill.
            terminate_child(&mut c, DOWN_WAIT);
        }
        for pid in self.stale_pids() {
            crate::signal::kill_term(pid);
        }
        let deadline = Instant::now() + DOWN_WAIT;
        while Instant::now() < deadline && !self.stale_pids().is_empty() {
            thread::sleep(Duration::from_millis(50));
        }
        for pid in self.stale_pids() {
            crate::signal::kill_hard(pid);
        }
        let _ = fs::remove_file(&self.cfg.ssh_ctl);
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.down();
    }
}

struct StdOutErr {
    stdout: String,
    stderr: String,
    code: i32,
}

/// SIGTERM then SIGKILL a child, the zeroagent way (`terminate`, a grace
/// window, then `kill`).
fn terminate_child(child: &mut Child, grace: Duration) {
    crate::signal::kill_term(child.id() as i32);
    let deadline = Instant::now() + grace;
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// True when the forwarded port accepts a connection.
pub fn port_open(port: u16, timeout: Duration) -> bool {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    match TcpStream::connect_timeout(&addr, timeout) {
        Ok(s) => {
            drop(s);
            true
        }
        Err(_) => false,
    }
}

/// The stale-pid scan against `/proc` (the caller excludes its own pid).
pub fn stale_pids_matching(ssh_ctl: &str, forward_spec: &str) -> Vec<i32> {
    stale_pids_in(Path::new("/proc"), ssh_ctl, forward_spec, None)
}

/// The scan itself against any `/proc`-shaped tree: an ssh process (basename
/// containing "ssh") whose argv mentions our control path or the exact
/// `-L` forward spec. Testable without a real /proc.
pub fn stale_pids_in(
    proc_root: &Path,
    ssh_ctl: &str,
    forward_spec: &str,
    exclude_pid: Option<i32>,
) -> Vec<i32> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(proc_root) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy().into_owned();
        if !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let pid: i32 = match name.parse() {
            Ok(p) => p,
            Err(_) => continue,
        };
        if Some(pid) == exclude_pid {
            continue;
        }
        let raw = match fs::read(entry.path().join("cmdline")) {
            Ok(b) => b,
            Err(_) => continue, // a vanished or unreadable process
        };
        let parts: Vec<String> = raw
            .split(|b| *b == 0)
            .filter(|p| !p.is_empty())
            .map(|p| String::from_utf8_lossy(p).into_owned())
            .collect();
        let first = match parts.first() {
            Some(f) => f,
            None => continue,
        };
        let base = Path::new(first)
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !base.contains("ssh") {
            continue;
        }
        let joined = parts.join(" ");
        if joined.contains(ssh_ctl) || joined.contains(forward_spec) {
            out.push(pid);
        }
    }
    out
}

/// A configured key that is not there cannot be offered by ssh. In a store
/// launch the sandbox hides `~/.ssh`, so a legacy `~/.ssh/id_ed25519` config
/// fails here with the one action that fixes it (`/setup`), not ssh's raw
/// "No such file or directory". An unsandboxed run with the key present
/// keeps working: only the missing-file case is refused.
fn missing_key_message(cfg: &GatewayConfig) -> Option<String> {
    if cfg.ssh_key == "/dev/null" {
        return None;
    }
    if Path::new(&crate::config::expanduser(&cfg.ssh_key)).exists() {
        return None;
    }
    Some(format!(
        "ssh key {} missing: /setup creates one under ~/.config/tinyhermes",
        cfg.ssh_key
    ))
}

/// The master argv: the forward to the tunnel's CURRENT remote port plus the
/// sandbox-safe base. `reforward` updates `Tunnel::remote` when a ticket
/// reports a port other than the deployment's initial guess, so the master
/// must read that field, not `cfg.remote_port`.
fn master_command(cfg: &GatewayConfig, host: &str, remote: u16) -> Command {
    let mut cmd = Command::new("ssh");
    crate::config::ssh_sandbox_args(&mut cmd);
    identity_args(&mut cmd, cfg);
    cmd.arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg(format!("ConnectTimeout={}", SSH_CONNECT_TIMEOUT))
        .arg("-o")
        .arg("StrictHostKeyChecking=accept-new")
        .arg("-o")
        .arg("ExitOnForwardFailure=yes")
        .arg("-o")
        .arg("ServerAliveInterval=15")
        .arg("-o")
        .arg("ServerAliveCountMax=3")
        .arg("-o")
        .arg("ControlMaster=yes")
        .arg("-o")
        .arg(format!("ControlPath={}", cfg.ssh_ctl))
        .arg("-o")
        .arg("ControlPersist=600")
        .arg("-N")
        .arg("-L")
        .arg(format!("{}:127.0.0.1:{}", cfg.local_port, remote))
        .arg(format!("{}@{}", cfg.user, host));
    cmd
}

/// The control-path command (ticket mint): no new master, same forward.
fn ctl_ssh_command(cfg: &GatewayConfig, host: &str, remote_cmd: &str) -> Command {
    let mut cmd = Command::new("ssh");
    crate::config::ssh_sandbox_args(&mut cmd);
    identity_args(&mut cmd, cfg);
    cmd.arg("-o")
        .arg("BatchMode=yes")
        .arg("-o")
        .arg(format!("ConnectTimeout={}", SSH_CONNECT_TIMEOUT))
        .arg("-o")
        .arg("StrictHostKeyChecking=accept-new")
        .arg("-o")
        .arg("ControlMaster=no")
        .arg("-o")
        .arg(format!("ControlPath={}", cfg.ssh_ctl))
        .arg(format!("{}@{}", cfg.user, host))
        .arg(remote_cmd);
    cmd
}

/// The teardown of a master left on our control path.
fn drop_master_command(cfg: &GatewayConfig, host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    crate::config::ssh_sandbox_args(&mut cmd);
    cmd.arg("-o")
        .arg(format!("ControlPath={}", cfg.ssh_ctl))
        .arg("-O")
        .arg("exit")
        .arg(format!("{}@{}", cfg.user, host));
    cmd
}

/// The liveness check on our own control path.
fn control_check_command(cfg: &GatewayConfig, host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    crate::config::ssh_sandbox_args(&mut cmd);
    cmd.arg("-o")
        .arg(format!("ControlPath={}", cfg.ssh_ctl))
        .arg("-O")
        .arg("check")
        .arg(format!("{}@{}", cfg.user, host));
    cmd
}

/// The identity the saved config means: `/dev/null` + `IdentitiesOnly` for a
/// keyless tailnet, the key path otherwise. A keyless gateway must not have
/// ssh offer the device's default key, or the tunnel would silently need one.
fn identity_args(cmd: &mut Command, cfg: &GatewayConfig) {
    if cfg.ssh_key == "/dev/null" {
        cmd.arg("-i")
            .arg("/dev/null")
            .arg("-o")
            .arg("IdentitiesOnly=yes");
    } else {
        cmd.arg("-i")
            .arg(crate::config::expanduser(&cfg.ssh_key));
    }
}

#[cfg(test)]
mod tests;
