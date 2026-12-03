//! The client glue's host-side tests: the control-socket `key` char
//! resolution, the launcher detection's shape, and the render coupling.

use super::*;
use serde_json::json;
use tinyhermes_input::keymap::parse_sym_map;

#[test]
fn ctl_key_resolves_through_the_sym_map_first() {
    // the stock device keymap gives keycode 92 the slash; the builtin layer
    // would give KEY_SLASH '/' too, but the sym layer wins, exactly as the
    // physical path resolves.
    let sym = parse_sym_map("keycode 92 = slash\nkeycode 26 = exclam\n");
    let cmd = ctl_cmd_with_char(json!({"cmd": "key", "value": "KEY_SLASH"}), &sym);
    assert_eq!(cmd["ch"], "/".to_owned(), "{cmd:?}");
    let cmd = ctl_cmd_with_char(json!({"cmd": "key", "value": "key_leftbrace"}), &sym);
    assert_eq!(cmd["ch"], "!".to_owned(), "keycode 26 is a sym key on this device");
    // names that are not sym keys fall back to the builtin layers
    let cmd = ctl_cmd_with_char(json!({"cmd": "key", "value": "KEY_2"}), &sym);
    assert_eq!(cmd["ch"], "2".to_owned());
    // multi-char names type nothing (ENTER, BACKSPACE, …)
    let cmd = ctl_cmd_with_char(json!({"cmd": "key", "value": "KEY_ENTER"}), &sym);
    assert!(cmd["ch"].is_null(), "{cmd:?}");
    // a value-less command stays a no-op
    let cmd = ctl_cmd_with_char(json!({"cmd": "key"}), &sym);
    assert!(cmd["ch"].is_null());
}

#[test]
fn non_key_commands_pass_through_unmarked() {
    let sym = tinyhermes_input::keymap::SymMap::empty();
    let cmd = ctl_cmd_with_char(json!({"cmd": "submit"}), &sym);
    assert!(cmd.get("ch").is_none(), "{cmd:?}");
}

#[test]
fn launcher_refuses_when_a_shell_runs_without_the_fd() {
    // the env-var path is what a grid launch sees; the /proc scan is
    // device-shaped (no gh0st process on a host, so Standalone here).
    assert_eq!(launcher(), Launcher::Standalone);
    assert!(!gh0st_running());
}

#[test]
fn fb_path_prefers_the_shell_env() {
    // LV_ > APPLAUNCH_ > config; the env is the shell's channel and wins.
    static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = ENV.lock().unwrap();
    let dev = DeviceConfig::default();
    std::env::set_var("LV_LINUX_FBDEV_DEVICE", "/dev/fb-shell");
    assert_eq!(fb_path(&dev), "/dev/fb-shell");
    std::env::remove_var("LV_LINUX_FBDEV_DEVICE");
    std::env::set_var("APPLAUNCH_LINUX_FBDEV_DEVICE", "/dev/fb-applaunch");
    assert_eq!(fb_path(&dev), "/dev/fb-applaunch");
    std::env::remove_var("APPLAUNCH_LINUX_FBDEV_DEVICE");
    assert_eq!(fb_path(&dev), dev.fb.clone());
}

