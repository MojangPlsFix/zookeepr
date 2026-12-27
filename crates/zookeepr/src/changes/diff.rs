//! `changes.diff`: the lines of the files asked for, one `git diff` per comparison over all of them, so that a line
//! moved between two of them is known. A second, coloured run says which lines moved.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{ChangeGroup, ChangeId, ChangesDiff, DiffLine, FileDiff, Hunk, LineKind};

use super::parse::{self, Raw, UNMERGED};
use super::patch::{self, Budget, Section};
use super::{MAX_CHANGES, New, Range, new_stamp, read_new, runs, stamp, untracked, wrong_group};
use crate::files::path;
use crate::git::view::{View, succeeded};

/// What the lines of one file, and of all files of an answer, may take; far below a frame's 16 MiB.
const MAX_FILE: usize = 1024 * 1024;
const MAX_ANSWER: usize = 4 * 1024 * 1024;
/// git's output of one run.
const PATCH_OUTPUT: usize = 16 * 1024 * 1024;
const MAX_CONTEXT: u32 = 1_000_000;

type Found = HashMap<ChangeId, FileDiff>;

fn file_diff(group: ChangeGroup, path: &str, section: Section, stamp: Option<String>) -> (ChangeId, FileDiff) {
    let id = ChangeId {
        group,
        path: path.to_owned(),
    };
    let diff = FileDiff {
        id: id.clone(),
        stamp: stamp.filter(|_| !section.binary && !section.hunks.is_empty()),
        hunks: section.hunks,
        binary: section.binary,
        more: section.more,
    };
    (id, diff)
}

/// Whether some line was taken away and some line added: only then can one have moved.
fn may_have_moved(sections: &[Section]) -> bool {
    let has = |kind| {
        sections
            .iter()
            .flat_map(|section| &section.hunks)
            .flat_map(|hunk| &hunk.lines)
            .any(|line| line.kind == kind)
    };
    has(LineKind::Removed) && has(LineKind::Added)
}

/// One comparison's `diff`, as its options ask.
#[derive(Clone, Copy)]
struct Patch<'a> {
    view: View<'a>,
    range: &'a Range,
    ignore_spacing: bool,
    /// `-U<n>`.
    context: &'a str,
}

impl Patch<'_> {
    /// git's output for `paths` with `head` before the options of the comparison, and whether it was cut.
    fn run(&self, config: &[&str], head: &[&str], paths: &[&str], output: usize) -> Result<(String, bool), ErrorBody> {
        let mut args = head.to_vec();
        args.extend(["-p", self.context, "--inter-hunk-context=0", "--ignore-cr-at-eol"]);
        if self.ignore_spacing {
            args.push("-w");
        }
        let args = self.range.command(&args, paths);
        let request = self.view.request(self.view.root, config, &args)?.max_output(output);
        succeeded("diff", self.view.call("diff", request)?)
    }

    /// The hunks of `paths` into `into`, under `group`.
    fn read(&self, paths: &[&str], group: ChangeGroup, budget: &mut Budget, into: &mut Found) -> Result<(), ErrorBody> {
        let (out, cut) = self.run(&[], &["--no-color", "--raw", "-z"], paths, PATCH_OUTPUT)?;
        let records = parse::records(&out);
        if records.raw.iter().any(|record| record.status == UNMERGED) {
            return Err(ErrorBody::new(
                ErrorCode::Conflict,
                "a merge began meanwhile, ask again",
            ));
        }
        let mut left = *budget;
        let mut sections = patch::sections(records.patch, "", &mut left);
        if may_have_moved(&sections) {
            let head = [
                "--color=always",
                "--color-moved=blocks",
                "--color-moved-ws=no",
                "--ws-error-highlight=none",
            ];
            // The escapes make it longer than the plain one; a line past the end is not moved.
            let (colored, _) = self.run(&patch::COLORS, &head, paths, PATCH_OUTPUT + PATCH_OUTPUT / 2)?;
            sections = patch::sections(records.patch, &colored, budget);
        } else {
            *budget = left;
        }
        if cut && let Some(last) = sections.last_mut() {
            last.more = true;
        }
        let mut sections = sections.into_iter();
        let mut answered = 0;
        for record in &records.raw {
            let Some(mut section) = sections.next() else { break };
            // A file that became a link: it goes, then it comes.
            if record.status == b'T'
                && let Some(second) = sections.next()
            {
                section.hunks.extend(second.hunks);
                section.binary |= second.binary;
                section.more |= second.more;
            }
            let stamped = self.range.stages().then(|| stamp(record)).flatten();
            let (id, diff) = file_diff(group, record.path, section, stamped);
            into.insert(id, diff);
            answered += 1;
        }
        let rest: &[Raw<'_>] = &records.raw[answered..];
        if !cut || rest.is_empty() {
            return Ok(());
        }
        // The output ended before these: ask for them alone, unless the file that filled it is all that fits.
        if answered > 0 && budget.answer > 0 {
            let rest: Vec<&str> = rest
                .iter()
                .flat_map(|record| [Some(record.path), record.old_path])
                .flatten()
                .collect();
            return self.read(&rest, group, budget, into);
        }
        for record in rest {
            let section = Section {
                more: true,
                ..Section::default()
            };
            let (id, diff) = file_diff(group, record.path, section, None);
            into.insert(id, diff);
        }
        Ok(())
    }
}

