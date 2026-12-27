//! TCP connections, their byte counts and owning programs.
//!
//! The kernel lists the connections over a local socket (`NETLINK_SOCK_DIAG`).
//! Addresses may not appear in an error or a log line.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::iter;
use std::mem::{self, MaybeUninit};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::fs::{CWD, Mode, OFlags, RawDir, readlinkat_raw};
use rustix::io::retry_on_intr;
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, netlink, recv, send, socket_with,
};
use rustix::path::Arg;

use crate::host::connections::{End, Listeners, Owner};
use crate::host::{Conn, ProcId, ProcStat, ProcTable, SocketReading};

/// Shown when the kernel gives no usable list.
const PROBLEM: &str = "The kernel does not list this PC's connections, \
                       so network use per program is missing.";

/// The shortest time between two searches for the owners of sockets. A little
/// under 2 s: readings come about 2 s apart, and one that is slightly early
/// should not put the search off until the next.
const SCAN_PAUSE: Duration = Duration::from_millis(1900);
/// A socket that this many searches did not find has a hidden owner.
const SCANS: u8 = 2;

/// How many programs above the holder of a socket are searched as well.
const MAX_LEVELS: usize = 40;

/// The kernel sends at most this much at once.
const BUFFER: usize = 32 * 1024;
/// The kernel answers at once. This only keeps a fault from blocking for ever.
const PATIENCE: Duration = Duration::from_secs(1);
/// How often to ask for a list, if it keeps changing while it is made.
const TRIES: usize = 3;

/// Sizes of a message header, of the fixed part of a connection, and of an
/// attribute header.
const HEADER: usize = 16;
const DIAG_MSG: usize = 72;
const ATTRIBUTE: usize = 4;

/// Message types.
const ERROR: u16 = 2;
const DONE: u16 = 3;
const OVERRUN: u16 = 4;
/// `TCPDIAG_GETSOCK`: TCP connections of both address families. The newer
/// request takes one family at a time, and the kernel walks its whole table for
/// each, which doubles the time.
const DIAG: u16 = 18;

/// Message flags: a request for a whole list, and a list that changed while it
/// was made.
const REQUEST_LIST: u16 = 0x301;
const INTERRUPTED: u16 = 0x10;

/// The attribute with the TCP details, and where its byte counts stand.
const TCP_INFO: u16 = 2;
const BYTES_ACKED: usize = 120;
const BYTES_RECEIVED: usize = 128;

/// States of a socket.
const ESTABLISHED: u8 = 1;
const LISTENING: u8 = 10;
const INET: u8 = AddressFamily::INET.as_raw() as u8;
const INET6: u8 = AddressFamily::INET6.as_raw() as u8;

/// Connections by the kernel's cookie, which it never gives to two sockets.
type Conns = HashMap<u64, Conn>;

/// What the kernel lists.
#[derive(Default)]
struct Found {
    conns: Conns,
    listeners: Listeners,
}

/// The kernel's list could not be read. It carries no reason, so that nothing
/// from a reply can leak into a message.
struct Failed;

/// Reads the established TCP connections. It keeps the last counters, to tell
/// what happened since, and the owners it found.
///
/// Known limits:
/// - UDP, and so HTTP/3, is not counted per program.
/// - A connection that opens and closes between two readings is missed.
/// - A half-closed connection is not counted, even if one side still sends.
/// - A server that has stopped listening loses its links, even if connections
///   to it are still open.
/// - The sockets of other users' programs have a hidden owner.
/// - Programs with a network of their own, such as those in containers, are
///   not seen.
/// - A device on the home network that uses a public IPv6 address counts as
///   internet.
pub struct SocketReader {
    /// Where the programs are listed.
    proc: PathBuf,
    buffer: Vec<u8>,
    /// Bytes sent and received, by cookie.
    bytes: HashMap<u64, (u64, u64)>,
    /// What is known about the owner of every socket, by cookie.
    seen: HashMap<u64, Seen>,
    /// Time since the last search for owners, if there was one.
    since_scan: Option<Duration>,
    /// When the newest program of the last search started, in ticks since boot.
    newest: u64,
    failed: bool,
}

/// What is known about the owner of one socket.
struct Seen {
    inode: u64,
    holder: Option<Holder>,
    /// Searches in a row that did not find it.
    misses: u8,
}

/// A program, and the descriptor it was seen to hold a socket by.
#[derive(Clone, Copy)]
struct Holder {
    program: ProcId,
    fd: u32,
}

impl Holder {
    /// Whether it still holds this socket by that descriptor.
    fn holds(self, proc: &Path, inode: u64) -> bool {
        let path = proc.join(format!("{}/fd/{}", self.program.pid, self.fd));
        socket_at(CWD, path) == Some(inode)
    }
}

impl Seen {
    fn new(inode: u64) -> Self {
        Self {
            inode,
            holder: None,
            misses: 0,
        }
    }

    fn owner(&self) -> Owner {
        match self.holder {
            Some(holder) => Owner::Program(holder.program),
            None if self.misses >= SCANS => Owner::Hidden,
            None => Owner::Unknown,
        }
    }

    /// Whether to search for it. No program holds a socket without an inode.
    fn wanted(&self) -> bool {
        self.inode != 0 && self.owner() == Owner::Unknown
    }
}

impl Default for SocketReader {
    fn default() -> Self {
        Self::new()
    }
}

impl SocketReader {
    pub fn new() -> Self {
        Self::at(Path::new("/proc"))
    }

    fn at(proc: &Path) -> Self {
        Self {
            proc: proc.to_path_buf(),
            buffer: vec![0; BUFFER],
            bytes: HashMap::new(),
            seen: HashMap::new(),
            since_scan: None,
            newest: 0,
            failed: false,
        }
    }

