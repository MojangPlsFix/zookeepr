//! `[servers.<key>]` (DECISIONS "Linux servers over SSH"): what an entry may hold, the key a new one gets, and the edits
//! that add, change and remove one in the text of `config.toml`.
//!
//! An entry never holds a secret: an address with a password in it is refused, and no message repeats what an entry says.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use toml::Value;
use toml::de::DeTable;
use zookeepr_proto::model::{EnvId, SERVER_KEY_MAX, ServerKey};

use super::check::{IGNORED, Walk};
use super::edit::{Edit, EditError, Key, change, remove};
use super::{Config, Environments, Section, same_env};
use crate::vm::env_look::{EnvEdit, Look, key_in, wrong};
use crate::vm::server::{Destination, Server};

const DESTINATION: &str = "destination";
const NAME: &str = "name";
/// Before an address in the form `ssh://user@host:port`, which an entry may have.
const URI: &str = "ssh://";
const ICON: &str = "icon";
const COLOR: &str = "color";
/// What applies in place of a wrong entry.
const NOT_CONNECTED: &str = "It is not connected";

/// One entry of the file, already checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub destination: String,
    #[serde(flatten)]
    pub look: Look,
}

impl Entry {
    pub fn look(&self) -> Look {
        self.look.clone()
    }
}

/// The dotted path of the entry `key`.
pub fn path(key: &str) -> String {
    format!("{}.{key}", Section::Servers.name())
}

/// The dotted path of the table that holds the look of environment `id`.
pub fn look_path(id: &str) -> String {
    match id.parse() {
        Ok(EnvId::Ssh(key)) => path(key.as_str()),
        Ok(EnvId::Native | EnvId::Wsl(_)) | Err(_) => format!("{}.{id}", Section::Environments.name()),
    }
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
    /// By environment id.
    looks: BTreeMap<String, Look>,
}

/// One edit of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The entry holds this from now on, and is made when there is none.
    Put(Server),
    /// The environment of this id is called and looks so from now on.
    Look(String, Look),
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

    /// Gives environment `id` another name, icon or colour, or a server another address, as `change` says.
    pub fn change(&self, id: &str, change: &EnvEdit) -> Result<Vec<Step>, String> {
        // As the file spells it.
        let id = key_in(&self.looks, id).unwrap_or(id);
        let look = change.of(&self.looks.get(id).cloned().unwrap_or_default());
        for (key, text) in [(ICON, &look.icon), (COLOR, &look.color)] {
            if let Some(must) = text.as_deref().and_then(|text| wrong(key, text)) {
                return Err(format!("The {key} {must}."));
            }
        }
        let key = match id.parse() {
            Ok(EnvId::Ssh(key)) => key,
            Ok(EnvId::Native | EnvId::Wsl(_)) if change.address.is_some() => {
                return Err("Only a server has an address.".to_owned());
            }
            Ok(EnvId::Native | EnvId::Wsl(_)) => return Ok(vec![Step::Look(id.to_owned(), look)]),
            Err(_) => return Err(format!("There is no environment {id}.")),
        };
        let server = self.servers.iter().find(|server| server.key == key);
        let address = change
            .address
            .as_deref()
            .or(server.map(|server| server.destination.as_str()));
        let mut steps = self.edit(
            &key,
            address.unwrap_or_default(),
            look.name.as_deref().unwrap_or_default(),
        )?;
        steps.push(Step::Look(id.to_owned(), look));
        Ok(steps)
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
pub(in crate::vm) fn named(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

/// `text` after `steps`. A removed server is no longer hidden either, so that one added again is not.
pub(in crate::vm) fn apply(text: &str, steps: &[Step], hidden: &Environments) -> Result<String, EditError> {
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
            Step::Look(id, look) => text = put_look(&text, id, look)?,
            Step::Remove(server) => {
                text = remove(&text, Section::Servers.name(), server.as_str())?;
                let id = EnvId::Ssh(server.clone()).to_string();
                if let Edit::Set(value) = hidden.show(&id, true) {
                    text = change(&text, Key::at("environments.hidden"), Some(&value))?;
                    hidden.hidden.retain(|other| *other != id);
                }
            }
        }
    }
    Ok(text)
}

