//! What `ssh` asks while the user connects to a server (DECISIONS "Questions of a server's ssh"): what a question is, how the
//! window says it, and which one an answer goes to. Pure; `conn/ask.rs` brings the questions, `ui/ask_dialog.rs` draws them.
//!
//! Only `ssh` itself writes the questions about a key file and a host key: what a server writes comes with
//! `(user@host) ` in front. Everything but those two is therefore shown as somebody else's words.
//!
//! No type here holds an answer longer than a call.

use zookeepr_proto::ssh_ask::{Secret, ToAsk};

use super::close::CANCEL;
use super::status::sanitize_msg;

/// Lines shown of a question; a server writes as many as it likes.
const LINES_MAX: usize = 12;
/// The end of `ssh`'s own question for a password.
const PASSWORD: &str = "'s password: ";

/// The key a host showed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    pub host: String,
    pub address: Option<String>,
    /// `ED25519`.
    pub kind: String,
    /// `SHA256:…`, which is also the answer that trusts it.
    pub fingerprint: String,
}

/// One question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// `ssh` wants the passphrase of this key file.
    Passphrase(String),
    /// The host is not in the user's known hosts.
    UnknownHost(HostKey),
    /// The host is known by another key: refused, as `ssh` itself refuses a changed one.
    OtherKey(Option<HostKey>),
    /// Something of `ssh`'s own that is not the user's to decide here (whether to learn more host keys): refused.
    Declined,
    /// Nothing to answer: a security key waits for its owner.
    Notice(String),
    /// Everything else, in the words of whoever asks.
    Text(String),
}

/// What `prompt` asks. `hint` is `ssh`'s own word about it (`SSH_ASKPASS_PROMPT`).
pub fn question(prompt: &str, hint: Option<&str>) -> Question {
    // Of the server, whatever it looks like.
    let of_ssh = !prompt.starts_with('(');
    if hint == Some("none") {
        return Question::Notice(shown(prompt));
    }
    if of_ssh && let Some(rest) = prompt.strip_prefix("Enter passphrase for key ") {
        let key = rest.trim_end().trim_end_matches(':').trim_matches('\'');
        return Question::Passphrase(sanitize_msg(key));
    }
    if of_ssh && prompt.starts_with("The authenticity of host '") {
        let known_otherwise = prompt.contains("keys of different type are already known for this host");
        return match host_key(prompt) {
            Some(key) if !known_otherwise => Question::UnknownHost(key),
            key => Question::OtherKey(key),
        };
    }
    if of_ssh && prompt.contains("continue connecting (yes/no") {
        return Question::OtherKey(None);
    }
    if of_ssh && (prompt.contains("(yes/no") || prompt.starts_with("Please type 'yes', 'no'")) {
        return Question::Declined;
    }
    Question::Text(shown(prompt))
}

/// `text` as it may be shown: its lines without control and hidden characters, not more than fit.
fn shown(text: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(sanitize_msg).collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.len() > LINES_MAX {
        lines.truncate(LINES_MAX);
        lines.push("…".to_owned());
    }
    lines.join("\n")
}

/// The host and key in `ssh`'s question about an unknown one.
fn host_key(prompt: &str) -> Option<HostKey> {
    let named = prompt.strip_prefix("The authenticity of host '")?;
    let (host, rest) = named.split_once(" (")?;
    let (address, _) = rest.split_once(")'")?;
    let (kind, fingerprint) = prompt.lines().find_map(|line| line.split_once(" key fingerprint is"))?;
    Some(HostKey {
        host: sanitize_msg(host),
        // `<no hostip for proxy command>` behind a jump host.
        address: (!address.starts_with('<')).then(|| sanitize_msg(address)),
        kind: sanitize_msg(kind),
        fingerprint: fingerprint_in(fingerprint)?,
    })
}

/// The fingerprint `text` starts with, whatever stands around it.
fn fingerprint_in(text: &str) -> Option<String> {
    let word = text.trim_start_matches([':', ' ']).split_whitespace().next()?;
    let word = word.trim_end_matches('.');
    let (hash, digits) = word.split_once(':')?;
    let known = matches!(hash, "SHA256" | "MD5") && !digits.is_empty();
    let clean = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | ':' | '=');
    (known && word.chars().all(clean)).then(|| word.to_owned())
}

