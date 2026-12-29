//! `changes.diff`: the lines of the files asked for, one `git diff` per comparison over all of them, so that a line
//! moved between two of them is known. A second, coloured run says which lines moved.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::files::{ChangeGroup, ChangeId, ChangesDiff, DiffLine, FileDiff, Hunk, LineKind};

use super::ends;
use super::list::is_special;
use super::parse::{self, Raw, UNMERGED};
use super::patch::{self, Budget, Section};
use super::{
    MAX_CHANGES, NEW, New, Range, content_ids, identity, new_stamp, read_new, runs, stamp, untracked, wrong_group,
};
use crate::files::path;
use crate::git::view::{View, succeeded};

/// What the lines of one file, and of all files of an answer, may take; far below a frame's 16 MiB.
const MAX_FILE: usize = 1024 * 1024;
const MAX_ANSWER: usize = 4 * 1024 * 1024;
/// git's output of one run.
const PATCH_OUTPUT: usize = 16 * 1024 * 1024;
const MAX_CONTEXT: u32 = 1_000_000;
/// The largest worktree file read to show the lines at a diff's ends.
const MAX_ENDS: u64 = 8 << 20;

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
        ended: section.ended,
        content: None,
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
    /// Line endings count: for the file whose newline at the end is all that changed.
    exact: bool,
    /// How many unchanged lines stand around a change.
    context: u32,
}

