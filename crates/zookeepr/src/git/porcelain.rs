//! Pure parsers for the git porcelain outputs of the command table (PLAN "Git command table"): G3 `worktree list
//! --porcelain` (newline and `-z`), G4 `for-each-ref` NUL format, G5 `status --porcelain=v2 --branch -z`, and the
//! RS-sectioned refresh batch (`docs/research/projects-worktrees.md` §3). Input is raw bytes; text is decoded
//! lossily as UTF-8. Unknown lines and keys are skipped so newer git versions keep parsing; structurally broken
//! records are errors. No input can panic these functions.

use std::fmt;

/// A structurally malformed record; carries what was being parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub &'static str);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "malformed git output: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

/// One worktree of `git worktree list --porcelain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    /// Commit id; `None` for a bare entry.
    pub head: Option<String>,
    /// Full ref (`refs/heads/x`); `None` when detached or bare.
    pub branch: Option<String>,
    pub bare: bool,
    pub detached: bool,
    /// `Some("")` when locked without a reason.
    pub locked: Option<String>,
    /// `Some(reason)` when git reports the worktree as prunable.
    pub prunable: Option<String>,
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Splits `line` at the first space: `("key", Some(value))`, or `("key", None)` without a space.
fn key_value(line: &[u8]) -> (&[u8], Option<&[u8]>) {
    match line.iter().position(|&c| c == b' ') {
        Some(i) => (&line[..i], Some(&line[i + 1..])),
        None => (line, None),
    }
}

/// Applies one attribute line to `wt`; `false` when the key is not one git emits for a worktree.
fn apply_attr(wt: &mut Worktree, line: &[u8], quoted: bool) -> bool {
    let reason = |v: Option<&[u8]>| {
        let v = v.unwrap_or_default();
        if quoted { unquote_c(v) } else { text(v) }
    };
    match key_value(line) {
        (b"HEAD", Some(v)) => wt.head = Some(text(v)),
        (b"branch", Some(v)) => wt.branch = Some(text(v)),
        (b"bare", None) => wt.bare = true,
        (b"detached", None) => wt.detached = true,
        (b"locked", v) => wt.locked = Some(reason(v)),
        (b"prunable", v) => wt.prunable = Some(reason(v)),
        _ => return false,
    }
    true
}

fn record_start(line: &[u8]) -> Result<Worktree, ParseError> {
    match line.strip_prefix(b"worktree ") {
        Some(p) => Ok(Worktree {
            path: text(p),
            ..Worktree::default()
        }),
        None => Err(ParseError("worktree record must start with `worktree <path>`")),
    }
}

/// git ends every record of a worktree listing with an empty line, so output that does not end in `end` was cut
/// off (a capped or killed run): the whole listing is unusable, not just its last record.
fn whole(out: &[u8], end: &[u8]) -> Result<(), ParseError> {
    if out.is_empty() || out.ends_with(end) {
        Ok(())
    } else {
        Err(ParseError("worktree listing is cut off"))
    }
}

/// Parses `git worktree list --porcelain` (newline-terminated). git prints the path raw, so a path containing
/// a newline continues on the following lines until a known attribute; lock and prune reasons with special
/// characters are C-quoted. Prefer [`parse_worktree_list_z`] (git ≥ 2.36), which is unambiguous.
pub fn parse_worktree_list(out: &[u8]) -> Result<Vec<Worktree>, ParseError> {
    whole(out, b"\n\n")?;
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    let mut in_path = false;
    for line in out.split(|&c| c == b'\n') {
        if line.is_empty() {
            list.extend(cur.take());
            in_path = false;
            continue;
        }
        match cur.as_mut() {
            None => {
                cur = Some(record_start(line)?);
                in_path = true;
            }
            Some(wt) => {
                if apply_attr(wt, line, true) {
                    in_path = false;
                } else if in_path {
                    wt.path.push('\n');
                    wt.path.push_str(&String::from_utf8_lossy(line));
                }
            }
        }
    }
    Ok(list)
}

