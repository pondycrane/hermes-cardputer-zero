//! The first-run setup wizard's model (issue #19): the screens, the fields,
//! the credential ladder's state and the connectivity test's progress.
//!
//! This module is deliberately pure: it never touches the filesystem, never
//! spawns a process and never opens a socket. The binary supplies the key
//! path, runs the probes (`tinyhermes-transport::setup`) and writes the
//! config; the model only decides what to show and which [`Action`] the
//! binary should take next. That split is what makes the wizard testable on
//! a host with no panel, no tailnet and no gateway.

/// The most gateway hosts the wizard keeps (the picker's ten-row budget).
pub const MAX_HOSTS: usize = 4;
/// Longest host / user field, so a held key cannot grow the model without
/// bound.
const MAX_HOST_CHARS: usize = 253;
const MAX_USER_CHARS: usize = 64;
const MAX_HERMES_CHARS: usize = 256;
/// Display width of the Credential view's command chunks (tiny face, 320 px).
pub const COMMAND_CHUNK: usize = 52;
/// Body rows the Credential screen gives the scrollable command.
pub const CREDENTIAL_ROWS: usize = 4;
/// Tailnet peer rows the Gateway picker shows (online first); the rest are
/// reachable by typing an address.
pub const PEER_ROWS: usize = 3;

/// The wizard's screens, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Network,
    Gateway,
    User,
    Credential,
    Hermes,
    Test,
    Done,
}

impl Step {
    /// The step name in the status bar (`setup · <name>`).
    pub fn title(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::Network => "network",
            Step::Gateway => "gateway",
            Step::User => "ssh user",
            Step::Credential => "credential",
            Step::Hermes => "hermes",
            Step::Test => "test",
            Step::Done => "done",
        }
    }
}

/// One tailnet peer, as the Gateway picker shows it. `host_name` + `os` are
/// the row's text, `online` orders and marks it, and `dns_name` is the
/// MagicDNS name stored when the peer is picked (issue #19 §3.2.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub host_name: String,
    pub os: String,
    pub online: bool,
    pub dns_name: String,
}

/// What `tailscale status --json` said, reduced to what the Network screen
/// shows. The wizard never tries to join a tailnet: `tailscale up` needs an
/// operator and is the human's action (issue #19 §2, §3.2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tailnet {
    Unknown,
    Running { name: String, peers: Vec<Peer> },
    NeedsLogin { auth_url: String },
    Stopped { state: String },
    Unavailable { detail: String },
}

impl Tailnet {
    /// One line for the Network screen and the status bar.
    pub fn describe(&self) -> String {
        match self {
            Tailnet::Unknown => "checking tailscale…".to_string(),
            Tailnet::Running { name, peers } => {
                format!("tailnet: {name} · {} peers", peers.len())
            }
            Tailnet::NeedsLogin { .. } => "tailnet: login needed".to_string(),
            // The LAN path must work without Tailscale, so both "no
            // tailscale" states say the same thing and still continue.
            Tailnet::Stopped { .. } => "tailnet down · same network only".to_string(),
            Tailnet::Unavailable { .. } => "no tailnet · same network only".to_string(),
        }
    }

    /// A short label for the Welcome screen, which already prefixes
    /// "Tailnet: " (§3.2.1).
    pub fn summary(&self) -> String {
        match self {
            Tailnet::Unknown => "checking…".to_string(),
            Tailnet::Running { name, peers } => {
                format!("{name} · {} peers", peers.len())
            }
            Tailnet::NeedsLogin { .. } => "login needed".to_string(),
            Tailnet::Stopped { .. } => "down".to_string(),
            Tailnet::Unavailable { .. } => "none".to_string(),
        }
    }

    /// The login URL `tailscale status --json` reported, when one is needed.
    pub fn auth_url(&self) -> Option<&str> {
        match self {
            Tailnet::NeedsLogin { auth_url } if !auth_url.is_empty() => Some(auth_url),
            _ => None,
        }
    }

