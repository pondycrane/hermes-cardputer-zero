//! The `[gateway]` configuration the tunnel needs, loaded the same way
//! `zeroconf.py` loads it: file candidate paths, then the environment, then
//! the built-in defaults. Nothing secret lives here — the gateway ticket is
//! minted at runtime by `hermes gateway attach` and held in memory only; it
//! is never a config value (issue #10 §4, `config.example.toml`).
//!
//! The parser is a deliberately small TOML subset reader for the one table
//! this crate needs: `key = value` lines (a bare string, an integer, or a
//! list of strings), `#` comments, quoted strings with the common escapes.
//! A config that cannot be read is not fatal: the built-in defaults match
//! the usual LAN setup, exactly as `zeroconf.py` behaves.

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The `[gateway]` section of the deployment config.
#[derive(Debug, Clone, PartialEq)]
pub struct GatewayConfig {
    /// Gateway hosts to try in order (tailnet name first, LAN fallback).
    pub hosts: Vec<String>,
    /// SSH user on the gateway host.
    pub user: String,
    /// The SSH key file used for the tunnel and the ticket mint (`~` expanded).
    pub ssh_key: String,
    /// The `hermes` CLI on the gateway host, as a remote command.
    pub hermes: String,
    /// Local end of the forwarded port.
    pub local_port: u16,
    /// The gateway port on the gateway host (loopback only).
    pub remote_port: u16,
    /// ControlMaster socket path.
    pub ssh_ctl: String,
    /// True when a config source supplied a non-neutral gateway: hosts, user
    /// or hermes differ from the built-in defaults. The client opens the
    /// first-run wizard when this is false (issue #19 §3.1).
    pub configured: bool,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        // Issue #19 §3.5: the neutral first-run defaults. A store install
        // has no gateway host and no user; the wizard fills them in. Ports
        // and the control socket stay the deployment values so an existing
        // config keeps working unchanged.
        GatewayConfig {
            hosts: Vec::new(),
            user: String::new(),
            // Issue #29 §3: the store's launch replaces `~/.ssh` with a
            // tmpfs, so the key this client creates must live under the one
            // directory the sandbox keeps writable. A device that still has
            // the old `~/.ssh/id_ed25519` keeps using it (see `load_from`).
            ssh_key: "~/.config/tinyhermes/id_ed25519".to_string(),
            hermes: "hermes".to_string(),
            local_port: 48630,
            remote_port: 48629,
            ssh_ctl: "/tmp/tinyhermes-ssh.sock".to_string(),
            configured: false,
        }
    }
}

impl GatewayConfig {
    /// The `%d:127.0.0.1:%d` forward spec handed to `ssh -L`.
    pub fn forward_spec(&self) -> String {
        format!("{}:127.0.0.1:{}", self.local_port, self.remote_port)
    }

    /// stderr sink for the ssh master: next to the control socket
    /// (`/tmp/tinyhermes-ssh.err` next to `/tmp/tinyhermes-ssh.sock`).
    pub fn ssh_err_path(&self) -> PathBuf {
        let ctl = Path::new(&self.ssh_ctl);
        let name = ctl
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.ssh_ctl.clone());
        match ctl.parent() {
            Some(dir) => dir.join(format!("{}.err", name.trim_end_matches(".sock"))),
            None => PathBuf::from(format!("{}.err", name.trim_end_matches(".sock"))),
        }
    }

    /// Load with zeroconf.py's precedence: `ZERO_CONFIG` (or an explicit
    /// path) > the deployment config files > the built-in defaults, then the
    /// `ZERO_GATEWAY_*` environment overrides.
    pub fn load() -> GatewayConfig {
        Self::load_from(None)
    }

    /// As [`GatewayConfig::load`], with an explicit config path taking the
    /// place of the `ZERO_CONFIG` candidate.
    pub fn load_from(explicit: Option<&str>) -> GatewayConfig {
        let mut cfg = GatewayConfig::default();
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(p) = explicit {
            candidates.push(PathBuf::from(p));
        }
        if let Ok(p) = env::var("ZERO_CONFIG") {
            if !p.is_empty() {
                candidates.push(PathBuf::from(p));
            }
        }
        if let Some(home) = env::var_os("HOME") {
            candidates.push(
                Path::new(&home).join(".config/tinyhermes/config.toml"),
            );
            // The Python client's deployment file stays readable as a
            // fallback: a device that has it should not need a second file,
            // and P6 retires the client without breaking its config.
            candidates.push(
                Path::new(&home).join(".config/zeroagent/config.toml"),
            );
        }
        candidates.push(PathBuf::from("/etc/tinyhermes/config.toml"));
        candidates.push(PathBuf::from("/etc/zeroagent/config.toml"));

        for cand in candidates {
            if let Ok(text) = fs::read_to_string(&cand) {
                if let Some(section) = parse_gateway_table(&text) {
                    apply_table(&mut cfg, &section);
                    break; // first readable candidate wins, like zeroconf's _candidate_paths
                }
            }
        }
        apply_env(&mut cfg);
        // Issue #29 §3: the default key is the sandbox-legal one, but an
        // unsandboxed deployment that already has `~/.ssh/id_ed25519` keeps
        // working without a reconfigure. Only the untouched default falls
        // back; a key named by the file or the environment is authoritative.
        let default_key = GatewayConfig::default().ssh_key;
        if cfg.ssh_key == default_key && !Path::new(&expanduser(&cfg.ssh_key)).exists() {
            if let Some(home) = env::var_os("HOME") {
                if Path::new(&home).join(".ssh/id_ed25519").exists() {
                    cfg.ssh_key = "~/.ssh/id_ed25519".to_string();
                }
            }
        }
        cfg.configured = !is_neutral(&cfg);
        cfg
    }
}

