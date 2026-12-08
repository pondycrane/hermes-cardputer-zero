//! The app's own paths: the `[device]` table (panel, keypad, control
//! socket) with `zeroconf.py`'s precedence — environment > config file >
//! built-in defaults — plus where `last_session` lives now and where the
//! Python client kept it (for the one-time adoption).
//!
//! The defaults are TinyHermes' own (`/tmp/tinyhermes.sock`), not the
//! Python client's: the two clients are distinct apps that must never hold
//! each other's sockets. A deployment config (or `ZERO_*` env) can point
//! either way.

use std::env;
use std::path::{Path, PathBuf};

/// The `[device]` section.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceConfig {
    /// The panel device (the shell passes the real path when it spawns us).
    pub fb: String,
    /// The keypad evdev device.
    pub keypad: String,
    /// The control socket, 0600; the pidfile, lock and log live alongside.
    pub ctl_sock: String,
}

impl Default for DeviceConfig {
    fn default() -> Self {
        DeviceConfig {
            fb: "/dev/fb0".to_owned(),
            keypad: "/dev/input/by-path/platform-3f804000.i2c-event".to_owned(),
            ctl_sock: "/tmp/tinyhermes.sock".to_owned(),
        }
    }
}

impl DeviceConfig {
    /// Load with `zeroconf.py`'s precedence: `ZERO_CONFIG` > the deployment
    /// config files > the built-in defaults, then the `ZERO_*` overrides.
    pub fn load() -> DeviceConfig {
        Self::load_from(None)
    }

    /// As [`DeviceConfig::load`], with an explicit path in the candidates.
    pub fn load_from(explicit: Option<&str>) -> DeviceConfig {
        let zero_config = env::var("ZERO_CONFIG").ok().filter(|p| !p.is_empty());
        let home = env::var_os("HOME");
        let candidates = device_candidates(explicit, home.as_deref(), zero_config.as_deref());
        let mut cfg = DeviceConfig::default();
        for (path, legacy_device) in candidates {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Some(section) = parse_device_table(&text) {
                    apply_table(&mut cfg, &section, legacy_device);
                    break; // first readable candidate wins, like zeroconf
                }
            }
        }
        apply_env(&mut cfg);
        cfg
    }
}

/// The config candidate files and what each may set (`legacy_device`):
///
/// - a TinyHermes-scoped file (`false`) sets everything;
/// - the Python deployment's file (`true`) may contribute the **panel and
///   keypad paths** — a device that has it should not need a second file —
///   but never the **control socket**: the two clients are distinct apps
///   that must never hold each other's sockets, and zeroagent's deployed
///   config points its socket at `/tmp/zeroagent.sock`.
///
/// Order is zeroconf's: `ZERO_CONFIG`/explicit path, the TinyHermes file,
/// the legacy deployment file, `/etc`.
fn device_candidates(
    explicit: Option<&str>,
    home: Option<&std::ffi::OsStr>,
    zero_config: Option<&str>,
) -> Vec<(PathBuf, bool)> {
    let mut candidates: Vec<(PathBuf, bool)> = Vec::new();
    if let Some(p) = explicit.or(zero_config) {
        if !p.is_empty() {
            candidates.push((PathBuf::from(p), false));
        }
    }
    if let Some(home) = home {
        candidates.push((Path::new(home).join(".config/tinyhermes/config.toml"), false));
        candidates.push((Path::new(home).join(".config/zeroagent/config.toml"), true));
    }
    candidates.push((PathBuf::from("/etc/tinyhermes/config.toml"), false));
    candidates.push((PathBuf::from("/etc/zeroagent/config.toml"), true));
    candidates
}

/// `~/.config/tinyhermes/last_session` — the store key this client resumes.
pub fn last_session_path() -> PathBuf {
    home().join(".config/tinyhermes/last_session")
}

/// The Python client's file, adopted on first run by
/// [`crate::session::migrate_legacy`].
pub fn legacy_last_session_path() -> PathBuf {
    home().join(".config/zeroagent/last_session")
}

/// The Python client's deployment file, whose `[gateway]` is adopted on
/// first run by `tinyhermes_transport::setup::adopt_legacy_gateway`
/// (issue #29 §4).
pub fn legacy_gateway_path() -> PathBuf {
    home().join(".config/zeroagent/config.toml")
}

/// The single-writer lock, alongside the control socket
/// (`/tmp/tinyhermes.sock.lock`).
pub fn lock_path(ctl_sock: &str) -> String {
    format!("{ctl_sock}.lock")
}

/// The pidfile, alongside the control socket (`/tmp/tinyhermes.pid`): the
/// name is derived from the socket path, so a relocated socket moves it.
pub fn pidfile_path(ctl_sock: &str) -> String {
    let base = ctl_sock.trim_end_matches(".sock");
    format!("{base}.pid")
}

/// The run log, alongside the control socket (`/tmp/tinyhermes.log`).
pub fn log_path(ctl_sock: &str) -> String {
    let base = ctl_sock.trim_end_matches(".sock");
    format!("{base}.log")
}

fn home() -> PathBuf {
    env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/root"))
}

fn apply_env(cfg: &mut DeviceConfig) {
    for (var, slot) in [
        ("ZERO_FB", 0u8),
        ("ZERO_KEYPAD", 1),
        ("ZERO_CTL_SOCK", 2),
    ] {
        if let Ok(v) = env::var(var) {
            if !v.is_empty() {
                match slot {
                    0 => cfg.fb = v,
                    1 => cfg.keypad = v,
                    _ => cfg.ctl_sock = v,
                }
            }
        }
    }
}

fn apply_table(cfg: &mut DeviceConfig, section: &[(String, String)], legacy_device: bool) {
    for (k, v) in section {
        match (k.as_str(), legacy_device) {
            ("fb", _) => cfg.fb = v.clone(),
            ("keypad", _) => cfg.keypad = v.clone(),
            // The Python deployment's socket stays the Python client's.
            ("ctl_sock", false) => cfg.ctl_sock = v.clone(),
            _ => {}
        }
    }
}

/// The `[device]` table of a config file: `key = value` lines, `#`
/// comments, quoted or bare strings — the same subset
/// `tinyhermes_transport::config` reads for `[gateway]`.
fn parse_device_table(text: &str) -> Option<Vec<(String, String)>> {
    let mut section: Option<Vec<(String, String)>> = None;
    let mut current = String::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_owned();
            if current == "device" && section.is_none() {
                section = Some(Vec::new());
            }
            continue;
        }
        if current != "device" {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        section
            .as_mut()
            .expect("current == device implies section")
            .push((k.trim().to_owned(), v.to_owned()));
    }
    section
}

#[cfg(test)]
mod tests;
