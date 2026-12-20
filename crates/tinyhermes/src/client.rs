//! The real client: the app loop that owns the panel, the keypad, the
//! control socket and the transport — the binary half of P4, with the
//! [`App`] model from `tinyhermes-core` and the [`Link`] implemented over
//! `tinyhermes-transport`'s [`Gateway`].
//!
//! Shape (zeroagent's `run` + `main`, threaded where Python was async):
//!
//! - the **loop thread** owns the [`App`]: it drains one combined event
//!   channel (gateway events, control commands, keypad actions), renders
//!   at most 10 Hz when something changed, and blinks at 2 Hz;
//! - a **keypad thread** reads evdev (never grabbed) and resolves
//!   [`Action`]s; in standalone mode it owns the held-Esc exit;
//! - a **shell link thread** says `hello 2` on the gh0st shell's socket and
//!   forwards its `pause`/`resume`/`redraw` (see [`crate::shell`]);
//! - a **control thread** accepts on `/tmp/tinyhermes.sock` (0600) and
//!   applies one JSON command per line;
//! - the **reconnect thread** mints and dials with the 2→30 s backoff, and
//!   a single-instance `flock` keeps a second panel writer out.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use tinyhermes_core::app::{App as Model, Link, Reply, State};
use tinyhermes_core::config::{
    legacy_gateway_path, log_path, lock_path, pidfile_path, DeviceConfig,
};
use tinyhermes_core::control::{log_line, InstanceLock};
use tinyhermes_core::session::migrate_legacy;
use tinyhermes_core::setup::{
    Action as SetupAction, Credential, Event as SetupEventCore, Setup, SetupConfig, Tailnet,
};
use tinyhermes_input::chords::{Action, Tracker, ESC_HOLD_MS};
use tinyhermes_input::keymap::{keymap_path, load_sym_map, SymMap};
use tinyhermes_input::reader::Reader;
use tinyhermes_input::signals;
use tinyhermes_panel::canvas::Canvas;
use tinyhermes_panel::font::FontStore;
use tinyhermes_panel::screen::Screen;
use tinyhermes_panel::theme;
use tinyhermes_panel::{PANEL_H, PANEL_W};
use tinyhermes_transport::config::expanduser;
use tinyhermes_transport::setup::{
    adopt_legacy_gateway, config_path, probe_ssh, run_test_cancellable, tailnet_status, write_config,
    TailnetInfo, TestReport,
};
use tinyhermes_transport::{Event, Gateway, GatewayConfig, Reconnect, Tunnel};

use crate::render::{body_row_count, draw, input_row_count, lines, picker_lines};
use crate::setup_render::{draw_setup, setup_lines};
use crate::shell::ShellLink;

/// Render coalescing cap (`FRAME_HZ` = 10).
const FRAME_PERIOD: Duration = Duration::from_millis(100);
/// The loop's wait quantum (Python's `asyncio.wait_for(..., 0.25)`), which
/// is also the 2 Hz blink's granularity.
const LOOP_TICK: Duration = Duration::from_millis(250);

/// What one channel delivers to the loop thread.
pub enum Msg {
    Gw(Event),
    Ctl(Value),
    Key(Action),
    /// A message from the gh0st shell link: its verb, and its first
    /// argument when it carries one.
    Shell(String, Option<String>),
    /// The keypad thread noticed the held-Esc exit (standalone mode).
    Quit(String),
    /// An asynchronous result for the setup wizard.
    Setup(SetupEvent),
}

/// A setup wizard's asynchronous result (the probes and the writer run on
/// helper threads so the panel never blocks on ssh).
pub enum SetupEvent {
    Tailnet(TailnetInfo),
    KeyReady { path: String, pubkey: String },
    KeyFailed(String),
    Credential {
        ok: bool,
        detail: String,
        keyless: bool,
    },
    Test {
        /// The run the report belongs to (see `Setup::run_gen`).
        gen: u64,
        report: TestReport,
    },
}

/// The transport half of [`Link`]: the real [`Gateway`], plus the reconnect
/// loop handle and the shared `last_session` id the loop re-reads (so a
/// drop after /new reattaches the new session, not the old one).
pub struct Glue {
    gw: Gateway,
    tunnel: Arc<Mutex<Tunnel>>,
    last: Arc<Mutex<Option<String>>>,
    reconnect: Mutex<Option<Reconnect>>,
    tx: Sender<Msg>,
}

impl Glue {
    pub fn new(
        gw: Gateway,
        tunnel: Arc<Mutex<Tunnel>>,
        last: Arc<Mutex<Option<String>>>,
        tx: Sender<Msg>,
    ) -> Glue {
        Glue { gw, tunnel, last, reconnect: Mutex::new(None), tx }
    }

    pub fn gw(&self) -> &Gateway {
        &self.gw
    }
}

impl Link for Glue {
    fn call(&mut self, method: &str, params: Value) -> Option<u64> {
        self.gw.call(method, params)
    }

    fn call_armed(&mut self, method: &str, params: Value, kind: &str) -> Option<u64> {
        self.gw.call_armed(method, params, kind, None)
    }

    fn respond(&mut self, req_id: u64, result: Value) -> bool {
        self.gw.respond(req_id, result)
    }

    fn respond_err(&mut self, req_id: u64, code: i64, message: &str) -> bool {
        self.gw.respond_err(req_id, code, message)
    }

    fn set_session(&mut self, sid: Option<String>, stored_sid: Option<String>, ready: bool) {
        self.gw.set_session(sid, stored_sid, ready);
        *self.last.lock().unwrap() = read_last_file();
    }