    /// The one command that logs in. The issue's exact form is
    /// `sudo tailscale up` (the Terminal app's path).
    pub fn command(&self) -> Option<&'static str> {
        match self {
            Tailnet::NeedsLogin { .. } => Some("sudo tailscale up"),
            _ => None,
        }
    }

    /// The peers the Gateway picker offers, online first.
    pub fn peers(&self) -> &[Peer] {
        match self {
            Tailnet::Running { peers, .. } => peers,
            _ => &[],
        }
    }

    /// Extra detail for the Network body (a backend state or parse error),
    /// never the whole raw JSON.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Tailnet::Stopped { state } => Some(state),
            Tailnet::Unavailable { detail } => Some(detail),
            _ => None,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Tailnet::Running { .. })
    }
}

/// How the tunnel authenticates: Tailscale SSH needs no key, otherwise the
/// wizard shows a public key the human authorizes on the gateway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Credential {
    Unknown,
    Keyless,
    Key,
}

/// One step of the connectivity test, in the order the gateway path needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestStep {
    Ssh,
    Hermes,
    Attach,
    Ws,
}

impl TestStep {
    pub fn label(self) -> &'static str {
        match self {
            TestStep::Ssh => "ssh",
            TestStep::Hermes => "hermes",
            TestStep::Attach => "attach",
            TestStep::Ws => "ws",
        }
    }

    /// The field to edit when this step fails: an ssh failure sends the
    /// human back to the credential, a hermes/attach/ws failure to the
    /// command (the gateway URL is minted by `hermes gateway attach`).
    pub fn field(self) -> Step {
        match self {
            TestStep::Ssh => Step::Credential,
            TestStep::Hermes | TestStep::Attach | TestStep::Ws => Step::Hermes,
        }
    }
}

/// One test step's outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestResult {
    pub ok: bool,
    pub detail: String,
    /// A short likely fix when the step failed (issue #19 §3.2.7).
    pub fix: Option<String>,
    /// The command the probe resolved to (the hermes fallback path).
    pub resolved: Option<String>,
}

impl TestResult {
    pub fn new(ok: bool, detail: String) -> TestResult {
        TestResult {
            ok,
            detail,
            fix: None,
            resolved: None,
        }
    }

    pub fn failed(detail: String, fix: String) -> TestResult {
        TestResult {
            ok: false,
            detail,
            fix: Some(fix),
            resolved: None,
        }
    }
}

/// The config the wizard would write. Ports and socket paths are the
/// existing deployment values, unchanged (issue #19 §3.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupConfig {
    pub hosts: Vec<String>,
    pub user: String,
    pub ssh_key: String,
    pub hermes: String,
}

/// What the binary should do after a key press or an event. The model never
/// performs the side effect itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    /// Ask the transport for `tailscale status --json`.
    ProbeTailnet,
    /// Try Tailscale SSH without a key (the credential ladder's first rung).
    ProbeKeyless,
    /// Make sure the SSH key exists (the binary generates it if missing).
    EnsureKey,
    /// Re-run the ssh credential probe.
    ProbeCredential,
    /// Run the full gateway test in the background. The generation token
    /// tags every report so a restart cannot mix two runs' results.
    RunTest(SetupConfig, u64),
    /// Write the config and enter the chat view.
    Save(SetupConfig),
    /// Leave the wizard without saving, back to the previous state.
    EnterChat,
}

/// An asynchronous result delivered to [`Setup::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Tailnet(Tailnet),
    KeyReady { path: String, pubkey: String },
    KeyFailed(String),
    Credential {
        ok: bool,
        detail: String,
        /// True when the successful probe was the Tailscale SSH (keyless)
        /// rung. A structured flag beats sniffing the detail text.
        keyless: bool,
    },
    Test {
        /// The run the report belongs to; reports from an older run are
        /// ignored so a restart cannot mix two runs' results.
        gen: u64,
        step: TestStep,
        result: TestResult,
    },
    SaveFailed(String),
}

