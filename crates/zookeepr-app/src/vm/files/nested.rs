//! The changed files under their folders, made once for each answer of the core: their order, which folder holds which, and as
//! much of a file's folder as tells it from others of its name. Pure.

use std::cmp::Ordering;

use super::tree::parent;

/// So many folders stand behind a file's name even where fewer would tell it from others.
const TAIL: usize = 2;

/// By name as the core sorts what is in a folder: in lower case, then as it is written.
fn by_name(a: &str, b: &str) -> Ordering {
    let lower = |name: &str| name.chars().flat_map(char::to_lowercase).collect::<String>();
    match (a == b, a.is_ascii() && b.is_ascii()) {
        (true, _) => Ordering::Equal,
        (_, true) => {
            let lower = |byte: u8| byte.to_ascii_lowercase();
            a.bytes().map(lower).cmp(b.bytes().map(lower)).then_with(|| a.cmp(b))
        }
        _ => lower(a).cmp(&lower(b)).then_with(|| a.cmp(b)),
    }
}

/// The order of the files `a` and `b` in the tree: in each folder first the folders, then the files, both by name.
pub fn order(mut a: &str, mut b: &str) -> Ordering {
    loop {
        match (a.split_once('/'), b.split_once('/')) {
            (Some((dir, inside)), Some((other, beside))) => match by_name(dir, other) {
                Ordering::Equal => (a, b) = (inside, beside),
                order => return order,
            },
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => return by_name(a, b),
        }
    }
}

/// A row of the tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub level: usize,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Folder {
        /// The folder from the root, with those that hold nothing but it.
        dir: String,
        /// The outermost of them is the first so many bytes of `dir`.
        outer: usize,
        /// What is in it ends before this node.
        end: usize,
    },
    /// The index of the file.
    File(usize),
}

/// The tree of the files `paths`, which stand in their [`order`].
pub fn nest(paths: &[&str]) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::with_capacity(paths.len());
    // The folders around the current file, by their nodes, and where their files end.
    let mut around: Vec<(usize, usize)> = Vec::new();
    for (at, path) in paths.iter().enumerate() {
        while let Some((node, _)) = around.pop_if(|(_, last)| *last <= at) {
            let here = nodes.len();
            if let What::Folder { end, .. } = &mut nodes[node].what {
                *end = here;
            }
        }
        // How much of the path the folders around it are, with the `/` behind them.
        let mut known = around.last().map_or(0, |(node, _)| match &nodes[*node].what {
            What::Folder { dir, .. } => dir.len() + 1,
            What::File(_) => 0,
        });
        while let Some(next) = path[known..].find('/') {
            let outer = known + next;
            let inside = |to: usize| {
                let dir = &path.as_bytes()[..=to];
                at + paths[at..].partition_point(|other| other.as_bytes().starts_with(dir))
            };
            let last = inside(outer);
            // One that holds nothing but one folder stands in one row with it: they are sorted, so the last file tells.
            let mut whole = outer;
            while let Some(deeper) = path[whole + 1..].find('/').map(|next| whole + 1 + next)
                && paths[last - 1].as_bytes().starts_with(&path.as_bytes()[..=deeper])
            {
                whole = deeper;
            }
            around.push((nodes.len(), last));
            nodes.push(Node {
                level: around.len() - 1,
                what: What::Folder {
                    dir: path[..whole].to_owned(),
                    outer,
                    end: 0,
                },
            });
            known = whole + 1;
        }
        nodes.push(Node {
            level: around.len(),
            what: What::File(at),
        });
    }
    let here = nodes.len();
    for (node, _) in around {
        if let What::Folder { end, .. } = &mut nodes[node].what {
            *end = here;
        }
    }
    nodes
}

/// `dir` and those of the folders around it that begin with its first `outer` bytes, the outermost first.
pub fn chain(dir: &str, outer: usize) -> impl Iterator<Item = &str> {
    let ends = dir.match_indices('/').map(|(at, _)| at).filter(move |at| *at >= outer);
    ends.chain([dir.len()]).map(|end| &dir[..end])
}

/// What the row of `dir` says: its path from the folder it is in, the outermost in the row being its first `outer` bytes.
pub fn own(dir: &str, outer: usize) -> &str {
    dir[parent(&dir[..outer]).len()..].trim_start_matches('/')
}

/// How many folders are to stand behind each of the files `paths`: as many as tell it from the others of its name.
pub fn tails(paths: &[&str]) -> Vec<usize> {
    // From the end: beside each other are those with the most in common there.
    let mut sorted: Vec<usize> = (0..paths.len()).collect();
    sorted.sort_by(|a, b| paths[*a].rsplit('/').cmp(paths[*b].rsplit('/')));
    // One that is in two groups is one file.
    let files: Vec<&[usize]> = sorted.chunk_by(|a, b| paths[*a] == paths[*b]).collect();
    let common = |a: &[usize], b: &[usize]| {
        let both = paths[a[0]].rsplit('/').zip(paths[b[0]].rsplit('/'));
        both.take_while(|(a, b)| a == b).count()
    };
    let mut tails = vec![0; paths.len()];
    let mut before = 0;
    for (at, file) in files.iter().enumerate() {
        let next = files.get(at + 1).map_or(0, |next| common(file, next));
        let all = paths[file[0]].matches('/').count();
        for of in *file {
            tails[*of] = before.max(next).max(TAIL).min(all);
        }
        before = next;
    }
    tails
}

/// The folder of the file `path` as it stands behind its name: the last `count` folders, `…/` in front where that is not all.
pub fn tail(path: &str, count: usize) -> String {
    let dir = parent(path);
    match dir.rmatch_indices('/').nth(count.saturating_sub(1)) {
        Some((at, _)) => format!("…{}", &dir[at..]),
        None => dir.to_owned(),
    }
}

#[cfg(test)]
#[path = "nested_tests.rs"]
mod tests;
