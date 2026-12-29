//! The pictures chosen as icons in an environment that is not this computer's: a distro, a server. Their paths mean nothing
//! here, or another file, or a share that asks for the user's sign-in: they are never opened, but asked of the core there
//! (`files.icon`), a part at a time.
//!
//! A record that came over such a connection has its picture [`mark`]ed with the environment it is in, so that nothing takes
//! it for a file of this computer.

use std::collections::HashSet;

use zookeepr_proto::base64;
use zookeepr_proto::files::{FilePart, FilesIcon, MAX_PICTURE};

/// In no path of any system.
const MARK: char = '\0';
/// The pictures of one environment: a server names as many as it likes.
pub const PICTURES_MAX: usize = 64;

/// The picture `path` of the environment `env`.
pub fn mark(env: &str, path: &str) -> String {
    format!("{MARK}{env}{MARK}{path}")
}

/// The environment and the path there of a [`mark`]ed picture; `None` for a file of this computer.
pub fn parts(picture: &str) -> Option<(&str, &str)> {
    picture.strip_prefix(MARK)?.split_once(MARK)
}

/// The path of `picture` where it is.
pub fn path(picture: &str) -> &str {
    parts(picture).map_or(picture, |(_, path)| path)
}

struct Coming {
    picture: String,
    stamp: String,
    bytes: Vec<u8>,
}

/// What is loaded of one environment's pictures: one after the other, each once for a connection.
#[derive(Default)]
pub struct Loads {
    wanted: Vec<String>,
    done: HashSet<String>,
    coming: Option<Coming>,
}

impl Loads {
    /// The marked `pictures` are drawn, and no others.
    pub fn want<'a>(&mut self, pictures: impl IntoIterator<Item = &'a str>) {
        self.wanted.clear();
        for picture in pictures {
            if self.wanted.len() == PICTURES_MAX {
                break;
            }
            if parts(picture).is_some() && !self.wanted.iter().any(|wanted| wanted == picture) {
                self.wanted.push(picture.to_owned());
            }
        }
        // One that is chosen again later may be another file by then.
        self.done.retain(|done| self.wanted.contains(done));
    }

    pub fn wants(&self, picture: &str) -> bool {
        self.wanted.iter().any(|wanted| wanted == picture)
    }

    /// Another connection: nothing that was asked is answered, and the files may have changed.
    pub fn reconnected(&mut self) {
        self.coming = None;
        self.done.clear();
    }

    /// What to ask now, unless something is on its way.
    pub fn begin(&mut self) -> Option<FilesIcon> {
        if self.coming.is_some() {
            return None;
        }
        let picture = self.wanted.iter().find(|wanted| !self.done.contains(*wanted))?;
        self.done.insert(picture.clone());
        self.coming = Some(Coming {
            picture: picture.clone(),
            stamp: String::new(),
            bytes: Vec::new(),
        });
        self.ask()
    }

    fn ask(&self) -> Option<FilesIcon> {
        self.coming.as_ref().map(|coming| FilesIcon {
            path: path(&coming.picture).to_owned(),
            from: coming.bytes.len() as u64,
            stamp: coming.stamp.clone(),
        })
    }

    /// The answer to the last question: the next one, or the whole file of a picture; an error is the end of that picture.
    pub fn came(&mut self, answer: Result<FilePart, String>) -> Result<Came, String> {
        let Some(mut coming) = self.coming.take() else {
            return Err("no picture was asked for".to_owned());
        };
        let part = answer?;
        let data = base64::decode(&part.data).ok_or("a part of it cannot be read")?;
        if part.from != coming.bytes.len() as u64 {
            return Err("it changed while it was read".to_owned());
        }
        coming.bytes.extend(data);
        let have = coming.bytes.len();
        if have > MAX_PICTURE || part.size > MAX_PICTURE as u64 {
            return Err("it is too large".to_owned());
        }
        if have as u64 >= part.size {
            return Ok(Came::Whole(coming.picture, coming.bytes));
        }
        if part.from == have as u64 {
            return Err("a part of it is empty".to_owned());
        }
        coming.stamp = part.stamp;
        self.coming = Some(coming);
        self.ask().map(Came::More).ok_or_else(String::new)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Came {
    More(FilesIcon),
    /// The picture and its file.
    Whole(String, Vec<u8>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(from: u64, size: u64, data: &[u8]) -> FilePart {
        FilePart {
            stamp: "s".into(),
            size,
            from,
            data: base64::encode(data),
        }
    }

    /// What a server names cannot pass for another environment's, or for a file here.
    #[test]
    fn a_mark_names_the_environment_it_came_from() {
        let own = mark("ssh:build", &mark("wsl:Ubuntu", "/a.png"));
        assert_eq!(parts(&own).map(|(env, _)| env), Some("ssh:build"));
        assert_eq!(parts(r"\\evil\share\x.png"), None);
        assert_eq!((path("/a.png"), path(&mark("wsl:U", "/b.png"))), ("/a.png", "/b.png"));
    }

    #[test]
    fn a_picture_comes_in_parts_and_the_next_one_after_it() {
        let (a, b) = (mark("wsl:U", "/a.png"), mark("wsl:U", "/b.png"));
        let mut loads = Loads::default();
        loads.want([a.as_str(), "/here.png", &b, &a]);
        let first = loads.begin().expect("the first");
        assert_eq!((first.path.as_str(), first.from), ("/a.png", 0));
        assert_eq!(loads.begin(), None, "one at a time");
        let more = loads.came(Ok(part(0, 5, b"abc")));
        let ask = FilesIcon {
            path: "/a.png".into(),
            from: 3,
            stamp: "s".into(),
        };
        assert_eq!(more, Ok(Came::More(ask)));
        assert_eq!(
            loads.came(Ok(part(3, 5, b"de"))),
            Ok(Came::Whole(a.clone(), b"abcde".to_vec()))
        );
        assert_eq!(loads.begin().map(|ask| ask.path), Some("/b.png".into()));
        assert!(loads.came(Err("gone".into())).is_err());
        assert_eq!(loads.begin(), None, "each once");
        loads.want([b.as_str()]);
        loads.want([a.as_str(), &b]);
        assert_eq!(loads.begin().map(|ask| ask.path), Some("/a.png".into()), "chosen again");
        loads.reconnected();
        assert_eq!(
            loads.begin().map(|ask| ask.path),
            Some("/a.png".into()),
            "of the next connection"
        );
    }

    #[test]
    fn a_core_that_lies_ends_the_picture() {
        let picture = mark("ssh:b", "/a.png");
        let huge = vec![0; MAX_PICTURE + 1];
        for lie in [
            part(1, 5, b"abc"),
            part(0, 5, b""),
            part(0, u64::MAX, b"abc"),
            part(0, 5, &huge),
            FilePart {
                data: "?".into(),
                ..part(0, 5, b"")
            },
        ] {
            let mut loads = Loads::default();
            loads.want([picture.as_str()]);
            loads.begin().expect("asked");
            assert!(loads.came(Ok(lie)).is_err());
            assert_eq!(loads.begin(), None);
        }
        let many: Vec<String> = (0..100).map(|n| mark("ssh:b", &format!("/{n}.png"))).collect();
        let mut loads = Loads::default();
        loads.want(many.iter().map(String::as_str));
        assert!(loads.wants(&many[PICTURES_MAX - 1]) && !loads.wants(&many[PICTURES_MAX]));
    }
}
