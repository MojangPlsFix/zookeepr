//! The dialog that adds a server: its two fields, the hosts of `~/.ssh/config` it offers, what a key does,
//! and what it says while the new server is connected. `ui/server_dialog.rs` paints it; `ui/root/servers.rs` does what an
//! [`Outcome`] asks for.

use super::filter;

/// `copy.server_*`.
pub const ADD_TITLE: &str = "Add server";
pub const ADDRESS: &str = "Address";
pub const ADDRESS_PLACEHOLDER: &str = "user@server";
pub const NAME: &str = "Name (optional)";
pub const HINT: &str =
    "A server or PC you reach with SSH: user@server, with :port if needed, or a name from ~/.ssh/config.";
/// `copy.server_puts`: what adding a server writes there. It stands above the fields, where no list and no error covers it.
pub const PUTS: &str = "Adding a server puts zookeepr's program into your user folder there, and on Linux the command zookeepr \
     into ~/.local/bin.";
/// `copy.server_setup`: what prepares a Windows PC as a server, another one and this one.
pub const SETUP: [&str; 2] = ["Copy the setup for a Windows PC", "Set up this PC as a server"];
/// `copy.server_setup_told`: the setup was copied, with the user's key or without one; and Windows asks for this PC.
pub const SETUP_TOLD: [&str; 3] = [
    "Copied. Paste it into PowerShell as administrator on that PC; it begins with '# Lets your other computers connect'. It opens that PC to sign-ins with your key and with passwords.",
    "Copied. Paste it into PowerShell as administrator on that PC; it begins with '# Lets your other computers connect'. It opens that PC to sign-ins with passwords.",
    "Windows may ask you first. Then a window opens this PC to sign-ins with passwords and says how to connect.",
];
pub const ADD: &str = "Add";
pub const RETRY: &str = "Try again";
pub const OK: &str = "OK";

/// The most hosts offered at once.
pub const HOSTS_SHOWN: usize = 5;

/// A focus stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Address,
    Name,
    /// [`SETUP`].
    SetupCopy,
    SetupHere,
    Cancel,
    Primary,
}

/// A key the open dialog handles; every other one is the focused field's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogKey {
    Next,
    Prev,
    Up,
    Down,
    Left,
    Right,
    Enter,
    Space,
    Escape,
}

/// What the dialog waits for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    Typing,
    /// The server is connected; what is happening now.
    Connecting(String),
    /// Connected, with something to read first.
    Told(String),
}