/// Parses `git worktree list --porcelain -z`: NUL-terminated attributes, an empty field ends a record.
pub fn parse_worktree_list_z(out: &[u8]) -> Result<Vec<Worktree>, ParseError> {
    whole(out, b"\0\0")?;
    let mut list = Vec::new();
    let mut cur: Option<Worktree> = None;
    for field in out.split(|&c| c == 0) {
        if field.is_empty() {
            list.extend(cur.take());
            continue;
        }
        match cur.as_mut() {
            None => cur = Some(record_start(field)?),
            Some(wt) => {
                apply_attr(wt, field, false);
            }
        }
    }
    Ok(list)
}

/// Undoes git's C-style quoting (`quote_c_style`) when `v` is wrapped in double quotes; otherwise `v` is literal.
pub fn unquote_c(v: &[u8]) -> String {
    let inner = match v {
        [b'"', inner @ .., b'"'] => inner,
        _ => return text(v),
    };
    let mut out = Vec::with_capacity(inner.len());
    let mut i = 0;
    while let Some(&c) = inner.get(i) {
        i += 1;
        if c != b'\\' {
            out.push(c);
            continue;
        }
        let Some(&e) = inner.get(i) else {
            out.push(c);
            break;
        };
        i += 1;
        let byte = match e {
            b'a' => 7,
            b'b' => 8,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 11,
            b'f' => 12,
            b'r' => b'\r',
            b'0'..=b'3' => {
                // At most three digits starting with 0-3: the value fits a byte (max 0o377).
                let mut n = e - b'0';
                for _ in 0..2 {
                    match inner.get(i) {
                        Some(&d @ b'0'..=b'7') => {
                            n = n * 8 + (d - b'0');
                            i += 1;
                        }
                        _ => break,
                    }
                }
                n
            }
            other => other,
        };
        out.push(byte);
    }
    text(&out)
}

/// Upstream of a local branch from `%(upstream:short)` and `%(upstream:track,nobracket)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub name: String,
    /// The configured upstream ref no longer exists.
    pub gone: bool,
    pub ahead: u32,
    pub behind: u32,
}

/// One G4 row: `%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(committerdate:unix)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefRow {
    pub refname: String,
    pub upstream: Option<Upstream>,
    /// Committer date of the tip commit; `None` when the ref does not point at a commit.
    pub committer_unix: Option<i64>,
}

/// Parses `ahead N`, `behind N`, `ahead N, behind M`, `gone` or the empty in-sync string into
/// `(gone, ahead, behind)`.
fn parse_track(t: &str) -> Result<(bool, u32, u32), ParseError> {
    const BAD: ParseError = ParseError("upstream track");
    if t == "gone" {
        return Ok((true, 0, 0));
    }
    let (mut ahead, mut behind) = (0, 0);
    for part in t.split(", ").filter(|p| !p.is_empty()) {
        let (k, n) = part.split_once(' ').ok_or(BAD)?;
        let n: u32 = n.parse().map_err(|_| BAD)?;
        match k {
            "ahead" => ahead = n,
            "behind" => behind = n,
            _ => return Err(BAD),
        }
    }
    Ok((false, ahead, behind))
}

/// Parses G4 `for-each-ref` output: one newline-terminated row per ref, four NUL-separated fields.
pub fn parse_for_each_ref(out: &[u8]) -> Result<Vec<RefRow>, ParseError> {
    let mut rows = Vec::new();
    for line in out.split(|&c| c == b'\n').filter(|l| !l.is_empty()) {
        let f: Vec<&[u8]> = line.split(|&c| c == 0).collect();
        let [refname, upstream, track, date] = f[..] else {
            return Err(ParseError("for-each-ref row must have 4 fields"));
        };
        let upstream = if upstream.is_empty() {
            None
        } else {
            let (gone, ahead, behind) = parse_track(&String::from_utf8_lossy(track))?;
            Some(Upstream {
                name: text(upstream),
                gone,
                ahead,
                behind,
            })
        };
        let committer_unix = match date {
            b"" => None,
            d => Some(
                String::from_utf8_lossy(d)
                    .parse()
                    .map_err(|_| ParseError("committer date"))?,
            ),
        };
        rows.push(RefRow {
            refname: text(refname),
            upstream,
            committer_unix,
        });
    }
    Ok(rows)
}