/// `text` with the look of environment `id`; a section that says nothing any more goes.
fn put_look(text: &str, id: &str, look: &Look) -> Result<String, EditError> {
    let table = look_path(id);
    let mut text = text.to_owned();
    for (name, value) in [(NAME, &look.name), (ICON, &look.icon), (COLOR, &look.color)] {
        let value = value.clone().map(Value::String);
        text = change(&text, Key { table: &table, name }, value.as_ref())?;
    }
    let environments = Section::Environments.name();
    let Some(id) = table.strip_prefix(environments).and_then(|id| id.strip_prefix('.')) else {
        return Ok(text);
    };
    let file: toml::Table = text.parse().unwrap_or_default();
    let section = file
        .get(environments)
        .and_then(|all| all.get(id))
        .and_then(Value::as_table);
    if section.is_some_and(toml::Table::is_empty) {
        return remove(&text, environments, id);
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
                name: entry.look.name.clone(),
            })
        };
        self.servers.iter().filter_map(server).collect()
    }

    pub(in crate::vm) fn listed(&self, text: &str) -> Listed {
        let file: toml::Table = text.parse().unwrap_or_default();
        let entries = file.get(Section::Servers.name()).and_then(Value::as_table);
        Listed {
            servers: self.servers(),
            taken: entries.map(|t| t.keys().cloned().collect()).unwrap_or_default(),
            looks: {
                let servers = self.servers().into_iter().map(|server| server.env_id().to_string());
                let servers = servers.map(|id| (id.clone(), self.look(&id)));
                servers.chain(self.environments.looks.clone()).collect()
            },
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

    /// `[environments]`: the hidden ones, and a section for each environment the user gave a name or an icon.
    pub(super) fn environments(&mut self, file: &DeTable<'_>, out: &mut toml::Table, before: Option<&toml::Table>) {
        let section = Section::Environments.name();
        let mut settings = DeTable::new();
        for (key, value) in file {
            let (at, id) = (key.span().start, key.get_ref().as_ref());
            let Some(entry) = value.get_ref().as_table() else {
                settings.insert(key.clone(), value.clone());
                continue;
            };
            let path = look_path(id);
            let refuse = match id.parse() {
                Ok(EnvId::Native | EnvId::Wsl(_)) => {
                    let other = out.iter().find(|(key, value)| value.is_table() && same_env(key, id));
                    other.map(|(other, _)| format!("[{section}] has \"{other}\" and \"{id}\", which are one"))
                }
                Ok(EnvId::Ssh(key)) => Some(format!(
                    "the look of a server belongs in [{}]",
                    self::path(key.as_str())
                )),
                Err(_) => Some(format!(
                    "\"{id}\" is no environment: native or \"wsl:Ubuntu\", in quotes"
                )),
            };
            if let Some(what) = refuse {
                self.report(at, Some(path), what, IGNORED.to_owned());
                continue;
            }
            let mut look = Look::default();
            for (name, value) in entry {
                let (at, name) = (name.span().start, name.get_ref().as_ref());
                self.look(&path, at, name, value.get_ref().as_str(), &mut look);
            }
            if let Ok(look) = toml::Table::try_from(look) {
                out.insert(id.to_owned(), Value::Table(look));
            }
        }
        let empty = toml::Table::new();
        self.section(&settings, section, out, before.unwrap_or(&empty));
    }

    /// The key `name` of a look in `[section]`, which holds `text` when it is one: a wrong one is left out alone.
    fn look(&mut self, section: &str, at: usize, name: &str, text: Option<&str>, look: &mut Look) {
        let slot = match name {
            NAME => &mut look.name,
            ICON => &mut look.icon,
            COLOR => &mut look.color,
            _ => {
                let what = format!("there is no setting {name} in [{section}]");
                return self.report(at, Some(section.to_owned()), what, IGNORED.to_owned());
            }
        };
        let wrong = match text {
            None => Some("must be a text in quotes"),
            Some(text) => wrong(name, text),
        };
        match wrong {
            None => {
                *slot = if name == NAME {
                    text.and_then(named)
                } else {
                    text.map(str::to_owned)
                }
            }
            Some(must) => {
                let what = format!("{name} of [{section}] {must}");
                self.report(at, Some(section.to_owned()), what, IGNORED.to_owned());
            }
        }
    }

    /// The entry `file` of `[section]`, or what makes it unusable.
    fn server(&mut self, section: &str, file: &DeTable<'_>) -> Result<Entry, String> {
        let (mut address, mut look) = (None, Look::default());
        for (name, value) in file {
            let (at, name) = (name.span().start, name.get_ref().as_ref());
            let text = value.get_ref().as_str();
            match name {
                DESTINATION => address = Some(text.ok_or("needs its destination in quotes")?),
                _ => self.look(section, at, name, text, &mut look),
            }
        }
        let address = address.ok_or("has no destination")?;
        match destination(address) {
            Ok(destination) => Ok(Entry {
                destination: destination.as_str().to_owned(),
                look,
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