/// What `ssh` says about a host whose key is not the known one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedHost {
    /// The new key's.
    pub fingerprint: Option<String>,
    /// The command that forgets the known key.
    pub forget: Option<String>,
}

impl ChangedHost {
    /// From the lines of `ssh`'s stderr. A jump host can write there too, and the user may run the command: it is made
    /// only of a plain name and path.
    pub fn read(errors: &[String]) -> ChangedHost {
        let after = |head: &str| errors.iter().position(|line| line.contains(head)).map(|at| at + 1);
        let fingerprint = after("key sent by the remote host is")
            .and_then(|at| errors.get(at))
            .and_then(|line| fingerprint_in(line));
        let host = errors.iter().find_map(|line| {
            let (named, _) = line.split_once(" has changed and you have requested strict checking")?;
            named.split_once("key for ").map(|(_, host)| host)
        });
        let file = errors.iter().find_map(|line| {
            let (_, at) = line.strip_prefix("Offending ")?.split_once(" key in ")?;
            at.trim_end().rsplit_once(':').map(|(file, _)| file)
        });
        ChangedHost {
            fingerprint,
            forget: host.and_then(|host| forget(host, file)),
        }
    }
}

/// `ssh-keygen -R` for `host` in the known hosts `file`.
fn forget(host: &str, file: Option<&str>) -> Option<String> {
    let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']');
    if host.is_empty() || host.starts_with('-') || !host.chars().all(name) {
        return None;
    }
    // A shell reads brackets as a pattern.
    let host = if host.contains('[') {
        format!("\"{host}\"")
    } else {
        host.to_owned()
    };
    let file = file.filter(|file| !file.replace('\\', "/").ends_with("/.ssh/known_hosts"));
    match file {
        // The user's own, which it takes by itself.
        None => Some(format!("ssh-keygen -R {host}")),
        Some(file)
            if file
                .chars()
                .any(|c| c.is_control() || matches!(c, '"' | '$' | '`' | '%' | '!')) =>
        {
            None
        }
        Some(file) => Some(format!("ssh-keygen -f \"{file}\" -R {host}")),
    }
}

/// What the dialog says and offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sheet {
    pub title: String,
    pub body: String,
    /// The last answer was not accepted.
    pub again: bool,
    /// Text of `ssh` or the server, set apart from ours.
    pub quote: Option<String>,
    /// Name and value.
    pub facts: Vec<(&'static str, String)>,
    /// The field for the answer, by its name.
    pub field: Option<Field>,
    /// A command to copy.
    pub command: Option<String>,
    pub confirm: Option<&'static str>,
    pub cancel: &'static str,
}

/// The field of a [`Sheet`]: what is typed there is never shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    /// An empty answer is one: a server may ask for Enter alone.
    pub may_be_empty: bool,
}

/// `copy.ask_*` of ui-spec.toml.
pub const AGAIN: &str = "That was not accepted.";
pub const CLOSE: &str = "Close";
pub const COPY: &str = "Copy";
const CONTINUE: &str = "Continue";
const TRUST: &str = "Trust and connect";

fn sheet(question: &Question, name: &str, again: bool) -> Sheet {
    let empty = Sheet {
        again,
        cancel: CANCEL,
        ..Sheet::default()
    };
    match question {
        Question::Passphrase(key) => Sheet {
            title: "Passphrase of your SSH key".to_owned(),
            body: format!("Your key for {name} is locked."),
            facts: vec![("Key", key.clone())],
            field: Some(Field {
                name: "Passphrase",
                may_be_empty: false,
            }),
            confirm: Some(CONTINUE),
            ..empty
        },
        Question::UnknownHost(key) => Sheet {
            title: "Is this the right server?".to_owned(),
            body: format!(
                "You connect to {name} for the first time. Trust it only if this is the fingerprint its owner gives you."
            ),
            facts: facts(key),
            confirm: Some(TRUST),
            ..empty
        },
        Question::Notice(text) => Sheet {
            title: asks(name),
            quote: Some(text.clone()),
            ..empty
        },
        // Refused before anybody saw them.
        Question::OtherKey(_) | Question::Declined => empty,
        Question::Text(text) => Sheet {
            title: asks(name),
            body: if text.starts_with('(') {
                "The server wrote this text.".to_owned()
            } else {
                String::new()
            },
            quote: Some(text.clone()),
            field: Some(Field {
                name: "Answer",
                may_be_empty: !text.ends_with(PASSWORD.trim_end()) || text.starts_with('('),
            }),
            confirm: Some(CONTINUE),
            ..empty
        },
    }
}