/// Kind of a `status --porcelain=v2` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    /// `1`: ordinary change.
    Changed,
    /// `2`: rename or copy (`X`/`Y` is `R` or `C`); `orig` is the source path.
    Renamed { orig: String },
    /// `u`: unmerged (conflict).
    Unmerged,
    /// `?`
    Untracked,
    /// `!`
    Ignored,
}

/// One path of `status --porcelain=v2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusEntry {
    pub kind: EntryKind,
    /// Index (`X`) and worktree (`Y`) state; `??` / `!!` for untracked / ignored.
    pub xy: [u8; 2],
    pub path: String,
}

/// Parsed `status --porcelain=v2 --branch -z`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// `None` before the first commit (`(initial)`).
    pub oid: Option<String>,
    /// Branch short name; `None` when detached.
    pub head: Option<String>,
    pub upstream: Option<String>,
    /// `(ahead, behind)`; absent when there is no upstream or it is gone.
    pub ahead_behind: Option<(u32, u32)>,
    pub entries: Vec<StatusEntry>,
}

fn xy(field: &[u8]) -> Result<[u8; 2], ParseError> {
    <[u8; 2]>::try_from(field).map_err(|_| ParseError("status XY must be 2 bytes"))
}

/// Splits `rec` into `n` space-separated fields, the last one taking the rest (paths may contain spaces).
fn fields(rec: &[u8], n: usize) -> Result<Vec<&[u8]>, ParseError> {
    let f: Vec<&[u8]> = rec.splitn(n, |&c| c == b' ').collect();
    if f.len() == n {
        Ok(f)
    } else {
        Err(ParseError("status entry has too few fields"))
    }
}

fn parse_ab(v: &str) -> Option<(u32, u32)> {
    let (a, b) = v.split_once(' ')?;
    Some((a.strip_prefix('+')?.parse().ok()?, b.strip_prefix('-')?.parse().ok()?))
}

fn apply_header(st: &mut Status, h: &[u8]) -> Result<(), ParseError> {
    let h = String::from_utf8_lossy(h);
    let Some((k, v)) = h.split_once(' ') else { return Ok(()) };
    match k {
        "branch.oid" => st.oid = (v != "(initial)").then(|| v.to_owned()),
        "branch.head" => st.head = (v != "(detached)").then(|| v.to_owned()),
        "branch.upstream" => st.upstream = Some(v.to_owned()),
        "branch.ab" => st.ahead_behind = Some(parse_ab(v).ok_or(ParseError("branch.ab"))?),
        _ => {}
    }
    Ok(())
}

/// Parses `git status --porcelain=v2 --branch -z`. Empty output is an error: git always prints the branch
/// headers, so nothing at all means the command did not run.
pub fn parse_status_v2(out: &[u8]) -> Result<Status, ParseError> {
    if out.is_empty() {
        return Err(ParseError("empty status output"));
    }
    let mut st = Status::default();
    let mut recs = out.split(|&c| c == 0);
    while let Some(rec) = recs.next() {
        let entry = match rec {
            [] => continue,
            [b'#', b' ', h @ ..] => {
                apply_header(&mut st, h)?;
                continue;
            }
            [b'1', b' ', ..] => {
                let f = fields(rec, 9)?;
                StatusEntry {
                    kind: EntryKind::Changed,
                    xy: xy(f[1])?,
                    path: text(f[8]),
                }
            }
            [b'2', b' ', ..] => {
                let f = fields(rec, 10)?;
                let orig = recs.next().ok_or(ParseError("rename without original path"))?;
                StatusEntry {
                    kind: EntryKind::Renamed { orig: text(orig) },
                    xy: xy(f[1])?,
                    path: text(f[9]),
                }
            }
            [b'u', b' ', ..] => {
                let f = fields(rec, 11)?;
                StatusEntry {
                    kind: EntryKind::Unmerged,
                    xy: xy(f[1])?,
                    path: text(f[10]),
                }
            }
            [b'?', b' ', p @ ..] => StatusEntry {
                kind: EntryKind::Untracked,
                xy: *b"??",
                path: text(p),
            },
            [b'!', b' ', p @ ..] => StatusEntry {
                kind: EntryKind::Ignored,
                xy: *b"!!",
                path: text(p),
            },
            _ => return Err(ParseError("unknown status record")),
        };
        st.entries.push(entry);
    }
    Ok(st)
}

