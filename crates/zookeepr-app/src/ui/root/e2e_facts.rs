//! What the E2E invariant checker reads (`test-hooks` builds, `$.facts` of the control channel's `query`,
//! testing/E2E.md §2.6): the selected environment and what each part of the window shows for it (rail, tree, tab
//! strip, the visible tab's stream, each environment's attachments and last `app.view`, the open dialog and palette
//! with the environment their target lives in), so a check can tell when they disagree.

use serde_json::{Value, json};

use super::{RootView, Session};
use crate::vm::agents::{agents, attention};
use crate::vm::close::Action;
use crate::vm::e2e_control::phase_name;
use crate::vm::palette::{Mode, Step};
use crate::vm::projects::tab_worktree;

/// What an id names in an environment's lists.
#[derive(Clone, Copy)]
enum Kind {
    Terminal,
    Worktree,
    Project,
}

/// The environment whose lists hold `id` as a `kind`.
fn owner<'a>(s: &'a Session, kind: Kind, id: &str) -> Option<&'a str> {
    s.envs
        .iter()
        .find(|e| match kind {
            Kind::Terminal => e.terminals.iter().any(|t| t.id.as_str() == id),
            Kind::Worktree => e.worktrees().iter().any(|w| w.id.as_str() == id),
            Kind::Project => e.projects().iter().any(|p| p.project.id.as_str() == id),
        })
        .map(|e| e.spec.id.as_str())
}

impl RootView {
    /// `$.facts`; `null` before the session exists.
    pub fn e2e_facts(&self, cx: &gpui::App) -> Value {
        let Some(s) = self.session.as_ref() else {
            return Value::Null;
        };
        let conn = s.env();
        let tree = self.projects.read(cx).tree();
        let rail_selected: Vec<&str> = s
            .rail
            .read(cx)
            .model()
            .envs
            .iter()
            .filter(|e| e.selected)
            .map(|e| e.id.as_str())
            .collect();
        let terminals: Vec<Value> = conn
            .terminals
            .iter()
            .map(|t| {
                json!({
                    "id": t.id.as_str(),
                    "worktree": tab_worktree(&t.worktree, &t.cwd),
                    "kind": t.kind,
                    "running": t.running,
                })
            })
            .collect();
        let active = s.active.as_deref().map(|id| {
            json!({
                "id": id,
                "pending": s.pending.contains(id),
                "attached": conn.plan.is_attached(id),
                "mirror": self.terminal_view(id).is_some(),
                "taken": s.taken().is_some(),
            })
        });
        let envs: Vec<Value> = s
            .envs
            .iter()
            .map(|e| {
                json!({
                    "id": e.spec.id,
                    "phase": phase_name(e.state.phase()),
                    "linked": e.linked,
                    "attached": e.plan.attached().collect::<Vec<_>>(),
                    "app_view": e.state.sent_view().map(|v| json!({
                        "visible": v.visible,
                        "focused": v.focused,
                        "selected_project": v.selected_project,
                        "selected_worktree": v.selected_worktree,
                        "visible_terminal": v.visible_terminal,
                    })),
                })
            })
            .collect();
        let dialog = self.dialog(cx).map(|d| {
            let (kind, target, of) = match &d.action {
                Action::CloseTab { id, .. } => ("close_tab", Some(id.as_str()), Some(Kind::Terminal)),
                Action::Paste { terminal, .. } => ("paste", Some(terminal.as_str()), Some(Kind::Terminal)),
                Action::CloseOthers(all) => ("close_others", Some(all.kept.as_str()), Some(Kind::Terminal)),
                Action::Quit => ("quit", None, None),
                Action::RestartHere => ("restart_here", None, None),
                Action::Leave => ("leave", None, None),
                Action::StayOpen => ("stay_open", None, None),
                Action::RemoveServer { .. } => ("remove_server", None, None),
                Action::RemoveDistro { .. } => ("remove_distro", None, None),
                Action::SetUp { .. } => ("set_up", None, None),
                Action::Agents(_) => ("agents", None, None),
                Action::UpdateFirst { .. } => ("update_first", None, None),
                Action::RemoveWorktree(r) => ("remove_worktree", Some(r.id.as_str()), Some(Kind::Worktree)),
                Action::RemoveProject { id, .. } => ("remove_project", Some(id.as_str()), Some(Kind::Project)),
                Action::RestartAgent { id } => ("restart_agent", Some(id.as_str()), Some(Kind::Terminal)),
                Action::HideWorktree(h) => ("hide_worktree", Some(h.id.as_str()), Some(Kind::Worktree)),
            };
            let env = target.zip(of).and_then(|(id, of)| owner(s, of, id));
            json!({"kind": kind, "target": target, "env": env})
        });
        let palette = self.palette().map(|p| {
            let target = match p.read(cx).palette().mode() {
                Mode::Text(Step::RenameTab(id)) => Some((Kind::Terminal, id.as_str())),
                Mode::Text(Step::NewWorktree(source) | Step::From(source, _)) => {
                    Some((Kind::Project, source.project.as_str()))
                }
                _ => None,
            };
            json!({
                "target": target.map(|(_, id)| id),
                "env": target.and_then(|(of, id)| owner(s, of, id)),
            })
        });
        let sessions = self.sessions_now(cx);
        let row = |x: &&crate::vm::agents::Session| {
            json!({
                "env": x.env,
                "tab": x.tab,
                "project": x.project,
                "worktree": x.worktree,
                "status": x.status.as_ref().map(|st| format!("{st:?}").to_lowercase()),
                "agent": x.agent,
            })
        };
        json!({
            "env": conn.spec.id,
            "phase": phase_name(conn.state.phase()),
            "stale": s.env().stale,
            "rail_selected": rail_selected,
            "env_projects": conn.projects().iter().map(|p| p.project.id.as_str()).collect::<Vec<_>>(),
            "env_worktrees": conn
                .worktrees()
                .iter()
                .map(|w| json!({"id": w.id.as_str(), "path": w.path.as_str()}))
                .collect::<Vec<_>>(),
            "tree_projects": tree.projects().iter().map(|p| p.project.id.as_str()).collect::<Vec<_>>(),
            "tree_worktrees": tree.worktrees().iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
            "tree_selected": tree.selected_id(),
            "strip_worktree": s.strip_worktree,
            "strip": self.tab_ids(cx),
            "pending": s.pending.of_env(s.selected).map(|p| p.key.as_str()).collect::<Vec<_>>(),
            "terminals": terminals,
            "active": active,
            "covered": self.terminal_covered(),
            "envs": envs,
            "dialog": dialog,
            "palette": palette,
            "attention": attention(&sessions).iter().map(row).collect::<Vec<_>>(),
            "agents": agents(&sessions).iter().map(row).collect::<Vec<_>>(),
        })
    }
}
