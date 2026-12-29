//! `changes.list`: git's `--raw` names the files and their kinds; `--numstat` counts them with their line endings and
//! again without, so that a file whose endings changed is known. Only such a file is read whole, to say how. Comparing
//! without endings reads the files, so only that run leaves out what merely looks changed to the index.

use std::collections::{HashMap, HashSet};
use std::thread;

use zookeepr_proto::error::ErrorBody;
use zookeepr_proto::files::{Against, Change, ChangeGroup, ChangeKind, Changes, EndingChange, Only};
use zookeepr_proto::model::LineCount;

use super::parse::{self, Num, Raw, Records, UNMERGED};
use super::{MAX_CHANGES, NEW, Range, content_ids, identity, new_lines, patch, runs, untracked};
use crate::git::view::View;

/// The largest new file whose lines are counted, and what is read of all of them together.
const COUNT_FILE: usize = 4 * 1024 * 1024;
const COUNT_ALL: usize = 32 * 1024 * 1024;
/// Every line of a file.
const WHOLE: &str = "-U1000000000";

/// The counts of one `--numstat`, by path.
type Counts<'a> = HashMap<&'a str, Option<(u32, u32)>>;

/// What is still to be found out about an entry, once it is known to be answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Nothing,
    /// Its line endings changed: from what to what.
    Endings,
    /// A new file: its lines.
    Lines,
    /// Unmerged: its lines against the last commit.
    Conflict,
}

fn kind(status: u8) -> ChangeKind {
    match status {
        b'A' | b'C' => ChangeKind::Added,
        b'M' => ChangeKind::Modified,
        b'D' => ChangeKind::Deleted,
        b'R' => ChangeKind::Renamed,
        UNMERGED => ChangeKind::Conflicted,
        _ => ChangeKind::Changed,
    }
}

fn change(group: ChangeGroup, path: &str, kind: ChangeKind) -> Change {
    Change {
        group,
        path: path.to_owned(),
        old_path: None,
        kind,
        added: None,
        removed: None,
        endings: None,
        only: None,
        content: None,
    }
}

fn counted(change: &mut Change, lines: Option<(u32, u32)>) {
    change.added = lines.map(|(added, _)| added);
    change.removed = lines.map(|(_, removed)| removed);
}

/// The entries of one comparison. `plain` counts endings too, `eol` does not and names the files that differ without
/// them, `shown` also not the spacing where that is left out; a path one of them says nothing about has no line that
/// differs for it.
fn assemble(
    group: ChangeGroup,
    raw: &[Raw<'_>],
    unchanged: &HashSet<&str>,
    plain: &Counts<'_>,
    eol: &Records<'_>,
    shown: Option<&Counts<'_>>,
    into: &mut Vec<(Change, Open)>,
) {
    let differ: HashSet<&str> = eol.raw.iter().map(|record| record.path).collect();
    let eol = by_path(&eol.num);
    let unmerged: HashSet<&str> = raw.iter().filter(|r| r.status == UNMERGED).map(|r| r.path).collect();
    for record in raw {
        if unmerged.contains(record.path) {
            if record.status == UNMERGED {
                into.push((change(group, record.path, ChangeKind::Conflicted), Open::Conflict));
            }
            continue;
        }
        let of = |counts: &Counts<'_>| counts.get(record.path).copied().unwrap_or(Some((0, 0)));
        let with_endings = of(plain);
        let without = with_endings.and(of(&eol));
        let lines = without.and(shown.map_or(without, of));
        let endings = with_endings != without;
        // Written again with the same content: not a change.
        if record.status == b'M' && !endings && (!differ.contains(record.path) || unchanged.contains(record.path)) {
            continue;
        }
        // Spacing left out, and nothing else differs: not a change. A new mode is one.
        if shown.is_some()
            && record.status == b'M'
            && lines == Some((0, 0))
            && !endings
            && record.old_mode == record.new_mode
        {
            continue;
        }
        let mut entry = change(group, record.path, kind(record.status));
        entry.old_path = record.old_path.map(str::to_owned);
        counted(&mut entry, lines);
        if record.status == b'M' && lines == Some((0, 0)) && !endings && record.old_mode != record.new_mode {
            entry.only = Some(Only::Mode);
        }
        into.push((entry, if endings { Open::Endings } else { Open::Nothing }));
    }
}

fn by_path<'a>(num: &[Num<'a>]) -> Counts<'a> {
    num.iter().map(|num| (num.path, num.lines)).collect()
}

