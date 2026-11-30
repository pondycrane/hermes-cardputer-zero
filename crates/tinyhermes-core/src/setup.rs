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

/// What `tailscale status --json` said, reduced to what the Network screen
/// shows. The wizard never tries to join a tailnet: `tailscale up` needs an
/// operator and is the human's action (issue #19 §2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tailnet {
    Unknown,
    Running { name: String, peers: usize },
    Stopped { state: String, command: String },
    Unavailable { detail: String },
}

impl Tailnet {
    /// One line for the Network screen.
    pub fn describe(&self) -> String {
        match self {
            Tailnet::Unknown => "checking tailscale…".to_string(),
            Tailnet::Running { name, peers } => {
                format!("tailnet up · {name} · {peers} peer(s)")
            }
            Tailnet::Stopped { state, .. } => format!("tailnet down · {state}"),
            Tailnet::Unavailable { detail } => {
                format!("tailnet unavailable · {}", short(detail, 46))
            }
        }
    }

    /// The command the human must run, when the tailnet is down.
    pub fn command(&self) -> Option<String> {
        match self {
            Tailnet::Stopped { command, .. } => Some(command.clone()),
            _ => None,
        }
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
    /// Run the full gateway test in the background.
    RunTest(SetupConfig),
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
    Credential { ok: bool, detail: String },
    Test { step: TestStep, result: TestResult },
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
    pub user: String,
    pub hermes: String,
    /// The SSH key path the wizard will write (`~` unexpanded is fine; the
    /// transport expands it).
    pub key_path: String,
    /// The public key text, once the binary has ensured the key.
    pub pubkey: String,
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
    /// Set when the wizard was opened from the chat (`/setup` or the dead
    /// state's `s`); Esc on Welcome then returns to chat.
    pub from_chat: bool,
    /// A transient error line (a bad host, an empty field).
    pub error: Option<String>,
    /// A transient note (e.g. the save failed).
    pub note: Option<String>,
}

impl Setup {
    /// A fresh wizard. `from_chat` distinguishes first-run (no previous
    /// chat) from a reconfigure opened over the chat.
    pub fn new(cfg: SetupConfig, key_path: String, pubkey: String, from_chat: bool) -> Setup {
        Setup {
            step: Step::Welcome,
            hosts: cfg.hosts,
            host_input: String::new(),
            host_sel: None,
            user: cfg.user,
            hermes: cfg.hermes,
            key_path,
            pubkey,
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
            from_chat,
            error: None,
            note: None,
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
            Step::Gateway => format!("{} host(s) · {} left", self.hosts.len(), MAX_HOSTS - self.hosts.len()),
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
                self.up();
                Action::None
            }
            "KEY_DOWN" => {
                self.down();
                Action::None
            }
            _ => {
                if let Some(c) = ch {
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
                self.key_path = path;
                self.pubkey = pubkey;
                self.start_credential()
            }
            Event::KeyFailed(detail) => {
                self.error = Some(detail);
                Action::None
            }
            Event::Credential { ok, detail } => {
                self.credential_ok = Some(ok);
                self.credential_detail = detail;
                self.credential = if ok && self.credential_detail.contains("keyless") {
                    // Tailscale SSH needs no key: the tunnel passes
                    // `-i /dev/null` (the same probe issue #19 §7.4 uses).
                    self.key_path = "/dev/null".to_string();
                    Credential::Keyless
                } else {
                    Credential::Key
                };
                Action::None
            }
            Event::Test { step, result } => {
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
                self.step = Step::Hermes;
                Action::None
            }
            Step::Done => {
                self.step = Step::Test;
                Action::None
            }
        }
    }

    fn up(&mut self) {
        if self.step != Step::Gateway || self.hosts.is_empty() {
            return;
        }
        self.host_sel = Some(match self.host_sel {
            Some(0) => self.hosts.len() - 1,
            Some(i) => i - 1,
            None => self.hosts.len() - 1,
        });
    }

    fn down(&mut self) {
        if self.step != Step::Gateway || self.hosts.is_empty() {
            return;
        }
        self.host_sel = Some(match self.host_sel {
            Some(i) => (i + 1) % self.hosts.len(),
            None => 0,
        });
    }

    fn start_credential(&mut self) -> Action {
        if self.credential_ok.is_none() && !self.tried_keyless {
            // The ladder's first rung: Tailscale SSH needs no key at all.
            self.tried_keyless = true;
            Action::ProbeKeyless
        } else if self.pubkey.is_empty() {
            Action::EnsureKey
        } else {
            Action::ProbeCredential
        }
    }

    fn start_test(&mut self) -> Action {
        self.step = Step::Test;
        self.test_running = true;
        for (_, slot) in &mut self.tests {
            *slot = None;
        }
        Action::RunTest(self.config())
    }

    fn add_host(&mut self) {
        let host = self.host_input.trim().to_string();
        if host.is_empty() {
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
    }

    fn type_char(&mut self, c: char) {
        if c.is_control() {
            return;
        }
        match self.step {
            Step::Gateway => push_bounded(&mut self.host_input, c, MAX_HOST_CHARS),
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

/// A short, single-line view of a probe's detail.
fn short(s: &str, n: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        one
    } else {
        format!("{}…", one.chars().take(n).collect::<String>())
    }
}

#[cfg(test)]
mod tests;