/// Record separator between batch sections.
pub const RS: u8 = 0x1e;

/// One raw section of the refresh batch: `RS <tag> <arg> NUL <body>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Section<'a> {
    pub tag: u8,
    pub arg: &'a [u8],
    pub body: &'a [u8],
}

/// Splits batch output into sections. Bytes before the first RS and sections without a NUL-terminated header
/// are dropped (a truncated header carries nothing usable). A literal RS inside a git body would split it; git
/// prints no RS in this output unless a path contains one, and such a worktree loses its refresh, not others'.
pub fn split_batch(out: &[u8]) -> Vec<Section<'_>> {
    out.split(|&c| c == RS)
        .skip(1)
        .filter_map(|s| {
            let (&tag, rest) = s.split_first()?;
            let nul = rest.iter().position(|&c| c == 0)?;
            Some(Section {
                tag,
                arg: &rest[..nul],
                body: &rest[nul + 1..],
            })
        })
        .collect()
}

/// Parsed refresh batch. `None` means the section was missing, empty or malformed: keep the previous value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Batch {
    pub worktrees: Option<Vec<Worktree>>,
    pub refs: Option<Vec<RefRow>>,
    /// One entry per `S<path>` section, in script order.
    pub status: Vec<(String, Option<Status>)>,
}