#[test]
fn the_wizard_generates_a_0600_key_and_reads_its_public_half() {
    let dir = std::env::temp_dir().join(format!("th-wizard-key-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let key = dir.join("tinyhermes_ed25519");
    let path = key.to_string_lossy().to_string();
    let pubkey = ensure_key(&path).expect("ssh-keygen generates the key");
    assert!(pubkey.starts_with("ssh-ed25519 "), "{pubkey}");
    let mode = std::fs::metadata(&key).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "the private half must be owner-only");
    // a second call is idempotent and reads the same public half.
    assert_eq!(ensure_key(&path).unwrap(), pubkey);
    assert_eq!(read_pubkey(&path), pubkey);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_wizard_key_path_keeps_a_configured_key_that_exists() {
    let dir = std::env::temp_dir().join(format!("th-wizard-path-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("id_ed25519");
    std::fs::write(&key, b"placeholder").unwrap();
    let mut cfg = GatewayConfig::default();
    cfg.ssh_key = key.to_string_lossy().to_string();
    assert_eq!(wizard_key_path(&cfg), cfg.ssh_key);
    cfg.ssh_key = "/dev/null".to_string();
    assert_eq!(wizard_key_path(&cfg), "/dev/null");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_device_without_an_ssh_key_gets_the_config_dir_key() {
    // The store sandbox hides ~/.ssh, so the wizard's own key must live in
    // the config directory; a device that already has the SSH key keeps it.
    let dir = std::env::temp_dir().join(format!("th-key-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(
        existing_key_path_in(&dir),
        "~/.config/tinyhermes/id_ed25519"
    );
    std::fs::create_dir_all(dir.join(".ssh")).unwrap();
    std::fs::write(dir.join(".ssh/id_ed25519"), b"placeholder").unwrap();
    assert_eq!(existing_key_path_in(&dir), "~/.ssh/id_ed25519");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn setup_config_from_seeds_the_shell_user_and_keeps_a_configured_one() {
    // §3.2.4: an empty config user starts as the shell's `$USER`; `$LOGNAME`
    // is the fallback when `$USER` is absent; a configured user is kept.
    let old_user = std::env::var("USER").ok();
    let old_logname = std::env::var("LOGNAME").ok();

    std::env::set_var("USER", "seed-user");
    std::env::set_var("LOGNAME", "login-user");
    let empty = GatewayConfig {
        user: String::new(),
        ..Default::default()
    };
    assert_eq!(setup_config_from(&empty).user, "seed-user");

    let configured = GatewayConfig {
        user: "configured".to_string(),
        ..Default::default()
    };
    assert_eq!(setup_config_from(&configured).user, "configured");

    std::env::remove_var("USER");
    assert_eq!(default_ssh_user(), "login-user");
    std::env::remove_var("LOGNAME");
    assert_eq!(default_ssh_user(), "");

    match old_user {
        Some(v) => std::env::set_var("USER", v),
        None => std::env::remove_var("USER"),
    }
    match old_logname {
        Some(v) => std::env::set_var("LOGNAME", v),
        None => std::env::remove_var("LOGNAME"),
    }
}

#[test]
fn a_keyless_config_keeps_its_marker_and_gets_a_real_fallback_key() {
    // `wizard_key_path` still returns `/dev/null` so the saved config keeps
    // the keyless marker; the ladder's fallback is a real path, never
    // `/dev/null` (the review's dead end).
    let cfg = GatewayConfig {
        ssh_key: "/dev/null".to_string(),
        configured: true,
        ..Default::default()
    };
    let s = setup_for(&cfg, true);
    assert_eq!(s.key_path, "/dev/null");
    assert_eq!(s.config().ssh_key, "/dev/null");
    assert_eq!(s.fallback_key, existing_key_path());
    assert_ne!(s.ensure_key_path(), "/dev/null");
    assert_eq!(s.ensure_key_path(), existing_key_path());
}

#[test]
fn a_keyed_config_keeps_its_existing_key_path() {
    let dir = std::env::temp_dir().join(format!("th-setup-for-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("id_ed25519");
    std::fs::write(&key, b"placeholder").unwrap();
    let cfg = GatewayConfig {
        ssh_key: key.to_string_lossy().to_string(),
        configured: true,
        ..Default::default()
    };
    let s = setup_for(&cfg, false);
    assert_eq!(s.key_path, cfg.ssh_key);
    assert_eq!(s.fallback_key, "");
    assert_eq!(s.ensure_key_path(), cfg.ssh_key);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cancelled_test_run_sends_no_reports() {
    // A restarted test cancels the old run: the forwarding thread must drop
    // its reports instead of racing the new run's slots.
    let (tx, rx) = channel::<Msg>();
    let cancel = Arc::new(AtomicBool::new(true));
    spawn_test(tx, GatewayConfig::default(), 4, cancel, String::new());
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}