impl Patch<'_> {
    /// git's output for `paths` with `head` before the options of the comparison, and whether it was cut.
    fn run(&self, config: &[&str], head: &[&str], paths: &[&str], output: usize) -> Result<(String, bool), ErrorBody> {
        let context = format!("-U{}", self.context);
        let between = format!("--inter-hunk-context={}", ends::GAP);
        let mut args = head.to_vec();
        args.extend(["-p", &context, &between]);
        if !self.exact {
            args.push("--ignore-cr-at-eol");
        }
        if self.ignore_spacing && !self.exact {
            args.push("-w");
        }
        let args = self.range.command(&args, paths);
        let request = self.view.request(self.view.root, config, &args)?.max_output(output);
        succeeded("diff", self.view.call("diff", request)?)
    }

    /// Shows the one to three unchanged lines a file's diff leaves out at its ends ([`ends`]), from its new side: the
    /// index's blobs in one call, or the worktree's files.
    fn close_ends(&self, files: &mut [(&Raw<'_>, Section)]) -> Result<(), ErrorBody> {
        let open: Vec<_> = files
            .iter_mut()
            .filter(|(record, section)| {
                !matches!(record.status, b'D' | b'T')
                    && !section.binary
                    && !section.more
                    && ends::wanted(&section.hunks, self.context)
            })
            .collect();
        let close = |section: &mut Section, new: &[u8]| {
            section.ended = ends::close(&mut section.hunks, &String::from_utf8_lossy(new), self.ignore_spacing);
        };
        if !self.range.cached {
            for (record, section) in open {
                let path = Path::new(self.view.root).join(record.path);
                if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_ENDS)
                    && let Ok(new) = fs::read(path)
                {
                    close(section, &new);
                }
            }
        } else if !open.is_empty() {
            let ids: String = open.iter().flat_map(|(record, _)| [record.new_id, "\n"]).collect();
            let request = self
                .view
                .request(self.view.root, &[], &["cat-file", "--batch"])?
                .stdin(ids)
                .keep_bytes()
                .max_output(PATCH_OUTPUT);
            // Cut short, the last files stay as git left them.
            let out = self.view.call("cat-file", request)?;
            for ((_, section), blob) in open.into_iter().zip(ends::blobs(&out.bytes)) {
                if let Some(blob) = blob {
                    close(section, blob);
                }
            }
        }
        Ok(())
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
        let mut sections = sections.into_iter().peekable();
        let mut files = Vec::new();
        for record in &records.raw {
            let Some(mut section) = sections.next_if(|section| section.names(record.path)) else {
                if cut && sections.peek().is_none() {
                    break;
                }
                // Listed, and nothing of it differs.
                files.push((record, Section::default()));
                continue;
            };
            // A file that became a link: it goes, then it comes.
            if record.status == b'T'
                && let Some(second) = sections.next_if(|section| section.names(record.path))
            {
                section.hunks.extend(second.hunks);
                section.binary |= second.binary;
                section.more |= second.more;
                section.ended = second.ended;
            }
            files.push((record, section));
        }
        self.close_ends(&mut files)?;
        let answered = files.len();
        let worktree: Vec<&str> = files
            .iter()
            .filter(|(record, _)| !self.range.cached && record.status != b'D')
            .map(|(record, _)| record.path)
            .collect();
        let ids = match content_ids(&self.view, &worktree) {
            // Nothing is staged by them: without one the file has no tick.
            Err(_) if !self.range.stages() => HashMap::new(),
            ids => ids?,
        };
        for (record, section) in files {
            let read = ids.get(record.path).map(String::as_str);
            let stamped = self.range.stages().then(|| stamp(record, read)).flatten();
            let (id, mut diff) = file_diff(group, record.path, section, stamped);
            // Of what is not staged only an unmerged file is compared with the last commit.
            let [old, new, mode] = match group == ChangeGroup::Unstaged && self.range.commit.is_some() {
                true => NEW,
                false => [record.old_id, record.new_id, record.new_mode],
            };
            diff.content = identity(old, (new, mode), read);
            into.insert(id, diff);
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

/// Whether all that changed is the newline at the file's end: one line out, the same one in, one of them without it.
fn newline_alone(diff: &FileDiff) -> bool {
    let lines = || diff.hunks.iter().flat_map(|hunk| &hunk.lines);
    let of = |kind| {
        let mut side = lines().filter(move |line| line.kind == kind);
        side.next().filter(|_| side.next().is_none())
    };
    of(LineKind::Removed)
        .zip(of(LineKind::Added))
        .is_some_and(|(old, new)| old.text == new.text && old.no_newline != new.no_newline)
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
    let context = params.context.unwrap_or(3).min(MAX_CONTEXT);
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
            // git reads no FIFO, and would fail the whole run.
            if !range.cached && is_special(view, path) {
                continue;
            }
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
            context,
            exact: false,
        };
        for paths in runs(&tracked) {
            patch.read(paths, range.group, &mut budget, &mut found)?;
        }
        // Ignoring line endings also ignores a newline that was added to or taken from the end: a file that shows
        // nothing for that is read again as it is.
        let silent: Vec<&str> = tracked
            .iter()
            .copied()
            .filter(|path| {
                let id = ChangeId {
                    group: range.group,
                    path: (*path).to_owned(),
                };
                found
                    .get(&id)
                    .is_none_or(|diff| diff.hunks.is_empty() && !diff.binary && !diff.more)
            })
            .flat_map(|path| std::iter::once(path).chain(old_of.get(path).copied().flatten()))
            .collect();
        for paths in runs(&silent) {
            let mut exact = Found::new();
            let patch = Patch { exact: true, ..patch };
            patch.read(paths, range.group, &mut budget, &mut exact)?;
            found.extend(exact.into_iter().filter(|(_, diff)| newline_alone(diff)));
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
            let names: Vec<&str> = new.iter().map(String::as_str).collect();
            let mut ids = match content_ids(view, &names) {
                Err(_) if range.group != ChangeGroup::Unstaged => HashMap::new(),
                ids => ids?,
            };
            for name in &new {
                let section = added(view, name, &mut budget, &mut bytes);
                // A link's target is shown, but has no lines to take.
                let link = fs::symlink_metadata(Path::new(view.root).join(name)).is_ok_and(|meta| meta.is_symlink());
                let read = ids.remove(name.as_str());
                let stamped = read.as_deref().filter(|_| !link && range.stages()).map(new_stamp);
                let (id, mut diff) = file_diff(range.group, name, section, stamped);
                diff.content = identity(NEW[0], (NEW[1], NEW[2]), read.as_deref());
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
                ended: false,
                stamp: None,
                content: None,
            })
        })
        .collect())
}
