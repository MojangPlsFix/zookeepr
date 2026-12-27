//! Porcelain parsers against fixtures recorded from real git (`tests/fixtures/git/gen.sh`, version in
//! `git-version.txt`), plus property tests that no input panics. `ZOOKEEPR_TEST_GIT_FIXTURES=<dir>` reads the fixtures
//! from `<dir>` instead: `just git-fixtures-check` records them there with the git on `PATH` (INT-06, every git of
//! the matrix).

use proptest::prelude::*;
use std::time::Duration;

use zookeepr::exec::ExecOutput;
use zookeepr::exec::cap::Capped;
use zookeepr::git::porcelain::{
    EntryKind, ParseError, RefRow, Status, Upstream, Worktree, parse_batch, parse_for_each_ref, parse_status_v2,
    parse_worktree_list, parse_worktree_list_z, split_batch, unquote_c,
};
use zookeepr::git::script::list_result;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/git/");

fn fixture(name: &str) -> Vec<u8> {
    let dir = std::env::var_os("ZOOKEEPR_TEST_GIT_FIXTURES").map_or_else(|| DIR.into(), std::path::PathBuf::from);
    std::fs::read(dir.join(name)).unwrap_or_else(|e| panic!("{}: {e}", dir.join(name).display()))
}

/// Whether the recording git has `git worktree list -z` (2.36+); gen.sh records the `-z` fixtures only then.
fn z_form() -> bool {
    let text = String::from_utf8(fixture("git-version.txt")).unwrap();
    let version = text.trim().strip_prefix("git version ").unwrap();
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap());
    let (major, minor) = (parts.next().unwrap(), parts.next().unwrap());
    (major, minor) >= (2, 36)
}

/// Temp-dir prefix the generator ran in, so paths can be compared without it.
fn tmp() -> String {
    String::from_utf8(fixture("tmp-prefix.txt")).unwrap()
}

fn rel(path: &str) -> &str {
    path.rsplit_once('/').unwrap().1
}

fn find<'a>(l: &'a [Worktree], name: &str) -> &'a Worktree {
    l.iter()
        .find(|w| rel(&w.path) == name)
        .unwrap_or_else(|| panic!("{name} missing"))
}

fn check_repo_worktrees(l: &[Worktree]) {
    let names: Vec<&str> = l.iter().map(|w| rel(&w.path)).collect();
    assert_eq!(
        names,
        [
            "repo",
            "wt\nnl",
            "wt detached",
            "wt-locked",
            "wt-prune",
            "wt-q\"uote",
            "wt-ünï 空 白"
        ]
    );
    assert!(
        l.iter()
            .all(|w| w.path.starts_with(&tmp()) && w.head.as_ref().is_some_and(|h| h.len() == 40))
    );
    assert!(l.iter().all(|w| !w.bare));
    let main = &l[0];
    assert_eq!(
        (main.branch.as_deref(), main.detached, &main.locked, &main.prunable),
        (Some("refs/heads/main"), false, &None, &None)
    );
    let det = find(l, "wt detached");
    assert_eq!((det.branch.as_deref(), det.detached), (None, true));
    assert_eq!(find(l, "wt-locked").locked.as_deref(), Some("on usb"));
    assert_eq!(find(l, "wt-q\"uote").locked.as_deref(), Some("multi\nline \"r\" é"));
    let p = find(l, "wt-prune");
    assert_eq!(
        p.prunable.as_deref(),
        Some("gitdir file points to non-existent location")
    );
    assert_eq!(p.branch.as_deref(), Some("refs/heads/prune-br"));
    assert_eq!(find(l, "wt\nnl").branch.as_deref(), Some("refs/heads/nl-br"));
    assert_eq!(find(l, "wt-ünï 空 白").branch.as_deref(), Some("refs/heads/uni-br"));
}

#[test]
fn worktree_list_newline_and_z_agree() {
    let n = parse_worktree_list(&fixture("worktree-list.txt")).unwrap();
    check_repo_worktrees(&n);
    if z_form() {
        let z = parse_worktree_list_z(&fixture("worktree-list-z.bin")).unwrap();
        check_repo_worktrees(&z);
        assert_eq!(n, z);
    }
}

