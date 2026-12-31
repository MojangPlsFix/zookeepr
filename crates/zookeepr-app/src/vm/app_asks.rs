//! What a terminal of this computer may ask of the app (`zookeepr env …`, DECISIONS "Agents and the environments"): how an
//! environment is listed, which question is refused and why, and what the user reads of a change an agent made. Pure.
//!
//! An agent reads these texts, so none quotes what a server may have written: that would be a way for a server to speak to
//! an agent on this computer. The window shows it to the user.

use zookeepr_proto::app_ask::{EnvRow, EnvRowKind, EnvRowState};
use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{Choice, EnvId, Icon, is_none_word, parse_color, parse_icon};
use zookeepr_proto::workspace::{Taken, TakenOff};

use super::conn_state::Phase;
use super::env_look::{self, EnvEdit};
use super::rail::EnvState;
use super::server::{End, Server};
use super::server_words;
use super::ssh_remove::{self, Kept};
use super::tabs::short_name;

/// The most characters of a terminal's title and of a server's name in a notice.
const TITLE_MAX: usize = 40;
/// The most characters of a command in a notice; behind them it says how many are left out.
const COMMAND_MAX: usize = 200;
/// After a sign-in was refused, an agent's next attempt before this many ms gets the same answer without one: servers lock
/// out an address that keeps failing.
const REFUSED_FOR_MS: u64 = 30_000;

fn error(code: ErrorCode, message: impl Into<String>) -> ErrorBody {
    ErrorBody::new(code, message)
}

/// The answer to a core behind SSH, whatever it asks.
pub fn for_a_server() -> ErrorBody {
    error(
        ErrorCode::NotAvailable,
        "this works only on the computer that zookeepr's window runs on, not on a server",
    )
}

/// The answer to a question of a newer build.
pub fn unknown() -> ErrorBody {
    error(
        ErrorCode::NotAvailable,
        "the zookeepr app here is older and does not know this",
    )
    .with_hint("the user has to restart the zookeepr app")
}

/// What the user reads now would give way to a file he did not ask for.
pub fn reads(what: &str) -> ErrorBody {
    error(ErrorCode::Conflict, format!("the user is reading {what} there")).with_hint("--focus shows yours instead")
}

pub fn quitting() -> ErrorBody {
    error(ErrorCode::NotAvailable, "the zookeepr app is about to quit")
}

/// An environment as the list has it; `order`: its place on the rail, where it is shown.
pub fn row(
    id: &str,
    name: &str,
    state: EnvState,
    order: Option<usize>,
    server: Option<(&Server, Option<&End>)>,
) -> EnvRow {
    let state = match state {
        EnvState::Connected => EnvRowState::Connected,
        EnvState::Starting => EnvRowState::Connecting,
        EnvState::Stopped => EnvRowState::Stopped,
        EnvState::Away => EnvRowState::Away,
    };
    let reason = server.and_then(|(server, end)| Some(not_connected(server, end?).message));
    EnvRow {
        id: id.to_owned(),
        name: name.to_owned(),
        kind: match id.parse() {
            Ok(EnvId::Native) => EnvRowKind::Native,
            Ok(EnvId::Wsl(_)) => EnvRowKind::Wsl,
            Ok(EnvId::Ssh(_)) | Err(_) => EnvRowKind::Server,
        },
        reason: reason.filter(|_| matches!(state, EnvRowState::Away | EnvRowState::Stopped)),
        state,
        address: server.map(|(server, _)| server.destination.as_str().to_owned()),
        shown: order.is_some(),
        order: order.and_then(|order| u32::try_from(order).ok()),
        icon: None,
        color: None,
    }
}