fn asks(name: &str) -> String {
    format!("{name} asks:")
}

fn facts(key: &HostKey) -> Vec<(&'static str, String)> {
    let mut facts = vec![("Server", key.host.clone())];
    facts.extend(key.address.clone().map(|address| ("Address", address)));
    facts.push(("Key type", key.kind.clone()));
    facts.push(("Fingerprint", key.fingerprint.clone()));
    facts
}

/// Nothing here accepts the new key.
fn changed(name: &str, host: &ChangedHost) -> Sheet {
    let mut body = format!(
        "zookeepr did not connect. If you did not reinstall {name}, someone may be intercepting the connection."
    );
    if host.forget.is_some() {
        body.push_str(" If you know why it changed, run this command and connect again.");
    }
    Sheet {
        title: format!("The identity of {name} has changed"),
        body,
        facts: host
            .fingerprint
            .iter()
            .map(|print| ("New fingerprint", print.clone()))
            .collect(),
        command: host.forget.clone(),
        cancel: CLOSE,
        ..Sheet::default()
    }
}

fn over(name: &str) -> Sheet {
    Sheet {
        title: format!("{name} is no longer waiting"),
        body: "The connection ended before you answered.".to_owned(),
        cancel: CLOSE,
        ..Sheet::default()
    }
}

/// What the dialog is about: a new value is a new dialog with an empty field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// This question.
    Question(u64),
    /// A question the user had in front of him ended without him.
    Over,
    /// The host has another key than the known one.
    Changed,
}

/// The questions of one connection.
#[derive(Clone, Debug)]
pub struct Asks {
    /// The server's name in the window.
    name: String,
    open: Vec<(u64, Question)>,
    /// The user saw the first of [`Asks::open`], and may be typing its answer.
    seen: bool,
    /// The question answered last: the same one again means that the answer was wrong.
    answered: Option<Question>,
    over: bool,
    changed: Option<ChangedHost>,
}

impl Asks {
    pub fn new(name: &str) -> Asks {
        Asks {
            name: name.to_owned(),
            open: Vec::new(),
            seen: false,
            answered: None,
            over: false,
            changed: None,
        }
    }

    /// `ssh` asks; a question that is not the user's is refused at once.
    pub fn asked(&mut self, id: u64, prompt: &str, hint: Option<&str>) -> Option<ToAsk> {
        match question(prompt, hint) {
            Question::Declined => Some(ToAsk::Refuse { id }),
            Question::OtherKey(key) => {
                self.changed = Some(ChangedHost {
                    fingerprint: key.as_ref().map(|key| key.fingerprint.clone()),
                    forget: key.as_ref().and_then(|key| forget(&key.host, None)),
                });
                Some(ToAsk::Refuse { id })
            }
            asked => {
                self.open.push((id, asked));
                None
            }
        }
    }

    /// Nobody waits for the answer to `id` any more.
    pub fn gone(&mut self, id: u64) {
        let Some(at) = self.open.iter().position(|(open, _)| *open == id) else {
            return;
        };
        let (_, question) = self.open.remove(at);
        if at == 0 && std::mem::take(&mut self.seen) && !matches!(question, Question::Notice(_)) {
            self.over = true;
        }
    }

    /// The connection is over: no question of it can be answered.
    pub fn ended(&mut self) {
        while let Some(&(id, _)) = self.open.first() {
            self.gone(id);
        }
    }

    /// The server's key is not the known one.
    pub fn host_changed(&mut self, host: ChangedHost) {
        self.changed = Some(host);
    }