    fn forget(&mut self) {
        self.gw.forget();
    }

    fn close(&mut self) {
        self.gw.close();
    }

    fn reconnect(&mut self) {
        // Started at most once, however many close frames arrive.
        let mut slot = self.reconnect.lock().unwrap();
        let running = slot.as_ref().map(|r| r.is_running()).unwrap_or(false);
        if running {
            return;
        }
        let events = self.gw.event_sender();
        *slot = Some(Reconnect::spawn(
            self.tunnel.clone(),
            self.gw.clone(),
            self.last.clone(),
            events,
        ));
    }

    fn quit(&mut self) {
        let _ = self.tx.send(Msg::Quit("quit".to_owned()));
    }
}

fn read_last_file() -> Option<String> {
    tinyhermes_core::session::read_last_session(
        &tinyhermes_core::config::last_session_path(),
    )
}

/// The transport reply → the model's reply (same shapes).
fn core_reply(r: tinyhermes_transport::Reply) -> Reply {
    match r {
        tinyhermes_transport::Reply::Result(v) => Reply::Result(v),
        tinyhermes_transport::Reply::Error { code, message } => Reply::Error { code, message },
    }
}

/// Whether a gh0st shell process exists (`zeroagent`'s `gh0st_running`).
pub fn gh0st_running() -> bool {
    let Ok(dir) = std::fs::read_dir("/proc") else { return false };
    for entry in dir.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if let Ok(comm) = std::fs::read_to_string(format!("/proc/{name}/comm")) {
            if comm.trim() == "gh0st" {
                return true;
            }
        }
    }
    false
}

/// `zeroagent`'s `launched_by_gh0st`: [`Launcher::Grid`] when the shell
/// spawned us (it passes `GH0ST_SHELL_FD`), [`Launcher::Refuse`] when one
/// runs without having spawned us — a refusal, not a mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launcher {
    Grid,
    Refuse,
    Standalone,
}

pub fn launcher() -> Launcher {
    if std::env::var_os("GH0ST_SHELL_FD").is_some() {
        Launcher::Grid
    } else if gh0st_running() {
        Launcher::Refuse
    } else {
        Launcher::Standalone
    }
}

/// The panel path: what the shell tells us first (its env channel wins over
/// a config file), then `ZERO_FB` via the config, then `/dev/fb0`.
pub fn fb_path(dev: &DeviceConfig) -> String {
    std::env::var("LV_LINUX_FBDEV_DEVICE")
        .or_else(|_| std::env::var("APPLAUNCH_LINUX_FBDEV_DEVICE"))
        .unwrap_or_else(|_| dev.fb.clone())
}

struct Args {
    fb: Option<String>,
    map: Option<String>,
    keypad: Vec<String>,
    ctl_sock: Option<String>,
}

fn parse_args() -> Args {
    let mut a = Args { fb: None, map: None, keypad: vec![], ctl_sock: None };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--fb" => a.fb = it.next(),
            "--map" => a.map = it.next(),
            "--keypad" => {
                if let Some(p) = it.next() {
                    a.keypad.push(p)
                }
            }
            "--ctl-sock" => a.ctl_sock = it.next(),
            other => {
                eprintln!("tinyhermes: unknown argument {other}");
                eprintln!(
                    "usage: tinyhermes [--fb PATH] [--map PATH] [--keypad PATH]… [--ctl-sock PATH]"
                );
                std::process::exit(2);
            }
        }
    }
    a
}

