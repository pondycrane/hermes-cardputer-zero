//! The P2 demo target: an input line on the device's own panel, driven
//! through `tinyhermes-input` — the evdev read loop (non-blocking, polled,
//! **never grabbed**), the keymap sym layer, shift/fn/ctrl chord state,
//! Tab, backspace, arrows, the Esc tap, and the two exits (Esc held 0.7 s;
//! `SIGTERM`). This is the exit-criterion evidence for phase P2 (issue
//! #10); the real screens land with P4.
//!
//! Two runs:
//!
//! - default: the live read loop over `/dev/input/event*` — physical keys
//!   reach it like any app's, because nothing is grabbed.
//! - `--replay FILE`: a script of `input_event`s (`<code> <value>` per
//!   line, `delay <ms>` to sleep, `#` comments) fed through the *same*
//!   tracker, renderer and exits. This is injected evidence — the device's
//!   `/dev/uinput` is root-owned 0600 and there is no sudo here, so no
//!   uinput device can be created; the events are driven straight into the
//!   input layer instead, labelled as injected wherever they are shown.
//!
//! Either way the demo writes a pidfile and binds a socket (the paths the
//! real client's control socket will use), and **both exits unlink them** —
//! the "no stale pidfile, no leftover socket" cleanup the phase's exit
//! criterion asks for. The control protocol itself is P4.

use std::io::Write;
use std::os::unix::net::UnixDatagram;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use tinyhermes_input::chords::{Action, Tracker, ESC_HOLD_MS};
use tinyhermes_input::keymap::{load_sym_map, keymap_path};
use tinyhermes_input::reader::Reader;
use tinyhermes_input::signals;

use tinyhermes_panel::canvas::Canvas;
use tinyhermes_panel::font::{BOLD_PX, PROSE_PX, SMALL_PX, TINY_PX, FontStore};
use tinyhermes_panel::layout::fit;
use tinyhermes_panel::metrics::Metrics;
use tinyhermes_panel::screen::Screen;
use tinyhermes_panel::theme::*;
use tinyhermes_panel::{PANEL_H, PANEL_W};

const USAGE: &str =
    "input-demo [--fb PATH] [--map PATH] [--keypad PATH]… [--replay FILE] [--hold]";

/// pidfile + socket the exit must leave no trace of.
const PIDFILE: &str = "/tmp/tinyhermes-input-demo.pid";
const SOCK: &str = "/tmp/tinyhermes-input-demo.sock";

struct Args {
    fb: Option<String>,
    map: Option<String>,
    keypads: Vec<String>,
    replay: Option<String>,
    hold: bool,
}

fn parse_args() -> Args {
    let mut a = Args { fb: None, map: None, keypads: vec![], replay: None, hold: false };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--fb" => a.fb = it.next(),
            "--map" => a.map = it.next(),
            "--keypad" => a.keypads.push(it.next().unwrap_or_default()),
            "--replay" => a.replay = it.next(),
            // Stay up after the replay ends, so the panel can be captured
            // and the run then finished with SIGTERM.
            "--hold" => a.hold = true,
            other => {
                eprintln!("input-demo: unknown argument {other}\n{USAGE}");
                std::process::exit(2);
            }
        }
    }
    a
}

/// The run's state: the input line, the tab flag (zeroagent's Tab toggles
/// reasoning; here it toggles its own hint rows so the key is visible),
/// the scroll position the arrows move, and the last action for the HUD.
struct Demo {
    input: String,
    show_hints: bool,
    scroll: i32,
    last: String,
}

