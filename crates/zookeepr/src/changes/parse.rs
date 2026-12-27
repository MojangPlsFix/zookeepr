//! What `git diff --raw`, `--numstat` and both print with `-z`, so that no name can be read as anything else. Pure.

/// The status of a path git stopped a merge at.
pub const UNMERGED: u8 = b'U';

/// One `--raw` record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raw<'a> {
    /// `A`, `M`, `D`, `R`, `C`, `T`, `U`.
    pub status: u8,
    pub old_mode: &'a str,
    pub new_mode: &'a str,
    /// The blobs of both sides; zeros where git did not read the file.
    pub old_id: &'a str,
    pub new_id: &'a str,
    pub path: &'a str,
    /// Where a renamed or copied file was.
    pub old_path: Option<&'a str>,
}

/// One `--numstat` record: the lines added and removed, none for a binary file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Num<'a> {
    pub path: &'a str,
    pub lines: Option<(u32, u32)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Records<'a> {
    pub raw: Vec<Raw<'a>>,
    pub num: Vec<Num<'a>>,
    /// The text `-p` adds after them.
    pub patch: &'a str,
}

/// The next field, which a NUL ends; `None` when the output was cut off in it.
fn field<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let (field, after) = rest.split_once('\0')?;
    *rest = after;
    Some(field)
}

fn raw<'a>(rest: &mut &'a str) -> Option<Raw<'a>> {
    let mut head = field(rest)?.strip_prefix(':')?.split(' ');
    let (old_mode, new_mode) = (head.next()?, head.next()?);
    let (old_id, new_id) = (head.next()?, head.next()?);
    let status = *head.next()?.as_bytes().first()?;
    let mut path = field(rest)?;
    let mut old_path = None;
    if matches!(status, b'R' | b'C') {
        old_path = Some(path);
        path = field(rest)?;
    }
    Some(Raw {
        status,
        old_mode,
        new_mode,
        old_id,
        new_id,
        path,
        old_path,
    })
}

fn num<'a>(rest: &mut &'a str) -> Option<Num<'a>> {
    let mut parts = field(rest)?.splitn(3, '\t');
    let (added, removed, mut path) = (parts.next()?, parts.next()?, parts.next()?);
    // A rename has both names after the counts.
    if path.is_empty() {
        field(rest)?;
        path = field(rest)?;
    }
    let lines = added.parse().ok().zip(removed.parse().ok());
    Some(Num { path, lines })
}

/// The records of `out`; one the output was cut in is left out.
#[must_use]
pub fn records(out: &str) -> Records<'_> {
    let mut found = Records::default();
    let mut rest = out;
    while !rest.is_empty() {
        // `-p` puts an empty field between the records and the text.
        if let Some(patch) = rest.strip_prefix('\0') {
            found.patch = patch;
            break;
        }
        if rest.starts_with(':') {
            let Some(record) = raw(&mut rest) else { break };
            found.raw.push(record);
        } else {
            let Some(record) = num(&mut rest) else { break };
            found.num.push(record);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Names with newlines, tabs, colons or digits are names, and a cut record counts for nothing.
    #[test]
    fn records_are_read_field_by_field() {
        let out = ":100644 100644 aaa 0000000 M\0a\nb\t:x\0:100644 100644 bbb bbb R100\x001\t2\tx\0new name\0\
                   3\t4\ta\nb\t:x\x000\t0\t\x001\t2\tx\0new name\0-\t-\tpic\0";
        let found = records(out);
        assert_eq!(
            found.raw,
            [
                Raw {
                    status: b'M',
                    old_mode: "100644",
                    new_mode: "100644",
                    old_id: "aaa",
                    new_id: "0000000",
                    path: "a\nb\t:x",
                    old_path: None,
                },
                Raw {
                    status: b'R',
                    old_mode: "100644",
                    new_mode: "100644",
                    old_id: "bbb",
                    new_id: "bbb",
                    path: "new name",
                    old_path: Some("1\t2\tx"),
                },
            ]
        );
        assert_eq!(
            found.num,
            [
                Num {
                    path: "a\nb\t:x",
                    lines: Some((3, 4)),
                },
                Num {
                    path: "new name",
                    lines: Some((0, 0)),
                },
                Num {
                    path: "pic",
                    lines: None,
                },
            ]
        );
        assert_eq!(
            records(":100644 100644 a b M\0x\0\0diff --git a/x b/x\n").patch,
            "diff --git a/x b/x\n"
        );
        let cut = records(":100644 100644 a b M\0x\0:100644 100644 a b R100\0old\0ne");
        assert_eq!(cut.raw.len(), 1);
    }
}
