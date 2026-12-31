//! Input gating during a paint (M1.U12; D46, PLAN §Attach "Input gating", AC-PROTO-23) and while disconnected
//! (AC-STATE-08): what the terminal view holds while its mirror is being built.

/// Most inputs held while a paint is in progress; later ones are dropped, so a stuck paint cannot grow the queue
/// without bound.
pub const MAX_HELD_INPUTS: usize = 1024;
/// Most text and paste bytes held at once: the daemon's PTY input queue (8 MiB, PLAN §Attach "Logical input is
/// all-or-nothing"), so a flush never sends more than the terminal could admit.
pub const MAX_HELD_BYTES: usize = 8 << 20;

/// One logical input typed while held. Keys and pastes are encoded only on release, against the mirror the paint
/// built, because the encoder modes (DECCKM, bracketed paste, kitty keys) come from that mirror. `K` is the
/// host's keystroke type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeldInput<K> {
    Key(K),
    /// A paste of `kind`; `confirmed` when the user already accepted an unsafe one.
    Paste {
        text: String,
        kind: crate::vm::paste::PasteKind,
        confirmed: bool,
    },
    /// An IME commit: plain text, encoded the same in every mode.
    Text(String),
}

impl<K> HeldInput<K> {
    /// The text bytes this input holds (a key counts none).
    fn text_len(&self) -> usize {
        match self {
            HeldInput::Key(_) => 0,
            HeldInput::Paste { text, .. } | HeldInput::Text(text) => text.len(),
        }
    }
}

/// Where a terminal's typed input goes. Held from the moment its attach is requested (a new tab takes keys at
/// once) and from `PAINT_BEGIN`, until `PAINT_END`: the paint builds the mirror whose modes encode the keys. Gated
/// while the environment is disconnected (AC-STATE-08): nothing typed then is sent, now or later. Mouse and focus
/// reports are not held: they describe a pointer and a window state that are stale by the time the paint ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputHold<K> {
    held: bool,
    gated: bool,
    queue: Vec<HeldInput<K>>,
    /// Text bytes in `queue`.
    bytes: usize,
}

impl<K> Default for InputHold<K> {
    fn default() -> Self {
        Self {
            held: false,
            gated: false,
            queue: Vec::new(),
            bytes: 0,
        }
    }
}

impl<K> InputHold<K> {
    /// An attach was requested or a paint began: input is queued from now on.
    pub fn hold(&mut self) {
        self.held = true;
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Whether something typed waits here; `types` says it of a key, for the release of one types nothing.
    pub fn waits(&self, types: impl Fn(&K) -> bool) -> bool {
        self.queue.iter().any(|input| match input {
            HeldInput::Key(key) => types(key),
            HeldInput::Paste { .. } | HeldInput::Text(_) => true,
        })
    }

    /// The environment disconnected (`gated`) or connected again. Gating drops what is queued: input typed
    /// before a disconnect is never sent after the reconnect.
    pub fn set_gated(&mut self, gated: bool) {
        self.gated = gated;
        if gated {
            self.queue.clear();
            self.bytes = 0;
        }
    }

    /// Drops `input` while gated; queues it while held (dropping it once [`MAX_HELD_INPUTS`] inputs or
    /// [`MAX_HELD_BYTES`] text bytes are waiting); gives it back to be sent now otherwise.
    pub fn admit(&mut self, input: HeldInput<K>) -> Option<HeldInput<K>> {
        if self.gated {
            return None;
        }
        if !self.held {
            return Some(input);
        }
        let bytes = self.bytes + input.text_len();
        if self.queue.len() < MAX_HELD_INPUTS && bytes <= MAX_HELD_BYTES {
            self.bytes = bytes;
            self.queue.push(input);
        }
        None
    }

    /// The paint ended: input flows again; returns what was typed meanwhile, oldest first.
    pub fn release(&mut self) -> Vec<HeldInput<K>> {
        self.held = false;
        self.bytes = 0;
        std::mem::take(&mut self.queue)
    }
}

#[cfg(test)]
mod hold_tests {
    use super::*;