/// `zeroagent`'s `main` + `run`: everything above the model. Returns the
/// process exit code.
pub fn run() -> i32 {
    let mut metrics = Metrics::from_env();
    let args = parse_args();
    let dev = DeviceConfig::load();
    // Adopt the previous client's gateway before deciding `configured`, so a
    // store build recovers what the device has been using (issue #29 §4).
    let carry_over = adopt_legacy_gateway(&config_path(), &legacy_gateway_path());
    let mut gw_cfg = GatewayConfig::load();

    // Adopt the Python client's last_session on first run, then read ours.
    migrate_legacy(
        &tinyhermes_core::config::legacy_last_session_path(),
        &tinyhermes_core::config::last_session_path(),
    );
    let last = read_last_file();

    let log = log_path(&dev.ctl_sock);
    let ctl_sock = args
        .ctl_sock
        .clone()
        .unwrap_or_else(|| std::env::var("ZERO_CTL_SOCK").unwrap_or_else(|_| dev.ctl_sock.clone()));

    // ── the panel ──────────────────────────────────────────────────────
    let fonts = FontStore::load();
    for n in &fonts.notes {
        log_line(&log, &format!("font: {n}"));
    }
    let fb = args.fb.clone().unwrap_or_else(|| fb_path(&dev));
    let mut screen = match Screen::open_path(&fb) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("tinyhermes: cannot open the panel {fb}: {e}");
            return 1;
        }
    };
    let mut canvas = Canvas::filled(PANEL_W as usize, PANEL_H as usize, theme::BG);

    // ── guards before the app touches anything else ────────────────────
    let grid = launcher();
    // Claim the shell link before anything paints: saying `hello` on it is
    // what stops the shell treating this app as stock and painting the grid
    // over it (see `shell`).
    let shell_link = ShellLink::from_env().map(Arc::new);
    match grid {
        Launcher::Refuse => {
            eprintln!(
                "tinyhermes: gh0st is running; launch TinyHermes from the grid, \
                 or stop APPLaunch.service first"
            );
            return 1;
        }
        Launcher::Grid => match &shell_link {
            Some(_) => log_line(&log, "launch: gh0st grid (shell link up)"),
            None => log_line(
                &log,
                "launch: gh0st grid but GH0ST_SHELL_FD is not a usable fd — \
                 the shell will keep painting the panel",
            ),
        },
        Launcher::Standalone => log_line(&log, "launch: standalone"),
    }
    let lock = match InstanceLock::acquire(&lock_path(&ctl_sock)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let pidfile = pidfile_path(&ctl_sock);
    let _ = std::fs::write(&pidfile, format!("{}\n", std::process::id()));
    // zeroagent's 0177 umask around the bind: the socket is private from
    // the instant it exists. No thread exists yet, so the process-global
    // umask is safe here (Control::open itself never touches it).
    let control = {
        let old = unsafe { libc::umask(0o177) };
        let opened = tinyhermes_core::control::Control::open(&ctl_sock);
        unsafe { libc::umask(old) };
        match opened {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("tinyhermes: control socket {ctl_sock}: {e}");
                return 1;
            }
        }
    };

    // ── the model and its channels ─────────────────────────────────────
    let (tx, rx): (Sender<Msg>, Receiver<Msg>) = channel();
    let (gw, gw_rx) = Gateway::new();
    let tunnel = Arc::new(Mutex::new(Tunnel::new(gw_cfg.clone())));
    let last_shared = Arc::new(Mutex::new(last.clone()));
    let mut glue = Glue::new(gw.clone(), tunnel.clone(), last_shared.clone(), tx.clone());
    let mut model = Model::new(tinyhermes_core::config::last_session_path());
    // The startup resume-check target: the file's store key, if any.
    model.resume_check = last.clone();

    // First run: the wizard owns the panel until a config exists, and it
    // must not start the tunnel (issue #19 §3.6). The tailnet probe starts
    // now so the welcome screen already has its state.
    let mut setup: Option<Setup> = if gw_cfg.configured {
        None
    } else {
        let mut s = setup_for(&gw_cfg, false);
        s.carry_over = carry_over.clone();
        spawn_tailnet(tx.clone());
        Some(s)
    };
    // The connectivity test's in-flight run, if any: a restart cancels it so
    // it cannot keep probing (or tear down the new run's tunnel).
    let mut test_cancel: Option<Arc<AtomicBool>> = None;

    // First paint, then bring the gateway up in the background (Python
    // renders before tunnel.up, so the panel never sits dark).
    let (render, flush) = match &setup {
        Some(s) => render_setup_frame(&mut canvas, s, &fonts, &mut screen, true),
        None => render_frame(&mut canvas, &mut model, &fonts, &mut screen, true),
    };
    let first = metrics.start.elapsed();
    metrics.note_first(first);
    metrics.note_frame(first, render, flush);
    if setup.is_none() {
        glue.reconnect();
    }

    // ── the keypad thread ──────────────────────────────────────────────
    let key_tx = tx.clone();
    let keypad_paths: Vec<String> = if args.keypad.is_empty() {
        tinyhermes_input::reader::scan_keypads()
    } else {
        args.keypad.clone()
    };
    let sym = load_sym_map(&keymap_path(args.map.as_deref()));
    let ctl_sym_sym = sym.clone();
    let keypad_handle = std::thread::Builder::new()
        .name("keypad".into())
        .spawn(move || keypad_loop(keypad_paths, sym, key_tx, grid == Launcher::Grid));

    // ── the shell link thread ──────────────────────────────────────────
    // `hello` goes out here, before the loop starts painting, so the shell
    // has handed the panel over by the time the first frame lands.
    let shell_handle = shell_link.as_ref().map(|link| {
        let link = Arc::clone(link);
        let tx = tx.clone();
        std::thread::Builder::new()
            .name("shell".into())
            .spawn(move || shell_loop(link, tx))
            .expect("the shell link thread")
    });

    // ── the control thread ─────────────────────────────────────────────
    let ctl_tx = tx.clone();
    let ctl_sym = ctl_sym_sym;
    let ctl_handle = std::thread::Builder::new()
        .name("control".into())
        .spawn(move || {
            let control = control.expect("the control socket was opened above");
            loop {
            for cmd in control.read_commands() {
                // `key` is resolved here, not at the call site: the control
                // path must see the same sym layer the physical keys do
                // (zeroagent's `key()` resolves in the app; here the app
                // model has no device map, so the socket thread carries it).
                if ctl_tx.send(Msg::Ctl(ctl_cmd_with_char(cmd, &ctl_sym))).is_err() {
                    return;
                }
            }
            }
        });

    // ── the gateway event pump ─────────────────────────────────────────
    let pump_tx = tx.clone();
    let pump_handle = std::thread::Builder::new()
        .name("gateway-events".into())
        .spawn(move || {
            for ev in gw_rx {
                if pump_tx.send(Msg::Gw(ev)).is_err() {
                    return;
                }
            }
        });

    // ── the loop ───────────────────────────────────────────────────────
    let term = signals::install();
    let mut dirty = true;
    let mut last_render = Instant::now() - FRAME_PERIOD;
    let mut last_tick = blink_tick();
    let mut exit_note = String::new();
    // The shell put us behind: draw nothing and answer `paused`, as the
    // link contract requires. `full` forces a whole-panel repaint, which
    // `resume` needs because the shell owns the panel while we are behind.
    let mut paused = false;
    let mut full = false;
    loop {
        if term.load(Ordering::SeqCst) {
            exit_note = "SIGTERM — exiting".to_owned();
            model.stop = true;
        }
        if model.stop {
            break;
        }
        let mut setup_exit = SetupExit::Stay;
        match rx.recv_timeout(LOOP_TICK) {
            Ok(Msg::Gw(ev)) => {
                apply_event(&mut model, &mut glue, ev, &log);
                dirty = true;
            }
            Ok(Msg::Setup(ev)) => {
                if let Some(s) = setup.as_mut() {
                    let a = apply_setup_event(s, ev);
                    setup_exit =
                        setup_action(a, s, &tx, &mut gw_cfg, &tunnel, &mut glue, &log, &mut test_cancel);
                }
                dirty = true;
            }
            Ok(Msg::Ctl(cmd)) => {
                if let Some(s) = setup.as_mut() {
                    if cmd.get("cmd").and_then(Value::as_str) == Some("quit") {
                        model.stop = true;
                    } else {
                        let a = wizard_ctl(s, &cmd);
                        setup_exit =
                            setup_action(a, s, &tx, &mut gw_cfg, &tunnel, &mut glue, &log, &mut test_cancel);
                    }
                } else {
                    model.ctl_cmd(&cmd, &mut glue);
                }
                dirty = true;
            }
            Ok(Msg::Key(a)) => {
                if let Some(s) = setup.as_mut() {
                    if matches!(a, Action::Quit) {
                        model.note("quit (Ctrl+C)");
                        model.stop = true;
                    } else {
                        let act = setup_key(s, a);
                        setup_exit =
                            setup_action(act, s, &tx, &mut gw_cfg, &tunnel, &mut glue, &log, &mut test_cancel);
                    }
                } else {
                    apply_action(&mut model, a, &mut glue);
                }
                dirty = true;
            }
            Ok(Msg::Shell(verb, _arg)) => match verb.as_str() {
                "pause" => {
                    if let Some(l) = &shell_link {
                        l.send(&["paused"]);
                    }
                    paused = true;
                    dirty = false;
                    log_line(&log, "shell: pause");
                }
                "resume" => {
                    paused = false;
                    dirty = true;
                    full = true;
                    log_line(&log, "shell: resume");
                }
                "redraw" => {
                    dirty = true;
                    full = true;
                }
                "hello" => {}
                other => log_line(&log, &format!("shell: {other}")),
            },
            Ok(Msg::Quit(why)) => {
                exit_note = why;
                model.stop = true;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if setup_exit != SetupExit::Stay {
            if let Some(c) = test_cancel.take() {
                c.store(true, Ordering::SeqCst);
            }
            setup = None;
            // Saved installs a new gateway path; Chat cancels but the chat's
            // tunnel must be live again (a `/setup` over a connected chat
            // closed it). `reconnect` is a no-op when the gateway is ready.
            glue.reconnect();
            dirty = true;
            full = true;
        }
        // `/setup` or the dead state's `s` asks for the wizard over the chat.
        if model.setup_requested {
            model.setup_requested = false;
            if let Some(c) = test_cancel.take() {
                c.store(true, Ordering::SeqCst);
            }
            let mut s = setup_for(&gw_cfg, true);
            s.carry_over = carry_over.clone();
            if gw_cfg.ssh_key == "/dev/null" {
                s.credential = Credential::Keyless;
                s.credential_ok = Some(true);
                s.credential_detail = "tailscale ssh (keyless)".to_string();
                s.tried_keyless = true;
            }
            setup = Some(s);
            spawn_tailnet(tx.clone());
            dirty = true;
            full = true;
        }
        // The picker's filter re-issues session.list once typing pauses
        // (issue #38); a request already in flight blocks a second one, so a
        // keystroke burst is one request and replies cannot reorder.
        if !paused {
            model.poll_picker_filter(&mut glue);
        }
        if !paused {
            let tick = blink_tick();
            if tick != last_tick {
                last_tick = tick;
                dirty = true;
            }
        }
        if dirty && !paused && last_render.elapsed() >= FRAME_PERIOD {
            let (render, flush) = match &setup {
                Some(s) => render_setup_frame(&mut canvas, s, &fonts, &mut screen, full),
                None => render_frame(&mut canvas, &mut model, &fonts, &mut screen, full),
            };
            metrics.note_frame(render + flush, render, flush);
            last_render = Instant::now();
            dirty = false;
            full = false;
        }
    }

    metrics.finish();

    // ── teardown (zeroagent's `finally`) ───────────────────────────────
    log_line(&log, &exit_note);
    glue.close();
    drop(glue);
    drop(pump_handle);
    drop(keypad_handle);
    drop(ctl_handle);
    drop(shell_handle);
    let _ = std::fs::remove_file(&pidfile);
    // the control thread owns the listener; unlink the path so the next
    // start binds fresh
    let _ = std::fs::remove_file(&ctl_sock);
    drop(lock);
    // leaving the SSH master behind strands the forward port; zeroagent's
    // `tunnel.down()` runs on every clean exit
    tunnel.lock().unwrap().down();
    0
}

/// Enrich `{"cmd":"key","value":"KEY_X"}` with the char the device layers
/// give that name, so the model's `key()` sees what the physical path sees.
fn ctl_cmd_with_char(mut cmd: Value, sym: &SymMap) -> Value {
    if cmd.get("cmd").and_then(Value::as_str) == Some("key") {
        let name = cmd
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_uppercase();
        // SYM-first precedence, then the builtin layers unshifted: the
        // control socket has no held-shift state.
        let ch = sym.char_for_name(&name).or_else(|| {
            tinyhermes_input::keys::char_for(&name, false)
        });
        if let Some(obj) = cmd.as_object_mut() {
            obj.insert("ch".to_owned(), Value::from(ch.map(|c| c.to_string())));
        }
    }
    cmd
}

fn blink_tick() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64 / 500)
        .unwrap_or(0)
}