/// The `--numstat` of `range` with `flags`, of `paths` or of all.
fn numstat(view: &View<'_>, range: &Range, flags: &[&str], paths: &[&str]) -> Result<(String, bool), ErrorBody> {
    let mut options = vec!["--no-color", "--numstat", "-z"];
    options.extend_from_slice(flags);
    view.read(&range.command(&options, paths))
}

/// What git says of one comparison: with line endings, without them, and without spacing where that is left out.
#[derive(Default)]
struct Passes {
    plain: String,
    cut: bool,
    eol: String,
    shown: Option<(String, bool)>,
}

/// Each is a diff of every file: they run side by side, as far as the runner lets them.
fn passes(view: &View<'_>, range: &Range, ignore_spacing: bool, paths: &[&str]) -> Result<Passes, ErrorBody> {
    let (plain, eol, shown) = thread::scope(|scope| {
        let pass = |flags: &'static [&str]| scope.spawn(move || numstat(view, range, flags, paths));
        let eol = pass(&["--raw", "--ignore-cr-at-eol"]);
        let shown = ignore_spacing.then(|| pass(&["--ignore-cr-at-eol", "-w"]));
        let joined = |pass: thread::ScopedJoinHandle<'_, _>| {
            pass.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        };
        (numstat(view, range, &["--raw"], paths), joined(eol), shown.map(joined))
    });
    let ((plain, cut), (eol, _)) = (plain?, eol?);
    Ok(Passes {
        plain,
        cut,
        eol,
        shown: shown.transpose()?,
    })
}

/// Whether what stands at `path` is something whose content cannot be read as a file's.
pub(super) fn is_special(view: &View<'_>, path: &str) -> bool {
    std::fs::symlink_metadata(std::path::Path::new(view.root).join(path))
        .is_ok_and(|meta| !(meta.is_file() || meta.is_dir() || meta.is_symlink()))
}

/// What git listed of the files whose content is to be told, by group and path: the old id, the new one and its mode.
struct Contents<'a> {
    of: HashSet<&'a str>,
    listed: HashMap<(ChangeGroup, String), (String, String, String)>,
}

impl Contents<'_> {
    fn note(&mut self, group: ChangeGroup, raw: &[Raw<'_>]) {
        for record in raw.iter().filter(|record| self.of.contains(record.path)) {
            let key = (group, record.path.to_owned());
            if record.status == UNMERGED {
                self.listed.insert(key, NEW.map(str::to_owned).into());
            } else {
                let sides = [record.old_id, record.new_id, record.new_mode].map(str::to_owned);
                self.listed.entry(key).or_insert(sides.into());
            }
        }
    }

    /// Tells them in `entries`. A file that cannot be read has none, and the list is whole all the same.
    fn tell(&self, view: &View<'_>, entries: &mut [(Change, Open)]) {
        let of = |change: &Change| self.of.contains(change.path.as_str());
        let read: Vec<&str> = entries
            .iter()
            .filter(|(change, _)| of(change) && change.group != ChangeGroup::Staged)
            .map(|(change, _)| change.path.as_str())
            .collect();
        let ids: HashMap<String, String> = content_ids(view, &read)
            .inspect_err(|err| tracing::debug!(error = %err.message, "cannot tell the contents of seen files"))
            .unwrap_or_default()
            .into_iter()
            .map(|(path, id)| (path.to_owned(), id))
            .collect();
        for (change, _) in entries.iter_mut().filter(|(change, _)| of(change)) {
            let id = ids.get(&change.path).filter(|_| change.group != ChangeGroup::Staged);
            let listed = self.listed.get(&(change.group, change.path.clone()));
            change.content = match listed {
                Some((old, new, mode)) => identity(old, (new, mode), id.map(String::as_str)),
                None => identity(NEW[0], (NEW[1], NEW[2]), id.map(String::as_str)),
            };
        }
    }
}