/// What a key or click did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    /// Close: what was begun is undone.
    Cancel,
    /// Close: the server is there.
    Done,
    /// Save what the fields hold, and connect a new server.
    Submit,
    /// Copy what prepares another Windows PC.
    SetupCopy,
    /// Prepare this PC, once Windows asked.
    SetupHere,
    /// Put this into the address field.
    Fill(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerDialog {
    address: String,
    name: String,
    focus: Stop,
    stage: Stage,
    /// Why the last attempt did not go through.
    error: Option<String>,
    /// An attempt to connect failed.
    failed: bool,
    hosts: Vec<String>,
    /// The offered host the arrow keys are on.
    cursor: Option<usize>,
    /// The offered hosts are closed until the address changes.
    closed: bool,
    /// The app runs on Windows, and so connects to Windows PCs too.
    windows: bool,
    /// What came of a setup, in place of the hint.
    note: Option<String>,
}

impl ServerDialog {
    pub fn add(windows: bool) -> ServerDialog {
        ServerDialog {
            address: String::new(),
            name: String::new(),
            focus: Stop::Address,
            stage: Stage::Typing,
            error: None,
            failed: false,
            hosts: Vec::new(),
            cursor: None,
            closed: false,
            windows,
            note: None,
        }
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn focus(&self) -> Stop {
        self.focus
    }

    /// The hosts of `~/.ssh/config` were read.
    pub fn set_hosts(&mut self, hosts: Vec<String>) {
        self.hosts = hosts;
    }

    /// The fields changed.
    pub fn set_address(&mut self, text: &str) {
        if self.address != text {
            text.clone_into(&mut self.address);
            self.error = None;
            self.note = None;
            self.cursor = None;
            self.closed = false;
        }
    }

    pub fn set_name(&mut self, text: &str) {
        text.clone_into(&mut self.name);
    }

    /// Says what came of a setup until the address changes.
    pub fn note(&mut self, text: String) {
        self.error = None;
        self.note = Some(text);
    }

    /// The setup it offers now.
    pub fn setups(&self) -> &'static [(Stop, &'static str)] {
        const OFFERED: [(Stop, &str); 2] = [(Stop::SetupCopy, SETUP[0]), (Stop::SetupHere, SETUP[1])];
        if self.windows && self.typing() { &OFFERED } else { &[] }
    }

    /// Whether the fields take text.
    pub fn typing(&self) -> bool {
        self.stage == Stage::Typing
    }

    /// Whether a new server is being connected.
    pub fn connecting(&self) -> bool {
        matches!(self.stage, Stage::Connecting(_))
    }

    /// The new server is being connected: `text` says how far it is.
    pub fn progress(&mut self, text: String) {
        self.focus = Stop::Cancel;
        self.error = None;
        self.stage = Stage::Connecting(text);
    }

    /// It was not saved, or not connected (`failed`), because of `why`: what was typed stays.
    pub fn refuse(&mut self, why: String, failed: bool) {
        self.stage = Stage::Typing;
        self.error = Some(why);
        self.failed = failed;
        self.focus = Stop::Address;
        self.closed = true;
        self.cursor = None;
    }

    /// The server is connected, and `text` is to be read before the dialog goes.
    pub fn tell(&mut self, text: String) {
        self.error = None;
        self.stage = Stage::Told(text);
        self.focus = Stop::Primary;
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The line under the fields while there is no error.
    pub fn line(&self) -> &str {
        match &self.stage {
            Stage::Typing => self.note.as_deref().unwrap_or(HINT),
            Stage::Connecting(text) | Stage::Told(text) => text,
        }
    }

    /// The label of the right button; `None` while there is nothing to confirm.
    pub fn primary(&self) -> Option<&'static str> {
        match self.stage {
            Stage::Connecting(_) => None,
            Stage::Told(_) => Some(OK),
            Stage::Typing if self.failed => Some(RETRY),
            Stage::Typing => Some(ADD),
        }
    }

    /// Whether the dialog can still be cancelled.
    pub fn cancels(&self) -> bool {
        !matches!(self.stage, Stage::Told(_))
    }

    /// The typed address up to the host and the host itself.
    fn typed(&self) -> (&str, &str) {
        let at = self.address.rfind('@').map_or(0, |at| at + 1);
        self.address.split_at(at)
    }

    /// The hosts offered now, and which one the arrow keys are on.
    pub fn offered(&self) -> (Vec<&str>, Option<usize>) {
        if self.focus != Stop::Address || !self.typing() || self.closed {
            return (Vec::new(), None);
        }
        let (_, host) = self.typed();
        let fits = |name: &&String| *name != host && (host.is_empty() || filter::find(name, host).is_some());
        let hosts = self.hosts.iter().filter(fits).take(HOSTS_SHOWN);
        (hosts.map(String::as_str).collect(), self.cursor)
    }

    /// Takes the offered host `at`, behind a user already typed.
    pub fn pick(&mut self, at: usize) -> Outcome {
        let Some(host) = self.offered().0.get(at).map(|host| (*host).to_owned()) else {
            return Outcome::Stay;
        };
        let address = format!("{}{host}", self.typed().0);
        self.set_address(&address);
        self.closed = true;
        Outcome::Fill(address)
    }

    fn stops(&self) -> &'static [Stop] {
        match self.stage {
            Stage::Typing if self.windows => &[
                Stop::Address,
                Stop::Name,
                Stop::SetupCopy,
                Stop::SetupHere,
                Stop::Cancel,
                Stop::Primary,
            ],
            Stage::Typing => &[Stop::Address, Stop::Name, Stop::Cancel, Stop::Primary],
            Stage::Connecting(_) => &[Stop::Cancel],
            Stage::Told(_) => &[Stop::Primary],
        }
    }

    /// A click on a stop.
    pub fn set_focus(&mut self, stop: Stop) {
        if self.stops().contains(&stop) {
            self.focus = stop;
        }
    }

    /// Whether the dialog takes `key`, and not the field that has the focus.
    pub fn takes(&self, key: DialogKey) -> bool {
        let field = matches!(self.focus, Stop::Address | Stop::Name);
        match key {
            DialogKey::Left | DialogKey::Right | DialogKey::Space => !field,
            _ => true,
        }
    }

    pub fn handle(&mut self, key: DialogKey) -> Outcome {
        let stops = self.stops();
        let at = stops.iter().position(|stop| *stop == self.focus).unwrap_or(0);
        let offered = self.offered().0.len();
        match key {
            DialogKey::Next => self.focus = stops[(at + 1) % stops.len()],
            DialogKey::Prev => self.focus = stops[(at + stops.len() - 1) % stops.len()],
            // In a field these are the field's.
            DialogKey::Left => self.set_focus(Stop::Cancel),
            DialogKey::Right => self.set_focus(Stop::Primary),
            DialogKey::Down if offered > 0 => {
                self.cursor = Some(self.cursor.map_or(0, |at| (at + 1).min(offered - 1)));
            }
            DialogKey::Up if offered > 0 => self.cursor = self.cursor.and_then(|at| at.checked_sub(1)),
            DialogKey::Down if self.focus == Stop::Address => self.set_focus(Stop::Name),
            DialogKey::Up if self.focus == Stop::Name => self.set_focus(Stop::Address),
            DialogKey::Up | DialogKey::Down => {}
            DialogKey::Escape => {
                return if self.cancels() { Outcome::Cancel } else { Outcome::Done };
            }
            DialogKey::Enter | DialogKey::Space => return self.press(),
        }
        if self.focus != Stop::Address {
            self.cursor = None;
        }
        Outcome::Stay
    }

    fn press(&mut self) -> Outcome {
        if let Some(at) = self.cursor.filter(|_| self.focus == Stop::Address) {
            return self.pick(at);
        }
        match (self.focus, &self.stage) {
            (Stop::Cancel, _) => Outcome::Cancel,
            (Stop::SetupCopy, Stage::Typing) => Outcome::SetupCopy,
            (Stop::SetupHere, Stage::Typing) => Outcome::SetupHere,
            (Stop::Primary, Stage::Told(_)) => Outcome::Done,
            (_, Stage::Typing) => Outcome::Submit,
            (_, Stage::Connecting(_) | Stage::Told(_)) => Outcome::Stay,
        }
    }
}

#[cfg(test)]
#[path = "server_dialog_tests.rs"]
mod tests;