/// One gateway event into the model.
fn apply_event(model: &mut Model, glue: &mut Glue, ev: Event, log: &str) {
    match ev {
        Event::Connected => model.on_connected(),
        Event::Response { id: _, method, kind, reply } => {
            model.on_response(&method, kind.as_deref(), &core_reply(reply), glue)
        }
        Event::GatewayEvent { kind, params } => model.on_gateway_event(&kind, &params, glue),
        Event::ServerRequest { id, method, params } => {
            model.on_server_request(id, &method, &params, glue)
        }
        Event::Timeout { kind, payload: _ } => model.on_timeout(&kind, glue),
        Event::SendFail(text) => {
            let secret = glue.gw().ticket_secret();
            model.on_sendfail(&tinyhermes_transport::scrub(&text, secret.as_deref()), glue)
        }
        Event::Closed(err) => {
            let secret = glue.gw().ticket_secret();
            let err = err.map(|e| tinyhermes_transport::scrub(&e, secret.as_deref()));
            model.on_closed(err.as_deref(), glue)
        }
        Event::ReconnectFailed { attempt: _, reason } => {
            log_line(log, &format!("reconnect failed: {reason}"));
            model.on_reconnect_failed(&reason)
        }
        Event::Reconnected => {}
        Event::Note { text, err } => {
            if err {
                model.note_err(&text)
            } else {
                model.note(&text)
            }
        }
    }
}