impl Demo {
    fn apply(&mut self, action: Action) {
        match action {
            Action::Char(c) => {
                self.input.push(c);
                self.last = format!("char {c:?}");
            }
            Action::Backspace => {
                self.input.pop();
                self.last = "backspace".to_owned();
            }
            Action::Enter => self.last = "enter (send — P4)".to_owned(),
            Action::Up => {
                self.scroll += 1;
                self.last = "up: scroll transcript — P4".to_owned();
            }
            Action::Down => {
                self.scroll = (self.scroll - 1).max(0);
                self.last = "down: scroll transcript — P4".to_owned();
            }
            Action::PageUp => {
                self.scroll += 10;
                self.last = "pageup: one screen up — P4".to_owned();
            }
            Action::PageDown => {
                self.scroll = (self.scroll - 10).max(0);
                self.last = "pagedown: one screen down — P4".to_owned();
            }
            Action::Home => self.last = "home: oldest row — P4".to_owned(),
            Action::End => self.last = "end: newest row — P4".to_owned(),
            Action::Left | Action::Right => {
                self.last = "arrow: cursor — P4".to_owned();
            }
            Action::Tab => {
                self.show_hints = !self.show_hints;
                self.last =
                    if self.show_hints { "tab: hints on" } else { "tab: hints off" }.to_owned();
            }
            Action::ShiftTab => {
                self.show_hints = !self.show_hints;
                self.last = if self.show_hints {
                    "shift-tab: hints on"
                } else {
                    "shift-tab: hints off"
                }
                .to_owned();
            }
            Action::Esc => {
                self.input.clear();
                self.last = "esc tap: input cleared".to_owned();
            }
            Action::Quit => self.last = "ctrl+c: quit (P4)".to_owned(),
        }
    }
}

fn render(
    canvas: &mut Canvas,
    fonts: &FontStore,
    demo: &Demo,
    shift: bool,
    ctrl: bool,
    caret_on: bool,
    sym_n: usize,
) {
    let prose = fonts.prose.px(PROSE_PX);
    let bold = fonts.bold.px(BOLD_PX);
    let small = fonts.small.px(SMALL_PX);
    let tiny = fonts.tiny.px(TINY_PX);
    let (w, h) = (PANEL_W, PANEL_H);

    canvas.fill_rect(0, 0, w - 1, h - 1, BG);
    canvas.fill_rect(0, 0, w - 1, TOP_H - 1, PANEL);
    canvas.fill_ellipse(3, 5, 8, 10, GREEN);
    canvas.draw_text(11, 1, "input demo", &bold, TEAL);
    let tag = format!("P2 · no grab · sym {sym_n}");
    let tag_w = tiny.width(&tag) as f32;
    canvas.draw_text((w as f32 - tag_w - 3.0) as i32, 2, &tag, &tiny, TEAL);
    canvas.hline(0, w - 1, TOP_H, RULE);

    let mut y = BODY_Y + 4;
    // Held modifiers, live — the press/release state, not just key events.
    let mods = format!(
        "shift:{}  ctrl:{}",
        if shift { "on " } else { "off" },
        if ctrl { "on " } else { "off" },
    );
    canvas.draw_text(PAD_X, y, &mods, &small, AMBER);
    y += LINE_H + 4;

    if demo.show_hints {
        for line in [
            "type · backspace deletes",
            "sym layer: / - = ; | \\ ! @ # …",
            "tab toggles this · arrows scroll",
            "hold ESC 0.7 s to exit",
        ] {
            canvas.draw_text(PAD_X, y, line, &small, THOUGHT);
            y += LINE_H;
        }
        y += 2;
    }
    canvas.draw_text(
        PAD_X,
        y,
        &fit(&format!("last: {}", demo.last), &tiny, TEXT_W),
        &tiny,
        DIM,
    );
    canvas.draw_text(PAD_X, y + LINE_H, &format!("scroll: {}", demo.scroll), &tiny, DIM);

    // input strip, as zeroagent's render(): rule, strip, `› ` prompt, text,
    // caret right after it.
    canvas.hline(0, w - 1, h - INPUT_H - 1, RULE);
    canvas.fill_rect(0, h - INPUT_H, w - 1, h - 1, PANEL);
    let strip_y = h - INPUT_H + 1;
    canvas.draw_text(PAD_X, strip_y, "›", &bold, TEAL);
    let x0 = PAD_X + 12;
    let shown = fit(&demo.input, &prose, TEXT_W - 20);
    canvas.draw_text(x0, strip_y, &shown, &prose, FG);
    let cx = x0 as f32 + prose.width(&shown) as f32;
    if caret_on {
        canvas.fill_rect(cx as i32 + 1, strip_y + 1, cx as i32 + 3, h - 4, TEAL);
    }
}

