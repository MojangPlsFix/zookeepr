//! The attach side of the registry (M1.T9, M1.T10): `terminal.attach` and the stream frames of every connection,
//! routed to the terminal's session.

use std::sync::Arc;

use zookeepr_proto::error::{ErrorBody, ErrorCode};
use zookeepr_proto::frame::{Frame, Kind, Payload};
use zookeepr_proto::handshake::Role;
use zookeepr_proto::model::Shown;
use zookeepr_proto::msg::{AttachResult, TerminalAttach};
use zookeepr_proto::picture::{PicturePart, TerminalPicture};

use super::super::attach::{Key, Outlet};
use super::super::owner;
use super::{Entry, Terminals, lock};
use crate::pty::Size;
use crate::status;

impl Terminals {
    /// `terminal.attach` from connection `conn`: `reply` gets the new stream id first, then the stream's frames
    /// follow it. Only an app's `owner:true` sets the size.
    pub fn attach(
        &self,
        conn: u64,
        role: Option<Role>,
        outlet: Arc<dyn Outlet>,
        params: &TerminalAttach,
        cell: (u32, u32),
        reply: impl FnOnce(AttachResult) -> bool,
    ) -> Result<(), ErrorBody> {
        let entry = self.find(&params.id)?;
        let key = {
            let mut inner = self.lock();
            let last = inner.last_stream.entry(conn).or_insert(0);
            let stream = last
                .checked_add(1)
                .ok_or_else(|| ErrorBody::new(ErrorCode::Internal, "this connection used every stream id"))?;
            *last = stream;
            let key = Key { conn, stream };
            inner.streams.insert(key, Arc::clone(&entry));
            key
        };
        if reply(AttachResult { stream: key.stream }) {
            let size = Size::new(params.cols, params.rows).with_cell(cell);
            let owner = owner::is_owner(role, params.owner);
            for conn in entry.session.attach(key, outlet, owner, size) {
                self.host.taken_from(conn, &params.id);
            }
        }
        Ok(())
    }

    /// A stream frame from connection `conn`. Frames on a stream that is not (or no longer) attached are dropped.
    pub fn frame(&self, conn: u64, frame: Frame, cell: (u32, u32)) {
        let key = Key {
            conn,
            stream: frame.stream(),
        };
        let Some(entry) = self.lock().streams.get(&key).cloned() else {
            return;
        };
        let session = &entry.session;
        if matches!(frame.kind(), Kind::Data | Kind::Wheel) {
            if session.attached(key).is_some() {
                // A refusal is reported by the session as `input_rejected`.
                let _ = if frame.kind() == Kind::Wheel {
                    session.wheel(key.stream, frame.into_payload())
                } else {
                    let (reads, blocked) = {
                        let info = lock(&entry.info);
                        (
                            super::send::reads(&info),
                            status::shown(&info.status) == Some(Shown::Blocked),
                        )
                    };
                    let admitted = session.input(key.stream, frame.into_payload(), reads, blocked);
                    self.follow_early(&entry);
                    admitted
                };
            }
            return;
        }
        match frame.parse_payload() {
            Ok(Payload::Credit(n)) => session.credit(key, n),
            Ok(Payload::Resize(size)) => {
                session.resize(key, size, cell);
            }
            Ok(Payload::Focus(focused)) if session.attached(key).is_some() => session.focus(focused),
            Ok(Payload::Close(_)) => {
                session.detach(key);
                self.lock().streams.remove(&key);
            }
            _ => {}
        }
    }

    /// The cells of connection `conn`'s app are `cell` pixels now: programs in the terminals it owns the size of hear of it.
    /// Not in one of another size than `grid`, the app's: its new size is on the way, and one change is told once.
    pub fn recell(&self, conn: u64, cell: (u32, u32), grid: (u16, u16)) {
        let of = |(key, entry): (&Key, &Arc<Entry>)| (key.conn == conn).then(|| (*key, Arc::clone(entry)));
        let shown: Vec<(Key, Arc<Entry>)> = self.lock().streams.iter().filter_map(of).collect();
        for (key, entry) in shown {
            entry.session.recell(key, cell, grid);
        }
    }

    /// `terminal.picture`: the next bytes of a picture terminal `id` shows.
    pub fn picture(&self, params: &TerminalPicture) -> Result<PicturePart, ErrorBody> {
        self.find(&params.id)?.session.picture(params.key, params.from)
    }

    /// Connection `conn` is gone: its streams end, and the files it did not finish sending go.
    pub fn disconnect(&self, conn: u64) {
        self.drop_uploads(|of, _| of == conn);
        let mut ended: Vec<Arc<Entry>> = Vec::new();
        {
            let mut inner = self.lock();
            inner.last_stream.remove(&conn);
            inner.streams.retain(|key, entry| {
                if key.conn == conn && !ended.iter().any(|seen| Arc::ptr_eq(seen, entry)) {
                    ended.push(Arc::clone(entry));
                }
                key.conn != conn
            });
        }
        for entry in ended {
            entry.session.detach_conn(conn);
        }
    }
}