    /// The connections now, with rates since the last call, `elapsed` ago. A
    /// connection that was not there in the last call has no rate yet. The
    /// owners are programs in `table`.
    pub fn read(&mut self, table: &ProcTable, elapsed: Duration) -> SocketReading {
        let found = sockets(&mut self.buffer);
        self.take(found, table, elapsed)
    }

    /// Why the last reading was empty, in one sentence. `None` if it worked.
    pub fn problem(&self) -> Option<&'static str> {
        self.failed.then_some(PROBLEM)
    }

    fn take(
        &mut self,
        found: Result<Found, Failed>,
        table: &ProcTable,
        elapsed: Duration,
    ) -> SocketReading {
        self.failed = found.is_err();
        let Ok(Found { conns, listeners }) = found else {
            // The next bytes would cover more time than the next `elapsed`.
            self.bytes.clear();
            return SocketReading::default();
        };
        self.find_owners(&conns, table, elapsed);
        let seconds = elapsed.as_secs_f64();
        let rate = |bytes: u64| {
            if elapsed.is_zero() {
                0.0
            } else {
                bytes as f64 / seconds
            }
        };
        let mut bytes = HashMap::with_capacity(conns.len());
        let mut ends = Vec::with_capacity(conns.len());
        for (cookie, conn) in conns {
            let (sent, received) = self
                .bytes
                .get(&cookie)
                .and_then(|&(sent, received)| {
                    // Counters that fell leave nothing to compare.
                    let sent = conn.sent.checked_sub(sent);
                    sent.zip(conn.received.checked_sub(received))
                })
                .unwrap_or((0, 0));
            bytes.insert(cookie, (conn.sent, conn.received));
            ends.push(End {
                owner: self.seen.get(&cookie).map_or(Owner::Unknown, Seen::owner),
                received_per_s: rate(received),
                sent_per_s: rate(sent),
                conn,
            });
        }
        self.bytes = bytes;
        SocketReading::new(&ends, &listeners)
    }

    /// Brings `seen` up to date, searching the programs if that is due.
    fn find_owners(&mut self, conns: &Conns, table: &ProcTable, elapsed: Duration) {
        self.seen.retain(|cookie, _| conns.contains_key(cookie));
        for (&cookie, conn) in conns {
            let new = || Seen::new(conn.inode);
            let seen = self.seen.entry(cookie).or_insert_with(new);
            let gone = |id: ProcId| table.get(&id.pid).is_none_or(|stat| stat.id != id);
            // A socket gets its inode when a program accepts the connection.
            if seen.inode != conn.inode || seen.holder.is_some_and(|holder| gone(holder.program)) {
                *seen = new();
            }
        }

        self.since_scan = self.since_scan.map(|time| time.saturating_add(elapsed));
        let due = self.since_scan.is_none_or(|time| time >= SCAN_PAUSE);
        if !due || !self.seen.values().any(Seen::wanted) {
            return;
        }
        self.since_scan = Some(Duration::ZERO);
        // Whoever opened a socket since the last search most likely had others
        // before, or has started since.
        let holders = self.seen.values().filter_map(|seen| seen.holder);
        let talkers: HashSet<ProcId> = holders.map(|holder| holder.program).collect();
        let starts = table.values().map(|stat| stat.id.start);
        let newest = mem::replace(&mut self.newest, starts.max().unwrap_or(0));

        // Asking for one known descriptor costs far less than a search.
        let proc = &self.proc;
        let is_settled = |seen: &Seen| {
            let holder = seen.holder;
            holder.is_some_and(|holder| holder.holds(proc, seen.inode))
        };
        let mut open: Vec<&mut Seen> = self
            .seen
            .values_mut()
            .filter(|seen| seen.inode != 0 && !is_settled(seen))
            .collect();
        // Hidden sockets do not keep the search going, but it may meet them.
        let hidden = |seen: &&mut Seen| seen.owner() == Owner::Hidden;
        let sockets = open.iter().map(|seen| (seen.inode, !hidden(seen)));
        let mut search = Search::new(proc, sockets.collect());
        search.run(table, |id| talkers.contains(&id) || id.start >= newest);
        for seen in &mut open {
            seen.holder = search.holders.get(&seen.inode).copied();
            seen.misses = match seen.holder {
                Some(_) => 0,
                None => seen.misses.saturating_add(1),
            };
        }
    }
}

/// A search for the programs that hold some sockets. If several hold the same
/// one, it belongs to the one that started first.
struct Search<'a> {
    proc: &'a Path,
    /// By inode, whether the search goes on until it is found. The others are
    /// only noted if the search meets them.
    sockets: HashMap<u64, bool>,
    /// How many of those are still to be found.
    left: usize,
    holders: HashMap<u64, Holder>,
    visited: HashSet<i32>,
}

impl<'a> Search<'a> {
    fn new(proc: &'a Path, sockets: HashMap<u64, bool>) -> Self {
        Self {
            proc,
            left: sockets.values().filter(|wanted| **wanted).count(),
            sockets,
            holders: HashMap::new(),
            visited: HashSet::new(),
        }
    }

    /// Searches the likely programs first, and then the others only as far as
    /// needed: reading every descriptor of the PC is what costs most.
    ///
    /// A program that started earlier can hold the same socket. It then handed
    /// it down, so the programs above each holder are searched as well.
    ///
    /// Known limit: if a likely program holds it, an earlier one that is not
    /// above that one goes unnoticed.
    fn run(&mut self, table: &ProcTable, is_likely: impl Fn(ProcId) -> bool) {
        let mut programs: Vec<ProcId> = table.values().map(|stat| stat.id).collect();
        programs.sort_unstable_by_key(|&id| (!is_likely(id), id.start, id.pid));
        for program in programs {
            if self.left == 0 {
                break;
            }
            self.visit(program);
        }
        let found: Vec<i32> = self.holders.values().map(|h| h.program.pid).collect();
        for pid in found {
            let parent = |stat: &ProcStat| table.get(&stat.ppid);
            let above = iter::successors(table.get(&pid).and_then(parent), |up| parent(up));
            for stat in above.take(MAX_LEVELS) {
                self.visit(stat.id);
            }
        }
    }

