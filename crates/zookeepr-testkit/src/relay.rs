//! `Relay` (testing/E2E.md §2.15): a bad network between two programs of a test, on 127.0.0.1. It carries every
//! connection made to [`Relay::addr`] to its target, and can make the way long ([`Relay::delay`]) or narrow
//! ([`Relay::rate`]), stop carrying ([`Relay::cut`]) and close connections ([`Relay::close_all`]).
//!
//! A cut loses nothing, as TCP does not: what either side sent meanwhile arrives after [`Relay::heal`], also from a
//! side that closed its connection during the cut. That is how input typed before a cut reaches a server late.
//!
//! It does not model packets: connecting costs no round trip, and nothing arrives out of order or twice.

use std::collections::VecDeque;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::Must as _;

/// What one read takes: small, so that a narrow way delivers steadily (3 ms at 10 Mbit/s).
const PACKET: usize = 4 << 10;
/// What a narrow way holds beside the bytes under way: the buffer of a router.
const ROUTER: usize = 64 << 10;
/// What a way without a limit on its rate holds.
const WIDE: usize = 4 << 20;

pub struct Relay {
    at: SocketAddr,
    net: Arc<Net>,
}

struct Net {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    delay: Duration,
    rate: Option<u64>,
    /// Whether a new connection starts cut.
    cut: bool,
    /// Until when each direction is busy sending; one way for all connections.
    busy: [Instant; 2],
    links: Vec<Link>,
    next: u64,
    over: bool,
}

/// One connection through the relay.
struct Link {
    id: u64,
    cut: bool,
    /// The side that connected, then the target.
    ends: [TcpStream; 2],
    /// What is under way to the target, then back.
    ways: [Way; 2],
}

#[derive(Default)]
struct Way {
    packets: VecDeque<Packet>,
    bytes: usize,
    ended: bool,
}

struct Packet {
    due: Instant,
    /// Empty: the sender closed its side.
    bytes: Vec<u8>,
}

/// The two directions, as indices of [`Link::ways`]; the sender's end has the same index.
const TO_TARGET: usize = 0;
const BACK: usize = 1;

impl Relay {
    /// A relay to `target`, for now as good as no relay.
    pub fn to(target: SocketAddr) -> Relay {
        let listener = TcpListener::bind("127.0.0.1:0").must("bind the relay");
        let at = listener.local_addr().must("the relay's address");
        let now = Instant::now();
        let net = Arc::new(Net {
            state: Mutex::new(State {
                delay: Duration::ZERO,
                rate: None,
                cut: false,
                busy: [now; 2],
                links: Vec::new(),
                next: 0,
                over: false,
            }),
            changed: Condvar::new(),
        });
        let carrier = net.clone();
        std::thread::spawn(move || {
            for near in listener.incoming().flatten() {
                // Held while connecting: a connection the target has seen is one `close_all` and the cuts reach.
                let mut state = carrier.lock();
                if state.over {
                    break;
                }
                // Nobody listens there: `near` is dropped, and its program sees the connection end.
                if let Ok(far) = TcpStream::connect(target) {
                    let _ = carrier.carry(&mut state, near, far);
                }
            }
        });
        Relay { at, net }
    }

    /// Where to connect instead of the target.
    pub fn addr(&self) -> SocketAddr {
        self.at
    }

    /// How long a byte takes, each way.
    pub fn delay(&self, one_way: Duration) {
        self.set(|s| s.delay = one_way);
    }

    /// How many bytes per second pass, each way, over all connections together; `None` is no limit.
    pub fn rate(&self, bytes_per_second: Option<u64>) {
        assert_ne!(bytes_per_second, Some(0), "a way that carries nothing is `cut`");
        self.set(|s| s.rate = bytes_per_second);
    }

    /// Nothing passes any more, also over new connections, and nobody is told.
    pub fn cut(&self) {
        self.set(|s| s.cut = true);
        self.cut_open();
    }

    /// [`Relay::cut`] of the connections open now; new ones pass.
    pub fn cut_open(&self) {
        self.set(|s| s.links.iter_mut().for_each(|l| l.cut = true));
    }