/// Parses the RS-sectioned refresh batch: `L` worktree list (newline or `-z`, detected), `R` for-each-ref,
/// `S<path>` status per worktree. Unknown tags are ignored. An `L` section without a single worktree is a failure
/// (the main worktree is always listed); an empty `R` body is a valid empty ref list.
pub fn parse_batch(out: &[u8]) -> Batch {
    let mut b = Batch::default();
    for s in split_batch(out) {
        match s.tag {
            b'L' => {
                let z = s.body.contains(&0);
                let parsed = if z {
                    parse_worktree_list_z(s.body)
                } else {
                    parse_worktree_list(s.body)
                };
                b.worktrees = parsed.ok().filter(|l| !l.is_empty());
            }
            b'R' => b.refs = parse_for_each_ref(s.body).ok(),
            b'S' => b.status.push((text(s.arg), parse_status_v2(s.body).ok())),
            _ => {}
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_newline_path_continues_until_attribute() {
        let out = b"worktree /a\nb\nHEAD 1\nbranch refs/heads/x\n\nworktree /c\nbare\n\n";
        let l = parse_worktree_list(out).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].path, "/a\nb");
        assert_eq!(l[0].head.as_deref(), Some("1"));
        assert_eq!(l[0].branch.as_deref(), Some("refs/heads/x"));
        assert!(!l[0].bare && !l[0].detached);
        assert!(l[1].bare);
    }

    #[test]
    fn worktree_unknown_line_after_attribute_is_not_path() {
        let l = parse_worktree_list(b"worktree /a\nHEAD 1\nfuture-key x\nmore\n\n").unwrap();
        assert_eq!(l[0].path, "/a");
    }

    #[test]
    fn worktree_record_without_header_is_error() {
        assert!(parse_worktree_list(b"HEAD 1\n").is_err());
        assert!(parse_worktree_list_z(b"HEAD 1\0").is_err());
        assert_eq!(parse_worktree_list(b"").unwrap(), vec![]);
        assert_eq!(parse_worktree_list_z(b"").unwrap(), vec![]);
    }

    #[test]
    fn worktree_reasons() {
        let l = parse_worktree_list(b"worktree /a\nlocked\nprunable \"x\\ty\"\n\n").unwrap();
        assert_eq!(l[0].locked.as_deref(), Some(""));
        assert_eq!(l[0].prunable.as_deref(), Some("x\ty"));
        let z = parse_worktree_list_z(b"worktree /a\0locked \"q\"\0detached\0\0worktree /b\0\0").unwrap();
        assert_eq!(z[0].locked.as_deref(), Some("\"q\""));
        assert!(z[0].detached);
        assert_eq!(z[1].path, "/b");
        assert_eq!(z.len(), 2);
    }

    #[test]
    fn unquote_escapes() {
        assert_eq!(
            unquote_c(br#""a\a\b\t\n\v\f\r\"\\\303\251\7z""#),
            "a\x07\x08\t\n\x0b\x0c\r\"\\é7z"
        );
        assert_eq!(unquote_c(br#""\101\1012""#), "AA2");
        assert_eq!(unquote_c(br#""\400""#), "400");
        assert_eq!(unquote_c(b"plain"), "plain");
        assert_eq!(unquote_c(b"\""), "\"");
        assert_eq!(unquote_c(b"\"x\\\""), "x\\");
        assert_eq!(unquote_c(br#""\08""#), "\x008");
        assert_eq!(unquote_c(br#""\377\q""#), "\u{fffd}q");
    }

    #[test]
    fn track_forms() {
        assert_eq!(parse_track(""), Ok((false, 0, 0)));
        assert_eq!(parse_track("gone"), Ok((true, 0, 0)));
        assert_eq!(parse_track("ahead 2"), Ok((false, 2, 0)));
        assert_eq!(parse_track("behind 3"), Ok((false, 0, 3)));
        assert_eq!(parse_track("ahead 2, behind 1"), Ok((false, 2, 1)));
        assert!(parse_track("sideways 1").is_err());
        assert!(parse_track("ahead x").is_err());
        assert!(parse_track("ahead").is_err());
    }

    #[test]
    fn for_each_ref_rows() {
        let rows = parse_for_each_ref(b"refs/heads/a\0o/a\0ahead 1\x0042\nrefs/heads/b\0\0\0\n").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].upstream,
            Some(Upstream {
                name: "o/a".into(),
                gone: false,
                ahead: 1,
                behind: 0
            })
        );
        assert_eq!(rows[0].committer_unix, Some(42));
        assert_eq!(
            rows[1],
            RefRow {
                refname: "refs/heads/b".into(),
                upstream: None,
                committer_unix: None
            }
        );
        assert!(parse_for_each_ref(b"a\0b\0c\n").is_err());
        assert!(parse_for_each_ref(b"a\0b\0c\0d\0e\n").is_err());
        assert!(parse_for_each_ref(b"a\0\0\0x\n").is_err());
        assert!(parse_for_each_ref(b"a\0u\0bad\x001\n").is_err());
    }

    #[test]
    fn status_records() {
        let out = b"# branch.oid (initial)\0# branch.head (detached)\0# stash 3\0\
1 .M N... 1 2 3 h i a b\0\
2 R. N... 1 2 3 h i R100 new\0old\0\
u UU N... 1 2 3 4 h1 h2 h3 c f\0? u t\0! ig\0";
        let st = parse_status_v2(out).unwrap();
        assert_eq!(
            (st.oid.as_deref(), st.head.as_deref(), st.ahead_behind),
            (None, None, None)
        );
        let e = &st.entries;
        assert_eq!(e.len(), 5);
        assert_eq!(
            (&e[0].kind, &e[0].xy, e[0].path.as_str()),
            (&EntryKind::Changed, b".M", "a b")
        );
        assert_eq!(e[1].kind, EntryKind::Renamed { orig: "old".into() });
        assert_eq!((&e[1].xy, e[1].path.as_str()), (b"R.", "new"));
        assert_eq!(
            (&e[2].kind, &e[2].xy, e[2].path.as_str()),
            (&EntryKind::Unmerged, b"UU", "c f")
        );
        assert_eq!(
            (&e[3].kind, &e[3].xy, e[3].path.as_str()),
            (&EntryKind::Untracked, b"??", "u t")
        );
        assert_eq!(
            (&e[4].kind, &e[4].xy, e[4].path.as_str()),
            (&EntryKind::Ignored, b"!!", "ig")
        );
    }

    #[test]
    fn status_headers() {
        let st =
            parse_status_v2(b"# branch.oid abc\0# branch.head m\0# branch.upstream o/m\0# branch.ab +2 -1\0").unwrap();
        assert_eq!(st.oid.as_deref(), Some("abc"));
        assert_eq!(st.head.as_deref(), Some("m"));
        assert_eq!(st.upstream.as_deref(), Some("o/m"));
        assert_eq!(st.ahead_behind, Some((2, 1)));
        for bad in ["+2", "2 -1", "+2 1", "+x -1", "+2 -y"] {
            let rec = format!("# branch.ab {bad}\0");
            assert!(parse_status_v2(rec.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn status_errors() {
        assert!(parse_status_v2(b"").is_err());
        assert!(parse_status_v2(b"x\0").is_err());
        assert!(parse_status_v2(b"1 .M N... 1 2 3 h i\0").is_err());
        assert!(parse_status_v2(b"1 .MM N... 1 2 3 h i p\0").is_err());
        assert!(parse_status_v2(b"2 R. N... 1 2 3 h i R1 p\0").is_ok());
        assert!(parse_status_v2(b"2 R. N... 1 2 3 h i R1 p").is_err());
        assert!(parse_status_v2(b"2 R. N... 1 2 3 h i p\0o\0").is_err());
        assert!(parse_status_v2(b"u UU N... 1 2 3 4 h1 h2 h3\0").is_err());
        assert!(parse_status_v2(b"\0").unwrap().entries.is_empty());
    }

    #[test]
    fn batch_sections() {
        let out = b"junk\x1eL\0worktree /a\nHEAD 1\n\n\x1eR\0\x1eSp q\0# branch.oid x\0\x1eS/f\0\x1eB\0\x1e\x1eX";
        let s = split_batch(out);
        assert_eq!(s.len(), 5);
        assert_eq!(
            s[2],
            Section {
                tag: b'S',
                arg: b"p q",
                body: b"# branch.oid x\0"
            }
        );
        let b = parse_batch(out);
        assert_eq!(b.worktrees.unwrap()[0].path, "/a");
        assert_eq!(b.refs, Some(vec![]));
        assert_eq!(b.status.len(), 2);
        assert_eq!(b.status[0].0, "p q");
        assert_eq!(b.status[0].1.as_ref().unwrap().oid.as_deref(), Some("x"));
        assert_eq!(b.status[1], ("/f".into(), None));
    }

    #[test]
    fn batch_failures_are_none() {
        let b = parse_batch(b"\x1eL\0\x1eR\0bad\n");
        assert_eq!(b, Batch::default());
        let z = parse_batch(b"\x1eL\0worktree /a\0HEAD 1\0\0");
        assert_eq!(z.worktrees.unwrap()[0].head.as_deref(), Some("1"));
        assert_eq!(parse_batch(b"\x1eL\0nope\n\n").worktrees, None);
        assert_eq!(parse_batch(b"\x1eL\0\n\n").worktrees, None, "no worktree at all");
        assert_eq!(
            parse_batch(b"\x1eL\0worktree /a\nb\n\n").worktrees.unwrap()[0].path,
            "/a\nb"
        );
    }

    #[test]
    fn parse_error_displays_context() {
        assert_eq!(ParseError("x").to_string(), "malformed git output: x");
    }
}