/// One keypad action into the model (`zeroagent`'s `on_keys` + `key`).
fn apply_action(model: &mut Model, a: Action, glue: &mut Glue) {
    match a {
        Action::Char(c) => model.key("", Some(c), glue),
        Action::Enter => model.key("KEY_ENTER", None, glue),
        Action::Backspace => model.key("KEY_BACKSPACE", None, glue),
        Action::Up => model.key("KEY_UP", None, glue),
        Action::Down => model.key("KEY_DOWN", None, glue),
        Action::PageUp => model.key("KEY_PAGEUP", None, glue),
        Action::PageDown => model.key("KEY_PAGEDOWN", None, glue),
        Action::Home => model.key("KEY_HOME", None, glue),
        Action::End => model.key("KEY_END", None, glue),
        Action::Left | Action::Right => {}
        Action::Tab => model.key("KEY_TAB", None, glue),
        Action::ShiftTab => model.key("KEY_SHIFT_TAB", None, glue),
        Action::Esc => model.key("KEY_ESC", None, glue),
        Action::Quit => {
            model.note("quit (Ctrl+C)");
            model.stop = true;
        }
    }
}

// ── the setup wizard's driver ──────────────────────────────────────────
/// Where the wizard goes after an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SetupExit {
    Stay,
    Saved,
    Chat,
}

fn core_tailnet(t: TailnetInfo) -> Tailnet {
    use tinyhermes_core::setup::Peer as CorePeer;
    use tinyhermes_transport::setup::Peer as WirePeer;
    fn peer(p: WirePeer) -> CorePeer {
        CorePeer {
            host_name: p.host_name,
            os: p.os,
            online: p.online,
            dns_name: p.dns_name,
        }
    }
    match t {
        TailnetInfo::Running { name, peers } => Tailnet::Running {
            name,
            peers: peers.into_iter().map(peer).collect(),
        },
        TailnetInfo::NeedsLogin { auth_url } => Tailnet::NeedsLogin { auth_url },
        TailnetInfo::Stopped { state } => Tailnet::Stopped { state },
        TailnetInfo::Unavailable { detail } => Tailnet::Unavailable { detail },
    }
}

fn core_step(s: tinyhermes_transport::setup::TestStep) -> tinyhermes_core::setup::TestStep {
    use tinyhermes_core::setup::TestStep as Core;
    use tinyhermes_transport::setup::TestStep as Wire;
    match s {
        Wire::Ssh => Core::Ssh,
        Wire::Hermes => Core::Hermes,
        Wire::Attach => Core::Attach,
        Wire::Ws => Core::Ws,
    }
}

fn apply_setup_event(s: &mut Setup, e: SetupEvent) -> SetupAction {
    match e {
        SetupEvent::Tailnet(t) => s.apply(SetupEventCore::Tailnet(core_tailnet(t))),
        SetupEvent::KeyReady { path, pubkey } => {
            s.apply(SetupEventCore::KeyReady { path, pubkey })
        }
        SetupEvent::KeyFailed(e) => s.apply(SetupEventCore::KeyFailed(e)),
        SetupEvent::Credential {
            ok,
            detail,
            keyless,
        } => s.apply(SetupEventCore::Credential {
            ok,
            detail,
            keyless,
        }),
        SetupEvent::Test { gen, report: r } => s.apply(SetupEventCore::Test {
            gen,
            step: core_step(r.step),
            result: tinyhermes_core::setup::TestResult {
                ok: r.ok,
                detail: r.detail,
                fix: r.fix,
                resolved: r.resolved,
            },
        }),
    }
}

fn setup_key(s: &mut Setup, a: Action) -> SetupAction {
    match a {
        Action::Char(c) => s.key("", Some(c)),
        Action::Enter => s.key("KEY_ENTER", None),
        Action::Backspace => s.key("KEY_BACKSPACE", None),
        Action::Up => s.key("KEY_UP", None),
        Action::Down => s.key("KEY_DOWN", None),
        // #21 added paging for the transcript; the wizard's own scrolling
        // (the credential screen's pubkey view) is one row at a time, so
        // a page key steps it by one rather than falling through.
        Action::PageUp => s.key("KEY_UP", None),
        Action::PageDown => s.key("KEY_DOWN", None),
        Action::Tab => s.key("KEY_TAB", None),
        Action::ShiftTab => s.key("KEY_TAB", None),
        Action::Esc => s.key("KEY_ESC", None),
        Action::Left | Action::Right | Action::Home | Action::End | Action::Quit => {
            SetupAction::None
        }
    }
}