    /// Ends every cut. What was sent meanwhile arrives.
    pub fn heal(&self) {
        self.set(|s| {
            s.cut = false;
            s.links.iter_mut().for_each(|l| l.cut = false);
        });
    }

    /// Closes every open connection at both ends; what is under way is lost.
    pub fn close_all(&self) {
        self.set(|s| s.links.drain(..).for_each(|l| l.close()));
    }

    /// The connections open now.
    pub fn open(&self) -> usize {
        self.net.lock().links.len()
    }

    fn set(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.net.lock());
        self.net.changed.notify_all();
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.set(|s| s.over = true);
        self.close_all();
        // Ends the accept loop.
        let _ = TcpStream::connect(self.at);
    }
}

impl Net {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn carry(self: &Arc<Net>, s: &mut State, near: TcpStream, far: TcpStream) -> std::io::Result<()> {
        for end in [&near, &far] {
            end.set_nodelay(true)?;
            little_buffer(end)?;
        }
        let (readers, writers) = (
            [near.try_clone()?, far.try_clone()?],
            [far.try_clone()?, near.try_clone()?],
        );
        s.next += 1;
        let (id, cut) = (s.next, s.cut);
        s.links.push(Link {
            id,
            cut,
            ends: [near, far],
            ways: Default::default(),
        });
        for (way, (from, to)) in [TO_TARGET, BACK].into_iter().zip(readers.into_iter().zip(writers)) {
            let net = self.clone();
            std::thread::spawn(move || net.take(id, way, from));
            let net = self.clone();
            std::thread::spawn(move || net.deliver(id, way, to));
        }
        Ok(())
    }