    #[test]
    fn input_flows_until_held_and_is_replayed_in_order() {
        let mut hold = InputHold::<u8>::default();
        assert!(!hold.is_held());
        assert_eq!(hold.admit(HeldInput::Key(1)), Some(HeldInput::Key(1)));
        hold.hold();
        assert!(hold.is_held());
        assert!(!hold.waits(|_| true));
        assert_eq!(hold.admit(HeldInput::Key(2)), None);
        assert!(hold.waits(|key| *key == 2) && !hold.waits(|key| *key != 2));
        assert_eq!(hold.admit(HeldInput::Text("é".into())), None);
        let paste = HeldInput::Paste {
            text: "a\nb".into(),
            kind: crate::vm::paste::PasteKind::Text,
            confirmed: true,
        };
        assert!(hold.waits(|_| false), "text");
        assert_eq!(hold.admit(paste.clone()), None);
        assert_eq!(
            hold.release(),
            vec![HeldInput::Key(2), HeldInput::Text("é".into()), paste]
        );
        assert!(!hold.is_held() && !hold.waits(|_| true));
        assert!(hold.release().is_empty());
        assert_eq!(hold.admit(HeldInput::Key(3)), Some(HeldInput::Key(3)));
    }

    #[test]
    fn a_stuck_paint_holds_at_most_the_cap() {
        let mut hold = InputHold::<usize>::default();
        hold.hold();
        for i in 0..MAX_HELD_INPUTS + 5 {
            assert_eq!(hold.admit(HeldInput::Key(i)), None);
        }
        let held = hold.release();
        assert_eq!(held.len(), MAX_HELD_INPUTS);
        assert_eq!(held.last(), Some(&HeldInput::Key(MAX_HELD_INPUTS - 1)));
    }

    #[test]
    fn held_text_is_capped_at_the_pty_queue_size() {
        let mut hold = InputHold::<u8>::default();
        hold.hold();
        let half = "x".repeat(MAX_HELD_BYTES / 2);
        assert_eq!(hold.admit(HeldInput::Text(half.clone())), None);
        assert_eq!(hold.admit(HeldInput::Text(half.clone())), None);
        assert_eq!(hold.admit(HeldInput::Text("y".into())), None, "over the cap: dropped");
        assert_eq!(hold.admit(HeldInput::Key(1)), None, "a key holds no text bytes");
        let held = hold.release();
        assert_eq!(held.len(), 3);
        assert_eq!(held.last(), Some(&HeldInput::Key(1)));
        // The count restarts with the next hold.
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Text(half.clone() + &half)), None);
        assert_eq!(hold.release().len(), 1);
    }

    /// AC-STATE-08: nothing typed while disconnected is sent, now or after the reconnect; a queue from before the
    /// disconnect is dropped with it.
    #[test]
    fn gated_input_is_dropped_and_clears_the_queue() {
        let mut hold = InputHold::<u8>::default();
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Key(1)), None);
        hold.set_gated(true);
        assert_eq!(hold.admit(HeldInput::Key(2)), None);
        hold.set_gated(false);
        assert!(hold.is_held(), "the attach is still pending");
        assert_eq!(hold.admit(HeldInput::Key(3)), None);
        assert_eq!(hold.release(), vec![HeldInput::Key(3)]);
        hold.set_gated(true);
        assert_eq!(hold.admit(HeldInput::Key(4)), None, "gated without a hold: dropped too");
        assert!(hold.release().is_empty());
        hold.set_gated(false);
        assert_eq!(hold.admit(HeldInput::Key(5)), Some(HeldInput::Key(5)));
        // Gating clears the byte count with the queue.
        hold.hold();
        assert_eq!(hold.admit(HeldInput::Text("x".repeat(MAX_HELD_BYTES))), None);
        hold.set_gated(true);
        hold.set_gated(false);
        assert_eq!(hold.admit(HeldInput::Text("y".into())), None);
        assert_eq!(hold.release(), vec![HeldInput::Text("y".into())]);
    }
}