#[test]
fn worktree_list_bare() {
    let mut lists = vec![parse_worktree_list(&fixture("worktree-list-bare.txt")).unwrap()];
    if z_form() {
        lists.push(parse_worktree_list_z(&fixture("worktree-list-bare-z.bin")).unwrap());
    }
    for l in lists {
        assert_eq!(l.len(), 2);
        assert_eq!(
            l[0],
            Worktree {
                path: format!("{}/bare.git", tmp()),
                bare: true,
                ..Worktree::default()
            }
        );
        assert_eq!(rel(&l[1].path), "wt-of-bare");
        assert_eq!(l[1].branch.as_deref(), Some("refs/heads/main"));
        assert!(!l[1].bare);
    }
}

fn status(name: &str) -> Status {
    parse_status_v2(&fixture(name)).unwrap()
}

#[test]
fn status_ahead_behind_with_rename_untracked_and_odd_names() {
    let st = status("status-ahead-behind.bin");
    assert_eq!(st.head.as_deref(), Some("main"));
    assert_eq!(st.upstream.as_deref(), Some("origin/main"));
    assert_eq!(st.ahead_behind, Some((2, 1)));
    assert_eq!(st.oid.as_ref().map(String::len), Some(40));
    let e: Vec<(&EntryKind, &[u8; 2], &str)> = st.entries.iter().map(|e| (&e.kind, &e.xy, e.path.as_str())).collect();
    assert_eq!(
        e,
        [
            (&EntryKind::Changed, b".M", "mod"),
            (
                &EntryKind::Renamed {
                    orig: "old name".into()
                },
                b"R.",
                "new näme"
            ),
            (&EntryKind::Changed, b"A.", "staged"),
            (&EntryKind::Untracked, b"??", "un tracked\nnl"),
        ]
    );
    let uno = status("status-uno.bin");
    assert_eq!(uno.entries, st.entries[..3]);
}

#[test]
fn status_unmerged() {
    let st = status("status-conflict.bin");
    assert_eq!(
        (st.head.as_deref(), &st.upstream, st.ahead_behind),
        (Some("locked-br"), &None, None)
    );
    let e: Vec<(&EntryKind, &[u8; 2], &str)> = st.entries.iter().map(|e| (&e.kind, &e.xy, e.path.as_str())).collect();
    assert_eq!(
        e,
        [
            (&EntryKind::Unmerged, b"UU", "bm"),
            (&EntryKind::Unmerged, b"AA", "cf"),
            (&EntryKind::Untracked, b"??", "untracked")
        ]
    );
}

#[test]
fn status_detached_gone_initial() {
    let d = status("status-detached.bin");
    assert_eq!((d.head, d.oid.map(|o| o.len()), d.entries.len()), (None, Some(40), 0));
    let g = status("status-gone.bin");
    assert_eq!(
        (g.head.as_deref(), g.upstream.as_deref(), g.ahead_behind),
        (Some("gone-br"), Some("origin/gone-br"), None)
    );
    let i = status("status-initial.bin");
    assert_eq!((i.oid, i.head.as_deref(), i.entries.len()), (None, Some("main"), 0));
}

#[test]
fn for_each_ref_tracks() {
    let rows = parse_for_each_ref(&fixture("for-each-ref.bin")).unwrap();
    let get = |r: &str| rows.iter().find(|x| x.refname == r).unwrap();
    let up = |name: &str, gone, ahead, behind| {
        Some(Upstream {
            name: name.into(),
            gone,
            ahead,
            behind,
        })
    };
    assert_eq!(get("refs/heads/main").upstream, up("origin/main", false, 2, 1));
    assert_eq!(get("refs/heads/gone-br").upstream, up("origin/gone-br", true, 0, 0));
    assert_eq!(get("refs/heads/side").upstream, up("origin/side", false, 0, 0));
    assert_eq!(get("refs/heads/uni-br").upstream, None);
    assert!(get("refs/remotes/origin/main").upstream.is_none());
    assert_eq!(rows.len(), 12);
    assert!(
        rows.iter()
            .all(|r: &RefRow| r.committer_unix.is_some_and(|t| t > 1_600_000_000))
    );
}

