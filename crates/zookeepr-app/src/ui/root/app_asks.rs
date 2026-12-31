//! What a terminal of this computer asks of the app (`zookeepr env …`, `config …`, `program …`, `terminal new --program`): done through the same
//! functions as the user's clicks, with a window or in the tray, but never with a question of `ssh`. What is refused, and
//! every word of an answer, is `vm/app_asks.rs`'s.

use super::focus::Focus;
use gpui::{Context, Window};
use serde::Serialize;
use serde_json::{Value, json};
use zookeepr_proto::app_ask::{AppAsked, AppOp, EnvRemoved, EnvRow, Program};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{Against, ChangeGroup, ChangeId};
use zookeepr_proto::ids::TerminalId;

use super::envs::gone;
use super::servers::{id_of, key_of};
use super::{RootView, programs};
use crate::ui::window::AppConfig;
use crate::vm::app_asks;
use crate::vm::config::ChangeError;
use crate::vm::config::servers::Step;
use crate::vm::conn_state::Phase;
use crate::vm::files::state::Files;
use crate::vm::notice::{Notice, NoticeKind};
use crate::vm::rail::{NATIVE_ID, wsl_env_id};
use crate::vm::server::{End, Server};
use crate::vm::server_remove::There;
use crate::vm::ssh_remove::Kept;
use crate::vm::wsl_id;

/// The questions whose answer takes a server.
#[derive(Default)]
pub(super) struct AppAsks(Vec<Waiting>);

struct Waiting {
    /// The environment that asks, its link, and the question's number there.
    from: (usize, u64, u64),
    /// The server's environment id; empty for what is about none.
    id: String,
    what: Waits,
}

enum Waits {
    /// Until it is connected, or is not; `added` for this question; `who` wants it.
    Connect { added: bool, who: String },
    /// Until the release check that runs has ended.
    Update,
    /// Until zookeepr is off the server and the server out of the list; who removed it, as which name.
    Remove { who: String, name: String },
}

/// What becomes of a question.
enum Done {
    Now(Value),
    Later(String, Waits),
}

fn value(of: &impl Serialize) -> Result<Value, ErrorBody> {
    serde_json::to_value(of).map_err(|err| ErrorBody::new(ErrorCode::Internal, err.to_string()))
}

pub(super) fn refused(error: ChangeError) -> ErrorBody {
    let (code, message) = match error {
        ChangeError::Refused(why) => (ErrorCode::BadRequest, why),
        ChangeError::NotSaved(why) => (ErrorCode::Conflict, format!("not saved: {why}")),
    };
    ErrorBody::new(code, message)
}

fn busy(message: String) -> ErrorBody {
    ErrorBody::new(ErrorCode::Busy, message)
}

/// The distros of this computer that the user has not added.
fn offered_rows(cx: &gpui::App) -> impl Iterator<Item = EnvRow> {
    let config = cx.try_global::<AppConfig>().into_iter();
    config.flat_map(|config| {
        config.offered().iter().map(|distro| {
            let id = wsl_env_id(&distro.name);
            app_asks::offered(&id, &config.config().name_of(&id, &distro.name))
        })
    })
}

impl RootView {
    pub(super) fn app_asked(
        &mut self,
        env: usize,
        asked: AppAsked,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.session.as_ref() else { return };
        let from = (env, s.envs[env].link_no(), asked.ask);
        let done = if s.quit.is_some() {
            Err(app_asks::quitting())
        } else {
            self.do_asked(env, asked, window, cx)
        };
        match done {
            Ok(Done::Later(id, what)) => {
                self.app_asks.0.push(Waiting { from, id, what });
                self.settle_app_asks(cx);
            }
            Ok(Done::Now(value)) => self.answer_ask(from, Ok(value)),
            Err(error) => self.answer_ask(from, Err(error)),
        }
        cx.notify();
    }

    fn answer_ask(&mut self, (env, link, ask): (usize, u64, u64), result: Result<Value, ErrorBody>) {
        if let Some(s) = self.session.as_mut() {
            s.envs[env].answer(link, ask, result);
        }
    }

