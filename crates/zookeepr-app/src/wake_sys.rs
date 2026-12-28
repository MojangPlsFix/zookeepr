//! Tells on Linux when the computer woke up or got a network address, so that a server that waits for its next attempt
//! is tried at once. Two threads sleep in the kernel until then; an idle app is never woken (D15). Windows says both to
//! the tray's hidden window (`tray_sys/windows.rs`).
//!
//! - **Wake-up:** a timer on the wall clock that the kernel cancels when that clock jumps, as it does after a suspend
//!   (`TFD_TIMER_CANCEL_ON_SET`). A clock set by hand or by NTP ends it too, which costs one attempt.
//! - **Network:** a netlink socket for address changes; only an address that was not there counts, since a kernel tells
//!   of the same one again each time its lifetime is renewed.

use std::collections::HashSet;
use std::io;

use rustix::net::netlink::SocketAddrNetlink;
use rustix::net::{AddressFamily, RecvFlags, SocketFlags, SocketType};
use rustix::time::{Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec};

use crate::tray_sys::{Sink, TrayEvent};

/// `RTMGRP_IPV4_IFADDR | RTMGRP_IPV6_IFADDR`.
const ADDRESS_GROUPS: u32 = 0x10 | 0x100;
const RTM_NEWADDR: u16 = 20;
const RTM_DELADDR: u16 = 21;
/// `IFA_ADDRESS` and `IFA_LOCAL`.
const ADDRESS_ATTRIBUTES: [u16; 2] = [1, 2];
/// The bytes of a `nlmsghdr` and of the `ifaddrmsg` behind it.
const HEADER: usize = 16;
const IFADDR: usize = 8;

/// Starts both watches; each that cannot start is left out, with a line in the log.
pub fn watch(sink: Sink) {
    for (name, run) in [
        ("wake-watch", sys_clock_jumps as fn(&Sink) -> io::Result<()>),
        ("network-watch", sys_new_addresses),
    ] {
        let sink = sink.clone();
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            if let Err(err) = run(&sink) {
                tracing::warn!(name, %err, "a watch ended");
            }
        });
        if let Err(err) = spawned {
            tracing::warn!(name, %err, "a watch did not start");
        }
    }
}

/// Reports every jump of the wall clock.
fn sys_clock_jumps(sink: &Sink) -> io::Result<()> {
    let timer = rustix::time::timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC)?;
    // A century away: the read below ends only when the clock jumps.
    let far = Itimerspec {
        it_interval: Timespec { tv_sec: 0, tv_nsec: 0 },
        it_value: Timespec {
            tv_sec: 1 << 32,
            tv_nsec: 0,
        },
    };
    loop {
        rustix::time::timerfd_settime(
            &timer,
            TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
            &far,
        )?;
        let mut expirations = [0u8; 8];
        match rustix::io::read(&timer, &mut expirations) {
            Err(rustix::io::Errno::CANCELED) => sink(TrayEvent::SystemBack),
            Err(rustix::io::Errno::INTR) => {}
            Err(err) => return Err(err.into()),
            Ok(_) => return Ok(()),
        }
    }
}

/// Reports every address this computer did not have.
fn sys_new_addresses(sink: &Sink) -> io::Result<()> {
    let socket = rustix::net::socket_with(AddressFamily::NETLINK, SocketType::RAW, SocketFlags::CLOEXEC, None)?;
    rustix::net::bind(&socket, &SocketAddrNetlink::new(0, ADDRESS_GROUPS))?;
    let mut known = HashSet::new();
    let mut datagram = vec![0u8; 8 * 1024];
    loop {
        match rustix::net::recv(&socket, &mut datagram[..], RecvFlags::empty()) {
            Ok((read, _)) => {
                if new_address(&datagram[..read], &mut known) {
                    sink(TrayEvent::SystemBack);
                }
            }
            // Too many at once for the socket: something changed, which is all that is asked.
            Err(rustix::io::Errno::NOBUFS) => sink(TrayEvent::SystemBack),
            Err(rustix::io::Errno::INTR) => {}
            Err(err) => return Err(err.into()),
        }
    }
}