/// The environment `env` names, by its id or its name.
pub fn find<'a>(rows: &'a [EnvRow], env: &str) -> Result<&'a EnvRow, ErrorBody> {
    if let Some(row) = rows.iter().find(|row| row.id == env) {
        return Ok(row);
    }
    let named: Vec<&EnvRow> = rows.iter().filter(|row| row.name.eq_ignore_ascii_case(env)).collect();
    match named[..] {
        [row] => Ok(row),
        [] => Err(error(ErrorCode::EnvNotFound, format!("there is no environment {env}"))
            .with_hint("zookeepr env list shows them")),
        _ => {
            let ids: Vec<&str> = named.iter().map(|row| row.id.as_str()).collect();
            Err(error(ErrorCode::Ambiguous, format!("several environments are called {env}")).with_hint(ids.join(", ")))
        }
    }
}

/// The change that the arguments of `env edit` ask for. `here`: they come from this computer itself, whose pictures the app can
/// read, and not from a distro.
pub fn edit(
    name: Option<String>,
    icon: Option<String>,
    color: Option<String>,
    address: Option<String>,
    here: bool,
) -> Result<EnvEdit, ErrorBody> {
    let check = |key: &str, text: &str| match env_look::wrong(key, text) {
        Some(why) if !is_none_word(text) => Err(error(ErrorCode::InvalidName, format!("the {key} {why}"))),
        _ => Ok(()),
    };
    let invalid = |why: String| error(ErrorCode::InvalidName, why);
    let icon = icon.map(|text| {
        let icon = parse_icon(&text).map_err(invalid)?;
        if matches!(icon, Choice::Set(Icon::Image(_))) && !here {
            let far = "a picture has to be on the computer that zookeepr's window runs on: name a glyph from here";
            return Err(error(ErrorCode::BadRequest, far));
        }
        check("icon", &text).map(|()| icon)
    });
    let color = color.map(|text| check("color", &text).and_then(|()| parse_color(&text).map_err(invalid)));
    Ok(EnvEdit {
        name: name.map(|name| Some(name).filter(|name| !name.trim().is_empty())),
        icon: icon.transpose()?,
        color: color.transpose()?,
        address,
    })
}

/// What works for a server alone was asked of `row`.
pub fn servers_only(row: &EnvRow, what: &str) -> ErrorBody {
    error(
        ErrorCode::BadRequest,
        format!("{} is no server: only a server can be {what}", row.name),
    )
}

/// The row of the distro `id`, called `name`, that the user has not added.
pub fn offered(id: &str, name: &str) -> EnvRow {
    EnvRow {
        reason: Some(only_he_adds(name)),
        ..row(id, name, EnvState::Stopped, None, None)
    }
}

fn only_he_adds(name: &str) -> String {
    format!("{name} is not added: only the user adds a WSL distro, with + below the environments in zookeepr")
}

/// An agent asked for something in, or for the adding of, the distro called `name`: putting zookeepr there is the user's.
pub fn not_added(name: &str) -> ErrorBody {
    error(ErrorCode::NeedsUser, only_he_adds(name))
}

/// Why `server` is not connected, for an agent: what it can do, or what only the user can.
pub fn not_connected(server: &Server, end: &End) -> ErrorBody {
    let name = server.name();
    match end {
        End::SignIn => error(
            ErrorCode::NeedsUser,
            format!("{name} needs a sign-in that only the user can do: connect it in zookeepr and answer there"),
        ),
        End::UnknownHost => error(
            ErrorCode::NeedsUser,
            format!(
                "{name} is new to this computer: the user has to connect it in zookeepr and confirm its fingerprint"
            ),
        ),
        End::StrictHost => error(
            ErrorCode::NeedsUser,
            format!(
                "the user's SSH settings allow only known servers, and {name} is none yet: the user has to add its key"
            ),
        ),
        End::ChangedHost(_) => error(
            ErrorCode::NeedsUser,
            format!("the identity of {name} has changed: only the user decides about that, in zookeepr"),
        ),
        End::NewerCore => error(
            ErrorCode::NeedsUser,
            format!("{name} runs a newer zookeepr: the user has to update zookeepr on this computer"),
        ),
        End::NotSetUp => not_set_up(name, "is not set up on"),
        End::Gone => not_set_up(name, "was removed from"),
        End::Unsupported(_) => error(
            ErrorCode::NotConnected,
            format!("{name} runs a system that zookeepr does not run on"),
        ),
        End::Failed(_) => error(ErrorCode::NotConnected, unquoted(name, "was not connected")),
        End::NotInstalled(words) if !words.contains("No space left") => {
            error(ErrorCode::NotConnected, unquoted(name, "could not start zookeepr"))
        }
        End::Same { .. } => error(ErrorCode::Conflict, server_words::failure(server, end)),
        End::NotInstalled(_) | End::Unreachable(_) | End::Ssh(_) | End::CannotAsk(_) | End::Bundle(_) | End::Lost => {
            error(ErrorCode::NotConnected, server_words::failure(server, end))
        }
    }
}

