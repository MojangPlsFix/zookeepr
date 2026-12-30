//! The files of a worktree and what changed in them, for the app's sidebar and `zookeepr files|changes` (DECISIONS "Files
//! and changes"). A path is relative to the worktree's root, with `/`, never absolute and never with `..`. The core asks
//! git and reads the files where they are; the app only draws.

use serde::{Deserialize, Serialize};

use crate::unknown::Unrecognized;

/// `files.list` [`FilesList`] → [`FileEntries`]: one folder, not what is below it.
pub const FILES_LIST: &str = "files.list";
/// `files.read` [`FilesRead`] → [`FileContent`].
pub const FILES_READ: &str = "files.read";
/// `files.part` [`FilesPart`] → [`FilePart`]: a file as it is on the disk, however large, in parts.
pub const FILES_PART: &str = "files.part";
/// `files.icon` [`FilesIcon`] → [`FilePart`]: a picture chosen as an icon, wherever it is where the core runs, for an app that
/// runs elsewhere.
pub const FILES_ICON: &str = "files.icon";
/// `files.find` [`FilesFind`] → [`FoundFiles`]: files whose path fits a typed text, the best first.
pub const FILES_FIND: &str = "files.find";
/// `changes.list` [`ChangesList`] → [`Changes`]: which files changed and by how many lines.
pub const CHANGES_LIST: &str = "changes.list";
/// `changes.diff` [`ChangesDiff`] → `[FileDiff]`, in the order asked for.
pub const CHANGES_DIFF: &str = "changes.diff";
/// `changes.bases` [`ChangesBases`] → [`Bases`]: what the worktree can be compared with.
pub const CHANGES_BASES: &str = "changes.bases";
/// The `welcome.features` entry of a daemon that takes [`ChangesBases::against`]; an older one leaves it out in silence.
pub const CHANGES_COMPARED: &str = "changes.bases.against";
/// `changes.stage` [`ChangesStage`] → `{}`: into the index or out of it. No file on disk changes.
pub const CHANGES_STAGE: &str = "changes.stage";

/// `changes.file` [`ChangesFile`] → [`FileContent`]: what a changed file was, or is, as the comparison names its two
/// sides.
pub const CHANGES_FILE: &str = "changes.file";

/// `changes.file` params: `against` as in the `changes.list` the file is from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesFile {
    pub worktree: String,
    #[serde(default)]
    pub against: Against,
    pub file: ChangeId,
    /// The side it was; else the side it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub old: bool,
}

/// `files.list` params: `worktree` is a worktree selector, `dir` empty for its root.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesList {
    pub worktree: String,
    #[serde(default)]
    pub dir: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Dir,
    File,
    /// Neither: a socket, a device, a link to nothing.
    #[serde(other)]
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    /// Of what a link leads to.
    pub kind: EntryKind,
    /// Git ignores it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignored: bool,
}

/// Folders first, each kind by name. `more` when the folder has more entries than one answer carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntries {
    pub entries: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// `files.read` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesRead {
    pub worktree: String,
    pub path: String,
    /// Not through a link that leads out of the worktree: a file names this one, not the user. A core before alpha 8
    /// does not know it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileContent {
    /// UTF-8, what is not replaced; line endings as in the file. `more` when only its beginning is here.
    Text {
        text: String,
        size: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        more: bool,
    },
    /// A picture the app can show, as base64.
    Picture {
        data: String,
        size: u64,
    },
    Binary {
        size: u64,
    },
    #[serde(other)]
    Unknown,
}

/// `files.part` params: the bytes of `path` from `from` on, when it still has the `stamp` that came with those before; else
/// from its beginning. Asked at its end, it says whether the file changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesPart {
    pub worktree: String,
    pub path: String,
    #[serde(default)]
    pub from: u64,
    #[serde(default)]
    pub stamp: String,
}

/// The largest picture given out.
pub const MAX_PICTURE: usize = 6 << 20;
/// The bytes of one [`FILES_ICON`] part: it comes unasked, and what is typed passes between two.
pub const ICON_PART: usize = 64 << 10;

/// `files.icon` params: as [`FilesPart`], of the `.png` or `.svg` at the absolute `path`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesIcon {
    pub path: String,
    #[serde(default)]
    pub from: u64,
    #[serde(default)]
    pub stamp: String,
}

/// `data`, base64, stands at `from` in a file of `size` bytes, which has another `stamp` once it is written again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilePart {
    pub stamp: String,
    pub size: u64,
    pub from: u64,
    pub data: String,
}

/// `files.find` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesFind {
    pub worktree: String,
    pub text: String,
}

/// The most paths one answer has.
pub const FOUND_MAX: usize = 100;

/// `partial` when the folder was too large to look through whole.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundFiles {
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

