//! The pictures the core keeps, of every terminal, within what they may take together (D23): in one terminal and in all,
//! the ones used longest ago go first. What is gone leaves an empty place of its size.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use zookeepr_proto::picture::PictureKey;

use super::command::Picture;

/// The most bytes of pictures of one terminal.
pub const TERMINAL_MAX: usize = 32 << 20;
/// The most bytes of pictures of all terminals.
pub const ALL_MAX: usize = 128 << 20;

struct Kept {
    picture: Arc<Picture>,
    /// Its place in the order.
    used: u64,
}

/// Every terminal's pictures.
#[derive(Default)]
pub struct Store {
    kept: HashMap<(u64, PictureKey), Kept>,
    /// By when they were last used.
    order: BTreeMap<u64, (u64, PictureKey)>,
    /// Bytes per terminal.
    bytes: HashMap<u64, usize>,
    clock: u64,
}

/// What a picture counts for: its bytes, and a little for each so that a great many small ones have an end.
fn cost(picture: &Picture) -> usize {
    picture.data.len() + 256
}

impl Store {
    /// Keeps `picture` for `terminal`.
    pub fn put(&mut self, terminal: u64, key: PictureKey, mut picture: Picture) {
        if self.touch(terminal, key) {
            return;
        }
        // One that came in parts has room for more, up to as much again.
        picture.data.shrink_to_fit();
        let cost = cost(&picture);
        while self
            .bytes
            .get(&terminal)
            .is_some_and(|bytes| bytes + cost > TERMINAL_MAX)
        {
            let oldest = self.order.values().find(|(of, _)| *of == terminal).copied();
            let Some((terminal, key)) = oldest else { break };
            self.remove(terminal, key);
        }
        while self.total() + cost > ALL_MAX {
            let Some((_, &(terminal, key))) = self.order.first_key_value() else {
                break;
            };
            self.remove(terminal, key);
        }
        let used = self.tick();
        self.order.insert(used, (terminal, key));
        *self.bytes.entry(terminal).or_default() += cost;
        let picture = Arc::new(picture);
        self.kept.insert((terminal, key), Kept { picture, used });
    }

    /// Marks a picture as just used; false when it is not there.
    pub fn touch(&mut self, terminal: u64, key: PictureKey) -> bool {
        let used = self.tick();
        let Some(kept) = self.kept.get_mut(&(terminal, key)) else {
            return false;
        };
        self.order.remove(&kept.used);
        self.order.insert(used, (terminal, key));
        kept.used = used;
        true
    }

    pub fn get(&self, terminal: u64, key: PictureKey) -> Option<Arc<Picture>> {
        self.kept.get(&(terminal, key)).map(|kept| Arc::clone(&kept.picture))
    }

    pub fn remove(&mut self, terminal: u64, key: PictureKey) {
        let Some(kept) = self.kept.remove(&(terminal, key)) else {
            return;
        };
        self.order.remove(&kept.used);
        if let Some(bytes) = self.bytes.get_mut(&terminal) {
            *bytes -= cost(&kept.picture);
            if *bytes == 0 {
                self.bytes.remove(&terminal);
            }
        }
    }

    /// The pictures of `terminal`, the last used first.
    pub fn of(&self, terminal: u64) -> impl Iterator<Item = (PictureKey, Arc<Picture>)> + '_ {
        let of = move |(of, key): &(u64, PictureKey)| (*of == terminal).then_some(*key);
        let keys = self.order.values().rev().filter_map(of);
        keys.filter_map(move |key| Some((key, self.get(terminal, key)?)))
    }

    /// The terminal is gone.
    pub fn forget(&mut self, terminal: u64) {
        if self.bytes.remove(&terminal).is_some() {
            self.order.retain(|_, (of, _)| *of != terminal);
            self.kept.retain(|(of, _), _| *of != terminal);
        }
    }

    /// Bytes of all terminals.
    pub fn total(&self) -> usize {
        self.bytes.values().sum()
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }
}

#[cfg(test)]
mod tests {
    use zookeepr_proto::picture::PictureFormat;

    use super::*;

    fn picture(len: usize) -> Picture {
        Picture {
            format: PictureFormat::Rgb,
            width: 1,
            height: 1,
            data: vec![0; len],
        }
    }

    fn key(n: u8) -> PictureKey {
        PictureKey([n; 16])
    }

    fn keys(store: &Store, terminal: u64) -> Vec<u8> {
        store.of(terminal).map(|(key, _)| key.0[0]).collect()
    }

    const EIGHTH: usize = TERMINAL_MAX / 8 - 256;

    #[test]
    fn a_terminals_oldest_go_when_it_has_too_many() {
        let mut store = Store::default();
        store.put(2, key(0), picture(5));
        for n in 0..8 {
            store.put(1, key(n), picture(EIGHTH));
        }
        assert_eq!(keys(&store, 1), [7, 6, 5, 4, 3, 2, 1, 0], "just full");
        assert!(store.touch(1, key(0)), "used again");
        store.put(1, key(1), picture(EIGHTH));
        store.put(1, key(8), picture(1));
        assert_eq!(keys(&store, 1), [8, 1, 0, 7, 6, 5, 4, 3], "the one used longest ago");
        assert_eq!(keys(&store, 2), [0], "another terminal's is older and stays");
        assert_eq!(store.total(), 7 * TERMINAL_MAX / 8 + 257 + 261);
    }

    #[test]
    fn the_oldest_of_all_go_when_all_have_too_many() {
        let mut store = Store::default();
        for terminal in 0..4 {
            for n in 0..8 {
                store.put(terminal, key(n), picture(EIGHTH));
            }
        }
        assert_eq!(store.total(), ALL_MAX);
        store.put(9, key(0), picture(1));
        assert_eq!(keys(&store, 0).len(), 7);
        assert_eq!((keys(&store, 1).len(), keys(&store, 9)), (8, vec![0]));
        assert!(store.get(0, key(0)).is_none() && store.get(0, key(1)).is_some());
    }

    #[test]
    fn nothing_is_left_of_what_goes() {
        let mut store = Store::default();
        store.put(1, key(1), picture(1));
        store.put(1, key(2), picture(2));
        store.put(2, key(1), picture(3));
        assert_eq!(store.get(1, key(2)).map(|p| p.data.len()), Some(2));
        store.remove(1, key(1));
        store.remove(1, key(1));
        assert_eq!((keys(&store, 1), store.total()), (vec![2], 258 + 259));
        store.forget(1);
        assert_eq!((keys(&store, 1), keys(&store, 2)), (vec![], vec![1]));
        store.remove(2, key(1));
        assert_eq!(store.total(), 0);
        assert!(store.kept.is_empty() && store.order.is_empty() && store.bytes.is_empty());
        assert!(!store.touch(2, key(1)));
    }

    /// Pictures of nothing count too, or a program could send them without end.
    #[test]
    fn small_ones_have_an_end() {
        let mut store = Store::default();
        for n in 0..TERMINAL_MAX as u32 / 256 + 10 {
            let mut key = PictureKey([0; 16]);
            key.0[..4].copy_from_slice(&n.to_le_bytes());
            store.put(1, key, picture(0));
        }
        assert_eq!(store.kept.len(), TERMINAL_MAX / 256);
    }
}
