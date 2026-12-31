//! FakeCore seeding: the base file's parts the core holds, and [`Seed`], which adds a base's projects to a core
//! through the wire (`project.add` of real git repositories, icons, groups, aliases and order).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use serde_json::{Value, json};
use zookeepr_proto::model::{EnvId, EnvPath, worktree_id};

use super::Client;
use crate::harness::git_fixture::{self, Checkout, Git};

/// `fixtures/<base>.toml`: the parts FakeCore seeds. Unknown keys are data for later milestones.
#[derive(Debug, Deserialize)]
pub(super) struct Base {
    pub(super) app: App,
    /// `[clock] now`: where every core's virtual clock ends once seeded.
    pub(super) clock: Clock,
    /// The environments, in the rail's discovery order (native first).
    pub(super) env: Vec<FixtureEnv>,
    /// None in `base-empty`.
    #[serde(default)]
    pub(super) project: Vec<Project>,
    #[serde(default)]
    pub(super) worktree: Vec<FixtureWorktree>,
    #[serde(default)]
    pub(super) group: Vec<Group>,
    #[serde(default)]
    pub(super) tab: Vec<Tab>,
    #[serde(default)]
    pub(super) branch: Vec<FixtureBranch>,
}

/// A `[[branch]]` git ref of a project (FIXTURES §4); the checked-out ones come from their worktrees.
#[derive(Debug, Deserialize)]
pub(super) struct FixtureBranch {
    pub(super) project: String,
    pub(super) name: String,
    pub(super) kind: String,
    #[serde(default)]
    pub(super) checked_out: Option<String>,
    #[serde(default)]
    pub(super) behind: u32,
    #[serde(default)]
    pub(super) last_commit: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Clock {
    pub(super) now: String,
}

/// An `[[env]]`: the native environment (`kind = "native"`, named after its OS), a WSL distro or a server (`ssh:<key>`).
#[derive(Debug, Deserialize)]
pub(super) struct FixtureEnv {
    pub(super) id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) distro: Option<String>,
    /// `connected` (a seeded core), `starting` or `stopped` (none).
    pub(super) state: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct App {
    #[serde(default)]
    pub(super) env_order: Vec<String>,
    pub(super) selected_env: String,
    pub(super) selected: HashMap<String, Selected>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Selected {
    pub(super) worktree: String,
    pub(super) project: String,
    #[serde(default)]
    pub(super) tab: Option<String>,
}

pub(super) fn open() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub(super) struct Project {
    pub(super) env: String,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: String,
    #[serde(default)]
    pub(super) kind: Option<String>,
    #[serde(default)]
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) color: Option<String>,
    #[serde(default = "open")]
    pub(super) open: bool,
    /// Worktree and group ids in tree order.
    #[serde(default)]
    pub(super) order: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct FixtureWorktree {
    pub(super) id: String,
    pub(super) project: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) branch: Option<String>,
    pub(super) path: String,
    #[serde(default)]
    pub(super) main: bool,
    #[serde(default)]
    pub(super) alias: bool,
    #[serde(default)]
    pub(super) git: git_fixture::State,
    /// The files of `fixtures/files/<name>` and what changed in them ([`git_fixture::Checkout::files`]).
    #[serde(default)]
    pub(super) files: Option<String>,
    #[serde(default)]
    pub(super) comments: Vec<Comment>,
    #[serde(default)]
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) color: Option<String>,
}

/// A comment on the changes of a worktree. An agent's is one of a terminal that ran before.
#[derive(Debug, Deserialize)]
pub(super) struct Comment {
    path: String,
    first: u32,
    /// The lines from there on as they were read then: what the file does not have any more is outdated.
    code: Vec<String>,
    text: String,
    /// The harness of the agent that left it; else it is the user's draft.
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    staged: bool,
}

/// Leaves the comments of `worktrees` where the core of `home` finds them when it starts: no command can leave one for an
/// agent that is none.
pub(super) fn publish_comments(home: &Path, worktrees: &[&FixtureWorktree], root: impl Fn(&str) -> PathBuf) {
    let mut last = 0;
    let mut of = |comment: &Comment| {
        last += 1;
        json!({
            "id": format!("n{last}"), "path": comment.path, "group": if comment.staged { "staged" } else { "unstaged" },
            "against": "commit", "side": "new", "first": comment.first,
            "last": comment.first + comment.code.len() as u32 - 1, "code": comment.code, "text": comment.text,
            "author": match &comment.by {
                Some(harness) => json!({ "by": "agent", "terminal": "t_0000c0de", "harness": harness }),
                None => json!({ "by": "user" }),
            },
            "created_ms": 0, "state": if comment.by.is_some() { "sent" } else { "draft" },
        })
    };
    let own = worktrees.iter().filter(|worktree| !worktree.comments.is_empty());
    let own: serde_json::Map<String, Value> = own
        .map(|worktree| {
            let path = root(&worktree.path).to_string_lossy().into_owned();
            let id = worktree_id(&EnvId::Native, &EnvPath(path));
            (id.as_str().to_owned(), worktree.comments.iter().map(&mut of).collect())
        })
        .collect();
    if own.is_empty() {
        return;
    }
    let state = home.join("state");
    std::fs::create_dir_all(&state).unwrap_or_else(|e| panic!("create {}: {e}", state.display()));
    let book = json!({ "version": 1, "last": last, "worktrees": own });
    std::fs::write(state.join("notes.json"), book.to_string()).unwrap_or_else(|e| panic!("write notes.json: {e}"));
}