/// The wizard's notion of "still the built-in defaults": no hosts, no user,
/// and the neutral `hermes` command. A file that only changes ports or the
/// key path is still unconfigured (issue #19 §3.1).
pub fn is_neutral(cfg: &GatewayConfig) -> bool {
    cfg.hosts.is_empty() && cfg.user.is_empty() && cfg.hermes == "hermes"
}

/// The client's own config file: `$ZERO_CONFIG` when set, else
/// `$HOME/.config/tinyhermes/config.toml`. Its parent is the one directory a
/// store install can write (`~/.ssh` is a tmpfs under the sandbox).
pub fn config_path() -> PathBuf {
    if let Ok(p) = env::var("ZERO_CONFIG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    match env::var_os("HOME") {
        Some(home) => Path::new(&home).join(".config/tinyhermes/config.toml"),
        None => PathBuf::from(".config/tinyhermes/config.toml"),
    }
}

/// The directory the client owns: the config file's parent.
pub fn config_dir() -> PathBuf {
    config_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(".config/tinyhermes"))
}

/// The known-hosts file ssh persists under the config dir, not `~/.ssh`.
pub fn known_hosts_path() -> PathBuf {
    config_dir().join("known_hosts")
}

/// Create the config directory (0700) so ssh can write `known_hosts` there
/// before the wizard has saved a config. An existing directory keeps its
/// mode: an explicit `$ZERO_CONFIG` parent (`/tmp`, `$HOME`) belongs to the
/// deployment, matching `setup::tighten_dir`'s rule for that case.
pub fn ensure_config_dir() -> PathBuf {
    let dir = config_dir();
    let existed = dir.exists();
    let _ = fs::create_dir_all(&dir);
    if !existed {
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    dir
}

/// Arguments every ssh call carries so a sandboxed launch works: skip the
/// system and user ssh config (`-F /dev/null`; under `--unshare-user` the
/// root-owned /etc files read back as nobody), and keep host keys in the
/// client's own config directory instead of the hidden `~/.ssh`.
pub fn ssh_sandbox_args(cmd: &mut std::process::Command) {
    cmd.arg("-F")
        .arg("/dev/null")
        .arg("-o")
        .arg(format!("UserKnownHostsFile={}", known_hosts_path().display()))
        .arg("-o")
        .arg("GlobalKnownHostsFile=/dev/null");
}

/// Expand a leading `~` the way the Python layer does ( HOME, then /dev/null silence).
pub fn expanduser(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Ok(home) = env::var("HOME") {
            if !home.is_empty() {
                return Path::new(&home).join(rest).to_string_lossy().into_owned();
            }
        }
    }
    path.to_string()
}

// ── the minimal TOML-subset reader ──────────────────────────────────────────

/// One parsed key: a string, an integer, or a list of strings.
#[derive(Debug, Clone, PartialEq)]
pub enum TomlValue {
    Str(String),
    Int(i64),
    List(Vec<String>),
}