#[test]
fn batch_from_refresh_script() {
    let raw = fixture("batch.bin");
    let tags: Vec<u8> = split_batch(&raw).iter().map(|s| s.tag).collect();
    assert_eq!(tags, b"LRSSS");
    let b = parse_batch(&raw);
    assert_eq!(b.worktrees.unwrap().len(), 7);
    assert_eq!(
        b.refs.unwrap(),
        parse_for_each_ref(&fixture("for-each-ref.bin")).unwrap()
    );
    let t = tmp();
    let paths: Vec<String> = b.status.iter().map(|(p, _)| p.clone()).collect();
    assert_eq!(
        paths,
        [format!("{t}/repo"), format!("{t}/wt detached"), format!("{t}/wt-prune")]
    );
    assert_eq!(b.status[0].1.as_ref().unwrap().ahead_behind, Some((2, 1)));
    assert_eq!(b.status[1].1.as_ref().unwrap().head, None);
    assert_eq!(
        b.status[2].1, None,
        "failed status (pruned worktree) keeps the previous value"
    );
}

/// git's output as the core keeps it when it may keep only `cap` bytes.
fn capped(bytes: &[u8], cap: usize) -> ExecOutput {
    let mut kept = Capped::new(cap);
    kept.push(bytes);
    ExecOutput {
        code: Some(0),
        stdout: kept.text(),
        stderr: String::new(),
        stdout_truncated: kept.truncated(),
        stderr_truncated: false,
        elapsed: Duration::ZERO,
        bytes: Vec::new(),
    }
}

/// Whether `bytes[..cut]` ends where git ends a record: nothing in the bytes themselves says more was to come.
fn at_record_end(bytes: &[u8], cut: usize, end: &[u8]) -> bool {
    cut == 0 || bytes[..cut].ends_with(end)
}

#[test]
fn a_cut_off_worktree_listing_fails_instead_of_applying_a_part() {
    // AC-GIT-07: a killed git stops anywhere, the output cap keeps any prefix and marks it.
    let newline = fixture("worktree-list.txt");
    let z = z_form().then(|| fixture("worktree-list-z.bin"));
    type Parse = fn(&[u8]) -> Result<Vec<Worktree>, ParseError>;
    let mut forms: Vec<(&[u8], &[u8], Parse)> = vec![(&newline, b"\n\n", parse_worktree_list)];
    if let Some(z) = &z {
        forms.push((z, b"\0\0", parse_worktree_list_z));
    }
    for (bytes, end, parse) in forms {
        assert_eq!(parse(bytes).unwrap().len(), 7);
        for cut in 0..bytes.len() {
            if !at_record_end(bytes, cut, end) {
                assert!(parse(&bytes[..cut]).is_err(), "cut at {cut} was accepted");
            }
        }
    }
    assert!(list_result(&capped(&newline, newline.len())).is_some());
    let batch = fixture("batch.bin");
    let l_end = 1 + batch[1..].iter().position(|&c| c == 0x1e).unwrap();
    for cap in 0..newline.len() {
        assert_eq!(list_result(&capped(&newline, cap)), None, "capped at {cap}");
    }
    for cap in 0..l_end {
        let out = capped(&batch, cap);
        assert_eq!(parse_batch(out.stdout.as_bytes()).worktrees, None, "capped at {cap}");
    }
    // The cap only reached a later section: the listing is whole.
    let out = capped(&batch, l_end + 3);
    assert_eq!(parse_batch(out.stdout.as_bytes()).worktrees.map(|l| l.len()), Some(7));
}

const PIECES: &[&[u8]] = &[
    b"worktree /x",
    b"HEAD a",
    b"locked \"\\3",
    b"prunable",
    b"# branch.ab +1 -2",
    b"2 R. N... 1 2 3 h i R1 p",
    b"u UU a",
    b"? p",
    b"\x1eL",
    b"\x1eS/p",
    b"\x1eR",
    b"ahead 1, behind",
    b"\0",
    b"\n",
    b" ",
    b"\"",
    b"\\",
];

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_bytes_never_panic(b in proptest::collection::vec(any::<u8>(), 0..256)) {
        let _ = parse_worktree_list(&b);
        let _ = parse_worktree_list_z(&b);
        let _ = parse_for_each_ref(&b);
        let _ = parse_status_v2(&b);
        let _ = parse_batch(&b);
        let _ = unquote_c(&b);
    }

    #[test]
    fn porcelain_shaped_input_never_panics(
        parts in proptest::collection::vec(
            proptest::sample::select(PIECES),
            0..40,
        )
    ) {
        let b = parts.concat();
        let _ = parse_worktree_list(&b);
        let _ = parse_worktree_list_z(&b);
        let _ = parse_for_each_ref(&b);
        let _ = parse_status_v2(&b);
        let _ = parse_batch(&b);
        let _ = unquote_c(&b);
    }
}