/// The control socket's wizard commands: `text` appends, `submit` enters,
/// `key` presses a named key.
fn wizard_ctl(s: &mut Setup, cmd: &Value) -> SetupAction {
    let c = cmd.get("cmd").and_then(Value::as_str).unwrap_or_default();
    match c {
        "key" => {
            let name = cmd
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_uppercase();
            let ch = cmd
                .get("ch")
                .and_then(Value::as_str)
                .and_then(|s| s.chars().next());
            s.key(&name, ch)
        }
        "text" => {
            let text = cmd.get("value").and_then(Value::as_str).unwrap_or_default();
            for ch in text.chars() {
                s.key("", Some(ch));
            }
            SetupAction::None
        }
        "submit" => s.key("KEY_ENTER", None),
        _ => SetupAction::None,
    }
}

/// The ssh user the wizard starts with when the config has none: the same
/// `$USER` the shell shows (§3.2.4). Editable on the User screen.
fn default_ssh_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_default()
}

fn setup_config_from(c: &GatewayConfig) -> SetupConfig {
    SetupConfig {
        hosts: c.hosts.clone(),
        user: if c.user.trim().is_empty() {
            default_ssh_user()
        } else {
            c.user.clone()
        },
        ssh_key: c.ssh_key.clone(),
        hermes: c.hermes.clone(),
    }
}

/// Give the wizard the config path and mode Done must show (§3.2.8): the
/// file the writer will replace, and its current mode when it exists.
fn prime_config_view(s: &mut Setup) {
    let path = config_path();
    s.config_path = path.display().to_string();
    s.config_mode = std::fs::metadata(&path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777);
}

/// The wizard's fields plus the deployment's ports and socket path: the
/// wizard does not edit those, so it keeps what the loaded config had.
fn gateway_config_from(c: &SetupConfig, base: &GatewayConfig) -> GatewayConfig {
    GatewayConfig {
        hosts: c.hosts.clone(),
        user: c.user.clone(),
        ssh_key: c.ssh_key.clone(),
        hermes: c.hermes.clone(),
        local_port: base.local_port,
        remote_port: base.remote_port,
        ssh_ctl: base.ssh_ctl.clone(),
        configured: true,
    }
}

/// Prefer the device's existing `~/.ssh/id_ed25519` (the credential ladder's
/// first rung, still valid unsandboxed); only a device without one gets the
/// wizard's own key. That key lives under the config dir, not `~/.ssh`: a
/// store launch replaces `~/.ssh` with a tmpfs, so a key there is invisible.
fn existing_key_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    existing_key_path_in(Path::new(&home))
}

/// The key path for a given home, so the test does not have to mutate the
/// process-wide `$HOME` other tests read.
fn existing_key_path_in(home: &Path) -> String {
    if home.join(".ssh/id_ed25519").exists() {
        "~/.ssh/id_ed25519".to_string()
    } else {
        "~/.config/tinyhermes/id_ed25519".to_string()
    }
}

/// The key path the wizard should show: the configured one when it exists,
/// the device's existing `id_ed25519` when it does not, else the wizard's
/// own path.
fn wizard_key_path(c: &GatewayConfig) -> String {
    if c.ssh_key == "/dev/null" {
        return c.ssh_key.clone();
    }
    if Path::new(&expanduser(&c.ssh_key)).exists() {
        c.ssh_key.clone()
    } else {
        existing_key_path()
    }
}

/// The wizard's initial model for a config: the key path it shows, the
/// public half when present, the Done screen's config view, and — for a
/// keyless config (`ssh_key = "/dev/null"`) — the fallback key the ladder
/// uses when the keyless rung fails.
fn setup_for(c: &GatewayConfig, from_chat: bool) -> Setup {
    let key_path = wizard_key_path(c);
    let pubkey = read_pubkey(&key_path);
    let mut s = Setup::new(setup_config_from(c), key_path, pubkey, from_chat);
    if c.ssh_key == "/dev/null" {
        s.fallback_key = existing_key_path();
    }
    prime_config_view(&mut s);
    s
}

