//! What the primary button does: validation (AC-MODAL-22, AC-MODAL-24) and the request with what changed.

use serde::Serialize;
use zookeepr_proto::model::{Choice, EnvPath, Icon, NONE};
use zookeepr_proto::terminal::TERMINAL_UPDATE;
use zookeepr_proto::workspace::{
    GROUP_CREATE, GROUP_RENAME, GroupCreate, GroupRename, PROJECT_RENAME, ProjectRename, WORKTREE_RENAME,
    WorktreeRename,
};

use super::{
    BAD_HEX, ColorPick, EMPTY_NAME, Edit, IconPick, Kind, Outcome, RESERVED_GROUP, Request, Stop, hex, parse_hex,
};
use crate::vm::env_look::EnvEdit;
use crate::vm::far_picture;
use crate::vm::tabs::sanitize_title;

impl Edit {
    /// Validates and builds the request (AC-MODAL-09, AC-MODAL-22, AC-MODAL-24); `Close` when nothing changed.
    pub(super) fn save(&mut self) -> Outcome {
        if self.picker.is_some() && self.focus == Stop::Hex && parse_hex(&self.hex).is_none() {
            self.hex_error = Some(BAD_HEX.to_owned());
            return Outcome::Stay;
        }
        if let Some(outcome) = self.save_own() {
            return outcome;
        }
        if let Kind::Env { id, own, .. } = &self.kind {
            let change = self.env_edit(own);
            return if change == EnvEdit::default() {
                Outcome::Close
            } else {
                Outcome::SaveEnv(id.clone(), change)
            };
        }
        let tab = matches!(self.kind, Kind::Tab { .. });
        let name = self.name.trim();
        let name = if tab { sanitize_title(name) } else { name.to_owned() };
        // An empty one gives a tab its program's title again.
        if name.is_empty() && !tab {
            self.error = Some(EMPTY_NAME.to_owned());
            return Outcome::Stay;
        }
        let group = matches!(self.kind, Kind::Group { .. } | Kind::NewGroup { .. });
        if group && name.eq_ignore_ascii_case(NONE) {
            self.error = Some(RESERVED_GROUP.to_owned());
            return Outcome::Stay;
        }
        if group && self.taken.contains(&name) {
            self.error = Some(format!("{name} already exists."));
            return Outcome::Stay;
        }
        let renamed = name != self.initial_name;
        let icon = (self.icon != self.initial_icon).then(|| icon_param(&self.icon));
        let color = (self.color != self.initial_color).then(|| self.color_param());
        let changed = renamed || icon.is_some() || color.is_some();
        // The folder's own name is no alias.
        let alias = |own: &str| if name == own { String::new() } else { name.clone() };
        // An edit sends its id plus what changed; a new group always goes out.
        Outcome::Save(match &self.kind {
            Kind::Project { id, name: own } if changed => {
                let (id, name) = (id.clone(), renamed.then(|| alias(own)));
                Request::new(PROJECT_RENAME, &ProjectRename { id, name, icon, color })
            }
            Kind::Group { project, name: own } if changed => {
                let (project, group) = (project.clone(), own.clone());
                let name = renamed.then(|| name.clone());
                let rename = GroupRename {
                    project,
                    group,
                    name,
                    icon,
                    color,
                };
                Request::new(GROUP_RENAME, &rename)
            }
            Kind::Worktree { id, dir } if changed => {
                let (id, name) = (id.clone(), renamed.then(|| alias(dir)));
                Request::new(WORKTREE_RENAME, &WorktreeRename { id, name, icon, color })
            }
            Kind::Tab { id, .. } if changed => {
                let title = renamed.then_some(name);
                Request::new(TERMINAL_UPDATE, &TabChange { id, title, icon, color })
            }
            Kind::NewGroup { project } => {
                let (project, name) = (project.clone(), name.clone());
                Request::new(
                    GROUP_CREATE,
                    &GroupCreate {
                        project,
                        name,
                        icon,
                        color,
                    },
                )
            }
            // The others are saved above.
            _ => {
                return Outcome::Close;
            }
        })
    }

    /// What changed. No name, or the environment's own one, is no name of the user's.
    pub(super) fn env_edit(&self, own: &str) -> EnvEdit {
        let name = self.name.trim();
        let clear = |text: String| {
            if text == NONE { Choice::Clear } else { Choice::Set(text) }
        };
        EnvEdit {
            name: (name != self.initial_name)
                .then(|| Some(name.to_owned()).filter(|name| !name.is_empty() && name != own)),
            icon: (self.icon != self.initial_icon).then(|| match &self.icon {
                IconPick::Folder => Choice::Clear,
                IconPick::Glyph(_) => Choice::Set(Icon::Nf(icon_param(&self.icon))),
                IconPick::Image(path) => Choice::Set(Icon::Image(EnvPath(path.clone()))),
            }),
            color: (self.color != self.initial_color).then(|| clear(self.color_param())),
            address: self
                .address
                .as_ref()
                .filter(|(before, now)| before != now)
                .map(|(_, now)| now.clone()),
        }
    }

    fn color_param(&self) -> String {
        match self.color {
            ColorPick::None => NONE.to_owned(),
            ColorPick::Swatch(at) => self.swatches.get(at).map_or(NONE, |(n, _)| n).to_owned(),
            ColorPick::Custom(rgb) => hex(rgb),
        }
    }
}

/// What an edited tab sends of `terminal.update`.
#[derive(Serialize)]
struct TabChange<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
}

/// The wire form of an icon choice: `none`, `U+XXXX` or the image path.
pub(super) fn icon_param(icon: &IconPick) -> String {
    match icon {
        IconPick::Folder => NONE.to_owned(),
        IconPick::Glyph(c) => format!("U+{:04X}", u32::from(*c)),
        IconPick::Image(path) => far_picture::path(path).to_owned(),
    }
}
