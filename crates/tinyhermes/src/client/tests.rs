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