/// A new file git does not know: every line of it added.
fn added(view: &View<'_>, path: &str, budget: &mut Budget, bytes: &mut Vec<u8>) -> Section {
    let line = |text: &str, no_newline| DiffLine {
        kind: LineKind::Added,
        text: text.to_owned(),
        moved: false,
        no_newline,
    };
    let mut section = Section::default();
    let mut lines = Vec::new();
    let mut spent = 0;
    let room = budget.file.min(budget.answer);
    match read_new(view, path, room, bytes) {
        New::Link(target) => lines.push(line(&target, true)),
        New::Binary => section.binary = true,
        New::Nothing => {}
        New::Text { cut } => {
            section.more = cut;
            let text = String::from_utf8_lossy(bytes);
            for whole in text.split_inclusive('\n') {
                let ended = whole.strip_suffix('\n');
                let shown = ended.unwrap_or(whole);
                let shown = shown.strip_suffix('\r').unwrap_or(shown);
                spent += shown.len() + 48;
                if spent > room {
                    section.more = true;
                    break;
                }
                lines.push(line(shown, ended.is_none() && !cut));
            }
        }
    }
    budget.answer = budget.answer.saturating_sub(spent);
    if !lines.is_empty() {
        section.hunks.push(Hunk {
            old_start: 0,
            new_start: 1,
            title: String::new(),
            lines,
        });
    }
    section
}

/// The ids git would give the content of the new files `paths`, its filters applied; none for a link, or for a name git
/// cannot be handed on a line.
fn content_ids<'a>(view: &View<'_>, paths: &'a [String]) -> Result<HashMap<&'a str, String>, ErrorBody> {
    let files: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|path| {
            !path.contains('\n')
                && fs::symlink_metadata(Path::new(view.root).join(path)).is_ok_and(|meta| meta.is_file())
        })
        .collect();
    if files.is_empty() {
        return Ok(HashMap::new());
    }
    let names: String = files.iter().flat_map(|path| [path, "\n"]).collect();
    let request = view
        .request(view.root, &[], &["hash-object", "--stdin-paths"])?
        .stdin(names);
    let (ids, _) = succeeded("hash-object", view.call("hash-object", request)?)?;
    Ok(files.into_iter().zip(ids.lines().map(str::to_owned)).collect())
}