/// Only the user says that zookeepr may be put on the server called `name`.
fn not_set_up(name: &str, state: &str) -> ErrorBody {
    error(
        ErrorCode::NeedsUser,
        format!("zookeepr {state} {name}: the user has to open its window, choose {name} there and say yes"),
    )
}

/// The user was asked for a command whether zookeepr may be put on the server called `name`, and said no.
pub fn refused_set_up(name: &str) -> ErrorBody {
    error(
        ErrorCode::NeedsUser,
        format!("the user does not want zookeepr on {name}: do not ask again unless he says so"),
    )
}

fn unquoted(name: &str, what: &str) -> String {
    format!("{name} {what}. The reason comes from the server: the user reads it in zookeepr")
}

/// Whether the attempt an agent asks for is not made, since the last one was refused at `since` by what `end` says.
pub fn refused_lately(end: Option<&End>, since: u64, now: u64) -> bool {
    end.is_some_and(|end| *end == End::SignIn) && now.saturating_sub(since) < REFUSED_FOR_MS
}

/// What came of connecting `server`; `None` while it is not decided. `linked`: the app still connects it.
pub fn connected(server: &Server, phase: Phase, end: Option<&End>, linked: bool) -> Option<Result<(), ErrorBody>> {
    let name = server.name();
    match (phase, end) {
        (Phase::Connected, _) => Some(Ok(())),
        (Phase::Refused { .. }, _) => Some(Err(error(
            ErrorCode::NeedsUser,
            format!("{name} runs another version of zookeepr: the user has to restart its core in zookeepr"),
        ))),
        (_, Some(end)) => Some(Err(not_connected(server, end))),
        _ if !linked => Some(Err(error(
            ErrorCode::NotConnected,
            format!("{name} was disconnected meanwhile"),
        ))),
        _ => None,
    }
}

/// The hint behind the failure of a server that was just added.
pub fn kept(id: &str) -> String {
    format!("it stays in the list: zookeepr env connect {id} tries again, zookeepr env remove {id} takes it out")
}

/// `running` terminals of `name` end, or leave the window, with `what`.
pub fn runs(name: &str, running: usize, what: &str) -> ErrorBody {
    let count = match running {
        1 => "1 terminal runs".to_owned(),
        n => format!("{n} terminals run"),
    };
    error(ErrorCode::Busy, format!("{count} on {name} and {what}")).with_hint("--force does it anyway")
}

/// Why zookeepr is still on `server`.
pub fn not_removed(server: &Server, kept: &Kept) -> ErrorBody {
    match kept {
        Kept::NoLink(end) => not_connected(server, end),
        Kept::Own => error(ErrorCode::Conflict, ssh_remove::failure(server, kept)),
        Kept::Refused(_) => error(ErrorCode::Conflict, unquoted(server.name(), "still has zookeepr")),
    }
}