    /// Takes what `from` sends, until it closes or the way is full.
    fn take(&self, id: u64, way: usize, mut from: TcpStream) {
        let mut buf = [0; PACKET];
        loop {
            let read = from.read(&mut buf).unwrap_or(0);
            let mut s = self.lock();
            let (delay, rate) = (s.delay, s.rate);
            let sent = sent_at(Instant::now(), s.busy[way], read, rate);
            s.busy[way] = sent;
            let Some(link) = s.link(id) else { return };
            link.ways[way].bytes += read;
            link.ways[way].packets.push_back(Packet {
                due: sent + delay,
                bytes: buf[..read].to_vec(),
            });
            self.changed.notify_all();
            if read == 0 {
                return;
            }
            loop {
                let room = room(s.delay, s.rate);
                if s.link(id).is_none_or(|l| l.ways[way].bytes < room) {
                    break;
                }
                s = self.changed.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    /// Hands each packet over when it is due and the link is not cut.
    fn deliver(&self, id: u64, way: usize, mut to: TcpStream) {
        loop {
            let mut s = self.lock();
            let packet = loop {
                let now = Instant::now();
                let Some(link) = s.link(id) else { return };
                let due = link.ways[way].packets.front().map(|p| p.due).filter(|_| !link.cut);
                s = match due {
                    Some(due) if due <= now => break link.ways[way].packets.pop_front(),
                    Some(due) => {
                        let waited = self.changed.wait_timeout(s, due - now);
                        waited.unwrap_or_else(PoisonError::into_inner).0
                    }
                    None => self.changed.wait(s).unwrap_or_else(PoisonError::into_inner),
                };
            };
            drop(s);
            let bytes = packet.map(|p| p.bytes).unwrap_or_default();
            let open = if bytes.is_empty() {
                let _ = to.shutdown(Shutdown::Write);
                false
            } else {
                to.write_all(&bytes).is_ok()
            };
            let mut s = self.lock();
            if let Some(at) = s.links.iter().position(|l| l.id == id) {
                let link = &mut s.links[at];
                link.ways[way].bytes -= bytes.len();
                link.ways[way].ended = !open;
                // The receiver is gone (the write failed), or both sides have closed.
                if !open && (!bytes.is_empty() || link.ways.iter().all(|w| w.ended)) {
                    s.links.swap_remove(at).close();
                }
            }
            self.changed.notify_all();
            if !open {
                return;
            }
        }
    }
}

impl State {
    fn link(&mut self, id: u64) -> Option<&mut Link> {
        self.links.iter_mut().find(|l| l.id == id)
    }
}

impl Link {
    fn close(self) {
        for end in self.ends {
            let _ = end.shutdown(Shutdown::Both);
        }
    }
}

/// When the last of `bytes` has left, on a way that is busy until `busy`.
fn sent_at(now: Instant, busy: Instant, bytes: usize, rate: Option<u64>) -> Instant {
    let takes = rate.map_or(Duration::ZERO, |rate| {
        Duration::from_nanos((bytes as u64).saturating_mul(1_000_000_000) / rate)
    });
    now.max(busy) + takes
}

/// How many bytes a way holds before its sender must wait.
fn room(delay: Duration, rate: Option<u64>) -> usize {
    rate.map_or(WIDE, |rate| {
        let under_way = u128::from(rate) * delay.as_micros() / 1_000_000;
        ROUTER + usize::try_from(under_way).unwrap_or(WIDE)
    })
}

/// The kernel's own buffer would hide a narrow way: up to 6 MB leave the sender at once.
#[cfg(unix)]
fn little_buffer(end: &TcpStream) -> std::io::Result<()> {
    Ok(rustix::net::sockopt::set_socket_recv_buffer_size(end, ROUTER)?)
}

#[cfg(not(unix))]
fn little_buffer(_end: &TcpStream) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PATIENCE, eventually};

    /// A client and the server's side of one connection through `relay`.
    fn pair(relay: &Relay, target: &TcpListener) -> (TcpStream, TcpStream) {
        let client = TcpStream::connect(relay.addr()).must("connect");
        client.set_read_timeout(Some(PATIENCE)).must("a deadline");
        let server = target.accept().must("accept").0;
        server.set_read_timeout(Some(PATIENCE)).must("a deadline");
        (client, server)
    }

    /// Whether the connection has ended; Windows reports a reset.
    fn ended(end: &mut TcpStream) -> bool {
        match end.read(&mut [0]) {
            Ok(read) => read == 0,
            Err(e) => {
                e.kind() == std::io::ErrorKind::ConnectionReset || e.kind() == std::io::ErrorKind::ConnectionAborted
            }
        }
    }

    #[test]
    fn delay_and_rate_hold_each_way() {
        let target = TcpListener::bind("127.0.0.1:0").must("bind");
        let relay = Relay::to(target.local_addr().must("addr"));
        let (mut client, mut server) = pair(&relay, &target);
        let mut byte = [0];

        relay.delay(Duration::from_millis(40));
        let sent = Instant::now();
        client.write_all(b"?").must("send");
        server.read_exact(&mut byte).must("receive");
        let there = sent.elapsed();
        server.write_all(b"!").must("answer");
        client.read_exact(&mut byte).must("receive");
        assert!(there >= Duration::from_millis(40), "{there:?}");
        assert!(sent.elapsed() >= Duration::from_millis(80), "{:?}", sent.elapsed());

        // 100 kB at 500 kB/s take 200 ms, and the other way stays free.
        relay.delay(Duration::ZERO);
        relay.rate(Some(500_000));
        let sent = Instant::now();
        let flood = std::thread::spawn({
            let mut server = server.try_clone().must("clone");
            move || server.write_all(&[b'x'; 100_000]).must("flood")
        });
        client.write_all(b"?").must("send");
        server.read_exact(&mut byte).must("receive");
        let mut back = vec![0; 100_000];
        client.read_exact(&mut back).must("receive");
        assert!(sent.elapsed() >= Duration::from_millis(200), "{:?}", sent.elapsed());
        flood.join().must("the flood");

        // One side's end reaches the other after the bytes before it; the other way stays open.
        relay.rate(None);
        client.write_all(b"last").must("send");
        client.shutdown(Shutdown::Write).must("end");
        let mut rest = String::new();
        server.read_to_string(&mut rest).must("receive");
        assert_eq!(rest, "last");
        server.write_all(b"!").must("answer");
        client.read_exact(&mut byte).must("receive");
        drop(server);
        assert!(ended(&mut client));
        eventually("the connection to be forgotten", PATIENCE, || relay.open() == 0);

        let (mut client, mut server) = pair(&relay, &target);
        relay.close_all();
        assert!(ended(&mut client));
        assert!(ended(&mut server));
    }
}