/// The `N` bytes at `at`.
fn bytes<const N: usize>(from: &[u8], at: usize) -> Option<[u8; N]> {
    from.get(at..at + N)?.try_into().ok()
}

/// Whether the netlink messages in `datagram` tell of an address that `known` (interface and address) does not hold;
/// keeps `known` up to date.
fn new_address(datagram: &[u8], known: &mut HashSet<Vec<u8>>) -> bool {
    let mut new = false;
    let mut at = 0;
    while let (Some(length), Some(kind)) = (bytes(datagram, at), bytes(datagram, at + 4)) {
        let length = u32::from_ne_bytes(length) as usize;
        let Some(message) = datagram.get(at..at + length).filter(|_| length >= HEADER) else {
            break;
        };
        let kind = u16::from_ne_bytes(kind);
        if (kind == RTM_NEWADDR || kind == RTM_DELADDR)
            && let Some(address) = address(message)
        {
            if kind == RTM_NEWADDR {
                new |= known.insert(address);
            } else {
                known.remove(&address);
            }
        }
        at += length.next_multiple_of(4);
    }
    new
}

/// The interface and address of an address message.
fn address(message: &[u8]) -> Option<Vec<u8>> {
    // `ifaddrmsg`: family, prefix length, flags, scope, then the interface's index.
    let index: [u8; 4] = bytes(message, HEADER + 4)?;
    let mut at = HEADER + IFADDR;
    while let (Some(length), Some(kind)) = (bytes(message, at), bytes(message, at + 2)) {
        let length = usize::from(u16::from_ne_bytes(length));
        let value = message.get(at + 4..at + length)?;
        if ADDRESS_ATTRIBUTES.contains(&u16::from_ne_bytes(kind)) {
            return Some([&index[..], value].concat());
        }
        at += length.next_multiple_of(4);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One netlink address message of `kind` for `address` on interface `index`, with a flags attribute before it.
    fn message(kind: u16, index: u32, address: &[u8]) -> Vec<u8> {
        let attribute = |kind: u16, value: &[u8]| {
            let mut out = (4 + value.len() as u16).to_ne_bytes().to_vec();
            out.extend(kind.to_ne_bytes());
            out.extend(value);
            out.resize(out.len().next_multiple_of(4), 0);
            out
        };
        let mut body = vec![2, 24, 0, 0];
        body.extend(index.to_ne_bytes());
        body.extend(attribute(8, &[0, 0, 0, 0]));
        body.extend(attribute(1, address));
        let mut out = ((HEADER + body.len()) as u32).to_ne_bytes().to_vec();
        out.extend(kind.to_ne_bytes());
        out.resize(HEADER, 0);
        out.extend(body);
        out
    }

    #[test]
    fn only_an_address_that_was_not_there_counts() {
        let mut known = HashSet::new();
        let here = message(RTM_NEWADDR, 2, &[10, 0, 0, 5]);
        assert!(new_address(&here, &mut known));
        assert!(!new_address(&here, &mut known), "its lifetime renewed");
        assert!(
            new_address(&message(RTM_NEWADDR, 3, &[10, 0, 0, 5]), &mut known),
            "on another interface"
        );
        assert!(
            !new_address(&message(RTM_DELADDR, 2, &[10, 0, 0, 5]), &mut known),
            "it left"
        );
        // Both messages of one datagram are read: the one that is back counts.
        let both = [message(RTM_NEWADDR, 3, &[10, 0, 0, 5]), here].concat();
        assert!(new_address(&both, &mut known));
    }

    #[test]
    fn a_cut_or_foreign_message_is_nothing() {
        let whole = message(RTM_NEWADDR, 2, &[10, 0, 0, 5]);
        for cut in [0, 3, HEADER, whole.len() - 4] {
            assert!(!new_address(&whole[..cut], &mut HashSet::new()), "{cut}");
        }
        assert!(!new_address(&message(16, 2, &[10, 0, 0, 5]), &mut HashSet::new()));
        assert!(
            !new_address(&[0; 32], &mut HashSet::new()),
            "a message without a length"
        );
    }
}
