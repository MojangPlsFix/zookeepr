//! Manual groups, aliases and icon/colour choices (D31, M2.P8): zookeepr metadata in `workspace.json`, never
//! written to git. Groups are folders one level deep inside a project, keyed by a name unique in that project; a
//! worktree's `group` names its folder. Projects and worktrees take an alias (the branch stays visible); projects,
//! groups and worktrees take an optional icon and colour. Invalid choices are `invalid_name`; omitted fields stay as they
//! are, and `none` clears an icon, a colour or a worktree's group (PLAN §Command table, R2–R4).

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::model::{
    Choice, EnvPath, Group, Icon, ProjectEvent, ProjectView, Style, Worktree, is_none_word, parse_color, parse_icon,
};

use super::names::{validate_alias, validate_group_name};
use super::path::normalize;
use super::workspace::Workspace;

/// Raw icon and colour choices as the caller sent them; `None` leaves a choice as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choices<'a> {
    pub icon: Option<&'a str>,
    pub color: Option<&'a str>,
}

/// Validated choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    icon: Option<Choice<Icon>>,
    color: Option<Choice<String>>,
}

impl Look {
    pub fn apply(self, style: &mut Style) {
        set(&mut style.icon, self.icon);
        set(&mut style.color, self.color);
    }
}

fn invalid(why: String) -> ErrorBody {
    ErrorBody::new(ErrorCode::InvalidName, why)
}

fn nothing_to_change(method: &str) -> ErrorBody {
    ErrorBody::bad_request(format!("{method} needs a name, an icon or a colour"))
}

fn set<T>(slot: &mut Option<T>, choice: Option<Choice<T>>) {
    match choice {
        None => {}
        Some(Choice::Clear) => *slot = None,
        Some(Choice::Set(value)) => *slot = Some(value),
    }
}

impl Workspace {
    /// Validates `choices`. An image icon must be an absolute path in this environment's syntax naming an existing
    /// file (`is_file`); it is stored normalised and never copied.
    pub fn look(&self, choices: Choices<'_>, is_file: impl Fn(&str) -> bool) -> Result<Look, ErrorBody> {
        let icon = match choices.icon.map(parse_icon).transpose().map_err(invalid)? {
            Some(Choice::Set(Icon::Image(raw))) => {
                let path =
                    normalize(self.style(), raw.as_str()).map_err(|why| invalid(format!("icon image {raw}: {why}")))?;
                if !is_file(&path) {
                    return Err(invalid(format!("icon image {path} is not an existing file")));
                }
                Some(Choice::Set(Icon::Image(EnvPath(path))))
            }
            other => other,
        };
        let color = choices.color.map(parse_color).transpose().map_err(invalid)?;
        Ok(Look { icon, color })
    }

    /// `project rename`: sets or clears (empty `name`) the alias, and the icon and colour. The project's `name`
    /// never changes. Emits the project when anything changed.
    pub fn rename_project(
        &mut self,
        reference: &str,
        name: Option<&str>,
        choices: Choices<'_>,
        is_file: impl Fn(&str) -> bool,
    ) -> Result<(ProjectView, Vec<ProjectEvent>), ErrorBody> {
        if name.is_none() && choices == Choices::default() {
            return Err(nothing_to_change("project.rename"));
        }
        let at = self.resolve(reference)?;
        let alias = name.map(validate_alias).transpose().map_err(invalid)?;
        let look = self.look(choices, is_file)?;
        let project = &mut self.projects[at];
        let before = project.clone();
        if let Some(alias) = alias {
            project.alias = alias;
        }
        set(&mut project.icon, look.icon);
        set(&mut project.color, look.color);
        let project = &self.projects[at];
        let events = if *project == before {
            Vec::new()
        } else {
            vec![self.upsert(project)]
        };
        Ok((self.view(project), events))
    }

    /// `worktree rename`: sets or clears (empty `name`) the worktree's alias, and its icon and colour; the directory
    /// and branch stay.
    pub fn rename_worktree(
        &mut self,
        reference: &str,
        name: Option<&str>,
        choices: Choices<'_>,
        is_file: impl Fn(&str) -> bool,
    ) -> Result<(Worktree, Vec<ProjectEvent>), ErrorBody> {
        if name.is_none() && choices == Choices::default() {
            return Err(nothing_to_change("worktree.rename"));
        }
        let (p, w) = self.resolve_worktree(reference)?;
        let alias = name.map(validate_alias).transpose().map_err(invalid)?;
        let look = self.look(choices, is_file)?;
        let meta = &mut self.projects[p].worktrees[w];
        let before = meta.clone();
        if let Some(alias) = alias {
            meta.alias = alias;
        }
        look.apply(&mut meta.style);
        let changed = *meta != before;
        Ok(self.worktree_changed(p, w, changed))
    }