fn read_pubkey(path: &str) -> String {
    let expanded = expanduser(path);
    std::fs::read_to_string(format!("{expanded}.pub"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Generate the wizard's ed25519 key when it is missing, 0600, and return
/// its public half. An existing key's `.pub` is derived with `ssh-keygen -y`
/// when only the private half is there.
fn ensure_key(path: &str) -> Result<String, String> {
    let expanded = expanduser(path);
    let key = PathBuf::from(&expanded);
    let pub_path = PathBuf::from(format!("{expanded}.pub"));
    if !key.exists() {
        if let Some(dir) = key.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
        let status = Command::new("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-f", &expanded, "-C", "tinyhermes"])
            .status()
            .map_err(|e| format!("ssh-keygen: {e}"))?;
        if !status.success() {
            return Err(format!("ssh-keygen exited {status}"));
        }
        let _ = std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600));
    }
    let pubkey = if pub_path.exists() {
        std::fs::read_to_string(&pub_path)
            .map_err(|e| format!("read {}: {e}", pub_path.display()))?
            .trim()
            .to_string()
    } else {
        let out = Command::new("ssh-keygen")
            .args(["-y", "-f", &expanded])
            .output()
            .map_err(|e| format!("ssh-keygen -y: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "ssh-keygen -y: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    if pubkey.is_empty() {
        return Err("ssh-keygen produced no public key".to_string());
    }
    Ok(pubkey)
}

fn spawn_tailnet(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let info = tailnet_status();
        let _ = tx.send(Msg::Setup(SetupEvent::Tailnet(info)));
    });
}

fn spawn_credential(tx: Sender<Msg>, cfg: GatewayConfig, keyless: bool) {
    std::thread::spawn(move || {
        let (ok, detail) = probe_ssh(&cfg, keyless);
        let _ = tx.send(Msg::Setup(SetupEvent::Credential {
            ok,
            detail,
            keyless,
        }));
    });
}

fn spawn_keygen(tx: Sender<Msg>, path: String, log: String) {
    std::thread::spawn(move || {
        match ensure_key(&path) {
            Ok(pubkey) => {
                let _ = tx.send(Msg::Setup(SetupEvent::KeyReady { path, pubkey }));
            }
            Err(e) => {
                log_line(&log, &format!("setup: key: {e}"));
                let _ = tx.send(Msg::Setup(SetupEvent::KeyFailed(e)));
            }
        }
    });
}

fn spawn_test(
    tx: Sender<Msg>,
    cfg: GatewayConfig,
    gen: u64,
    cancel: Arc<AtomicBool>,
    log: String,
) {
    std::thread::spawn(move || {
        let (report_tx, report_rx) = channel::<TestReport>();
        let run_cancel = cancel.clone();
        std::thread::spawn(move || run_test_cancellable(&cfg, report_tx, gen, &run_cancel));
        for report in report_rx {
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            if tx
                .send(Msg::Setup(SetupEvent::Test { gen, report }))
                .is_err()
            {
                log_line(&log, "setup: test receiver gone");
                return;
            }
        }
    });
}

/// Carry out one wizard action. Returns whether the wizard should close.
fn setup_action(
    a: SetupAction,
    s: &mut Setup,
    tx: &Sender<Msg>,
    gw_cfg: &mut GatewayConfig,
    tunnel: &Arc<Mutex<Tunnel>>,
    glue: &mut Glue,
    log: &str,
    test_cancel: &mut Option<Arc<AtomicBool>>,
) -> SetupExit {
    match a {
        SetupAction::None => SetupExit::Stay,
        SetupAction::ProbeTailnet => {
            spawn_tailnet(tx.clone());
            SetupExit::Stay
        }
        SetupAction::ProbeKeyless => {
            spawn_credential(tx.clone(), gateway_config_from(&s.config(), gw_cfg), true);
            SetupExit::Stay
        }
        SetupAction::ProbeCredential => {
            spawn_credential(tx.clone(), gateway_config_from(&s.config(), gw_cfg), false);
            SetupExit::Stay
        }
        SetupAction::EnsureKey => {
            // A keyless config must not keygen `/dev/null`: the model hands
            // back its fallback key path.
            spawn_keygen(tx.clone(), s.ensure_key_path(), log.to_string());
            SetupExit::Stay
        }
        SetupAction::RunTest(c, gen) => {
            // A restart must stop the old run before the new one starts: it
            // gets a fresh generation (its own control path) and the old
            // run's cancellation flag is set.
            if let Some(old) = test_cancel.take() {
                old.store(true, Ordering::SeqCst);
            }
            let cancel = Arc::new(AtomicBool::new(false));
            *test_cancel = Some(cancel.clone());
            spawn_test(
                tx.clone(),
                gateway_config_from(&c, gw_cfg),
                gen,
                cancel,
                log.to_string(),
            );
            SetupExit::Stay
        }
        SetupAction::Save(c) => {
            let gw = gateway_config_from(&c, gw_cfg);
            match write_config(&gw, &config_path()) {
                Ok(report) => {
                    if let Some(mode) = report.tightened_from {
                        log_line(
                            log,
                            &format!("setup: tightened config mode from {mode:04o} to 0600"),
                        );
                    }
                    // Drop the old gateway path before installing the new
                    // one: the chat must reconnect through the saved host.
                    let _ = tunnel.lock().unwrap().down();
                    glue.close();
                    *gw_cfg = gw.clone();
                    *tunnel.lock().unwrap() = Tunnel::new(gw);
                    SetupExit::Saved
                }
                Err(e) => {
                    log_line(log, &format!("setup: save: {e}"));
                    s.apply(SetupEventCore::SaveFailed(e));
                    SetupExit::Stay
                }
            }
        }
        SetupAction::EnterChat => SetupExit::Chat,
    }
}

fn render_setup_frame(
    canvas: &mut Canvas,
    setup: &Setup,
    fonts: &FontStore,
    screen: &mut Screen,
    first: bool,
) -> (Duration, Duration) {
    let ls = setup_lines(setup, fonts, theme::TEXT_W);
    let blink = blink_tick() % 2 == 0;
    let t = Instant::now();
    draw_setup(canvas, setup, fonts, &ls, blink);
    let render = t.elapsed();
    let t = Instant::now();
    let _ = if first {
        screen.show_all(canvas)
    } else {
        screen.show(canvas)
    };
    (render, t.elapsed())
}


/// Compose and flush one frame. `first` uses the full-frame `pwrite`
/// (`Screen::show_all`), later frames write only dirty rows. Returns the
/// render and flush halves so the opt-in [`Metrics`] can report them
/// separately.
fn render_frame(
    canvas: &mut Canvas,
    model: &mut Model,
    fonts: &FontStore,
    screen: &mut Screen,
    first: bool,
) -> (Duration, Duration) {
    let text_w = theme::TEXT_W;
    let ls = if model.picker.is_some() {
        picker_lines(model, fonts, text_w)
    } else {
        lines(model, fonts, text_w)
    };
    // The strip may grow to three rows (issue #32): tell the model how many
    // body rows this frame can show before reconciling the scroll anchor.
    let strip_rows = input_row_count(model, fonts, PANEL_W);
    model.set_body_rows(body_row_count(strip_rows, PANEL_H));
    model.sync_lines(ls.len());
    let blink = blink_tick() % 2 == 0;
    // the working pulse phase, from the status pulse's own clock (Python's
    // `int((time.time() - self.t0) * 2) % 2`)
    let pulse = matches!(model.state, State::Working | State::Ask | State::Pick)
        && (model.t0.elapsed().as_millis() as u64 / 500) % 2 == 0;
    let t = Instant::now();
    draw(canvas, model, fonts, &ls, blink, pulse);
    let render = t.elapsed();
    let t = Instant::now();
    let _ = if first { screen.show_all(canvas) } else { screen.show(canvas) };
    (render, t.elapsed())
}

/// Opt-in on-device timing (`TINYHERMES_METRICS=/path/to/file`).
///
/// The file is written once at exit so the act of measuring does not perturb
/// the frames it reports. `first_paint_us` is `run()` entry → the first
/// full-frame `pwrite`; `frame_us` is render + flush for each frame after
/// that; `rss_kb` is the kernel's `VmHWM` high-water mark. These are
/// in-process spans, not exec-to-exit: docs/p6 labels each measurement.
struct Metrics {
    path: Option<std::path::PathBuf>,
    start: Instant,
    first_paint: Option<Duration>,
    frames: Vec<(Duration, Duration, Duration)>,
}

impl Metrics {
    fn from_env() -> Metrics {
        Metrics {
            path: std::env::var_os("TINYHERMES_METRICS").map(std::path::PathBuf::from),
            start: Instant::now(),
            first_paint: None,
            frames: Vec::new(),
        }
    }

    fn note_first(&mut self, d: Duration) {
        self.first_paint = Some(d);
    }

    fn note_frame(&mut self, total: Duration, render: Duration, flush: Duration) {
        if self.path.is_some() {
            self.frames.push((total, render, flush));
        }
    }

    fn finish(&self) {
        let Some(path) = &self.path else { return };
        let mut out = String::new();
        out.push_str(&format!(
            "first_paint_us={}\n",
            self.first_paint.map(|d| d.as_micros()).unwrap_or(0)
        ));
        for (i, (total, render, flush)) in self.frames.iter().enumerate() {
            out.push_str(&format!(
                "frame{i}_us={} render_us={} flush_us={}\n",
                total.as_micros(),
                render.as_micros(),
                flush.as_micros()
            ));
        }
        out.push_str(&format!("rss_kb={}\n", vm_hwm_kb().unwrap_or(0)));
        out.push_str(&format!("run_us={}\n", self.start.elapsed().as_micros()));
        let _ = std::fs::write(path, out);
    }
}

/// `VmHWM` from `/proc/self/status` (peak resident set, kB).
fn vm_hwm_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}