/// The diffs of `params.files`, in their order. A file that did not change has no hunks.
///
/// # Errors
/// git's, or `bad_request` for a path out of the worktree, a group the comparison has not, or a branch that is none.
pub fn diff(view: &View<'_>, params: &ChangesDiff) -> Result<Vec<FileDiff>, ErrorBody> {
    if params.files.len() > MAX_CHANGES {
        return Err(ErrorBody::bad_request(format!("at most {MAX_CHANGES} files at once")));
    }
    let against_branch = matches!(params.against, zookeepr_proto::files::Against::Branch(_));
    for file in &params.files {
        path::below(cfg!(windows), &file.path)?;
        if (file.group == ChangeGroup::Branch) != against_branch {
            return Err(wrong_group());
        }
    }
    let context = format!("-U{}", params.context.unwrap_or(3).min(MAX_CONTEXT));
    let mut budget = Budget {
        file: MAX_FILE,
        answer: MAX_ANSWER,
    };
    let mut found = Found::new();
    let mut bytes = Vec::new();
    for range in Range::of(view, &params.against)? {
        let wanted: Vec<&str> = params
            .files
            .iter()
            .filter(|file| file.group == range.group)
            .map(|file| file.path.as_str())
            .collect();
        if wanted.is_empty() {
            continue;
        }
        // The whole list: which paths are unmerged, and a renamed file's old name. Pairing renames reads files, so it is
        // asked for only where a path asked for looks new without it.
        let list = |renames| view.read(&range.command(&["--no-color", "--raw", "-z", renames], &[]));
        let (mut listing, _) = list("--no-renames")?;
        let looks_new: HashSet<&str> = parse::records(&listing)
            .raw
            .iter()
            .filter(|record| record.status == b'A')
            .map(|record| record.path)
            .collect();
        if wanted.iter().any(|path| looks_new.contains(path)) {
            listing = list("-M")?.0;
        }
        let listed = parse::records(&listing).raw;
        let unmerged: HashSet<&str> = listed
            .iter()
            .filter(|record| record.status == UNMERGED)
            .map(|record| record.path)
            .collect();
        let old_of: HashMap<&str, Option<&str>> = listed.iter().map(|record| (record.path, record.old_path)).collect();
        let (mut tracked, mut conflicted, mut other) = (Vec::new(), Vec::new(), Vec::new());
        for path in wanted {
            if unmerged.contains(path) {
                conflicted.push(path);
            } else if let Some(&old) = old_of.get(path) {
                tracked.push(path);
                tracked.extend(old);
            } else {
                other.push(path);
            }
        }
        let patch = Patch {
            view: *view,
            range: &range,
            ignore_spacing: params.ignore_spacing,
            context: &context,
        };
        for paths in runs(&tracked) {
            patch.read(paths, range.group, &mut budget, &mut found)?;
        }
        // Git's own state of a merge is no diff: the file with its markers against the last commit is.
        if range.group == ChangeGroup::Unstaged && !conflicted.is_empty() {
            let head = Range::with(ChangeGroup::Unstaged, "HEAD".into());
            let patch = Patch { range: &head, ..patch };
            for paths in runs(&conflicted) {
                patch.read(paths, range.group, &mut budget, &mut found)?;
            }
        }
        if range.group != ChangeGroup::Staged {
            let mut new = Vec::new();
            for paths in runs(&other) {
                // A folder asked for names its files, which were not asked for.
                let names = untracked(view, paths)?.0;
                new.extend(names.into_iter().filter(|name| paths.contains(&name.as_str())));
            }
            let mut ids = if range.group == ChangeGroup::Unstaged {
                content_ids(view, &new)?
            } else {
                HashMap::new()
            };
            for name in &new {
                let section = added(view, name, &mut budget, &mut bytes);
                let stamped = ids.remove(name.as_str()).map(|id| new_stamp(&id));
                let (id, diff) = file_diff(range.group, name, section, stamped);
                found.insert(id, diff);
            }
        }
    }
    Ok(params
        .files
        .iter()
        .map(|id| {
            found.remove(id).unwrap_or_else(|| FileDiff {
                id: id.clone(),
                hunks: Vec::new(),
                binary: false,
                more: false,
                stamp: None,
            })
        })
        .collect())
}
