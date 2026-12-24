//! `[servers.<key>]` (DECISIONS "Linux servers over SSH"): what an entry may hold, the key a new one gets, and the edits
//! that add, change and remove one in the text of `config.toml`.
//!
//! An entry never holds a secret: an address with a password in it is refused, and no message repeats what an entry says.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use toml::Value;
use toml::de::DeTable;
use zookeepr_proto::model::{SERVER_KEY_MAX, ServerKey};

use super::check::{IGNORED, Walk};
use super::edit::{Edit, EditError, Key, change, remove};
use super::{Config, Environments, Section};
use crate::vm::server::{Destination, Server};

const DESTINATION: &str = "destination";
const NAME: &str = "name";
/// Before an address in the form `ssh://user@host:port`, which an entry may have.
const URI: &str = "ssh://";
/// What applies in place of a wrong entry.
const NOT_CONNECTED: &str = "It is not connected";

/// One entry of the file, already checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub destination: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The dotted path of the entry `key`.
pub fn path(key: &str) -> String {
    format!("{}.{key}", Section::Servers.name())
}

/// Who and where an address says, as far as this app reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Address<'a> {
    user: Option<&'a str>,
    host: &'a str,
    port: Option<&'a str>,
}

impl<'a> Address<'a> {
    fn of(text: &'a str) -> Address<'a> {
        let uri = text.strip_prefix(URI);
        let rest = uri.map_or(text, |rest| rest.split('/').next().unwrap_or(rest));
        let (user, host) = match rest.rsplit_once('@') {
            Some((user, host)) => (Some(user), host),
            None => (None, rest),
        };
        let (host, port) = match host.strip_prefix('[').and_then(|h| h.split_once(']')) {
            Some((host, port)) => (host, port.strip_prefix(':')),
            // More than one colon is an IPv6 address.
            None => match host.split_once(':') {
                Some((host, port)) if !port.contains(':') => (host, Some(port)),
                _ => (host, None),
            },
        };
        Address { user, host, port }
    }

    /// Whether both lead to the same login.
    fn same(&self, other: &Address<'_>) -> bool {
        self.user == other.user && self.port == other.port && self.host.eq_ignore_ascii_case(other.host)
    }
}

/// `%40` and the like in the user of an `ssh://` address, as `ssh` reads them; anything else stays as it is.
fn decoded(user: &str) -> String {
    let mut bytes = Vec::with_capacity(user.len());
    let mut rest = user;
    while let Some((before, after)) = rest.split_once('%') {
        bytes.extend_from_slice(before.as_bytes());
        let hex = after.get(..2).filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()));
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(b'%');
                rest = after;
            }
        }
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8(bytes).unwrap_or_else(|_| user.to_owned())
}

/// How `ssh` takes `destination`: `user@host`, and the port for its `-p`. Never as an `ssh://` address, in which it takes
/// no IPv6 address, and no user with an `@` in the name.
pub fn login(destination: &Destination) -> (String, Option<&str>) {
    let text = destination.as_str();
    let Address { user, host, port } = Address::of(text);
    let name = match user {
        Some(user) if text.starts_with(URI) => format!("{}@{host}", decoded(user)),
        Some(user) => format!("{user}@{host}"),
        None => host.to_owned(),
    };
    (name, port)
}

/// The address `text` as an entry holds it, when it is one.
pub fn destination(text: &str) -> Result<Destination, &'static str> {
    let given = Destination::new(text)?;
    let address = Address::of(given.as_str());
    if address.user.is_some_and(|user| user.contains(':')) {
        return Err("Leave out the password. ssh asks for it when it connects.");
    }
    if address.host.is_empty() || address.user.is_some_and(str::is_empty) {
        return Err("Type a server, such as user@server.");
    }
    let Some(port) = address.port else {
        return Ok(given);
    };
    if !port.bytes().all(|b| b.is_ascii_digit()) || !port.parse::<u16>().is_ok_and(|port| port > 0) {
        return Err("The port must be a number from 1 to 65535.");
    }
    Ok(given)
}