/// What the files are compared with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Against {
    /// The last commit, in the two groups [`ChangeGroup::Staged`] and [`ChangeGroup::Unstaged`].
    #[default]
    Commit,
    /// Where the branch left this one (its merge base): what the branch adds, committed or not.
    Branch(String),
    /// One a newer build asks for: a core refuses it.
    #[serde(untagged)]
    Unknown(Unrecognized),
}

/// `changes.list` params.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesList {
    pub worktree: String,
    #[serde(default)]
    pub against: Against,
    /// Leave out what differs only in spacing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_spacing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeGroup {
    /// The last commit against the index.
    Staged,
    /// The index against the files, and the new files git does not know.
    Unstaged,
    /// [`Against::Branch`], which knows no groups. A group of a newer build reads as this one.
    #[serde(other)]
    Branch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    /// Git stopped in a merge here.
    Conflicted,
    /// Of another kind now: a file that became a link.
    #[serde(other)]
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineEnding {
    Lf,
    Crlf,
    #[serde(other)]
    Mixed,
}

/// From the first to the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndingChange(pub LineEnding, pub LineEnding);

/// The whole of a change that has no changed line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Only {
    /// The file's mode: whether it can be run.
    Mode,
    /// Whether the file ends with a newline.
    Newline,
    /// What a newer build names.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub group: ChangeGroup,
    pub path: String,
    /// Where a renamed file was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub kind: ChangeKind,
    /// Lines, not counting those that differ in their ending alone; both absent for a binary file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
    /// The line endings changed. With `added` and `removed` 0 and the kind [`ChangeKind::Modified`], nothing else did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endings: Option<EndingChange>,
    /// Where no line of the file changed: what did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<Only>,
}

/// By group, then by path. `more` when there are more than one answer carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changes {
    pub files: Vec<Change>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// A file of [`Changes`] by its group and path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangeId {
    pub group: ChangeGroup,
    pub path: String,
}

/// `changes.diff` params: `against` and `ignore_spacing` as in the `changes.list` the files are from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesDiff {
    pub worktree: String,
    #[serde(default)]
    pub against: Against,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_spacing: bool,
    pub files: Vec<ChangeId>,
    /// Unchanged lines around a change; absent for the usual 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineKind {
    Added,
    Removed,
    /// Unchanged; also a kind of a newer build.
    #[serde(other)]
    Same,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: LineKind,
    /// Without its line ending.
    pub text: String,
    /// The same line stands elsewhere on the other side: moved, not written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub moved: bool,
    /// The file ends here without a line ending.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_newline: bool,
}

/// A run of lines; the numbers of its first line on both sides count from 1.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    /// What git names it after: the function around it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub lines: Vec<DiffLine>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub id: ChangeId,
    pub hunks: Vec<Hunk>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub binary: bool,
    /// Too large: the hunks are its beginning.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// The last hunk goes to the end of the file: nothing is left out behind it. An older core never says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
    /// What the file was on both sides, opaque: a [`Part`] of it is staged only while it is still that. Absent where
    /// lines of the file cannot be staged alone: against a branch, unmerged, binary, a link, a submodule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<String>,
}

/// `changes.bases` params.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesBases {
    pub worktree: String,
    /// The branch it is compared with now, for [`Bases::compared`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<String>,
}

/// `usual` is what a new branch most likely left: the remote's default branch, else `main` or `master`; absent where the
/// worktree is on it itself. `branches` are the local ones, then those of the remotes, the latest commit first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bases {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usual: Option<String>,
    pub branches: Vec<String>,
    /// The local branch of `usual`'s name, where its remote's is further.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<Behind>,
    /// The branch asked about, where the one it follows is further. An older core never says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compared: Option<Behind>,
}

/// `branch` lacks `count` commits of `of`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Behind {
    pub branch: String,
    pub of: String,
    pub count: u32,
}

/// `changes.stage` params: whole files, into the index (`stage`) or back out of it; with `part`, some lines of the one
/// file in `paths`, of its unstaged diff with `stage` and of its staged one without.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesStage {
    pub worktree: String,
    pub paths: Vec<String>,
    pub stage: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<Part>,
}

/// Changed lines of a file, named by their numbers so that every view of it names them alike. The core answers
/// `conflict` with the detail [`STALE_DIFF`] when the file is no longer the one of the stamp, and `bad_request` where
/// the lines cannot be told apart from what the view left out (spacing, line endings): the whole file is then the way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// [`FileDiff::stamp`] of the diff the lines are from.
    pub stamp: String,
    /// `ignore_spacing` of that diff.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_spacing: bool,
    pub blocks: Vec<Block>,
}

/// The removed lines among the old file's lines `old` and the added ones among the new file's lines `new`, both ends
/// included; a whole hunk, or some lines of one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<(u32, u32)>,
}

/// The detail of the `conflict` a [`Part`] of an outdated diff is answered with.
pub const STALE_DIFF: &str = "stale_diff";