    /// Notes the sockets of one program, unless that was done before.
    fn visit(&mut self, program: ProcId) {
        if !self.visited.insert(program.pid) {
            return;
        }
        let dir = self.proc.join(format!("{}/fd", program.pid));
        each_socket(&dir, |inode, fd| {
            let Some(&wanted) = self.sockets.get(&inode) else {
                return;
            };
            let new = Holder { program, fd };
            match self.holders.entry(inode) {
                Entry::Vacant(entry) => {
                    entry.insert(new);
                    self.left -= usize::from(wanted);
                }
                Entry::Occupied(mut entry) => {
                    let age = |holder: &Holder| (holder.program.start, holder.program.pid);
                    if age(&new) < age(entry.get()) {
                        entry.insert(new);
                    }
                }
            }
        });
    }
}

/// Calls `found` with every socket in a folder of file descriptors, and its
/// descriptor. A program that is gone or may not be read has none.
fn each_socket(dir: &Path, mut found: impl FnMut(u64, u32)) {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let Ok(dir) = rustix::fs::open(dir, flags, Mode::empty()) else {
        return;
    };
    let mut entries = [MaybeUninit::uninit(); 4096];
    let mut entries = RawDir::new(&dir, &mut entries);
    while let Some(Ok(entry)) = entries.next() {
        let name = entry.file_name();
        if let Some(inode) = socket_at(&dir, name)
            && let Some(fd) = name.to_str().ok().and_then(|name| name.parse().ok())
        {
            found(inode, fd);
        }
    }
}

/// The socket behind a descriptor, if it is one.
fn socket_at(dir: impl AsFd, path: impl Arg) -> Option<u64> {
    // Just enough for the longest socket. Of a file's path, no more than this is
    // ever read, and none of it is kept.
    let mut target = [0; 32];
    let len = readlinkat_raw(dir, path, &mut target).ok()?;
    socket_inode(&target[..len])
}

/// The number in `socket:[…]`.
fn socket_inode(target: &[u8]) -> Option<u64> {
    let number = target.strip_prefix(b"socket:[")?.strip_suffix(b"]")?;
    std::str::from_utf8(number).ok()?.parse().ok()
}

/// Every established TCP connection of this PC, and where programs listen.
fn sockets(buffer: &mut [u8]) -> Result<Found, Failed> {
    let mut found = Found::default();
    for _ in 0..TRIES {
        // If every try is interrupted, the list may lack a few sockets.
        if !list(buffer, &mut found)? {
            break;
        }
    }
    Ok(found)
}

/// Adds the sockets to `found`. Returns whether the list changed while the
/// kernel made it.
fn list(buffer: &mut [u8], found: &mut Found) -> Result<bool, Failed> {
    // A new socket each time, so that no old reply can be waiting in it.
    let socket = socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        Some(netlink::SOCK_DIAG),
    )
    .map_err(|_| Failed)?;
    set_socket_timeout(&socket, Timeout::Recv, Some(PATIENCE)).map_err(|_| Failed)?;
    let seq = 1;
    let request = request(seq);
    retry_on_intr(|| send(&socket, &request, SendFlags::empty())).map_err(|_| Failed)?;
    let mut interrupted = false;
    loop {
        // With `TRUNC`, the second number is the true length of the reply.
        let (kept, len) =
            retry_on_intr(|| recv(&socket, &mut *buffer, RecvFlags::TRUNC)).map_err(|_| Failed)?;
        if len > kept {
            return Err(Failed);
        }
        let progress = parse_reply(&buffer[..kept], seq, found)?;
        interrupted |= progress.interrupted;
        if progress.done {
            return Ok(interrupted);
        }
    }
}

/// Asks for the established TCP connections, with TCP details, and for the
/// sockets that listen.
fn request(seq: u32) -> [u8; 76] {
    let mut bytes = [0; 76];
    bytes[..4].copy_from_slice(&76_u32.to_ne_bytes());
    bytes[4..6].copy_from_slice(&DIAG.to_ne_bytes());
    bytes[6..8].copy_from_slice(&REQUEST_LIST.to_ne_bytes());
    bytes[8..12].copy_from_slice(&seq.to_ne_bytes());
    bytes[19] = 1 << (TCP_INFO - 1);
    // The bytes between would name a single connection.
    let states = 1_u32 << ESTABLISHED | 1 << LISTENING;
    bytes[68..72].copy_from_slice(&states.to_ne_bytes());
    bytes
}

/// How far the kernel's list has come.
struct Progress {
    done: bool,
    interrupted: bool,
}

/// Adds the sockets in one reply to `found`. It fails if the kernel reports
/// an error, or if a length does not fit.
fn parse_reply(mut reply: &[u8], seq: u32, found: &mut Found) -> Result<Progress, Failed> {
    let mut progress = Progress {
        done: false,
        interrupted: false,
    };
    while !reply.is_empty() && !progress.done {
        let len = u32_at(reply, 0).ok_or(Failed)? as usize;
        let body = reply.get(HEADER..len).ok_or(Failed)?;
        let kind = u16_at(reply, 4).ok_or(Failed)?;
        let flags = u16_at(reply, 6).ok_or(Failed)?;
        let ours = u32_at(reply, 8) == Some(seq);
        reply = after(reply, len);
        if !ours {
            continue;
        }
        progress.interrupted |= flags & INTERRUPTED != 0;
        match kind {
            DIAG => parse_socket(body, found)?,
            // The body is an error number, or 0 if all went well.
            DONE if u32_at(body, 0) == Some(0) => progress.done = true,
            DONE | ERROR | OVERRUN => return Err(Failed),
            _ => {}
        }
    }
    Ok(progress)
}

