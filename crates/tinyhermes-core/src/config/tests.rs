//! The control-socket paths and the single-writer guard.
//!
//! Config precedence is `zeroconf.py`'s: `ZERO_CONFIG`/explicit file, then
//! the deployment config files, then the built-in defaults, then the
//! `ZERO_FB` / `ZERO_KEYPAD` / `ZERO_CTL_SOCK` environment overrides.

use super::*;
use std::fs;
use std::sync::{Mutex, MutexGuard, OnceLock};


/// The sandbox-safe temp base: bazel's `TEST_TMPDIR` (isolated per test
/// action) when present, the system temp dir otherwise.
fn base() -> PathBuf {
    // /tmp: the sandbox allows writes there (the control-socket tests bind
    // in it), and bazel's TEST_TMPDIR turned out to be intermittently
    // unwritable under the linux-sandbox.
    std::env::temp_dir()
}

fn dir() -> PathBuf {
    let d = base().join(format!("tinyhermes-config-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0)));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// `ZERO_*` variables are process-global: every test that writes them holds
/// this, so two `load`s cannot observe each other's leftovers.
fn env_lock() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().unwrap()
}

#[test]
fn defaults_match_the_tinyhermes_paths() {
    let c = DeviceConfig::default();
    assert_eq!(c.fb, "/dev/fb0");
    assert_eq!(c.keypad, "/dev/input/by-path/platform-3f804000.i2c-event");
    assert_eq!(c.ctl_sock, "/tmp/tinyhermes.sock");
    assert_eq!(lock_path("/tmp/tinyhermes.sock"), "/tmp/tinyhermes.sock.lock");
    assert_eq!(pidfile_path("/tmp/tinyhermes.sock"), "/tmp/tinyhermes.pid");
    assert_eq!(log_path("/tmp/tinyhermes.sock"), "/tmp/tinyhermes.log");
    assert_eq!(pidfile_path("/tmp/x.sock"), "/tmp/x.pid");
}

#[test]
fn device_table_is_read_from_the_config_file() {
    let _env = env_lock();
    let d = dir();
    let p = d.join("config.toml");
    fs::write(
        &p,
        "# a config\n[device]\nfb = \"/tmp/fb\"\nkeypad = '/dev/ev'\nctl_sock=/tmp/ctl.sock\n\n[gateway]\nhosts = [\"h\"]\n",
    )
    .unwrap();
    for v in ["ZERO_FB", "ZERO_KEYPAD", "ZERO_CTL_SOCK", "ZERO_CONFIG"] {
        env::remove_var(v);
    }
    // explicit path first, like ZERO_CONFIG would be
    let c = DeviceConfig::load_from(Some(&p.to_string_lossy()));
    assert_eq!(c.fb, "/tmp/fb");
    assert_eq!(c.keypad, "/dev/ev");
    assert_eq!(c.ctl_sock, "/tmp/ctl.sock");
    // the [gateway] table's keys are not device keys
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn env_overrides_win() {
    let _env = env_lock();
    let d = dir();
    let p = d.join("config.toml");
    fs::write(&p, "[device]\nfb = \"/tmp/fromfile\"\nctl_sock = \"/tmp/sockfile\"\n").unwrap();
    env::set_var("ZERO_FB", "/dev/fb9");
    env::set_var("ZERO_CTL_SOCK", "/tmp/sockenv");
    env::remove_var("ZERO_KEYPAD");
    let c = DeviceConfig::load_from(Some(&p.to_string_lossy()));
    assert_eq!(c.fb, "/dev/fb9");
    assert_eq!(c.ctl_sock, "/tmp/sockenv");
    assert_eq!(c.keypad, DeviceConfig::default().keypad);
    for v in ["ZERO_FB", "ZERO_CTL_SOCK", "ZERO_KEYPAD"] {
        env::remove_var(v);
    }
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn a_missing_or_tableless_file_falls_back_to_the_defaults() {
    let _env = env_lock();
    let d = dir();
    for v in ["ZERO_FB", "ZERO_KEYPAD", "ZERO_CTL_SOCK"] {
        env::remove_var(v);
    }
    // a config without a [device] table: the defaults survive
    let p = d.join("config.toml");
    fs::write(&p, "[gateway]\nhosts = [\"h\"]\n").unwrap();
    assert_eq!(DeviceConfig::load_from(Some(&p.to_string_lossy())), DeviceConfig::default());
    // a missing file: the defaults
    assert_eq!(
        DeviceConfig::load_from(Some(&d.join("nope.toml").to_string_lossy())),
        DeviceConfig::default()
    );
    let _ = fs::remove_dir_all(&d);
}

#[test]
fn the_legacy_file_never_supplies_the_socket() {
    // A device that has only the zeroagent deployment file must not inherit
    // the Python client's control socket: the two apps never share one.
    let section = vec![
        ("fb".to_owned(), "/tmp/legacy-fb".to_owned()),
        ("keypad".to_owned(), "/dev/legacy-ev".to_owned()),
        ("ctl_sock".to_owned(), "/tmp/zeroagent.sock".to_owned()),
    ];
    let mut cfg = DeviceConfig::default();
    apply_table(&mut cfg, &section, true);
    assert_eq!(cfg.fb, "/tmp/legacy-fb");
    assert_eq!(cfg.keypad, "/dev/legacy-ev");
    assert_eq!(cfg.ctl_sock, DeviceConfig::default().ctl_sock);
    // a tinyhermes-scoped file (or ZERO_CONFIG) sets everything
    let mut cfg = DeviceConfig::default();
    apply_table(&mut cfg, &section, false);
    assert_eq!(cfg.ctl_sock, "/tmp/zeroagent.sock");
}

#[test]
fn candidate_order_and_legacy_tags() {
    let cands = device_candidates(None, Some("/home/u".as_ref()), Some("/tmp/cfg.toml"));
    assert_eq!(
        cands,
        vec![
            (PathBuf::from("/tmp/cfg.toml"), false),
            (PathBuf::from("/home/u/.config/tinyhermes/config.toml"), false),
            (PathBuf::from("/home/u/.config/zeroagent/config.toml"), true),
            (PathBuf::from("/etc/tinyhermes/config.toml"), false),
            (PathBuf::from("/etc/zeroagent/config.toml"), true),
        ],
        "ZERO_CONFIG takes the explicit slot; the legacy files are tagged"
    );
    // no ZERO_CONFIG: the explicit path first, then the files
    let cands = device_candidates(Some("/tmp/x.toml"), None, None);
    assert_eq!(cands[0], (PathBuf::from("/tmp/x.toml"), false));
    assert!(cands.len() == 3, "/etc is still a candidate: {cands:?}");
}

#[test]
fn paths_follow_the_socket_name() {
    assert_eq!(last_session_path(), home().join(".config/tinyhermes/last_session"));
    assert_eq!(legacy_last_session_path(), home().join(".config/zeroagent/last_session"));
}