/// The shell link read loop: say `hello` so the shell hands the panel over,
/// then forward its verbs to the loop thread. Exits when the shell hangs up
/// — the app runs on alone rather than spin on a dead socket.
fn shell_loop(link: Arc<ShellLink>, tx: Sender<Msg>) {
    // Version 2 is what this app speaks; a shell that never reads leaves us
    // with nothing to drive, so the thread does not start at all.
    if !link.send(&["hello", &crate::shell::VERSION.to_string()]) {
        return;
    }
    loop {
        let mut pfd = libc::pollfd { fd: link.fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: polls one pollfd we own, for the loop's own tick.
        let rc = unsafe { libc::poll(&mut pfd, 1, LOOP_TICK.as_millis() as i32) };
        if rc < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return;
        }
        if rc == 0 {
            continue;
        }
        if pfd.revents & libc::POLLIN == 0 {
            if pfd.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
                return;
            }
            continue;
        }
        match link.recv() {
            Some(fields) => {
                let verb = fields.first().cloned().unwrap_or_default();
                if tx.send(Msg::Shell(verb, fields.get(1).cloned())).is_err() {
                    return;
                }
            }
            // Readable and empty: the shell hung up.
            None => return,
        }
    }
}

/// The keypad read loop (never grabbed): resolve EV_KEY events into
/// [`Action`]s and send them; in standalone mode the held-Esc gesture
/// exits, in grid mode the shell owns the gesture and SIGTERMs us.
fn keypad_loop(
    keypads: Vec<String>,
    sym: SymMap,
    tx: Sender<Msg>,
    grid: bool,
) {
    let mut reader = match Reader::open_paths(&keypads) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Msg::Gw(Event::Note {
                text: format!("no keypad ({e}) — drive via the control socket"),
                err: false,
            }));
            return;
        }
    };
    let mut tracker = Tracker::new(sym);
    let started = Instant::now();
    loop {
        let now_ms = started.elapsed().as_millis() as u64;
        if !grid && tracker.esc_held_ms(now_ms).map(|h| h >= ESC_HOLD_MS).unwrap_or(false) {
            let _ = tx.send(Msg::Quit("esc held — exiting".to_owned()));
            return;
        }
        match reader.wait(50) {
            Ok(events) => {
                for ev in events {
                    if let Some(a) = tracker.on_event(ev.code, ev.value, now_ms) {
                        if tx.send(Msg::Key(a)).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(_) => return, // every device gone: the loop cannot read keys
        }
    }
}

#[cfg(test)]
mod tests;