/// Adds one socket to `found`, unless it is of a kind not asked for.
fn parse_socket(body: &[u8], found: &mut Found) -> Result<(), Failed> {
    let (fixed, mut attributes) = body.split_at_checked(DIAG_MSG).ok_or(Failed)?;
    let (Some(local), Some(remote)) = (
        address(fixed[0], &fixed[8..24], &fixed[4..6]),
        address(fixed[0], &fixed[24..40], &fixed[6..8]),
    ) else {
        return Ok(());
    };
    match fixed[1] {
        ESTABLISHED => {}
        LISTENING => {
            found.listeners.add(local);
            return Ok(());
        }
        _ => return Ok(()),
    }
    let cookie = [44, 48].map(|at| u32_at(fixed, at).map_or(0, u64::from));
    let mut conn = Conn {
        local,
        remote,
        inode: u32_at(fixed, 68).map_or(0, u64::from),
        sent: 0,
        received: 0,
    };
    while !attributes.is_empty() {
        let len = u16_at(attributes, 0).ok_or(Failed)? as usize;
        let value = attributes.get(ATTRIBUTE..len).ok_or(Failed)?;
        if u16_at(attributes, 2) == Some(TCP_INFO) {
            // Very old kernels send less than this.
            conn.sent = u64_at(value, BYTES_ACKED).unwrap_or(0);
            conn.received = u64_at(value, BYTES_RECEIVED).unwrap_or(0);
        }
        attributes = after(attributes, len);
    }
    found.conns.insert(cookie[0] | cookie[1] << 32, conn);
    Ok(())
}

/// An address and a port, both in network order. An IPv4 address stands in the
/// first four bytes.
fn address(family: u8, ip: &[u8], port: &[u8]) -> Option<SocketAddr> {
    let ip: IpAddr = match family {
        INET => Ipv4Addr::from(array::<4>(ip, 0)?).into(),
        INET6 => Ipv6Addr::from(array::<16>(ip, 0)?).into(),
        _ => return None,
    };
    Some(SocketAddr::new(ip, u16::from_be_bytes(array(port, 0)?)))
}