/// The wizard's state.
pub struct Setup {
    pub step: Step,
    /// Confirmed gateway hosts, tried in order.
    pub hosts: Vec<String>,
    /// The host being typed on the Gateway screen.
    pub host_input: String,
    /// The selected host row, for removal with Esc.
    pub host_sel: Option<usize>,
    /// The selected tailnet peer row on the Gateway screen. Up/Down walk
    /// the peers first, then the confirmed hosts; a printable character
    /// returns to typing.
    pub peer_sel: Option<usize>,
    /// First visible line of the Credential screen's exact-command view.
    pub credential_scroll: usize,
    /// The config path the binary will write, shown on Done (§3.2.8).
    pub config_path: String,
    /// The config file's current mode, if it already exists.
    pub config_mode: Option<u32>,
    pub user: String,
    pub hermes: String,
    /// The SSH key path the wizard will write (`~` unexpanded is fine; the
    /// transport expands it).
    pub key_path: String,
    /// The public key text, once the binary has ensured the key.
    pub pubkey: String,
    /// The key path a keyless config falls back to when the keyless rung
    /// fails. `key_path` stays `/dev/null` while the keyless path works, so
    /// the saved config keeps that marker; a fallback keygen switches
    /// `key_path` to this path.
    pub fallback_key: String,
    pub tailnet: Tailnet,
    pub credential: Credential,
    /// `Some(true)` when the credential probe succeeded.
    pub credential_ok: Option<bool>,
    pub credential_detail: String,
    /// Whether the ladder has already tried the keyless rung, so a retry
    /// moves on to the key rather than repeating it.
    pub tried_keyless: bool,
    /// One slot per [`TestStep`], in order.
    pub tests: Vec<(TestStep, Option<TestResult>)>,
    pub test_running: bool,
    /// The current test run's token: every report carries it so a restarted
    /// run ignores the previous run's late reports.
    pub run_gen: u64,
    /// Set when the wizard was opened from the chat (`/setup` or the dead
    /// state's `s`); Esc on Welcome then returns to chat.
    pub from_chat: bool,
    /// A transient error line (a bad host, an empty field).
    pub error: Option<String>,
    /// A transient note (e.g. the save failed).
    pub note: Option<String>,
    /// The gateway this device was already using, adopted from the previous
    /// client's config on first run (issue #29 §4). Welcome names it so a
    /// recovered deployment reads as carried over, not lost.
    pub carry_over: Option<String>,
}

impl Setup {
    /// A fresh wizard. `from_chat` distinguishes first-run (no previous
    /// chat) from a reconfigure opened over the chat.
    pub fn new(cfg: SetupConfig, key_path: String, pubkey: String, from_chat: bool) -> Setup {
        Setup {
            step: Step::Welcome,
            // An existing config may carry more than the wizard's picker
            // budget; keep the first MAX_HOSTS rather than let status()
            // subtract past zero (§3.2.3).
            hosts: cfg.hosts.into_iter().take(MAX_HOSTS).collect(),
            host_input: String::new(),
            host_sel: None,
            peer_sel: None,
            credential_scroll: 0,
            config_path: String::new(),
            config_mode: None,
            user: cfg.user,
            hermes: cfg.hermes,
            key_path,
            pubkey,
            fallback_key: String::new(),
            tailnet: Tailnet::Unknown,
            credential: Credential::Unknown,
            credential_ok: None,
            credential_detail: String::new(),
            tried_keyless: false,
            tests: vec![
                (TestStep::Ssh, None),
                (TestStep::Hermes, None),
                (TestStep::Attach, None),
                (TestStep::Ws, None),
            ],
            test_running: false,
            run_gen: 0,
            from_chat,
            error: None,
            note: None,
            carry_over: None,
        }
    }

    /// The config the wizard would write.
    pub fn config(&self) -> SetupConfig {
        SetupConfig {
            hosts: self.hosts.clone(),
            user: self.user.trim().to_string(),
            ssh_key: self.key_path.clone(),
            hermes: self.hermes.trim().to_string(),
        }
    }

    /// The field the active screen edits, for the renderer's input strip.
    pub fn field(&self) -> &str {
        match self.step {
            Step::Gateway => &self.host_input,
            Step::User => &self.user,
            Step::Hermes => &self.hermes,
            _ => "",
        }
    }