/// `copy.agent_servers`: the user reads what an agent did to his servers.
pub fn added(who: &str, name: &str, address: &str) -> String {
    format!("{who} added the server “{}” ({address}).", quoted(name))
}

pub fn removed(who: &str, name: &str) -> String {
    format!("{who} removed the server “{}”.", quoted(name))
}

/// `copy.agent_distro_removed`.
pub fn distro_removed(who: &str, name: &str) -> String {
    format!("{who} removed the WSL distro “{}” from the list.", quoted(name))
}

pub fn moved(who: &str, name: &str, address: &str) -> String {
    format!("{who} changed the address of “{}” to {address}.", quoted(name))
}

/// `raw`, which an agent chose, inside the quotes of a sentence: on one line, without a quote that would end it early.
fn quoted(raw: &str) -> String {
    let raw = raw.replace(['“', '”', '„', '‟', '"', '″', '＂', '〝', '〞', '〟', '❝', '❞'], "");
    short_name(&raw, TITLE_MAX)
}

/// `copy.agent_taken_off` and `copy.agent_tabs_closed`: what a command took off the list, and the tabs that went with it.
pub fn taken_off(who: &str, taken: &TakenOff) -> String {
    let what = match taken.what {
        Taken::Project => "the project ",
        Taken::Worktree => "the worktree ",
        Taken::Group => "the group ",
        Taken::Unknown => "",
    };
    let tabs = match taken.tabs {
        0 => String::new(),
        1 => " Its tab was closed.".to_owned(),
        tabs => format!(" Its {tabs} tabs were closed."),
    };
    format!("{who} removed {what}“{}” from the list.{tabs}", quoted(&taken.name))
}

/// `copy.agent_programs`: the user reads what an agent did to his own programs, with the command.
pub fn program_added(who: &str, name: &str, command: &str) -> String {
    format!(
        "{who} added the program “{}”. It runs “{}”.",
        quoted(name),
        line(command)
    )
}

pub fn program_removed(who: &str, name: &str, command: &str) -> String {
    format!(
        "{who} removed the program “{}”. It ran “{}”.",
        quoted(name),
        line(command)
    )
}

pub fn program_renamed(who: &str, old: &str, new: &str) -> String {
    format!("{who} renamed the program “{}” to “{}”.", quoted(old), quoted(new))
}

pub fn program_changed(who: &str, name: &str, (old, new): (&str, &str)) -> String {
    let (name, old, new) = (quoted(name), line(old), line(new));
    format!("{who} changed the program “{name}” from “{old}” to “{new}”.")
}

pub fn program_looks(who: &str, name: &str) -> String {
    format!("{who} changed the icon or colour of the program “{}”.", quoted(name))
}

/// `command`, which an agent may have chosen, on one line inside the quotes of a sentence.
fn line(command: &str) -> String {
    let command = &command.replace(['“', '”', '„', '‟'], "\"");
    match command.chars().count().saturating_sub(COMMAND_MAX) {
        0 => short_name(command, COMMAND_MAX),
        more => format!("{} ({more} more characters)", short_name(command, COMMAND_MAX)),
    }
}

/// `copy.agent_who`: the terminal called `title` that asked, or a command that ran in none.
pub fn who(title: Option<&str>) -> String {
    let title = title.map(quoted);
    match title.filter(|title| !title.is_empty()) {
        Some(title) => format!("The terminal “{title}”"),
        None => "A zookeepr command".to_owned(),
    }
}

/// There is no program `name` among the user's `names`.
pub fn no_program(name: &str, names: &[&str]) -> ErrorBody {
    let hint = if names.is_empty() {
        "there are none: zookeepr program add NAME -- COMMAND adds one when the user asks for it".to_owned()
    } else {
        format!("there are: {}", names.join(", "))
    };
    error(ErrorCode::BadRequest, format!("config.toml has no program {name}")).with_hint(hint)
}

#[cfg(test)]
#[path = "app_asks_tests.rs"]
mod tests;