/// What follows an item of this length. Items start at multiples of four.
fn after(bytes: &[u8], len: usize) -> &[u8] {
    bytes.get(len.next_multiple_of(4)..).unwrap_or_default()
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk().copied()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    array(bytes, at).map(u16::from_ne_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    array(bytes, at).map(u32::from_ne_bytes)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    array(bytes, at).map(u64::from_ne_bytes)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::symlink;

    use tempfile::TempDir;

    use super::*;
    use crate::host::{Links, read_table};

    const SECOND: Duration = Duration::from_secs(1);
    const SEQ: u32 = 7;

    // ---- Made-up kernel replies ----

    /// A message with a true length, padded to where the next one starts.
    fn message(kind: u16, flags: u16, seq: u32, body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend((HEADER as u32 + body.len() as u32).to_ne_bytes());
        bytes.extend(kind.to_ne_bytes());
        bytes.extend(flags.to_ne_bytes());
        bytes.extend(seq.to_ne_bytes());
        bytes.extend(0_u32.to_ne_bytes());
        bytes.extend(body);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        bytes
    }

    fn attribute(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend((4 + body.len() as u16).to_ne_bytes());
        bytes.extend(kind.to_ne_bytes());
        bytes.extend(body);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
        bytes
    }

    /// The fixed part of a connection from 10.0.0.2:5000 to 8.8.8.8:443.
    fn connection(cookie: u64, inode: u32) -> Vec<u8> {
        let mut bytes = vec![0; DIAG_MSG];
        bytes[0] = 2;
        bytes[1] = 1;
        bytes[4..6].copy_from_slice(&5000_u16.to_be_bytes());
        bytes[6..8].copy_from_slice(&443_u16.to_be_bytes());
        bytes[8..12].copy_from_slice(&[10, 0, 0, 2]);
        bytes[24..28].copy_from_slice(&[8, 8, 8, 8]);
        bytes[44..48].copy_from_slice(&(cookie as u32).to_ne_bytes());
        bytes[48..52].copy_from_slice(&((cookie >> 32) as u32).to_ne_bytes());
        bytes[68..72].copy_from_slice(&inode.to_ne_bytes());
        bytes
    }

    fn tcp_info(sent: u64, received: u64) -> Vec<u8> {
        let mut bytes = vec![0; 232];
        bytes[120..128].copy_from_slice(&sent.to_ne_bytes());
        bytes[128..136].copy_from_slice(&received.to_ne_bytes());
        bytes
    }

    fn done() -> Vec<u8> {
        message(DONE, 0, SEQ, &0_i32.to_ne_bytes())
    }

    fn parse(reply: &[u8]) -> Result<(Progress, Conns), Failed> {
        let mut found = Found::default();
        let progress = parse_reply(reply, SEQ, &mut found)?;
        Ok((progress, found.conns))
    }

    #[test]
    fn parses_a_connection() {
        let cookie = 0x0000_0009_0000_0004;
        let mut body = connection(cookie, 77);
        body.extend(attribute(8, &[0]));
        body.extend(attribute(TCP_INFO, &tcp_info(1000, 1 << 40)));
        let mut reply = message(DIAG, 0, SEQ, &body);
        reply.extend(done());
        let (progress, found) = parse(&reply).ok().unwrap();
        assert!(progress.done && !progress.interrupted);
        assert_eq!(found.len(), 1);
        let conn = &found[&cookie];
        assert_eq!(conn.local, "10.0.0.2:5000".parse().unwrap());
        assert_eq!(conn.remote, "8.8.8.8:443".parse().unwrap());
        assert_eq!((conn.inode, conn.sent, conn.received), (77, 1000, 1 << 40));
    }

    #[test]
    fn parses_a_version_6_address() {
        let mut body = connection(1, 77);
        body[0] = 10;
        body[8..24].copy_from_slice(&"2001:db8::2".parse::<Ipv6Addr>().unwrap().octets());
        body[24..40].copy_from_slice(&"2001:db8::3".parse::<Ipv6Addr>().unwrap().octets());
        let (_, found) = parse(&message(DIAG, 0, SEQ, &body)).ok().unwrap();
        assert_eq!(found[&1].local, "[2001:db8::2]:5000".parse().unwrap());
        assert_eq!(found[&1].remote, "[2001:db8::3]:443".parse().unwrap());
    }

    #[test]
    fn a_listening_socket_is_no_connection() {
        let mut body = connection(1, 77);
        body[1] = LISTENING;
        body[6..8].fill(0);
        body[24..28].fill(0);
        body.extend(attribute(TCP_INFO, &tcp_info(1000, 2000)));
        let mut found = Found::default();
        let reply = message(DIAG, 0, SEQ, &body);
        assert!(parse_reply(&reply, SEQ, &mut found).is_ok());
        assert!(found.conns.is_empty());
        assert!(found.listeners.has("10.0.0.2:5000".parse().unwrap()));
        assert!(!found.listeners.has("10.0.0.2:443".parse().unwrap()));
    }

    #[test]
    fn missing_byte_counts_are_zero() {
        // No TCP info at all, then one from before the counters existed.
        let mut short = connection(2, 77);
        short.extend(attribute(TCP_INFO, &tcp_info(1000, 2000)[..104]));
        let mut reply = message(DIAG, 0, SEQ, &connection(1, 77));
        reply.extend(message(DIAG, 0, SEQ, &short));
        let (_, found) = parse(&reply).ok().unwrap();
        assert_eq!((found[&1].sent, found[&1].received), (0, 0));
        assert_eq!((found[&2].sent, found[&2].received), (0, 0));
    }

    #[test]
    fn a_cut_off_reply_fails_and_never_panics() {
        let mut body = connection(1, 77);
        body.extend(attribute(TCP_INFO, &tcp_info(1000, 2000)));
        let reply = message(DIAG, 0, SEQ, &body);
        for len in 1..reply.len() {
            assert!(parse(&reply[..len]).is_err(), "{len}");
        }
        assert!(parse(&reply).is_ok());
    }

    #[test]
    fn lying_lengths_fail() {
        let mut body = connection(1, 77);
        body.extend(attribute(TCP_INFO, &tcp_info(1000, 2000)));
        let reply = message(DIAG, 0, SEQ, &body);
        for len in [0_u32, 1, 15, reply.len() as u32 + 1, u32::MAX] {
            let mut lying = reply.clone();
            lying[..4].copy_from_slice(&len.to_ne_bytes());
            assert!(parse(&lying).is_err(), "message of {len}");
        }
        for len in [0_u16, 3, 237, u16::MAX] {
            let mut lying = reply.clone();
            let at = HEADER + DIAG_MSG;
            lying[at..at + 2].copy_from_slice(&len.to_ne_bytes());
            assert!(parse(&lying).is_err(), "attribute of {len}");
        }
        // Long enough for its header, too short for a connection.
        let short = message(DIAG, 0, SEQ, &connection(1, 77)[..DIAG_MSG - 1]);
        assert!(parse(&short).is_err());
    }

    #[test]
    fn errors_fail() {
        assert!(parse(&message(ERROR, 0, SEQ, &(-2_i32).to_ne_bytes())).is_err());
        assert!(parse(&message(OVERRUN, 0, SEQ, &[])).is_err());
        assert!(parse(&message(DONE, 0, SEQ, &(-12_i32).to_ne_bytes())).is_err());
        assert!(parse(&message(DONE, 0, SEQ, &[])).is_err());
    }

    #[test]
    fn an_interrupted_dump_is_noticed() {
        let mut reply = message(DIAG, INTERRUPTED, SEQ, &connection(1, 77));
        reply.extend(done());
        let (progress, _) = parse(&reply).ok().unwrap();
        assert!(progress.done && progress.interrupted);
    }

    #[test]
    fn a_reply_without_an_end_goes_on() {
        let (progress, _) = parse(&message(DIAG, 0, SEQ, &connection(1, 77)))
            .ok()
            .unwrap();
        assert!(!progress.done);
    }

    #[test]
    fn unrelated_messages_are_skipped() {
        let mut closing = connection(2, 77);
        closing[1] = 6;
        let mut strange = connection(3, 77);
        strange[0] = 99;
        let mut reply = message(DIAG, 0, SEQ + 1, &connection(1, 77));
        reply.extend(message(DONE, 0, SEQ + 1, &0_i32.to_ne_bytes()));
        reply.extend(message(DIAG, 0, SEQ, &closing));
        reply.extend(message(DIAG, 0, SEQ, &strange));
        reply.extend(message(1, 0, SEQ, &[]));
        let (progress, found) = parse(&reply).ok().unwrap();
        assert!(!progress.done);
        assert!(found.is_empty());
    }

    // ---- Made-up programs and connections ----

    fn id(pid: i32, start: u64) -> ProcId {
        ProcId { pid, start }
    }

    /// A made-up `/proc` and the table that goes with it.
    struct Pc {
        proc: TempDir,
        table: ProcTable,
        reader: SocketReader,
    }

    impl Pc {
        fn new() -> Self {
            let proc = tempfile::tempdir().unwrap();
            let reader = SocketReader::at(proc.path());
            Self {
                proc,
                table: ProcTable::new(),
                reader,
            }
        }

        fn program(&mut self, pid: i32, start: u64) {
            self.child(pid, 1, start);
        }

        fn child(&mut self, pid: i32, ppid: i32, start: u64) {
            fs::create_dir_all(self.proc.path().join(format!("{pid}/fd"))).unwrap();
            let stat = ProcStat {
                id: ProcId { pid, start },
                ppid,
                name: "x".to_string(),
                own_ticks: 0,
                child_ticks: 0,
                last_cpu: 0,
            };
            self.table.insert(pid, stat);
        }

        /// Gives a program a file descriptor that points to `target`.
        fn open(&self, pid: i32, fd: i32, target: &str) {
            symlink(target, self.proc.path().join(format!("{pid}/fd/{fd}"))).unwrap();
        }

        fn close(&self, pid: i32, fd: i32) {
            fs::remove_file(self.proc.path().join(format!("{pid}/fd/{fd}"))).unwrap();
        }

        /// A reading of these connections, while a server listens on port 8080.
        fn read(&mut self, conns: &[(u64, Conn)], elapsed: Duration) -> SocketReading {
            let conns = conns.iter().cloned().collect();
            let mut listeners = Listeners::default();
            listeners.add("127.0.0.1:8080".parse().unwrap());
            let found = Found { conns, listeners };
            self.reader.take(Ok(found), &self.table, elapsed)
        }

        /// The owner of a single internet connection in the next reading.
        fn owner(&mut self, cookie: u64, inode: u64, elapsed: Duration) -> Option<i32> {
            let traffic = self
                .read(&[(cookie, internet(inode, 0, 0))], elapsed)
                .traffic;
            assert_eq!(traffic.len(), 1);
            traffic[0].0
        }
    }

    fn internet(inode: u64, sent: u64, received: u64) -> Conn {
        Conn {
            local: "10.0.0.2:5000".parse().unwrap(),
            remote: "8.8.8.8:443".parse().unwrap(),
            inode,
            sent,
            received,
        }
    }

    /// Both ends of a connection from inode 1 to port 8080, held by `server`.
    fn local_pair(server: u64) -> [(u64, Conn); 2] {
        let end = |local: &str, remote: &str, inode| Conn {
            local: local.parse().unwrap(),
            remote: remote.parse().unwrap(),
            ..internet(inode, 0, 0)
        };
        [
            (1, end("127.0.0.1:5000", "127.0.0.1:8080", 1)),
            (2, end("127.0.0.1:8080", "127.0.0.1:5000", server)),
        ]
    }

    #[test]
    fn new_connection_does_not_count_old_bytes() {
        let mut pc = Pc::new();
        let first = pc.read(&[(1, internet(77, 5000, 9000))], SECOND);
        assert_eq!(first.traffic, [(None, 1, 0.0, 0.0)]);
        let second = pc.read(&[(1, internet(77, 5100, 9600))], 2 * SECOND);
        assert_eq!(second.traffic, [(None, 1, 300.0, 50.0)]);
        // The same inode and addresses, but another socket.
        let third = pc.read(&[(2, internet(77, 90_000, 90_000))], SECOND);
        assert_eq!(third.traffic, [(None, 1, 0.0, 0.0)]);
    }

    #[test]
    fn counters_that_fell_add_nothing() {
        let mut pc = Pc::new();
        pc.read(&[(1, internet(77, 5000, 5000))], SECOND);
        let fell = pc.read(&[(1, internet(77, 9000, 10))], SECOND);
        assert_eq!(fell.traffic, [(None, 1, 0.0, 0.0)]);
        let next = pc.read(&[(1, internet(77, 9001, 12))], SECOND);
        assert_eq!(next.traffic, [(None, 1, 2.0, 1.0)]);
    }

    #[test]
    fn no_elapsed_time_gives_no_rate() {
        let mut pc = Pc::new();
        pc.read(&[(1, internet(77, 0, 0))], SECOND);
        let reading = pc.read(&[(1, internet(77, 100, 100))], Duration::ZERO);
        assert_eq!(reading.traffic, [(None, 1, 0.0, 0.0)]);
    }

    #[test]
    fn hidden_owner_is_none() {
        let mut pc = Pc::new();
        // In the table, but its descriptors may not be read.
        pc.program(10, 100);
        fs::remove_dir(pc.proc.path().join("10/fd")).unwrap();
        for _ in 0..4 {
            assert_eq!(pc.owner(1, 77, 2 * SECOND), None);
        }
    }

    #[test]
    fn only_sockets_are_recognised() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.open(10, 0, "/home/someone/socket:[77]");
        pc.open(10, 1, "pipe:[77]");
        pc.open(10, 2, "socket:[770]");
        assert_eq!(pc.owner(1, 77, SECOND), None);
        pc.open(10, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, 2 * SECOND), Some(10));
        assert_eq!(
            socket_inode(b"socket:[18446744073709551615]"),
            Some(u64::MAX)
        );
        assert_eq!(socket_inode(b"socket:[7"), None);
        assert_eq!(socket_inode(b"socket:[]"), None);
    }

    #[test]
    fn a_shared_socket_belongs_to_the_earliest_program() {
        let mut pc = Pc::new();
        for (pid, start) in [(10, 300), (30, 200), (20, 200), (40, 400)] {
            pc.program(pid, start);
            pc.open(pid, 3, "socket:[77]");
        }
        assert_eq!(pc.owner(1, 77, SECOND), Some(20));
    }

    #[test]
    fn an_inherited_socket_belongs_to_the_program_it_came_from() {
        let mut pc = Pc::new();
        // 10 started 20, and 20 started 30. The last two had connections before.
        for (pid, ppid) in [(10, 1), (20, 10), (30, 20)] {
            pc.child(pid, ppid, pid as u64);
        }
        pc.open(20, 3, "socket:[2]");
        pc.open(30, 3, "socket:[3]");
        let old = [(2, internet(2, 0, 0)), (3, internet(3, 0, 0))];
        pc.read(&old, SECOND);
        // 20 has closed the new one already.
        pc.open(10, 4, "socket:[77]");
        pc.open(30, 4, "socket:[77]");
        let mut conns = old.to_vec();
        conns.push((1, internet(77, 0, 0)));
        let traffic = pc.read(&conns, 2 * SECOND).traffic;
        let owners: Vec<_> = traffic.iter().map(|row| row.0).collect();
        assert_eq!(owners, [Some(10), Some(20), Some(30)]);
    }

    #[test]
    fn a_search_goes_no_further_than_needed() {
        let mut pc = Pc::new();
        for pid in [10, 20, 30, 40] {
            pc.program(pid, pid as u64);
        }
        pc.open(30, 3, "socket:[77]");
        pc.open(40, 3, "socket:[78]");
        let visited = |sockets: &[(u64, bool)], likely: i32| {
            let mut search = Search::new(pc.proc.path(), sockets.iter().copied().collect());
            search.run(&pc.table, |id| id.pid == likely);
            let mut visited: Vec<i32> = search.visited.into_iter().collect();
            visited.sort_unstable();
            visited
        };
        assert_eq!(visited(&[(77, true)], 30), [30]);
        assert_eq!(visited(&[(77, true)], 40), [10, 20, 30, 40]);
        assert_eq!(visited(&[(77, true), (78, false)], 0), [10, 20, 30]);
        assert_eq!(visited(&[(79, true)], 0), [10, 20, 30, 40]);
    }

    #[test]
    fn scans_are_two_seconds_apart() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        assert_eq!(pc.owner(1, 77, SECOND), None);
        pc.open(10, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), None);
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
    }

    #[test]
    fn every_second_reading_may_scan_even_if_it_is_a_little_early() {
        for (apart, owner) in [(1999, Some(10)), (1000, None)] {
            let mut pc = Pc::new();
            pc.program(10, 100);
            let apart = Duration::from_millis(apart);
            assert_eq!(pc.owner(1, 77, apart), None);
            pc.open(10, 3, "socket:[77]");
            assert_eq!(pc.owner(1, 77, apart), owner, "{apart:?}");
        }
    }

    #[test]
    fn known_sockets_cause_no_scan() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 50);
        pc.open(10, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
        // A scan would now find the older program first.
        pc.open(20, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, 10 * SECOND), Some(10));
    }

    #[test]
    fn a_hidden_socket_causes_no_scan_until_it_closes() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.owner(1, 77, 2 * SECOND);
        pc.owner(1, 77, 2 * SECOND);
        pc.open(10, 3, "socket:[77]");
        // Two scans did not find it, so it is not looked for again.
        assert_eq!(pc.owner(1, 77, 2 * SECOND), None);
        pc.read(&[], 2 * SECOND);
        assert_eq!(pc.owner(1, 77, 2 * SECOND), Some(10));
    }

    #[test]
    fn a_scan_corrects_owners_that_let_go() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 200);
        pc.open(10, 3, "socket:[77]");
        pc.open(20, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
        pc.close(10, 3);
        let conns = [(1, internet(77, 0, 0)), (2, internet(78, 0, 0))];
        let reading = pc.read(&conns, 2 * SECOND);
        assert_eq!(
            reading.traffic,
            [(None, 1, 0.0, 0.0), (Some(20), 1, 0.0, 0.0)]
        );
    }

    #[test]
    fn a_reused_descriptor_no_longer_shows_the_owner() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 200);
        pc.open(10, 3, "socket:[77]");
        pc.open(20, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
        pc.close(10, 3);
        pc.open(10, 3, "socket:[78]");
        let conns = [(1, internet(77, 0, 0)), (2, internet(78, 0, 0))];
        let traffic = pc.read(&conns, 2 * SECOND).traffic;
        assert_eq!(traffic, [(Some(10), 1, 0.0, 0.0), (Some(20), 1, 0.0, 0.0)]);
    }

    #[test]
    fn a_dead_or_reused_pid_owns_nothing() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 200);
        pc.open(10, 3, "socket:[77]");
        pc.open(20, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
        // Another program got the PID. No scan is due yet.
        pc.program(10, 300);
        pc.close(10, 3);
        assert_eq!(pc.owner(1, 77, SECOND), None);
        assert_eq!(pc.owner(1, 77, SECOND), Some(20));
        pc.table.remove(&20);
        assert_eq!(pc.owner(1, 77, SECOND), None);
    }

    #[test]
    fn a_vanished_program_is_skipped() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 200);
        pc.open(20, 3, "socket:[77]");
        fs::remove_dir_all(pc.proc.path().join("10")).unwrap();
        assert_eq!(pc.owner(1, 77, SECOND), Some(20));
    }

    #[test]
    fn the_port_rule_waits_until_the_owner_is_known_to_be_hidden() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.open(10, 3, "socket:[1]");
        let mut matches = Vec::new();
        for _ in 0..4 {
            let links = pc.read(&local_pair(2), SECOND).links;
            matches.push(links.talks_to(id(10, 100), &HashSet::new(), Some(8080)));
        }
        // Scans in the first and third reading; the second one settles it.
        assert_eq!(matches, [false, false, true, true]);
    }

    #[test]
    fn a_connection_not_accepted_yet_causes_no_scan() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 50);
        pc.open(10, 3, "socket:[77]");
        assert_eq!(pc.owner(1, 77, SECOND), Some(10));
        // A scan would now find the older program first.
        pc.open(20, 3, "socket:[77]");
        for _ in 0..4 {
            let conns = [(1, internet(77, 0, 0)), (2, internet(0, 0, 0))];
            let reading = pc.read(&conns, 2 * SECOND);
            assert_eq!(
                reading.traffic,
                [(None, 1, 0.0, 0.0), (Some(10), 1, 0.0, 0.0)]
            );
        }
    }

    #[test]
    fn a_connection_gets_its_owner_once_it_is_accepted() {
        let mut pc = Pc::new();
        pc.program(10, 100);
        pc.program(20, 50);
        pc.open(10, 3, "socket:[1]");
        let by_port = |links: &Links| links.talks_to(id(10, 100), &HashSet::new(), Some(8080));
        let to_server =
            |links: &Links| links.talks_to(id(10, 100), &HashSet::from([id(20, 50)]), None);
        for cookie in 3..8 {
            // Another new connection makes every reading scan.
            let mut conns = local_pair(0).to_vec();
            conns.push((cookie, internet(cookie, 0, 0)));
            let links = pc.read(&conns, 2 * SECOND).links;
            assert!(!by_port(&links) && !to_server(&links));
        }
        // The server accepts it, which gives the same socket an inode.
        pc.open(20, 4, "socket:[2]");
        let links = pc.read(&local_pair(2), 2 * SECOND).links;
        assert!(to_server(&links) && !by_port(&links));
    }

    #[test]
    fn a_failed_reading_is_empty_and_says_so() {
        let mut pc = Pc::new();
        pc.read(&[(1, internet(77, 0, 0))], SECOND);
        assert_eq!(pc.reader.problem(), None);
        let reading = pc.reader.take(Err(Failed), &pc.table, SECOND);
        assert!(reading.traffic.is_empty());
        assert!(
            !reading
                .links
                .talks_to(id(10, 100), &HashSet::from([id(20, 50)]), Some(8080))
        );
        let problem = pc.reader.problem().unwrap();
        assert!(problem.ends_with('.') && !problem.contains("os error"));
        // The bytes since the last good reading took longer than `elapsed`.
        let next = pc.read(&[(1, internet(77, 100, 100))], SECOND);
        assert_eq!(next.traffic, [(None, 1, 0.0, 0.0)]);
        assert_eq!(pc.reader.problem(), None);
    }

    // ---- This PC ----

    /// A listener and a client connected to it, on loopback.
    fn connect(listen: &str) -> (TcpListener, TcpStream) {
        let listener = TcpListener::bind(listen).unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        (listener, client)
    }

    #[test]
    fn loopback_client_and_server_are_linked() {
        // The second listener is a version 6 socket with a mapped address.
        for listen in ["127.0.0.1:0", "[::ffff:127.0.0.1]:0"] {
            let (listener, _client) = connect(listen);
            let _server = listener.accept().unwrap();
            let port = listener.local_addr().unwrap().port();
            let me = std::process::id() as i32;
            let table = read_table();
            let me = table[&me].id;
            let mut reader = SocketReader::new();
            let links = reader.read(&table, SECOND).links;
            assert_eq!(reader.problem(), None);
            assert!(links.talks_to(me, &HashSet::from([me]), None), "{listen}");
            assert!(!links.talks_to(me, &HashSet::new(), Some(port)), "{listen}");
        }
    }

    #[test]
    fn only_the_client_talks_to_the_server() {
        let socket = |fd: i32| {
            let link = fs::read_link(format!("/proc/self/fd/{fd}")).unwrap();
            link.into_os_string().into_string().unwrap()
        };
        for listen in ["127.0.0.1:0", "0.0.0.0:0", "[::]:0"] {
            let (listener, client) = connect(listen);
            let (server, _) = listener.accept().unwrap();
            // Two made-up programs hold the two real ends. The search does not
            // depend on who holds the listening socket.
            let mut pc = Pc::new();
            pc.program(10, 100);
            pc.program(20, 200);
            pc.open(10, 3, &socket(client.as_raw_fd()));
            pc.open(20, 3, &socket(server.as_raw_fd()));
            let links = pc.reader.read(&pc.table, SECOND).links;
            assert!(
                links.talks_to(id(10, 100), &HashSet::from([id(20, 200)]), None),
                "{listen}"
            );
            assert!(
                !links.talks_to(id(20, 200), &HashSet::from([id(10, 100)]), None),
                "{listen}"
            );
        }
    }

    #[test]
    fn a_listening_socket_is_not_searched_for() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let found = sockets(&mut vec![0; BUFFER]).ok().unwrap();
        assert!(found.listeners.has(address));
        assert!(found.conns.values().all(|conn| conn.local != address));
        let mut pc = Pc::new();
        let found = Found {
            conns: Conns::new(),
            ..found
        };
        let reading = pc.reader.take(Ok(found), &pc.table, SECOND);
        assert!(reading.traffic.is_empty());
        // Nothing to look for, so there was no search and nothing was missed.
        assert!(pc.reader.seen.is_empty() && pc.reader.since_scan.is_none());
    }

    #[test]
    fn the_kernel_counts_the_bytes_and_accepts_give_the_inode() {
        const SENT: u64 = 100_000;
        let (listener, mut client) = connect("127.0.0.1:0");
        let port = listener.local_addr().unwrap().port();
        let me = client.local_addr().unwrap().port();
        // The end with these ports, from a new list.
        let end = |local: u16, remote: u16| {
            let found = sockets(&mut vec![0; BUFFER]).ok().unwrap().conns;
            found
                .into_iter()
                .find(|(_, conn)| (conn.local.port(), conn.remote.port()) == (local, remote))
                .unwrap()
        };
        let (waiting, conn) = end(port, me);
        assert_eq!(conn.inode, 0);

        let (mut server, _) = listener.accept().unwrap();
        client.write_all(&[1; SENT as usize]).unwrap();
        server.read_exact(&mut [0; SENT as usize]).unwrap();
        server.write_all(&[1; 10]).unwrap();
        client.read_exact(&mut [0; 10]).unwrap();
        let (cookie, conn) = end(port, me);
        assert_eq!(cookie, waiting);
        assert_ne!(conn.inode, 0);
        assert_eq!(conn.received, SENT);
        // The answer confirmed every byte. Opening the connection counts as one.
        let (_, conn) = end(me, port);
        assert!((SENT..=SENT + 1).contains(&conn.sent), "{}", conn.sent);
        assert_eq!(conn.received, 10);
    }
}