/// The user the address names.
pub fn user(destination: &Destination) -> Option<&str> {
    Address::of(destination.as_str()).user
}

/// Whether the address names the user `root`.
pub fn is_root(destination: &Destination) -> bool {
    user(destination) == Some("root")
}

/// What a server is called by its address: the first part of its host's name, or the whole of an IP address.
fn host_name(host: &str) -> &str {
    if host.contains(':') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host;
    }
    host.split('.').find(|part| !part.is_empty()).unwrap_or(host)
}

/// A key for a server on `host` that `taken` does not hold.
fn key_for(host: &str, taken: &BTreeSet<String>) -> Option<ServerKey> {
    let mut key = String::new();
    for c in host_name(host).chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            key.push(c);
        } else if !key.is_empty() && !key.ends_with('-') {
            key.push('-');
        }
    }
    key.truncate(SERVER_KEY_MAX);
    let base = match key.trim_end_matches('-') {
        "" => "server",
        base => base,
    };
    (1..=taken.len() + 1).find_map(|n| {
        let end = if n == 1 { String::new() } else { format!("-{n}") };
        let key = format!("{}{end}", &base[..base.len().min(SERVER_KEY_MAX - end.len())]);
        ServerKey::new(&key).filter(|key| !taken.contains(key.as_str()))
    })
}

/// The entries of the file as an edit finds them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    pub servers: Vec<Server>,
    /// Every key the file has, those of wrong entries too.
    pub taken: BTreeSet<String>,
}

/// One edit of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The entry holds this from now on, and is made when there is none.
    Put(Server),
    Remove(ServerKey),
}

impl Listed {
    /// Adds a server at the address `text`, called `name`, in place of the entry `instead` that an attempt left.
    pub fn add(&self, text: &str, name: &str, instead: Option<&ServerKey>) -> Result<Vec<Step>, String> {
        let destination = destination(text)?;
        self.free(&destination, instead)?;
        let mut taken = self.taken.clone();
        if let Some(old) = instead {
            taken.remove(old.as_str());
        }
        let address = Address::of(destination.as_str());
        let key = key_for(address.host, &taken).ok_or("That server cannot be added.")?;
        // What the key does not say the name does: a host's own spelling, or the address where another has that key.
        let label = host_name(address.host);
        let first = key_for(address.host, &BTreeSet::new());
        let own = named(name).or_else(|| {
            let label = if first.as_ref() == Some(&key) {
                label
            } else {
                destination.as_str().trim_start_matches(URI)
            };
            (label != key.as_str()).then(|| label.to_owned())
        });
        let put = Step::Put(Server {
            key,
            destination,
            name: own,
        });
        Ok(instead.cloned().map(Step::Remove).into_iter().chain([put]).collect())
    }

    /// Gives the server `key` another address or name; its key stays.
    pub fn edit(&self, key: &ServerKey, text: &str, name: &str) -> Result<Vec<Step>, String> {
        let destination = destination(text)?;
        self.free(&destination, Some(key))?;
        if !self.servers.iter().any(|server| server.key == *key) {
            return Err("This server is not in config.toml any more.".to_owned());
        }
        Ok(vec![Step::Put(Server {
            key: key.clone(),
            destination,
            name: named(name),
        })])
    }

    /// Whether no other server than `but` has the address.
    fn free(&self, destination: &Destination, but: Option<&ServerKey>) -> Result<(), String> {
        let address = Address::of(destination.as_str());
        let same =
            |server: &&Server| Some(&server.key) != but && Address::of(server.destination.as_str()).same(&address);
        match self.servers.iter().find(same) {
            Some(server) => Err(format!("This server is there already: {}.", server.name())),
            None => Ok(()),
        }
    }
}