    /// The label beside the input strip.
    pub fn field_label(&self) -> &'static str {
        match self.step {
            Step::Gateway => "add host",
            Step::User => "ssh user",
            Step::Hermes => "hermes",
            _ => "",
        }
    }

    /// The exact line to run on the gateway to authorize the wizard's public
    /// key (issue #19 §3.2.5.3). The pubkey is single-quoted for the shell.
    pub fn authorized_keys_command(&self) -> String {
        if self.pubkey.is_empty() {
            return String::new();
        }
        let quoted = self.pubkey.replace('\'', "'\\''");
        format!("mkdir -p ~/.ssh && echo '{quoted}' >> ~/.ssh/authorized_keys")
    }

    /// The command split into panel-sized chunks for the scrollable
    /// Credential view. It is one shell line; the chunks are only a display
    /// wrap, not separate commands.
    pub fn credential_command_lines(&self) -> Vec<String> {
        let cmd = self.authorized_keys_command();
        cmd.as_bytes()
            .chunks(COMMAND_CHUNK)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect()
    }

    /// The largest first-line offset the Credential view can scroll to.
    pub fn credential_scroll_max(&self) -> usize {
        self.credential_command_lines()
            .len()
            .saturating_sub(CREDENTIAL_ROWS)
    }

    /// How Done states the file mode: the target, or the current mode and
    /// the tightening the writer will apply (§3.2.8, §3.4).
    pub fn config_mode_text(&self) -> String {
        match self.config_mode {
            Some(m) if m & 0o777 == 0o600 => "0600".to_string(),
            Some(m) => format!("{:04o} → 0600 on save", m & 0o777),
            None => "0600 (new file)".to_string(),
        }
    }

    /// The tailnet peer under the picker's cursor, if any.
    pub fn selected_peer(&self) -> Option<&Peer> {
        self.peer_sel
            .filter(|i| *i < PEER_ROWS)
            .and_then(|i| self.tailnet.peers().get(i))
    }

    /// The first failed test step, when the test has finished.
    pub fn first_failure(&self) -> Option<TestStep> {
        self.tests
            .iter()
            .find_map(|(step, r)| match r {
                Some(r) if !r.ok => Some(*step),
                _ => None,
            })
    }

    /// True when all four test steps passed.
    pub fn all_ok(&self) -> bool {
        self.tests.iter().all(|(_, r)| matches!(r, Some(r) if r.ok))
    }

    /// True when every test step has a result (pass or fail).
    pub fn test_finished(&self) -> bool {
        self.tests.iter().all(|(_, r)| r.is_some())
    }

    /// A one-line status for the status bar, beyond the step name.
    pub fn status(&self) -> String {
        match self.step {
            Step::Welcome => "first-run setup".to_string(),
            Step::Network => self.tailnet.describe(),
            Step::Gateway => format!(
                "{} host(s) · {} left",
                self.hosts.len(),
                MAX_HOSTS.saturating_sub(self.hosts.len())
            ),
            Step::User => "the SSH user on the gateway".to_string(),
            Step::Credential => match self.credential {
                Credential::Keyless => "tailscale ssh (no key)".to_string(),
                Credential::Key => "public key".to_string(),
                Credential::Unknown => "checking…".to_string(),
            },
            Step::Hermes => "the hermes CLI on the gateway".to_string(),
            Step::Test => {
                if self.test_running {
                    "testing…".to_string()
                } else if self.all_ok() {
                    "all steps pass".to_string()
                } else {
                    "a step failed — Enter to fix".to_string()
                }
            }
            Step::Done => "ready".to_string(),
        }
    }

    /// The next action for entering the current step, if any (the initial
    /// tailnet probe and the credential probe).
    pub fn on_enter(&mut self) -> Action {
        match self.step {
            Step::Network if self.tailnet == Tailnet::Unknown => Action::ProbeTailnet,
            Step::Credential => self.start_credential(),
            _ => Action::None,
        }
    }

    /// Handle one key. `ch` is `Some` for a printable character; the named
    /// keys mirror `tinyhermes-input`'s [`Action`](tinyhermes_input::chords::Action)
    /// names.
    pub fn key(&mut self, name: &str, ch: Option<char>) -> Action {
        self.error = None;
        self.note = None;
        match name {
            "KEY_ENTER" => self.enter(),
            "KEY_ESC" => self.escape(),
            "KEY_BACKSPACE" => {
                self.backspace();
                Action::None
            }
            "KEY_UP" => {
                if self.step == Step::Credential {
                    self.scroll_credential(-1);
                } else {
                    self.up();
                }
                Action::None
            }
            "KEY_DOWN" => {
                if self.step == Step::Credential {
                    self.scroll_credential(1);
                } else {
                    self.down();
                }
                Action::None
            }
            _ => {
                if let Some(c) = ch {
                    // `r` re-runs `tailscale status --json` on Network
                    // (§3.2.2's Re-check) without leaving the screen.
                    if self.step == Step::Network && matches!(c, 'r' | 'R') {
                        self.tailnet = Tailnet::Unknown;
                        self.credential_scroll = 0;
                        return Action::ProbeTailnet;
                    }
                    // `n` is the explicit LAN-only choice (issue #29 §1):
                    // when there is no usable tailnet, it advances exactly
                    // like Enter, but the row makes the choice visible.
                    if self.step == Step::Network
                        && matches!(c, 'n' | 'N')
                        && !self.tailnet.is_running()
                    {
                        self.step = Step::Gateway;
                        return Action::None;
                    }
                    self.type_char(c);
                }
                Action::None
            }
        }
    }

    /// Apply an asynchronous result. Returns a follow-up action (e.g. the
    /// credential probe once the key exists).
    pub fn apply(&mut self, event: Event) -> Action {
        match event {
            Event::Tailnet(t) => {
                self.tailnet = t;
                Action::None
            }
            Event::KeyReady { path, pubkey } => {
                // A keygen that raced a successful keyless probe must not
                // replace the `/dev/null` marker the keyless path saved.
                if !(self.credential == Credential::Keyless
                    && self.credential_ok == Some(true))
                {
                    self.key_path = path;
                }
                self.pubkey = pubkey;
                self.start_credential()
            }
            Event::KeyFailed(detail) => {
                self.error = Some(detail);
                Action::None
            }
            Event::Credential { ok, detail, keyless } => {
                self.credential_ok = Some(ok);
                self.credential_detail = detail;
                self.credential = if ok && keyless {
                    // Tailscale SSH needs no key: the tunnel passes
                    // `-i /dev/null` (the same probe issue #19 §7.4 uses).
                    self.key_path = "/dev/null".to_string();
                    Credential::Keyless
                } else {
                    Credential::Key
                };
                Action::None
            }
            Event::Test { gen, step, result } => {
                if gen != self.run_gen {
                    // A report from a run the human restarted: the slots
                    // belong to the new run, so this result is stale.
                    return Action::None;
                }
                // The hermes probe may resolve the `~/.local/bin/hermes`
                // fallback; write that path, not the bare command (§3.2.6).
                if step == TestStep::Hermes {
                    if let Some(path) = &result.resolved {
                        self.hermes = path.clone();
                    }
                }
                if let Some((_, slot)) = self.tests.iter_mut().find(|(s, _)| *s == step) {
                    *slot = Some(result);
                }
                if self.test_finished() {
                    self.test_running = false;
                }
                Action::None
            }
            Event::SaveFailed(detail) => {
                self.note = Some(detail);
                Action::None
            }
        }
    }

    // ── navigation ────────────────────────────────────────────────────
    fn enter(&mut self) -> Action {
        match self.step {
            Step::Welcome => {
                self.step = Step::Network;
                self.on_enter()
            }
            Step::Network => {
                self.step = Step::Gateway;
                Action::None
            }
            Step::Gateway => {
                if !self.host_input.trim().is_empty() {
                    self.add_host();
                    Action::None
                } else if let Some(i) = self.peer_sel {
                    self.add_peer(i);
                    Action::None
                } else if self.hosts.is_empty() {
                    self.error = Some("at least one gateway host is required".to_string());
                    Action::None
                } else {
                    self.step = Step::User;
                    Action::None
                }
            }
            Step::User => {
                if self.user.trim().is_empty() {
                    self.error = Some("ssh user is required".to_string());
                    Action::None
                } else {
                    self.step = Step::Credential;
                    self.start_credential()
                }
            }
            Step::Credential => {
                if self.credential_ok == Some(true) {
                    self.step = Step::Hermes;
                    Action::None
                } else {
                    self.start_credential()
                }
            }
            Step::Hermes => {
                if self.hermes.trim().is_empty() {
                    self.error = Some("hermes command is required".to_string());
                    Action::None
                } else {
                    self.start_test()
                }
            }
            Step::Test => {
                if self.test_running {
                    return Action::None;
                }
                if self.all_ok() {
                    self.step = Step::Done;
                    Action::None
                } else if let Some(step) = self.first_failure() {
                    self.step = step.field();
                    if self.step == Step::Credential {
                        // The test's ssh step is a second opinion on the
                        // credential: forget the earlier probe so the ladder
                        // re-runs from the keyless rung instead of trusting a
                        // stale success.
                        self.reset_credential();
                        self.start_credential()
                    } else {
                        Action::None
                    }
                } else {
                    self.error = Some("run the test first".to_string());
                    Action::None
                }
            }
            Step::Done => Action::Save(self.config()),
        }
    }

    fn escape(&mut self) -> Action {
        match self.step {
            Step::Welcome => {
                if self.from_chat {
                    Action::EnterChat
                } else {
                    self.note = Some("save or quit (Ctrl+C)".to_string());
                    Action::None
                }
            }
            Step::Network => {
                self.step = Step::Welcome;
                Action::None
            }
            Step::Gateway => {
                if !self.host_input.is_empty() {
                    self.host_input.clear();
                } else if self.peer_sel.is_some() {
                    self.peer_sel = None;
                } else if let Some(i) = self.host_sel {
                    self.hosts.remove(i);
                    self.host_sel = None;
                } else {
                    self.step = Step::Network;
                }
                Action::None
            }
            Step::User => {
                self.step = Step::Gateway;
                Action::None
            }
            Step::Credential => {
                self.step = Step::User;
                Action::None
            }
            Step::Hermes => {
                self.step = Step::Credential;
                Action::None
            }
            Step::Test => {
                self.test_running = false;
                // The run that was in flight must not fill this screen after
                // the user leaves it; a later `start_test` bumps the
                // generation again.
                self.run_gen = self.run_gen.wrapping_add(1);
                self.step = Step::Hermes;
                Action::None
            }
            Step::Done => {
                self.step = Step::Test;
                Action::None
            }
        }
    }

    /// Rows Up/Down walk on the Gateway screen: the tailnet peers, then the
    /// confirmed hosts.
    fn gateway_cursor(&self) -> Option<usize> {
        let np = self.tailnet.peers().len().min(PEER_ROWS);
        match (self.peer_sel, self.host_sel) {
            (Some(i), _) => Some(i),
            (None, Some(i)) => Some(np + i),
            _ => None,
        }
    }

    fn set_gateway_cursor(&mut self, c: usize) {
        let np = self.tailnet.peers().len().min(PEER_ROWS);
        if c < np {
            self.peer_sel = Some(c);
            self.host_sel = None;
        } else {
            self.peer_sel = None;
            self.host_sel = Some(c - np);
        }
    }

    fn gateway_len(&self) -> usize {
        self.tailnet.peers().len().min(PEER_ROWS) + self.hosts.len()
    }

    fn up(&mut self) {
        if self.step != Step::Gateway {
            return;
        }
        let n = self.gateway_len();
        if n == 0 {
            return;
        }
        let c = match self.gateway_cursor() {
            Some(0) => n - 1,
            Some(i) => i - 1,
            None => n - 1,
        };
        self.set_gateway_cursor(c);
    }

    fn down(&mut self) {
        if self.step != Step::Gateway {
            return;
        }
        let n = self.gateway_len();
        if n == 0 {
            return;
        }
        let c = match self.gateway_cursor() {
            Some(i) => (i + 1) % n,
            None => 0,
        };
        self.set_gateway_cursor(c);
    }

    fn scroll_credential(&mut self, delta: isize) {
        if self.step != Step::Credential {
            return;
        }
        let max = self.credential_scroll_max();
        let next = self.credential_scroll as isize + delta;
        self.credential_scroll = next.clamp(0, max as isize) as usize;
    }

    fn start_credential(&mut self) -> Action {
        if self.credential_ok == Some(true) {
            // The credential is already verified (the keyless rung may have
            // succeeded on a `/setup` over a keyless config); re-entering
            // the screen must not start a keygen for `/dev/null`.
            return Action::None;
        }
        if !self.tried_keyless {
            // The ladder's first rung: Tailscale SSH needs no key at all.
            self.tried_keyless = true;
            Action::ProbeKeyless
        } else if self.pubkey.is_empty() {
            // A keyless config falls back to its own key path, never to
            // `/dev/null` (which `ssh-keygen -y` cannot read).
            Action::EnsureKey
        } else {
            Action::ProbeCredential
        }
    }

    /// The key path `EnsureKey` should use: a keyless config's fallback
    /// path, else the configured/displayed path.
    pub fn ensure_key_path(&self) -> String {
        if self.key_path == "/dev/null" && !self.fallback_key.is_empty() {
            self.fallback_key.clone()
        } else {
            self.key_path.clone()
        }
    }

    /// Forget the credential probe so the ladder re-runs from its first
    /// rung (used when the Test screen's ssh step fails, §3.2.7).
    fn reset_credential(&mut self) {
        self.credential = Credential::Unknown;
        self.credential_ok = None;
        self.credential_detail.clear();
        self.tried_keyless = false;
    }

    fn start_test(&mut self) -> Action {
        self.step = Step::Test;
        self.test_running = true;
        // A restart gets a new token; the previous run's late reports carry
        // the old one and are ignored.
        self.run_gen = self.run_gen.wrapping_add(1);
        for (_, slot) in &mut self.tests {
            *slot = None;
        }
        Action::RunTest(self.config(), self.run_gen)
    }

    fn add_host(&mut self) {
        let host = self.host_input.trim().to_string();
        if host.is_empty() {
            return;
        }
        if host.contains("://") {
            self.error = Some("a host cannot contain a scheme (://)".to_string());
            return;
        }
        if host.contains('/') {
            self.error = Some("a host cannot contain /".to_string());
            return;
        }
        if host.chars().any(|c| c.is_whitespace()) {
            self.error = Some("a host cannot contain spaces".to_string());
            return;
        }
        if host.chars().count() > MAX_HOST_CHARS {
            self.error = Some("host too long".to_string());
            return;
        }
        if self.hosts.iter().any(|h| h == &host) {
            self.error = Some("host already in the list".to_string());
            return;
        }
        if self.hosts.len() >= MAX_HOSTS {
            self.error = Some(format!("at most {MAX_HOSTS} hosts"));
            return;
        }
        self.hosts.push(host);
        self.host_input.clear();
        self.host_sel = Some(self.hosts.len() - 1);
        self.peer_sel = None;
    }

    /// Store the MagicDNS name of the picked tailnet peer.
    fn add_peer(&mut self, i: usize) {
        if i >= PEER_ROWS {
            self.peer_sel = None;
            return;
        }
        let Some(peer) = self.tailnet.peers().get(i) else {
            self.peer_sel = None;
            return;
        };
        let host = if peer.dns_name.is_empty() {
            peer.host_name.clone()
        } else {
            peer.dns_name.clone()
        };
        self.peer_sel = None;
        if host.is_empty() {
            self.error = Some("that peer has no name — type an address".to_string());
            return;
        }
        if self.hosts.iter().any(|h| h == &host) {
            self.error = Some("host already in the list".to_string());
            return;
        }
        if self.hosts.len() >= MAX_HOSTS {
            self.error = Some(format!("at most {MAX_HOSTS} hosts"));
            return;
        }
        self.hosts.push(host);
        self.host_sel = Some(self.hosts.len() - 1);
    }

    fn type_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        match self.step {
            Step::Gateway => {
                self.peer_sel = None;
                push_bounded(&mut self.host_input, c, MAX_HOST_CHARS);
            }
            Step::User => push_bounded(&mut self.user, c, MAX_USER_CHARS),
            Step::Hermes => push_bounded(&mut self.hermes, c, MAX_HERMES_CHARS),
            _ => {}
        }
    }

    fn backspace(&mut self) {
        match self.step {
            Step::Gateway => {
                self.host_input.pop();
            }
            Step::User => {
                self.user.pop();
            }
            Step::Hermes => {
                self.hermes.pop();
            }
            _ => {}
        }
    }
}

fn push_bounded(s: &mut String, c: char, max: usize) {
    if s.chars().count() < max {
        s.push(c);
    }
}

#[cfg(test)]
mod tests;
