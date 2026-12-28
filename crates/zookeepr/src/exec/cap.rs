//! Output cap and truncation marker (pure): keeps the first `cap` bytes, counts the rest.

/// A byte accumulator that stops storing at `cap` but keeps counting what it dropped.
#[derive(Debug, Clone)]
pub struct Capped {
    buf: Vec<u8>,
    cap: usize,
    dropped: u64,
}

impl Capped {
    #[must_use]
    pub fn new(cap: usize) -> Self {
        Self {
            buf: Vec::new(),
            cap,
            dropped: 0,
        }
    }

    /// Store as much of `chunk` as still fits; count the remainder as dropped.
    pub fn push(&mut self, chunk: &[u8]) {
        let room = self.cap.saturating_sub(self.buf.len());
        let take = room.min(chunk.len());
        self.buf.extend_from_slice(&chunk[..take]);
        self.dropped = self.dropped.saturating_add((chunk.len() - take) as u64);
    }

    #[must_use]
    pub fn stored(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    #[must_use]
    pub fn truncated(&self) -> bool {
        self.dropped > 0
    }

    /// The stored bytes.
    #[must_use]
    pub fn kept(&self) -> &[u8] {
        &self.buf
    }

    /// Lossy UTF-8 text of the stored bytes, followed by [`marker`] when anything was dropped.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::from_utf8_lossy(&self.buf).into_owned();
        if self.truncated() {
            out.push_str(&marker(self.dropped));
        }
        out
    }
}

/// The marker appended to truncated output.
#[must_use]
pub fn marker(dropped: u64) -> String {
    format!("\n[truncated: {dropped} bytes dropped]")
}