/// pidfile + bound datagram socket, unlinked again on every exit path —
/// `SIGTERM`, the Esc hold, or the replay end.
struct Guard {
    _socket: UnixDatagram,
}

impl Guard {
    fn open(pid: u32) -> std::io::Result<Guard> {
        // A stale socket or pidfile from a killed run is ours to clear.
        let _ = std::fs::remove_file(SOCK);
        let _ = std::fs::remove_file(PIDFILE);
        let socket = UnixDatagram::bind(SOCK)?;
        let mut f = std::fs::File::create(PIDFILE)?;
        writeln!(f, "{pid}")?;
        Ok(Guard { _socket: socket })
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        drop(std::fs::remove_file(SOCK));
        drop(std::fs::remove_file(PIDFILE));
    }
}

/// The replay script: `<code> <value>` events, `delay <ms>` sleeps, `#`
/// comments, blank lines.
#[derive(Clone, Copy, Debug)]
enum ReplayItem {
    Event(u16, i32),
    Delay(u64),
}

fn parse_replay(text: &str) -> Vec<ReplayItem> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.splitn(2, '#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if let Some(ms) = line.strip_prefix("delay ") {
            if let Ok(ms) = ms.trim().parse::<u64>() {
                out.push(ReplayItem::Delay(ms));
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        if let (Some(code), Some(value)) = (parts.next(), parts.next()) {
            if let (Ok(code), Ok(value)) = (code.parse::<u16>(), value.parse::<i32>()) {
                out.push(ReplayItem::Event(code, value));
            }
        }
    }
    out
}