/// Adds what `range` finds to `into`; `true` where git's list was cut.
fn compare(
    view: &View<'_>,
    range: &Range,
    ignore_spacing: bool,
    into: &mut Vec<(Change, Open)>,
    contents: &mut Contents<'_>,
) -> Result<bool, ErrorBody> {
    // git reads no FIFO and no socket: one in the place of a tracked file fails a whole comparison.
    let (mut special, mut found) = (Vec::new(), passes(view, range, ignore_spacing, &[]));
    if !range.cached && found.as_ref().is_err_and(|err| err.message.contains("cannot hash")) {
        let options = ["--no-color", "--raw", "-z", "--no-renames"];
        let (listing, _) = view.read(&range.command(&options, &[]))?;
        let listed = parse::records(&listing).raw;
        let (odd, rest): (Vec<&str>, Vec<&str>) = listed
            .iter()
            .map(|record| record.path)
            .partition(|path| is_special(view, path));
        if !odd.is_empty() && runs(&rest).count() <= 1 {
            special = odd.into_iter().map(str::to_owned).collect();
            found = if rest.is_empty() {
                Ok(Passes::default())
            } else {
                passes(view, range, ignore_spacing, &rest)
            };
        }
    }
    let Passes { plain, cut, eol, shown } = found?;
    into.extend(
        special
            .iter()
            .map(|path| (change(range.group, path, ChangeKind::Changed), Open::Nothing)),
    );
    let records = parse::records(&plain);
    contents.note(range.group, &records.raw);
    let (counts, eol) = (by_path(&records.num), parse::records(&eol));
    let unchanged = unchanged(view, &records.raw, &counts, &eol.raw)?;
    assemble(
        range.group,
        &records.raw,
        &unchanged,
        &counts,
        &eol,
        shown
            .as_ref()
            .map(|(out, _)| by_path(&parse::records(out).num))
            .as_ref(),
        into,
    );
    Ok(cut)
}

/// The files that only look changed to the index among those a git that does not read them (before 2.35) still names
/// after `eol`'s comparison: their content has the id the old side has.
fn unchanged<'a>(
    view: &View<'_>,
    raw: &[Raw<'a>],
    plain: &Counts<'_>,
    eol: &[Raw<'_>],
) -> Result<HashSet<&'a str>, ErrorBody> {
    let differ: HashSet<&str> = eol.iter().map(|record| record.path).collect();
    let looks: Vec<&Raw<'a>> = raw
        .iter()
        .filter(|record| {
            record.status == b'M'
                && record.old_mode == record.new_mode
                && record.new_id.bytes().all(|digit| digit == b'0')
                && differ.contains(record.path)
                && matches!(plain.get(record.path), None | Some(None | Some((0, 0))))
        })
        .collect();
    let paths: Vec<&str> = looks.iter().map(|record| record.path).collect();
    let ids = content_ids(view, &paths)?;
    Ok(looks
        .iter()
        .filter(|record| ids.get(record.path).is_some_and(|id| id == record.old_id))
        .map(|record| record.path)
        .collect())
}

/// The lines of the unmerged files against the last commit, markers included.
fn count_conflicts(view: &View<'_>, entries: &mut [(Change, Open)]) -> Result<(), ErrorBody> {
    let paths: Vec<&str> = entries
        .iter()
        .filter(|(_, open)| *open == Open::Conflict)
        .map(|(change, _)| change.path.as_str())
        .collect();
    let head = Range::with(ChangeGroup::Unstaged, "HEAD".into());
    let mut outputs = Vec::new();
    for run in runs(&paths) {
        outputs.push(numstat(view, &head, &["--ignore-cr-at-eol"], run)?.0);
    }
    let counts: HashMap<String, Option<(u32, u32)>> = outputs
        .iter()
        .flat_map(|out| parse::records(out).num)
        .map(|num| (num.path.to_owned(), num.lines))
        .collect();
    for (change, open) in entries {
        if *open == Open::Conflict {
            counted(change, counts.get(&change.path).copied().flatten());
        }
    }
    Ok(())
}

/// How the line endings of the entries of `range` that are marked changed, from the files whole.
fn find_endings(view: &View<'_>, range: &Range, entries: &mut [(Change, Open)]) -> Result<(), ErrorBody> {
    let mut paths = Vec::new();
    for (change, open) in entries.iter() {
        if change.group == range.group && *open == Open::Endings {
            paths.push(change.path.as_str());
            paths.extend(change.old_path.as_deref());
        }
    }
    let mut found: HashMap<String, (EndingChange, bool)> = HashMap::new();
    for run in runs(&paths) {
        let (out, _) = view.read(&range.command(&["--no-color", "--raw", "-z", "-p", WHOLE], run))?;
        let records = parse::records(&out);
        let mut sections = patch::endings(records.patch).into_iter();
        for record in &records.raw {
            let Some((old, new, newline)) = sections.next() else {
                break;
            };
            // A file that became a link has two, and no line endings to compare.
            if record.status == b'T' {
                sections.next();
            } else {
                found.insert(record.path.to_owned(), (EndingChange(old, new), newline));
            }
        }
    }
    for (change, open) in entries {
        if change.group == range.group && *open == Open::Endings {
            let found = found.get(&change.path).copied();
            // The same ending before and after, and one line that only gained or lost it.
            if found.is_some_and(|(EndingChange(old, new), newline)| newline && old == new) {
                change.only = Some(Only::Newline);
            } else {
                change.endings = found.map(|(endings, _)| endings);
            }
        }
    }
    Ok(())
}