/// `name` as an entry holds it; nothing for an empty one.
pub(super) fn named(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// `text` after `steps`. A removed server is no longer hidden either, so that one added again is not.
pub(super) fn apply(text: &str, steps: &[Step], hidden: &Environments) -> Result<String, EditError> {
    let string = |text: &str| Value::String(text.to_owned());
    let mut text = text.to_owned();
    let mut hidden = hidden.clone();
    for step in steps {
        match step {
            Step::Put(server) => {
                let table = path(server.key.as_str());
                let destination = string(server.destination.as_str());
                let key = |name| Key { table: &table, name };
                text = change(&text, key(DESTINATION), Some(&destination))?;
                text = change(&text, key(NAME), server.name.as_deref().map(string).as_ref())?;
            }
            Step::Remove(server) => {
                text = remove(&text, Section::Servers.name(), server.as_str())?;
                let id = zookeepr_proto::model::EnvId::Ssh(server.clone()).to_string();
                if let Edit::Set(value) = hidden.show(&id, true) {
                    text = change(&text, Key::at("environments.hidden"), Some(&value))?;
                    hidden.hidden.retain(|other| *other != id);
                }
            }
        }
    }
    Ok(text)
}

impl Config {
    /// The servers, by their keys.
    pub fn servers(&self) -> Vec<Server> {
        let server = |(key, entry): (&String, &Entry)| {
            Some(Server {
                key: ServerKey::new(key)?,
                destination: destination(&entry.destination).ok()?,
                name: entry.name.clone(),
            })
        };
        self.servers.iter().filter_map(server).collect()
    }

    pub(super) fn listed(&self, text: &str) -> Listed {
        let file: toml::Table = text.parse().unwrap_or_default();
        let entries = file.get(Section::Servers.name()).and_then(Value::as_table);
        Listed {
            servers: self.servers(),
            taken: entries.map(|t| t.keys().cloned().collect()).unwrap_or_default(),
        }
    }
}

impl Walk<'_> {
    /// `[servers]`: a wrong entry is left out alone, a wrong name only itself.
    pub(super) fn servers(&mut self, file: &DeTable<'_>, out: &mut toml::Table) {
        let mut entries = BTreeMap::new();
        for (key, value) in file {
            let (at, key) = (key.span().start, key.get_ref().as_ref());
            let section = path(key);
            let refuse = |what: String| (what, NOT_CONNECTED.to_owned());
            let entry = if ServerKey::new(key).is_none() {
                Err(refuse(format!(
                    "\"{key}\" cannot be the key of a server: 1 to {SERVER_KEY_MAX} of a-z, 0-9 and - can"
                )))
            } else if let Some(entry) = value.get_ref().as_table() {
                self.server(&section, entry)
                    .map_err(|what| refuse(format!("[{section}] {what}")))
            } else {
                Err(refuse(format!("{key} must be a section [{section}]")))
            };
            match entry {
                Ok(entry) => {
                    entries.insert(key.to_owned(), entry);
                }
                Err((what, instead)) => self.report(at, Some(section), what, instead),
            }
        }
        if let Ok(table) = toml::Table::try_from(entries) {
            *out = table;
        }
    }

    /// The entry `file` of `[section]`, or what makes it unusable.
    fn server(&mut self, section: &str, file: &DeTable<'_>) -> Result<Entry, String> {
        let (mut address, mut own) = (None, None);
        for (name, value) in file {
            let (at, name) = (name.span().start, name.get_ref().as_ref());
            let text = value.get_ref().as_str();
            match name {
                DESTINATION => address = Some(text.ok_or("needs its destination in quotes")?),
                NAME => {
                    own = text.and_then(named);
                    if own.is_none() {
                        let what = format!("name of [{section}] must be a text in quotes");
                        let key = section.rsplit('.').next().unwrap_or(section);
                        self.report(at, Some(section.to_owned()), what, format!("It is called {key}"));
                    }
                }
                _ => {
                    let what = format!("there is no setting {name} in [{section}]");
                    self.report(at, Some(section.to_owned()), what, IGNORED.to_owned());
                }
            }
        }
        let address = address.ok_or("has no destination")?;
        match destination(address) {
            Ok(destination) => Ok(Entry {
                destination: destination.as_str().to_owned(),
                name: own,
            }),
            Err(why) => {
                let why = why.trim_end_matches('.');
                Err(format!("has a wrong destination ({why})"))
            }
        }
    }
}

#[cfg(test)]
#[path = "servers_tests.rs"]
mod tests;