#[derive(Debug, Deserialize)]
pub(super) struct Group {
    pub(super) id: String,
    pub(super) project: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) color: Option<String>,
    #[serde(default = "open")]
    pub(super) open: bool,
    #[serde(default)]
    pub(super) order: Vec<String>,
}

/// Puts the fixture's icon and colour into a request; the wire has a curated icon by its Material Design name (`owl` →
/// `md-owl`).
pub(super) fn styled(params: &mut Value, icon: Option<&str>, color: Option<&str>) {
    if let Some(icon) = icon {
        params["icon"] = json!(format!("md-{icon}"));
    }
    if let Some(color) = color {
        params["color"] = json!(color);
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct Tab {
    pub(super) id: String,
    pub(super) worktree: String,
    pub(super) title: String,
    pub(super) screen: String,
    /// An OSC 0 title the tab's program sets before it draws its screen (`s-tab-long-title`).
    #[serde(default)]
    pub(super) osc_title: Option<String>,
    /// A shell runs the screen program in front under this name (`t_nvim`: `nvim`), so the core reports it as the
    /// tab's foreground child.
    #[serde(default)]
    pub(super) foreground_child: Option<String>,
    /// The program (`shell`, or the agent harness `claude`, `codex`, `omp`, `pi`).
    #[serde(default)]
    pub(super) harness: Option<String>,
    /// The agent status word (`working`, `blocked`, `done`, `idle`, `error`), reported by the tab's program.
    #[serde(default)]
    pub(super) status: Option<String>,
    /// The last status change (RFC 3339); tabs report their statuses in this order.
    #[serde(default)]
    pub(super) since: Option<String>,
    /// A tab without a status: its last activity (RFC 3339), what its session row's time reads (`t_zk_nvim`: `1d`).
    #[serde(default)]
    pub(super) last_active: Option<String>,
    #[serde(default)]
    pub(super) msg: Option<String>,
    /// `false`: a result not yet looked at; `true` marks a done or error result seen.
    #[serde(default)]
    pub(super) seen: Option<bool>,
    /// The user pinned it.
    #[serde(default)]
    pub(super) pinned: bool,
    #[serde(default)]
    pub(super) icon: Option<String>,
    #[serde(default)]
    pub(super) color: Option<String>,
    /// A command tab's command line (`s-resuming`: `cargo watch -x test`).
    #[serde(default)]
    pub(super) command: Option<String>,
    /// `command_not_rerun`: the command came back after a crash as a fresh shell, which shows the core's note
    /// line ([`zookeepr_proto::terminal::command_note`], AC-STATE-21) above its screen.
    #[serde(default)]
    pub(super) resume: Option<String>,
}

/// The longest agent message FakeCore reports (bytes before base64).
const MSG_SEED_MAX: usize = 1024;

impl Tab {
    /// The core's note line a resumed command's fresh shell prints first, for `resume = "command_not_rerun"`.
    pub(super) fn resume_note(&self) -> Option<String> {
        match self.resume.as_deref()? {
            "command_not_rerun" => {
                let command = self
                    .command
                    .as_deref()
                    .unwrap_or_else(|| panic!("{}: no command", self.id));
                Some(zookeepr_proto::terminal::command_note(command))
            }
            other => panic!("{}: unknown resume {other:?}", self.id),
        }
    }

    /// The OSC 7501 report the tab's program prints before its screen: its status word, the harness's `app` value
    /// (the app draws the harness icon from it) and its message.
    /// `resuming` is no report but the core's own resume state (M3.A8): its tab reports nothing.
    pub(super) fn status_report(&self) -> Option<Vec<u8>> {
        let word = self.status.as_ref().filter(|word| *word != "resuming")?;
        let mut pairs = vec![("state".to_owned(), word.clone())];
        let app = match self.harness.as_deref() {
            Some("claude") => Some("claude-code"),
            other => other.filter(|h| *h != "shell"),
        };
        pairs.extend(app.map(|app| ("app".to_owned(), app.to_owned())));
        // The VT drops an OSC past its buffer: a longer fixture message (`s-attention-overflow`, AC-PANEL-23) is
        // seeded cut to its first `MSG_SEED_MAX` bytes, still past what one row shows; the app's own cut is checked
        // on the full text in `vm/agents_tests.rs`.
        pairs.extend(self.msg.as_deref().map(|msg| {
            let mut end = msg.len().min(MSG_SEED_MAX);
            while !msg.is_char_boundary(end) {
                end -= 1;
            }
            ("msg".to_owned(), msg[..end].to_owned())
        }));
        Some(zookeepr_testkit::script::status_report(&pairs))
    }
}

/// Seeding one base's projects into a core.
pub(super) struct Seed<'a> {
    pub(super) base: &'a Base,
    pub(super) git: Git,
    /// Where the configured (never fetched) `origin` URLs point.
    pub(super) origins: PathBuf,
    pub(super) expand: &'a dyn Fn(&str) -> PathBuf,
    pub(super) ids: HashMap<String, String>,
    pub(super) collapsed: Vec<String>,
}

/// A path as the core reports it, for matching listed worktrees to fixture ones.
pub(super) fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

impl Seed<'_> {
    pub(super) fn project(&mut self, client: &mut Client, project: &Project) {
        let root = (self.expand)(&project.path);
        let worktrees: Vec<&FixtureWorktree> = self.base.worktree.iter().filter(|w| w.project == project.id).collect();
        let git = project.kind.as_deref() == Some("git");
        if git {
            let checkout = |w: &FixtureWorktree| Checkout {
                path: (self.expand)(&w.path),
                branch: w.branch.clone().unwrap_or_else(|| panic!("{}: no branch", w.id)),
                state: w.git,
                files: w
                    .files
                    .as_ref()
                    .map(|name| crate::harness::ui_dir().join("fixtures/files").join(name)),
            };
            let main = worktrees
                .iter()
                .find(|w| w.main)
                .unwrap_or_else(|| panic!("{}: no main worktree", project.id));
            let linked: Vec<Checkout> = worktrees.iter().filter(|w| !w.main).map(|w| checkout(w)).collect();
            let refs: Vec<git_fixture::Ref> = (self.base.branch.iter())
                .filter(|b| b.project == project.id && b.checked_out.is_none())
                .map(|b| git_fixture::Ref {
                    name: b.name.clone(),
                    remote: b.kind == "remote",
                    behind: b.behind,
                    last_commit: b.last_commit.clone(),
                })
                .collect();
            self.git
                .repo(&self.origins.join(&project.id), &checkout(main), &linked, &refs);
        } else {
            std::fs::create_dir_all(&root).unwrap_or_else(|e| panic!("create {}: {e}", root.display()));
        }
        let view = client.call(
            "project.add",
            json!({ "path": root, "name": project.name, "folder": !git }),
        );
        let id = view["id"]
            .as_str()
            .unwrap_or_else(|| panic!("project.add: {view}"))
            .to_owned();
        self.ids.insert(project.id.clone(), id.clone());
        if !project.open {
            self.collapsed.push(id.clone());
        }
        if project.icon.is_some() || project.color.is_some() {
            let mut params = json!({ "id": id });
            styled(&mut params, project.icon.as_deref(), project.color.as_deref());
            client.call("project.rename", params);
        }
        let groups: Vec<&Group> = self.base.group.iter().filter(|g| g.project == project.id).collect();
        for group in &groups {
            let mut params = json!({ "project": id, "name": group.name });
            styled(&mut params, group.icon.as_deref(), group.color.as_deref());
            client.call("group.create", params);
            let key = format!("{id}/{}", group.name);
            if !group.open {
                self.collapsed.push(key.clone());
            }
            self.ids.insert(group.id.clone(), key);
        }

        let listed = client.call("worktree.list", json!({ "project": id, "refresh": git }));
        for w in &worktrees {
            let want = canonical(&(self.expand)(&w.path));
            let found = listed
                .as_array()
                .into_iter()
                .flatten()
                .find(|l| l["path"].as_str().is_some_and(|p| canonical(Path::new(p)) == want));
            let real = found
                .and_then(|l| l["id"].as_str())
                .unwrap_or_else(|| panic!("{}: {} not listed in {listed}", project.id, w.id));
            self.ids.insert(w.id.clone(), real.to_owned());
            let mut change = json!({ "id": real });
            if w.alias {
                change["name"] = json!(w.name);
            }
            styled(&mut change, w.icon.as_deref(), w.color.as_deref());
            if change.as_object().is_some_and(|change| change.len() > 1) {
                client.call("worktree.rename", change);
            }
        }
        for group in &groups {
            for member in &group.order {
                client.call("worktree.move", json!({ "id": self.ids[member], "group": group.name }));
            }
        }
        // The fixture's order: the ungrouped worktrees as listed in `order`, then each group's members.
        let order: Vec<&str> = project
            .order
            .iter()
            .flat_map(|entry| match groups.iter().find(|g| g.id == *entry) {
                Some(group) => group.order.iter().map(String::as_str).collect(),
                None => vec![entry.as_str()],
            })
            .filter(|entry| worktrees.iter().any(|w| w.id == *entry && !w.main))
            .collect();
        for (position, entry) in order.iter().enumerate() {
            client.call(
                "worktree.update",
                json!({ "id": self.ids[*entry], "order": position + 1 }),
            );
        }
    }
}