/// Adds the new files git does not know to the group `group`.
fn add_untracked(view: &View<'_>, group: ChangeGroup, into: &mut Vec<(Change, Open)>) -> Result<bool, ErrorBody> {
    let (names, cut) = untracked(view, &[])?;
    // A file taken out of the index is still in the folder: against a branch it has its one entry already.
    let listed: HashSet<&str> = into
        .iter()
        .filter(|(change, _)| change.group == group)
        .map(|(change, _)| change.path.as_str())
        .collect();
    let new: Vec<(Change, Open)> = names
        .iter()
        .filter(|name| !listed.contains(name.as_str()))
        .map(|name| (change(group, name, ChangeKind::Added), Open::Lines))
        .collect();
    into.extend(new);
    Ok(cut)
}

/// What changed, by group, then by path; `told`: the paths whose contents are told with it.
///
/// # Errors
/// git's, or `bad_request` for a branch that is none.
pub fn list(view: &View<'_>, against: &Against, ignore_spacing: bool, told: &[String]) -> Result<Changes, ErrorBody> {
    let mut contents = Contents {
        of: told.iter().map(String::as_str).collect(),
        listed: HashMap::new(),
    };
    let ranges = Range::of(view, against)?;
    let mut entries = Vec::new();
    let mut more = false;
    for range in &ranges {
        more |= compare(view, range, ignore_spacing, &mut entries, &mut contents)?;
    }
    match against {
        Against::Commit => {
            // git names an unmerged path in both comparisons; it is not staged.
            entries.retain(|(change, open)| *open != Open::Conflict || change.group == ChangeGroup::Unstaged);
            more |= add_untracked(view, ChangeGroup::Unstaged, &mut entries)?;
        }
        // A branch: the ranges of anything else were refused.
        _ => {
            more |= add_untracked(view, ChangeGroup::Branch, &mut entries)?;
            let (unmerged, _) = view.read(&["ls-files", "-u", "-z"])?;
            let unmerged: HashSet<&str> = unmerged
                .split_terminator('\0')
                .filter_map(|record| record.split_once('\t'))
                .map(|(_, path)| path)
                .collect();
            for (change, _) in &mut entries {
                if unmerged.contains(change.path.as_str()) {
                    change.kind = ChangeKind::Conflicted;
                }
            }
        }
    }
    entries.sort_by(|(a, _), (b, _)| (a.group, &a.path).cmp(&(b.group, &b.path)));
    more |= entries.len() > MAX_CHANGES;
    entries.truncate(MAX_CHANGES);
    if entries.iter().any(|(_, open)| *open == Open::Conflict) {
        count_conflicts(view, &mut entries)?;
    }
    for range in &ranges {
        find_endings(view, range, &mut entries)?;
    }
    let (mut bytes, mut budget) = (Vec::new(), COUNT_ALL);
    for (change, open) in &mut entries {
        if *open == Open::Lines {
            let lines = new_lines(view, &change.path, COUNT_FILE.min(budget), &mut bytes);
            budget = budget.saturating_sub(bytes.len());
            counted(change, lines.map(|added| (added, 0)));
        }
    }
    if !told.is_empty() {
        contents.tell(view, &mut entries);
    }
    Ok(Changes {
        files: entries.into_iter().map(|(change, _)| change).collect(),
        more,
    })
}

/// What `list` against the last commit adds up to, staged and unstaged together: the number of the strip's button.
/// `None` when the list was cut: a part of it is no sum.
///
/// # Errors
/// git's.
pub fn total(view: &View<'_>) -> Result<Option<LineCount>, ErrorBody> {
    let listed = list(view, &Against::Commit, false, &[])?;
    let sum = listed.files.iter().fold(LineCount::default(), |sum, file| LineCount {
        added: sum.added.saturating_add(file.added.unwrap_or(0)),
        removed: sum.removed.saturating_add(file.removed.unwrap_or(0)),
    });
    Ok((!listed.more).then_some(sum))
}
