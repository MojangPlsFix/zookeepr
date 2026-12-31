//! The rows of the category Environments: the WSL distros the user added, those he can add, and the servers.

use super::{Act, Builder, Cell, DISCONNECT, EDIT, HIDDEN, Look, REMOVE, Row, SERVER_ADD, ServerAct, ServerRow};
use crate::vm::close::CANCEL;
use crate::vm::config::{Section as Table, same_env, servers};
use crate::vm::env_chooser::CONNECT;
use crate::vm::rail::EnvState;
use crate::vm::server_dialog::ADD;
use crate::vm::server_state;
use crate::vm::wsl_id;

/// A Windows PC that is prepared so that zookeepr reaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pc {
    This,
    Other,
}

/// `copy.pc_this`, `copy.pc_other`: the title, what it is for and the button.
pub const PC: [[&str; 3]; 2] = [
    [
        "Reach this PC from another one",
        "Opens this PC to SSH sign-ins, so that zookeepr on your other computers can connect to it.",
        "Open this PC",
    ],
    [
        "Reach another Windows PC from here",
        "Copies a text that you run on that PC. Then add the PC as a server above.",
        "Copy",
    ],
];
/// `copy.pc_told`: the text was copied, with the user's key or without one; and Windows asks for this PC.
pub const PC_TOLD: [&str; 3] = [
    "Copied. Paste it into PowerShell as administrator on that PC; it begins with '# Lets your other computers connect'. It opens that PC to sign-ins with your key and with passwords.",
    "Copied. Paste it into PowerShell as administrator on that PC; it begins with '# Lets your other computers connect'. It opens that PC to sign-ins with passwords.",
    "Windows may ask you first. Then a window opens this PC to sign-ins with passwords and says how to connect.",
];