    /// What the window shows now.
    pub fn sheet(&self) -> Option<(About, Sheet)> {
        if let Some(host) = &self.changed {
            return Some((About::Changed, changed(&self.name, host)));
        }
        if self.over {
            return Some((About::Over, over(&self.name)));
        }
        let (id, question) = self.open.first()?;
        let again = self.answered.as_ref() == Some(question);
        Some((About::Question(*id), sheet(question, &self.name, again)))
    }

    /// The user has what [`Asks::sheet`] says in front of him.
    pub fn shown(&mut self) {
        self.seen = !self.open.is_empty();
    }

    /// The user confirmed the sheet about question `id`, with `text` in its field. `None` when it is not the one asked now.
    pub fn answer(&mut self, id: u64, text: Secret) -> Option<ToAsk> {
        let (_, question) = self.open.first().filter(|(open, _)| *open == id)?;
        let text = match question {
            Question::UnknownHost(key) => Secret::new(key.fingerprint.clone()),
            Question::Passphrase(_) | Question::Text(_) => text,
            Question::Notice(_) | Question::OtherKey(_) | Question::Declined => return None,
        };
        self.answered = Some(self.open.remove(0).1);
        self.seen = false;
        Some(ToAsk::Answer { id, text })
    }

    /// The user closed the sheet `about`; whether that gives up the connection.
    pub fn dismiss(&mut self, about: About) -> Option<GivenUp> {
        match about {
            About::Over => self.over = false,
            About::Changed => self.changed = None,
            About::Question(id) => {
                let (_, question) = self.open.iter().find(|(open, _)| *open == id)?;
                let why = match question {
                    Question::UnknownHost(_) => GivenUp::Host,
                    _ => GivenUp::SignIn,
                };
                self.open.clear();
                self.seen = false;
                return Some(why);
            }
        }
        None
    }
}

/// What the user did not do for the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenUp {
    SignIn,
    /// Trust the host.
    Host,
}

/// Where the dialog's focus is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Field,
    Copy,
    Cancel,
    Confirm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stay,
    Copy,
    Cancel,
    Confirm,
}

/// A key the dialog may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskKey {
    Next,
    Prev,
    Enter,
    Space,
    Escape,
}

impl Sheet {
    fn stops(&self) -> Vec<Stop> {
        [
            self.field.map(|_| Stop::Field),
            self.command.as_ref().map(|_| Stop::Copy),
            Some(Stop::Cancel),
            self.confirm.map(|_| Stop::Confirm),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Where the focus is first: the field, else the button that changes nothing.
    pub fn first(&self) -> Stop {
        self.field.map_or(Stop::Cancel, |_| Stop::Field)
    }

    /// Whether the dialog takes `key` at `focus`; the field gets the others.
    pub fn takes(focus: Stop, key: AskKey) -> bool {
        key != AskKey::Space || focus != Stop::Field
    }

    /// `key` at `focus`, with the field `empty` or not: the focus after it, and what it does.
    pub fn key(&self, focus: Stop, key: AskKey, empty: bool) -> (Stop, Outcome) {
        let stops = self.stops();
        let at = stops.iter().position(|stop| *stop == focus).unwrap_or_default();
        match key {
            AskKey::Next => (stops[(at + 1) % stops.len()], Outcome::Stay),
            AskKey::Prev => (stops[(at + stops.len() - 1) % stops.len()], Outcome::Stay),
            AskKey::Escape => (focus, Outcome::Cancel),
            AskKey::Enter | AskKey::Space => self.press(focus, empty),
        }
    }

    /// The button at `stop` was clicked, or Enter pressed there. Without an answer the focus goes to the field.
    pub fn press(&self, stop: Stop, empty: bool) -> (Stop, Outcome) {
        match stop {
            Stop::Copy => (stop, Outcome::Copy),
            Stop::Cancel => (stop, Outcome::Cancel),
            Stop::Field | Stop::Confirm => match self.field {
                Some(field) if empty && !field.may_be_empty => (Stop::Field, Outcome::Stay),
                _ => (stop, Outcome::Confirm),
            },
        }
    }
}

#[cfg(test)]
#[path = "ask_tests.rs"]
mod tests;