    fn do_asked(
        &mut self,
        from: usize,
        asked: AppAsked,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<Done, ErrorBody> {
        let who = self.who_asks(from, asked.by.as_ref());
        let mut rows = self.env_rows(cx);
        let added = rows.len();
        rows.extend(offered_rows(cx));
        // What is not added is listed, and nothing else: only the user puts zookeepr into a distro.
        let find = |env: &str| {
            let row = app_asks::find(&rows, env)?;
            match rows[added..].contains(row) {
                true => Err(app_asks::not_added(&row.name)),
                false => Ok(row.clone()),
            }
        };
        match asked.op {
            AppOp::EnvList => value(&rows).map(Done::Now),
            AppOp::ProgramList => value(&programs::rows(cx)).map(Done::Now),
            AppOp::ProgramAdd {
                name,
                command,
                icon,
                color,
            } => {
                let look = app_asks::edit(None, icon, color, None, self.is_native(from))?;
                let row = self.add_program_for_agent(&name, command, &look, &who, cx)?;
                value(&row).map(Done::Now)
            }
            AppOp::ProgramEdit {
                name,
                new_name,
                command,
                icon,
                color,
            } => {
                let look = app_asks::edit(None, icon, color, None, self.is_native(from))?;
                let row = self.edit_program_for_agent(&name, (new_name, command), &look, &who, cx)?;
                value(&row).map(Done::Now)
            }
            AppOp::ProgramRemove { name } => {
                let gone = self.remove_program_for_agent(&name, &who, cx)?;
                value(&gone).map(Done::Now)
            }
            AppOp::Program { name } => {
                let program = programs::named(&name, cx)?;
                let look = self
                    .session
                    .as_ref()
                    .map(|s| programs::look_in(&program, &s.envs[from]));
                let (icon, color) = look.unwrap_or_default();
                let command = program.command;
                value(&Program { command, icon, color }).map(Done::Now)
            }
            AppOp::EnvAdd { address, .. } if wsl_id::distro_of(&address).is_some() => {
                let row = find(&address)?;
                let there = format!("{} is there already", row.name);
                Err(ErrorBody::new(ErrorCode::Conflict, there))
            }
            AppOp::EnvAdd { address, name } => {
                let name = name.unwrap_or_default();
                let added = self.change_servers(|listed| listed.add(&address, &name, None), false, window, cx);
                let Some(server) = added.map_err(refused)? else {
                    return Err(ErrorBody::new(ErrorCode::Internal, "the server is not in the list"));
                };
                let id = id_of(&server.key);
                let told = app_asks::added(&who, server.name(), server.destination.as_str());
                self.tell_change_of(Some(id.clone()), told);
                Ok(Done::Later(id, Waits::Connect { added: true, who }))
            }
            AppOp::EnvConnect { env } => {
                let row = find(&env)?;
                if Self::server(&row.id, cx).is_none() {
                    return Err(app_asks::servers_only(&row, "connected"));
                }
                if !row.shown {
                    let hidden = ErrorBody::new(ErrorCode::Conflict, format!("{} is hidden", row.name));
                    return Err(hidden.with_hint(format!("zookeepr env show {}", row.id)));
                }
                self.connect_for_agent(&row, window, cx)?;
                Ok(Done::Later(row.id, Waits::Connect { added: false, who }))
            }
            AppOp::EnvDisconnect { env, force } => {
                let row = find(&env)?;
                if Self::server(&row.id, cx).is_none() {
                    return Err(app_asks::servers_only(&row, "disconnected"));
                }
                let env = self.free(&row)?;
                self.outlives(&row, env, force)?;
                self.disconnect_server(env, window, cx);
                self.row_of(&row.id, cx).map(Done::Now)
            }
            AppOp::EnvShow { env, shown, force } => {
                let row = find(&env)?;
                if !shown && row.shown && row.id != NATIVE_ID {
                    let env = self.free(&row)?;
                    if env == from {
                        let inside = format!("this command runs in {}, which ends its connection", row.name);
                        return Err(ErrorBody::new(ErrorCode::CallerInside, inside));
                    }
                    self.outlives(&row, env, force)?;
                }
                self.show_env_in_rail(&row.id, shown, cx)
                    .map_err(ErrorBody::bad_request)?;
                self.reconcile_hidden(window, cx);
                self.row_of(&row.id, cx).map(Done::Now)
            }
            AppOp::EnvMove { env, order } => {
                let row = find(&env)?;
                if !row.shown {
                    let hidden = ErrorBody::new(ErrorCode::Conflict, format!("{} is hidden", row.name));
                    return Err(hidden.with_hint(format!("zookeepr env show {}", row.id)));
                }
                self.move_env(&row.id, usize::try_from(order).unwrap_or(usize::MAX), cx);
                self.row_of(&row.id, cx).map(Done::Now)
            }
            AppOp::EnvRemove { env, uninstall, force } => {
                let row = find(&env)?;
                self.remove_for_agent(&row, uninstall, force, (from, who), window, cx)
            }
            AppOp::EnvEdit {
                env,
                name,
                icon,
                color,
                address,
            } => {
                let row = find(&env)?;
                let change = app_asks::edit(name, icon, color, address, self.is_native(from))?;
                let moves = change.address.is_some() && row.address.is_some();
                if moves {
                    let env = self.free(&row)?;
                    self.outlives(&row, env, false).map_err(|error| {
                        error.with_hint(format!("zookeepr env disconnect {} --force ends them first", row.id))
                    })?;
                }
                self.edit_env(&row.id, change, window, cx)
                    .map_err(ErrorBody::bad_request)?;
                if let Some(server) = Self::server(&row.id, cx).filter(|_| moves) {
                    let text = app_asks::moved(&who, server.name(), server.destination.as_str());
                    self.tell_change(text);
                }
                self.row_of(&row.id, cx).map(Done::Now)
            }
            AppOp::Show(target) => {
                let focus = self.focus_asked(Focus::activate(from, target), window, cx);
                Ok(Done::Now(json!({ "focus": focus })))
            }
            AppOp::UpdateCheck => {
                self.check_updates_for_agent(cx);
                Ok(Done::Later(String::new(), Waits::Update))
            }
            AppOp::ConfigList { section } => {
                let rows = self.settings_for_agent(cx, |settings| settings.list(section.as_deref()))?;
                value(&rows).map(Done::Now)
            }
            AppOp::ConfigGet { key } => {
                let row = self.settings_for_agent(cx, |settings| settings.get(&key))?;
                value(&row).map(Done::Now)
            }
            AppOp::ConfigSet { key, value: text } => {
                let row = self.change_for_agent(&key, Some(&text), &who, cx)?;
                value(&row).map(Done::Now)
            }
            AppOp::ConfigReset { key } => {
                let row = self.change_for_agent(&key, None, &who, cx)?;
                value(&row).map(Done::Now)
            }
            AppOp::FileOpen {
                worktree,
                path,
                line,
                focus,
            } => {
                let open = move |files: &mut Files, now| files.open_file(&path, line, now);
                self.show_for_agent((from, &worktree), None, focus, open, window, cx)?;
                Ok(Done::Now(json!({})))
            }
            AppOp::ChangesOpen {
                against: Against::Unknown(_),
                ..
            }
            | AppOp::Unknown => Err(app_asks::unknown()),
            AppOp::ChangesOpen {
                worktree,
                against,
                path,
                focus,
            } => {
                let of = against.clone();
                let open = move |files: &mut Files, now| {
                    files.compare_with(of, now);
                    let group = ChangeGroup::Branch;
                    files.open_changes(path.map(|path| (ChangeId { group, path }, false)), now);
                };
                self.show_for_agent((from, &worktree), Some(&against), focus, open, window, cx)?;
                Ok(Done::Now(json!({})))
            }
        }
    }

    /// Whether environment `env` is this computer itself, whose pictures the app can read.
    fn is_native(&self, env: usize) -> bool {
        self.session.as_ref().is_some_and(|s| s.envs[env].spec.id == NATIVE_ID)
    }

    /// Who the user reads that did it.
    fn who_asks(&self, env: usize, by: Option<&TerminalId>) -> String {
        let terminals = self.session.as_ref().map(|s| &s.envs[env].terminals);
        let by = by.and_then(|by| terminals?.iter().find(|t| t.id == *by));
        app_asks::who(by.map(|t| t.title.as_str()))
    }

    /// Every environment: those on the rail in its order, then the hidden ones.
    fn env_rows(&self, cx: &gpui::App) -> Vec<EnvRow> {
        let Some(s) = self.session.as_ref() else {
            return Vec::new();
        };
        let shown: Vec<String> = self.rail_envs(cx).into_iter().map(|env| env.id).collect();
        let hidden = s.envs.iter().map(|env| env.spec.id.clone());
        let hidden = hidden.filter(|id| !shown.contains(id) && !gone(id, cx));
        let ids: Vec<String> = shown.iter().cloned().chain(hidden).collect();
        ids.iter()
            .enumerate()
            .filter_map(|(at, id)| {
                let conn = s.envs.iter().find(|env| env.spec.id == *id)?;
                let server = Self::server(id, cx);
                let look = cx.try_global::<AppConfig>().map(|c| c.config().look(id));
                let look = look.unwrap_or_default();
                let row = app_asks::row(
                    id,
                    &conn.spec.name,
                    conn.rail_state(),
                    (at < shown.len()).then_some(at),
                    server.as_ref().map(|server| (server, conn.state.reason())),
                );
                Some(EnvRow {
                    icon: look.icon,
                    color: look.color,
                    ..row
                })
            })
            .collect()
    }

    /// The answer with the environment `id` as it is now.
    fn row_of(&mut self, id: &str, cx: &mut Context<Self>) -> Result<Value, ErrorBody> {
        self.refresh_rail(cx);
        value(app_asks::find(&self.env_rows(cx), id)?)
    }

    /// The environment of `row`, unless the user or a removal is at it now.
    fn free(&self, row: &EnvRow) -> Result<usize, ErrorBody> {
        let env = self.env_index(&row.id);
        let env = env.ok_or_else(|| ErrorBody::new(ErrorCode::EnvNotFound, format!("{} is gone", row.name)))?;
        if self.removing_server(&row.id) {
            return Err(busy(format!("zookeepr is being taken off {} now", row.name)));
        }
        if self.signing_in(&row.id) || self.adding_server(&row.id) {
            return Err(busy(format!("the user is connecting {} now", row.name)));
        }
        Ok(env)
    }

    /// How many programs run in environment `env`, as far as it said.
    fn running(&self, env: usize) -> usize {
        let conn = self.session.as_ref().map(|s| &s.envs[env]);
        conn.map_or(0, |conn| {
            conn.terminals.iter().filter(|t| t.running).count() + conn.unlisted()
        })
    }

    /// Refuses to end the connection of environment `env` where its terminals end with it.
    fn outlives(&self, row: &EnvRow, env: usize, force: bool) -> Result<(), ErrorBody> {
        let state = self.session.as_ref().map(|s| &s.envs[env].state);
        let ends = state.is_some_and(|state| state.phase() == Phase::Connected && state.degraded());
        match self.running(env) {
            running if ends && running > 0 && !force => {
                Err(app_asks::runs(&row.name, running, "would end with the connection"))
            }
            _ => Ok(()),
        }
    }

    /// Connects the server of `row` without a question, unless an attempt runs already.
    fn connect_for_agent(
        &mut self,
        row: &EnvRow,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<(), ErrorBody> {
        if self.signing_in(&row.id) || self.adding_server(&row.id) {
            return Ok(());
        }
        let env = self.free(row)?;
        let now = self.now_ms(cx);
        let Some(s) = self.session.as_ref() else { return Ok(()) };
        let conn = &s.envs[env];
        let settled = match conn.state.phase() {
            Phase::Connected | Phase::Refused { .. } => true,
            Phase::Disconnected { since } => app_asks::refused_lately(conn.state.end(), since, now),
            Phase::NotDeployed | Phase::Starting => false,
        };
        if !settled && conn.wire().is_none() {
            self.end_server_link(env, true, window, cx);
            self.spawn_link(env, cx);
            self.refresh_rail(cx);
        }
        Ok(())
    }

    /// `by`: the environment that asks, and who the user reads it was.
    fn remove_for_agent(
        &mut self,
        row: &EnvRow,
        uninstall: bool,
        force: bool,
        (from, who): (usize, String),
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<Done, ErrorBody> {
        let Some(server) = Self::server(&row.id, cx) else {
            return self.remove_distro_for_agent(row, uninstall, force, (from, who), window, cx);
        };
        let env = self.free(row)?;
        let name = &row.name;
        match self.there(env) {
            There::Same(..) if uninstall => {
                let same = format!("{name} is the same server as another environment, whose terminals would end");
                return Err(ErrorBody::new(ErrorCode::Conflict, same));
            }
            There::Away if uninstall => {
                let away = format!("{name} is not connected, so zookeepr cannot be taken off it");
                return Err(ErrorBody::new(ErrorCode::NotConnected, away));
            }
            There::Untold if !force => {
                let untold = format!("{name} has not said yet what runs there");
                return Err(busy(untold).with_hint("--force does it anyway"));
            }
            There::Told(_) if !force && self.running(env) > 0 => {
                let what = if uninstall {
                    "would end"
                } else {
                    "would leave the window"
                };
                return Err(app_asks::runs(name, self.running(env), what));
            }
            There::Same(..) | There::Away | There::Untold | There::Told(_) => {}
        }
        if uninstall {
            self.uninstall_server(&server, false, window, cx);
            let name = name.clone();
            return Ok(Done::Later(row.id.clone(), Waits::Remove { who, name }));
        }
        self.change_servers(|_| Ok(vec![Step::Remove(server.key.clone())]), false, window, cx)
            .map_err(refused)?;
        self.tell_change(app_asks::removed(&who, name));
        value(&EnvRemoved {
            removed: row.id.clone(),
            uninstalled: false,
        })
        .map(Done::Now)
    }

    /// Takes the distro of `row` out of the list; nothing in it changes.
    fn remove_distro_for_agent(
        &mut self,
        row: &EnvRow,
        uninstall: bool,
        force: bool,
        (from, who): (usize, String),
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Result<Done, ErrorBody> {
        if wsl_id::distro_of(&row.id).is_none() {
            return Err(ErrorBody::bad_request("this computer cannot be removed"));
        }
        if uninstall {
            return Err(app_asks::servers_only(row, "uninstalled from here"));
        }
        let env = self.free(row)?;
        let name = &row.name;
        if env == from {
            let inside = format!("this command runs in {name}, which ends its connection");
            return Err(ErrorBody::new(ErrorCode::CallerInside, inside));
        }
        if !force && self.running(env) > 0 {
            return Err(app_asks::runs(name, self.running(env), "would leave the window"));
        }
        self.remove_distro(&row.id, window, cx);
        self.tell_change(app_asks::distro_removed(&who, name));
        value(&EnvRemoved {
            removed: row.id.clone(),
            uninstalled: false,
        })
        .map(Done::Now)
    }

    /// The user reads what an agent did, each change until he dismisses it: no other notice takes its place.
    pub(super) fn tell_change(&mut self, text: String) {
        self.tell_change_of(None, text);
    }

    /// Likewise of the server `id`, as long as it is in the list.
    fn tell_change_of(&mut self, id: Option<String>, text: String) {
        let told = (Notice::new(NoticeKind::Info, text), id);
        if self.agent_notices.last() != Some(&told) {
            self.agent_notices.push(told);
        }
    }

    /// zookeepr is still on `server`: who waits for its removal hears why.
    pub(super) fn removal_failed(&mut self, server: &Server, kept: &Kept) {
        let id = id_of(&server.key);
        let waiting = std::mem::take(&mut self.app_asks.0);
        for ask in waiting {
            if ask.id == id && matches!(ask.what, Waits::Remove { .. }) {
                self.answer_ask(ask.from, Err(app_asks::not_removed(server, kept)));
            } else {
                self.app_asks.0.push(ask);
            }
        }
    }

    /// After every change: the questions whose server is connected, or is not, or is gone, get their answer.
    pub(super) fn settle_app_asks(&mut self, cx: &mut Context<Self>) {
        if self.app_asks.0.is_empty() {
            return;
        }
        let mut waiting = std::mem::take(&mut self.app_asks.0);
        waiting.retain(|ask| match self.settled(ask, cx) {
            Some(result) => {
                self.answer_ask(ask.from, result);
                false
            }
            None => true,
        });
        self.app_asks.0 = waiting;
    }

    fn settled(&mut self, ask: &Waiting, cx: &mut Context<Self>) -> Option<Result<Value, ErrorBody>> {
        let server = Self::server(&ask.id, cx);
        let done = match (&ask.what, server) {
            (Waits::Update, _) => value(&self.update_told(cx)?),
            (Waits::Remove { .. }, Some(_)) => return None,
            (Waits::Remove { who, name }, None) => {
                self.tell_change(app_asks::removed(who, name));
                value(&EnvRemoved {
                    removed: ask.id.clone(),
                    uninstalled: true,
                })
            }
            (Waits::Connect { .. }, None) => Err(ErrorBody::new(ErrorCode::EnvNotFound, "it was removed meanwhile")),
            (Waits::Connect { added, .. }, Some(server)) => {
                let env = self.env_index(&ask.id)?;
                let s = self.session.as_ref()?;
                let conn = &s.envs[env];
                // The user is asked, where he can see it.
                if self.window.is_some() && conn.state.end().is_some_and(End::wants_set_up) {
                    return None;
                }
                let result = app_asks::connected(&server, conn.state.phase(), conn.state.end(), conn.linked)?;
                match result {
                    Ok(()) => self.row_of(&ask.id, cx),
                    Err(error) if *added => Err(error.with_hint(app_asks::kept(&ask.id))),
                    Err(error) => Err(error),
                }
            }
        };
        Some(done)
    }

    /// The server that a command wants connected and that zookeepr is not set up on, and whose command it is.
    pub(super) fn command_wants_set_up(&self, cx: &gpui::App) -> Option<(String, String)> {
        let s = self.session.as_ref()?;
        self.app_asks.0.iter().find_map(|ask| {
            let Waits::Connect { who, .. } = &ask.what else {
                return None;
            };
            let env = self.env_index(&ask.id)?;
            let wants = s.envs[env].state.end().is_some_and(End::wants_set_up) && Self::server(&ask.id, cx).is_some();
            wants.then(|| (ask.id.clone(), who.clone()))
        })
    }

    /// The user does not want zookeepr on the server `id`: every command that waits for it hears so, and one that was added
    /// for a command leaves the list.
    pub(super) fn refuse_command(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = Self::server(id, cx) else { return };
        let mut added = false;
        for ask in std::mem::take(&mut self.app_asks.0) {
            match ask.what {
                Waits::Connect { added: new, .. } if ask.id == id => {
                    added |= new;
                    self.answer_ask(ask.from, Err(app_asks::refused_set_up(server.name())));
                }
                _ => self.app_asks.0.push(ask),
            }
        }
        if added {
            self.drop_server(&server.key, Some(window), cx);
        }
    }

    fn removing_server(&self, id: &str) -> bool {
        key_of(id).is_some_and(|key| self.servers.removes(&key))
    }

    fn adding_server(&self, id: &str) -> bool {
        key_of(id).is_some_and(|key| self.servers.adds(&key))
    }
}