/// Parse the `[gateway]` table out of a config file. Returns `None` when the
/// file has no `[gateway]` table (the caller then tries the next candidate).
pub fn parse_gateway_table(text: &str) -> Option<Vec<(String, TomlValue)>> {
    let mut out: Vec<(String, TomlValue)> = Vec::new();
    let mut in_gateway = false;
    let mut any = false;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            in_gateway = line == "[gateway]";
            continue;
        }
        if !in_gateway {
            continue;
        }
        let (key, rest) = match line.split_once('=') {
            Some(kv) => kv,
            None => continue, // a malformed line is skipped, not fatal
        };
        let key = key.trim().to_string();
        let rest = rest.trim();
        let val = if rest.starts_with('[') {
            // a list of quoted strings, possibly across one line only
            let inner = rest.trim_start_matches('[').trim_end_matches(']');
            TomlValue::List(
                split_list(inner)
                    .into_iter()
                    .filter_map(|s| parse_quoted(s.trim()))
                    .collect(),
            )
        } else if let Some(s) = parse_quoted(rest) {
            TomlValue::Str(s)
        } else if let Ok(i) = rest.parse::<i64>() {
            TomlValue::Int(i)
        } else {
            continue;
        };
        out.push((key, val));
        any = true;
    }
    if any { Some(out) } else { None }
}

pub(crate) fn apply_table(cfg: &mut GatewayConfig, table: &[(String, TomlValue)]) {
    for (key, val) in table {
        match (key.as_str(), val) {
            ("hosts", TomlValue::List(items)) if !items.is_empty() => {
                cfg.hosts = items.clone();
            }
            ("user", TomlValue::Str(s)) => cfg.user = s.clone(),
            ("ssh_key", TomlValue::Str(s)) => cfg.ssh_key = expanduser(s),
            ("hermes", TomlValue::Str(s)) => cfg.hermes = s.clone(),
            ("local_port", TomlValue::Int(i)) if *i >= 1 && *i <= 65535 => {
                cfg.local_port = *i as u16;
            }
            ("remote_port", TomlValue::Int(i)) if *i >= 1 && *i <= 65535 => {
                cfg.remote_port = *i as u16;
            }
            ("ssh_ctl", TomlValue::Str(s)) => cfg.ssh_ctl = s.clone(),
            _ => {}
        }
    }
}

fn apply_env(cfg: &mut GatewayConfig) {
    if let Ok(v) = env::var("ZERO_GATEWAY_HOSTS") {
        let hosts: Vec<String> = v
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if !hosts.is_empty() {
            cfg.hosts = hosts;
        }
    }
    for (env_name, slot) in [
        ("ZERO_GATEWAY_USER", 0),
        ("ZERO_GATEWAY_KEY", 1),
        ("ZERO_HERMES", 2),
    ] {
        if let Ok(v) = env::var(env_name) {
            if !v.is_empty() {
                let v = if env_name == "ZERO_GATEWAY_KEY" {
                    expanduser(&v)
                } else {
                    v
                };
                match slot {
                    0 => cfg.user = v,
                    1 => cfg.ssh_key = v,
                    _ => cfg.hermes = v,
                }
            }
        }
    }
    if let Ok(v) = env::var("ZERO_LOCAL_PORT") {
        if let Ok(i) = v.parse::<u16>() {
            if i >= 1 {
                cfg.local_port = i;
            }
        }
    }
    if let Ok(v) = env::var("ZERO_REMOTE_PORT") {
        if let Ok(i) = v.parse::<u16>() {
            if i >= 1 {
                cfg.remote_port = i;
            }
        }
    }
}

/// Split a list body on top-level commas (no nested lists in this subset).
fn split_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut prev_escape = false;
    for ch in s.chars() {
        if in_str {
            cur.push(ch);
            if ch == '\\' && !prev_escape {
                prev_escape = true;
                continue;
            }
            if ch == '"' && !prev_escape {
                in_str = false;
            }
            prev_escape = false;
        } else {
            match ch {
                '"' => {
                    in_str = true;
                    cur.push(ch);
                }
                ',' => {
                    out.push(cur.clone());
                    cur.clear();
                }
                _ => cur.push(ch),
            }
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur);
    }
    out
}

/// Read one quoted string with the common escapes, or `None` when the text is
/// not a quoted string.
fn parse_quoted(s: &str) -> Option<String> {
    let s = s.trim();
    let body = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests;