    /// `worktree move --group`: assigns the worktree to a group of its own project, or unassigns it with `none`.
    pub fn move_worktree(&mut self, reference: &str, group: &str) -> Result<(Worktree, Vec<ProjectEvent>), ErrorBody> {
        let (p, w) = self.resolve_worktree(reference)?;
        let group = if is_none_word(group) {
            None
        } else {
            Some(self.projects[p].groups[self.group_index(p, group)?].name.clone())
        };
        let meta = &mut self.projects[p].worktrees[w];
        let changed = meta.group != group;
        meta.group = group;
        Ok(self.worktree_changed(p, w, changed))
    }

    /// The worktree's record, and when `changed` its project (whose `worktrees` carry the metadata) and itself.
    fn worktree_changed(&self, p: usize, w: usize, changed: bool) -> (Worktree, Vec<ProjectEvent>) {
        let project = &self.projects[p];
        let events = if changed {
            vec![self.upsert(project), self.upsert_worktree(project, w)]
        } else {
            Vec::new()
        };
        (self.record(project, w), events)
    }

    fn group_index(&self, p: usize, name: &str) -> Result<usize, ErrorBody> {
        let project = &self.projects[p];
        project.groups.iter().position(|g| g.name == name).ok_or_else(|| {
            ErrorBody::new(
                ErrorCode::GroupNotFound,
                format!("no group {name:?} in project {}", project.name),
            )
        })
    }

    pub(super) fn name_taken(&self, p: usize, name: &str) -> Result<(), ErrorBody> {
        let project = &self.projects[p];
        if project.groups.iter().any(|g| g.name == name) {
            return Err(invalid(format!(
                "project {} already has a group {name:?}",
                project.name
            )));
        }
        Ok(())
    }

    /// `group create`: appends a group to the project; its name is unique there.
    pub fn create_group(
        &mut self,
        project: &str,
        name: &str,
        choices: Choices<'_>,
        is_file: impl Fn(&str) -> bool,
    ) -> Result<(Group, Vec<ProjectEvent>), ErrorBody> {
        let p = self.resolve(project)?;
        let name = validate_group_name(name).map_err(invalid)?;
        self.name_taken(p, &name)?;
        let look = self.look(choices, is_file)?;
        let mut group = Group {
            name,
            icon: None,
            color: None,
        };
        set(&mut group.icon, look.icon);
        set(&mut group.color, look.color);
        self.projects[p].groups.push(group.clone());
        Ok((group, vec![self.upsert(&self.projects[p])]))
    }

    /// `group rename`: renames the group (its members follow in the same change) and/or sets its icon and colour.
    pub fn rename_group(
        &mut self,
        project: &str,
        group: &str,
        name: Option<&str>,
        choices: Choices<'_>,
        is_file: impl Fn(&str) -> bool,
    ) -> Result<(Group, Vec<ProjectEvent>), ErrorBody> {
        if name.is_none() && choices == Choices::default() {
            return Err(nothing_to_change("group.rename"));
        }
        let p = self.resolve(project)?;
        let g = self.group_index(p, group)?;
        let old = self.projects[p].groups[g].name.clone();
        let new = name.map(validate_group_name).transpose().map_err(invalid)?;
        let new = match new {
            Some(new) if new != old => {
                self.name_taken(p, &new)?;
                new
            }
            _ => old.clone(),
        };
        let look = self.look(choices, is_file)?;
        let project = &mut self.projects[p];
        let before = project.groups[g].clone();
        let entry = &mut project.groups[g];
        entry.name.clone_from(&new);
        set(&mut entry.icon, look.icon);
        set(&mut entry.color, look.color);
        let after = entry.clone();
        let members = if new == old {
            Vec::new()
        } else {
            self.regroup(p, &old, Some(&new))
        };
        let events = if after == before {
            Vec::new()
        } else {
            self.group_events(p, &members)
        };
        Ok((after, events))
    }

    /// `group remove`: forgets the group; its members stay and become unassigned.
    pub fn remove_group(&mut self, project: &str, group: &str) -> Result<Vec<ProjectEvent>, ErrorBody> {
        let p = self.resolve(project)?;
        let g = self.group_index(p, group)?;
        self.keep_group(p, g);
        let gone = self.projects[p].groups.remove(g);
        let members = self.regroup(p, &gone.name, None);
        Ok(self.group_events(p, &members))
    }

    /// Moves every member of group `from` to `to`; returns their indices.
    fn regroup(&mut self, p: usize, from: &str, to: Option<&str>) -> Vec<usize> {
        let mut moved = Vec::new();
        for (index, meta) in self.projects[p].worktrees.iter_mut().enumerate() {
            if meta.group.as_deref() == Some(from) {
                meta.group = to.map(str::to_owned);
                moved.push(index);
            }
        }
        moved
    }

    pub(super) fn group_events(&self, p: usize, members: &[usize]) -> Vec<ProjectEvent> {
        let project = &self.projects[p];
        let mut events = vec![self.upsert(project)];
        events.extend(members.iter().map(|&w| self.upsert_worktree(project, w)));
        events
    }
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