fn main() {
    let args = parse_args();
    let term = signals::install();

    // Panel path: --fb > LV_LINUX_FBDEV_DEVICE > APPLAUNCH_LINUX_FBDEV_DEVICE
    // > /dev/fb0 (the panel crate owns the env half).
    let fb = args.fb.clone().unwrap_or_else(tinyhermes_panel::screen::fb_path);
    // Keymap path: --map > APPLAUNCH_LINUX_KEYBOARD_MAP > the stock path.
    let map_path = keymap_path(args.map.as_deref());
    let sym = load_sym_map(&map_path);
    eprintln!(
        "input-demo: fb={fb} map={map_path} sym_entries={} esc_hold_ms={ESC_HOLD_MS}",
        sym.len()
    );

    let mut tracker = Tracker::new(sym.clone());
    let mut demo = Demo {
        input: String::new(),
        show_hints: true,
        scroll: 0,
        last: "ready".to_owned(),
    };
    let fonts = FontStore::load();
    for n in &fonts.notes {
        eprintln!("font: {n}");
    }
    let mut screen = match Screen::open_path(&fb) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("input-demo: cannot open the panel {fb}: {e} (stop APPLaunch first)");
            std::process::exit(1);
        }
    };
    let mut canvas = Canvas::new(320, 170);

    let guard = match Guard::open(std::process::id()) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("input-demo: cannot bind {PIDFILE}/{SOCK}: {e}");
            std::process::exit(1);
        }
    };
    let started = Instant::now();

    // Runs until one of the exits sets this: SIGTERM, the Esc hold, ctrl+c
    // or (replay, no --hold) the end of the script.
    let mut exit_reason = String::new();

    if let Some(replay_path) = args.replay {
        // Injected evidence: the same tracker, renderer and exits, fed a
        // script instead of the read loop.
        let text = match std::fs::read_to_string(&replay_path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("input-demo: cannot read {replay_path}: {e}");
                std::process::exit(1);
            }
        };
        let script = parse_replay(&text);
        let mut now = 0u64;
        for item in script {
            match item {
                ReplayItem::Delay(wait) => {
                    std::thread::sleep(Duration::from_millis(wait));
                    now += wait;
                }
                ReplayItem::Event(code, value) => {
                    if let Some(action) = tracker.on_event(code, value, now) {
                        demo.apply(action);
                        let m = *tracker.modifiers();
                        render(
                            &mut canvas, &fonts, &demo,
                            m.shift, m.ctrl, true, sym.len(),
                        );
                        screen.show_all(&canvas).expect("flush");
                    }
                }
            }
            // The hold check runs on the same wall clock the live loop
            // uses: an Esc press that stays down across a `delay` past
            // 0.7 s exits here, exactly as a held physical key does.
            if tracker.esc_held_ms(now).is_some_and(|h| h >= ESC_HOLD_MS) {
                exit_reason = format!("esc held {ESC_HOLD_MS} ms (replayed)");
                break;
            }
        }
        if exit_reason.is_empty() {
            if args.hold {
                exit_reason = "holding for SIGTERM".to_owned();
            } else {
                exit_reason = "replay done".to_owned();
            }
        }
        // --hold: stay up so the panel can be captured, then exit on
        // SIGTERM — exercising the signal cleanup path on this run too.
        if args.hold && exit_reason.starts_with("holding") {
            while !term.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
            exit_reason = "SIGTERM".to_owned();
        }
        // The exit frame, whatever the path was: the HUD's `last:` line
        // names it, so the capture after the exit shows the reason.
        demo.last = format!("{exit_reason} — cleaned up");
        let m = *tracker.modifiers();
        render(&mut canvas, &fonts, &demo, m.shift, m.ctrl, true, sym.len());
        screen.show_all(&canvas).expect("exit flush");
    } else {
        // The live read loop: non-blocking devices, poll with a timeout,
        // no grab. Physical keys reach us and every other reader alike.
        let paths = if args.keypads.is_empty() {
            tinyhermes_input::reader::scan_keypads()
        } else {
            args.keypads.clone()
        };
        if paths.is_empty() {
            eprintln!("input-demo: no /dev/input/event* devices found");
            std::process::exit(1);
        }
        let mut reader = match Reader::open_paths(&paths) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("input-demo: {e}");
                std::process::exit(1);
            }
        };
        eprintln!(
            "input-demo: reading {} evdev device(s), poll timeout 50 ms, no EVIOCGRAB",
            reader.len()
        );
        render(&mut canvas, &fonts, &demo, false, false, false, true, sym.len());
        screen.show_all(&canvas).expect("first flush");

        let mut caret_on = true;
        let mut last_blink = Instant::now();
        loop {
            let now = started.elapsed().as_millis() as u64;
            if signals::requested() {
                exit_reason = "SIGTERM".to_owned();
                break;
            }
            if tracker.esc_held_ms(now).is_some_and(|h| h >= ESC_HOLD_MS) {
                exit_reason = format!("esc held {ESC_HOLD_MS} ms");
                break;
            }
            match reader.wait(50) {
                Ok(events) => {
                    let now = started.elapsed().as_millis() as u64;
                    let mut quit = false;
                    for ev in events {
                        if let Some(action) = tracker.on_event(ev.code, ev.value, now) {
                            demo.apply(action);
                            if action == Action::Quit {
                                quit = true;
                                break;
                            }
                        }
                    }
                    let m = *tracker.modifiers();
                    render(&mut canvas, &fonts, &demo, m.shift, m.ctrl, caret_on, sym.len());
                    screen.show(&canvas).expect("flush");
                    if quit {
                        exit_reason = "ctrl+c".to_owned();
                        break;
                    }
                }
                Err(e) => {
                    eprintln!("input-demo: keypad loop: {e}");
                    exit_reason = format!("keypad loop failed: {e}");
                    break;
                }
            }
            if last_blink.elapsed() >= Duration::from_millis(500) {
                caret_on = !caret_on;
                last_blink = Instant::now();
            }
        }
    }

    eprintln!("input-demo: exit — {exit_reason}");
    drop(guard); // unlinks pidfile + socket
    eprintln!("input-demo: pidfile {PIDFILE} socket {SOCK} unlinked — exit 0");
}