impl Builder<'_> {
    /// A switch for every distro the user added, `Add` for each of the others, then a switch for every other id the list holds.
    pub(super) fn environments(&self) -> Vec<Row> {
        let environments = &self.input.config.environments;
        let (distros, offered, hidden) = (self.input.distros, self.input.offered, &environments.hidden);
        let gone = hidden.iter().enumerate().filter(|(i, id)| {
            let servers = self.input.servers.iter().map(|server| &server.id);
            let mut before = distros.iter().chain(offered).chain(&hidden[..*i]).chain(servers);
            !before.any(|other| same_env(other, id))
        });
        let added = distros.iter().map(|id| {
            let row = self.environment(id, None);
            let remove = self.distro_cell(id, &row.title, false);
            Row {
                reset: Some(remove),
                ..row
            }
        });
        let offered = offered.iter().map(|id| {
            let row = self.environment(id, Some("Not added."));
            let add = self.distro_cell(id, &row.title, true);
            Row {
                cells: vec![add],
                ..row
            }
        });
        let gone = gone.map(|(_, id)| self.environment(id, Some("Not found on this computer.")));
        added.chain(offered).chain(gone).collect()
    }

    /// The row of the environment `id`, of which `state` is told, with the switch that hides it.
    fn environment(&self, id: &str, state: Option<&str>) -> Row {
        let own = wsl_id::distro_of(id).unwrap_or(id);
        let title = self.input.config.name_of(id, own);
        // Called something else, it says which distro it is.
        let about = state
            .map(str::to_owned)
            .or_else(|| (title != own).then(|| format!("{own}.")));
        let about = self.with_core(id, about.unwrap_or_default());
        Row {
            id: format!("{HIDDEN}:{id}"),
            about: (!about.is_empty()).then_some(about),
            problem: self.problems.get(servers::look_path(id).as_str()).cloned(),
            cells: vec![self.shown_switch(id, &title, self.input.config.environments.is_hidden(id))],
            title,
            ..Row::default()
        }
    }

    /// `Add` or `Remove` of the distro `id`, called `title`. The file does not hold which are added.
    fn distro_cell(&self, id: &str, title: &str, add: bool) -> Cell {
        let (key, label, look) = if add {
            ("add", ADD, Look::Action)
        } else {
            ("remove", REMOVE, Look::Button)
        };
        Cell {
            id: format!("settings.distro.{key}:{id}"),
            label: label.to_owned(),
            name: format!("{label} {title}"),
            look,
            act: Some(Act::Distro { id: id.to_owned(), add }),
        }
    }

    /// On Windows: how this PC and another one are prepared, each with what came of it.
    pub(super) fn pcs(&self) -> impl Iterator<Item = Row> {
        let told = self.input.pc.into_iter();
        told.flat_map(|told| [Pc::This, Pc::Other].into_iter().zip(told))
            .map(|(pc, told)| {
                let [title, about, button] = PC[pc as usize];
                let key = match pc {
                    Pc::This => "this",
                    Pc::Other => "other",
                };
                Row {
                    id: format!("pc.{key}"),
                    title: title.to_owned(),
                    about: Some(told.clone().unwrap_or_else(|| about.to_owned())),
                    cells: vec![Cell {
                        id: format!("settings.pc:{key}"),
                        label: button.to_owned(),
                        name: format!("{button}: {title}"),
                        look: Look::Action,
                        act: Some(Act::Pc(pc)),
                    }],
                    ..Row::default()
                }
            })
    }

    /// A server: to connect or disconnect it, to change its entry, to hide it and to remove it.
    pub(super) fn server(&self, server: &ServerRow) -> Row {
        let ServerRow { id, name, address, .. } = server;
        let cell = |what: ServerAct, label: &str, live: bool| Cell {
            id: format!("settings.server.{}:{id}", what.key()),
            label: label.to_owned(),
            name: format!("{label} {name}"),
            look: Look::Button,
            act: live
                .then(|| Act::Server { id: id.clone(), what })
                .or_else(|| self.act(Act::Server { id: id.clone(), what })),
        };
        let hidden = self.input.config.environments.is_hidden(id);
        let banner = server.banner.as_ref().filter(|_| !hidden);
        let mut failed = None;
        let (state, links) = match server.state {
            _ if hidden => ("Hidden.".to_owned(), Vec::new()),
            EnvState::Connected => (
                "Connected.".to_owned(),
                vec![cell(ServerAct::Disconnect, DISCONNECT, true)],
            ),
            EnvState::Starting => (
                server_state::connecting(name, server.installing),
                vec![cell(ServerAct::Disconnect, CANCEL, true)],
            ),
            EnvState::Stopped | EnvState::Away => match banner {
                None => (
                    "Not connected.".to_owned(),
                    vec![cell(ServerAct::Connect, CONNECT, true)],
                ),
                Some(banner) => {
                    failed = Some(banner.text.clone());
                    let steps = banner.actions.iter().filter_map(|(label, act)| {
                        Some(match act {
                            server_state::Act::Connect => cell(ServerAct::Connect, label, true),
                            server_state::Act::Details => cell(ServerAct::Details, label, true),
                            server_state::Act::Show(other) => Cell {
                                act: Some(Act::Server {
                                    id: other.clone(),
                                    what: ServerAct::Show,
                                }),
                                ..cell(ServerAct::Show, label, true)
                            },
                            // The row has them, or they are about a connected server.
                            server_state::Act::Remove
                            | server_state::Act::Disconnect
                            | server_state::Act::KeepRunning
                            | server_state::Act::RestartHere
                            | server_state::Act::Read
                            | server_state::Act::Copy(_) => return None,
                        })
                    });
                    // zookeepr keeps trying: that can be ended too.
                    let away = server.state == EnvState::Away;
                    let end = away.then(|| cell(ServerAct::Disconnect, DISCONNECT, true));
                    (String::new(), steps.chain(end).collect())
                }
            },
        };
        let about = if state.is_empty() {
            address.clone()
        } else {
            format!("{address}. {state}")
        };
        let shown = self.shown_switch(id, name, hidden);
        let key = id.split_once(':').map_or(id.as_str(), |(_, key)| key);
        Row {
            id: format!("{SERVER_ADD}:{id}"),
            title: name.clone(),
            about: Some(self.with_core(id, about)),
            problem: self.problems.get(servers::path(key).as_str()).cloned(),
            failed,
            cells: links
                .into_iter()
                .chain([cell(ServerAct::Edit, EDIT, false), shown])
                .collect(),
            reset: Some(cell(ServerAct::Remove, REMOVE, false)),
            ..Row::default()
        }
    }

    /// `about` of the environment `id`, with the version of its core when that is another one.
    fn with_core(&self, id: &str, about: String) -> String {
        match self.input.about.other_core(id) {
            Some(core) if about.is_empty() => core,
            Some(core) => format!("{about} {core}"),
            None => about,
        }
    }

    /// The entries of the file that are no server: each says what is wrong with it.
    pub(super) fn wrong_servers(&self) -> Vec<Row> {
        let listed = |key: &str| self.input.config.servers.contains_key(key);
        let problems = self.problems.iter().filter_map(|(path, problem)| {
            let key = path.strip_prefix(Table::Servers.name())?.strip_prefix('.')?;
            (!listed(key)).then(|| Row {
                id: format!("{SERVER_ADD}:{path}"),
                title: key.to_owned(),
                problem: Some(problem.clone()),
                ..Row::default()
            })
        });
        problems.collect()
    }

    /// The switch that shows or hides the environment `id`, called `title`.
    fn shown_switch(&self, id: &str, title: &str, hidden: bool) -> Cell {
        Cell {
            id: format!("settings.control:{HIDDEN}:{id}"),
            label: if hidden { "Hidden" } else { "Shown" }.to_owned(),
            name: format!("Show {title}"),
            look: Look::Switch(!hidden),
            act: self.act(Act::Show {
                id: id.to_owned(),
                shown: hidden,
            }),
        }
    }
}
