//! The connections of this PC, from the tables of the network.
//!
//! The tables name the program that holds each socket, so the look-up of an
//! owner is one read. The traffic of a connection comes from the statistics of
//! it, which the network keeps for every connection.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetPerTcp6ConnectionEStats, GetPerTcpConnectionEStats, MIB_TCP6ROW,
    MIB_TCP6ROW_OWNER_MODULE, MIB_TCP6TABLE_OWNER_MODULE, MIB_TCPROW_LH, MIB_TCPROW_LH_0,
    MIB_TCPROW_OWNER_MODULE, MIB_TCPTABLE_OWNER_MODULE, TCP_ESTATS_DATA_ROD_v0,
    TCP_TABLE_OWNER_MODULE_ALL, TcpConnectionEstatsData,
};
use windows_sys::Win32::Networking::WinSock::{IN6_ADDR, IN6_ADDR_0};

use crate::host::ProcTable;
use crate::host::connections::{Conn, End, Listeners, Owner, SocketReading};

/// A connection is made, or a program waits for others to come.
const MADE: u32 = 5;
const WAITING: u32 = 2;

/// A reading of the connections of this PC.
#[derive(Default)]
pub struct SocketReader {
    /// The bytes every connection had at the reading before, by its two ends.
    before: HashMap<(SocketAddr, SocketAddr), (u64, u64)>,
    /// How many readings in a row could not read at all.
    bad: u32,
}

/// The least time between two readings, so a rate is never divided by zero.
const LEAST_ELAPSED: f64 = 1.0 / 1_000_000.0;

impl SocketReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// What the connections were doing. `elapsed` is since the reading before.
    pub fn read(&mut self, table: &ProcTable, elapsed: Duration) -> SocketReading {
        let mut ends: Vec<End> = Vec::new();
        let mut listeners = Listeners::default();
        let ok = read_family(4, table, &mut ends, &mut listeners)
            & read_family(6, table, &mut ends, &mut listeners);
        self.bad = if ok { 0 } else { self.bad.saturating_add(1) };
        add_rates(&mut ends, &mut self.before, elapsed);
        SocketReading::new(&ends, &listeners)
    }

    /// What went wrong, if the readings stay empty.
    pub fn problem(&self) -> Option<&'static str> {
        (self.bad > 2).then_some("The tables of the connections cannot be read.")
    }
}

/// Reads the connections of one family of addresses, 4 or 6, into the ends.
fn read_family(
    family: u32,
    table: &ProcTable,
    ends: &mut Vec<End>,
    listeners: &mut Listeners,
) -> bool {
    let Some(bytes) = table_of(family) else {
        return false;
    };
    let head = match family {
        4 => bytes.as_ptr() as *const MIB_TCPTABLE_OWNER_MODULE as *const u32,
        _ => bytes.as_ptr() as *const MIB_TCP6TABLE_OWNER_MODULE as *const u32,
    };
    let rows = unsafe { head.add(1) };
    let count = unsafe { *head as usize };
    let step = row_size(family);
    if count == 0 {
        return true;
    }
    if step
        .checked_mul(count)
        .is_none_or(|needed| needed > bytes.len() - 4)
    {
        // The table was read again for nothing: it may have been too short.
        return false;
    }
    for index in 0..count {
        let row = unsafe { rows.add(index * step) };
        match family {
            4 => {
                let row = unsafe { &*(row as *const MIB_TCPROW_OWNER_MODULE) };
                let local = SocketAddr::new(
                    Ipv4Addr::from(row.dwLocalAddr.swap_bytes()).into(),
                    port(row.dwLocalPort),
                );
                let remote = SocketAddr::new(
                    Ipv4Addr::from(row.dwRemoteAddr.swap_bytes()).into(),
                    port(row.dwRemotePort),
                );
                take_connection(
                    table,
                    row.dwState,
                    (local, remote),
                    row.dwOwningPid as i32,
                    ends,
                    listeners,
                    bytes_of_v4,
                );
            }
            _ => {
                let row = unsafe { &*(row as *const MIB_TCP6ROW_OWNER_MODULE) };
                let local = SocketAddr::new(
                    Ipv6Addr::from(row.ucLocalAddr).into(),
                    port(row.dwLocalPort),
                );
                let remote = SocketAddr::new(
                    Ipv6Addr::from(row.ucRemoteAddr).into(),
                    port(row.dwRemotePort),
                );
                take_connection(
                    table,
                    row.dwState,
                    (local, remote),
                    row.dwOwningPid as i32,
                    ends,
                    listeners,
                    bytes_of_v6,
                );
            }
        }
    }
    true
}

/// One row of the connections of this PC.
fn take_connection(
    table: &ProcTable,
    state: u32,
    ends_at: (SocketAddr, SocketAddr),
    pid: i32,
    ends: &mut Vec<End>,
    listeners: &mut Listeners,
    bytes: impl Fn(&(SocketAddr, SocketAddr)) -> Option<(u64, u64)>,
) {
    let owner = match table.get(&pid) {
        Some(stat) => Owner::Program(stat.id),
        None => Owner::Hidden,
    };
    if state == WAITING {
        listeners.add(ends_at.0);
        return;
    }
    if state != MADE {
        return;
    }
    let (local, remote) = ends_at;
    let (received, sent) = bytes(&(local, remote)).unwrap_or((0, 0));
    ends.push(End {
        conn: Conn {
            local,
            remote,
            // Windows does not hand over the number that the program holds the
            // connection by, and the owner is read directly instead.
            inode: 0,
            sent,
            received,
        },
        owner,
        received_per_s: 0.0,
        sent_per_s: 0.0,
    });
}

/// The bytes a connection made over IPv4 has had since it was made.
fn bytes_of_v4(connection: &(SocketAddr, SocketAddr)) -> Option<(u64, u64)> {
    let row = MIB_TCPROW_LH {
        Anonymous: MIB_TCPROW_LH_0 { dwState: MADE },
        dwLocalAddr: of_v4(connection.0),
        dwLocalPort: port_of(connection.0.port()),
        dwRemoteAddr: of_v4(connection.1),
        dwRemotePort: port_of(connection.1.port()),
    };
    let mut out = TCP_ESTATS_DATA_ROD_v0::default();
    let size = std::mem::size_of::<TCP_ESTATS_DATA_ROD_v0>() as u32;
    let done = unsafe {
        GetPerTcpConnectionEStats(
            &row,
            TcpConnectionEstatsData,
            std::ptr::null_mut(),
            0,
            0,
            std::ptr::null_mut(),
            0,
            0,
            std::ptr::addr_of_mut!(out) as *mut u8,
            1,
            size,
        )
    };
    if done != 0 {
        return None;
    }
    Some((out.DataBytesIn, out.DataBytesOut))
}

/// The same, for one made over IPv6.
fn bytes_of_v6(connection: &(SocketAddr, SocketAddr)) -> Option<(u64, u64)> {
    let row = MIB_TCP6ROW {
        State: MADE as _,
        LocalAddr: IN6_ADDR {
            u: IN6_ADDR_0 {
                Byte: of_v6(connection.0),
            },
        },
        dwLocalScopeId: 0,
        dwLocalPort: port_of(connection.0.port()),
        RemoteAddr: IN6_ADDR {
            u: IN6_ADDR_0 {
                Byte: of_v6(connection.1),
            },
        },
        dwRemoteScopeId: 0,
        dwRemotePort: port_of(connection.1.port()),
    };
    let mut out = TCP_ESTATS_DATA_ROD_v0::default();
    let size = std::mem::size_of::<TCP_ESTATS_DATA_ROD_v0>() as u32;
    let done = unsafe {
        GetPerTcp6ConnectionEStats(
            &row,
            TcpConnectionEstatsData,
            std::ptr::null_mut(),
            0,
            0,
            std::ptr::null_mut(),
            0,
            0,
            std::ptr::addr_of_mut!(out) as *mut u8,
            1,
            size,
        )
    };
    if done != 0 {
        return None;
    }
    Some((out.DataBytesIn, out.DataBytesOut))
}

/// The connections of one family of addresses, in two goes: once to ask the
/// size of the table, once to read it.
fn table_of(family: u32) -> Option<Vec<u8>> {
    let mut size = 0u32;
    let answer = unsafe {
        GetExtendedTcpTable(
            std::ptr::null_mut(),
            &mut size,
            0,
            family,
            TCP_TABLE_OWNER_MODULE_ALL,
            0,
        )
    };
    if answer != ERROR_INSUFFICIENT_BUFFER || size < 4 {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    let read = unsafe {
        GetExtendedTcpTable(
            bytes.as_mut_ptr() as *mut _,
            &mut size,
            0,
            family,
            TCP_TABLE_OWNER_MODULE_ALL,
            0,
        )
    };
    // The table may have grown between the two reads.
    if read != 0 || size as usize > bytes.len() {
        return None;
    }
    Some(bytes)
}

/// The size of one row of a table, in bytes.
fn row_size(family: u32) -> usize {
    match family {
        4 => std::mem::size_of::<MIB_TCPROW_OWNER_MODULE>(),
        _ => std::mem::size_of::<MIB_TCP6ROW_OWNER_MODULE>(),
    }
}

/// The bytes a connection had, turned into rates of a second.
fn add_rates(
    ends: &mut [End],
    before: &mut HashMap<(SocketAddr, SocketAddr), (u64, u64)>,
    elapsed: Duration,
) {
    let mut now = HashMap::new();
    for end in ends {
        let ends_at = (end.conn.local, end.conn.remote);
        now.insert(ends_at, (end.conn.received, end.conn.sent));
        if elapsed.is_zero() {
            continue;
        }
        if let Some(&past) = before.get(&ends_at) {
            let passed = elapsed.as_secs_f64().max(LEAST_ELAPSED);
            end.received_per_s = end.conn.received.saturating_sub(past.0) as f64 / passed;
            end.sent_per_s = end.conn.sent.saturating_sub(past.1) as f64 / passed;
        }
    }
    *before = now;
}

/// An address as one number, its bytes turned the right way round.
fn of_v4(address: SocketAddr) -> u32 {
    match address.ip() {
        std::net::IpAddr::V4(ip) => u32::from(ip).swap_bytes(),
        _ => 0,
    }
}

/// An address as its bytes, which the tables keep in order.
fn of_v6(address: SocketAddr) -> [u8; 16] {
    match address.ip() {
        std::net::IpAddr::V6(ip) => ip.octets(),
        _ => [0; 16],
    }
}

/// A port as the tables hold it, whole bytes swapped.
fn port_of(value: u16) -> u32 {
    (value.rotate_left(8)) as u32
}

/// A port as it is held in a row, back the right way round.
fn port(value: u32) -> u16 {
    (((value & 0xff) << 8) | ((value >> 8) & 0xff)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_and_addresses_turn_the_right_way_round() {
        let from = SocketAddr::new(Ipv4Addr::new(127, 0, 0, 1).into(), 8795);
        assert_eq!(of_v4(from).swap_bytes(), 0x7f00_0001);
        assert_eq!(port(port_of(8795u16)), 8795);
        assert_eq!(of_v6(from), [0u8; 16]);
    }

    #[test]
    fn a_reading_of_an_unreadable_table_is_honest() {
        let mut reader = SocketReader::new();
        // The tables come out of the system; on Wine they may not, and then
        // nothing is made of them.
        let reading = reader.read(&ProcTable::new(), Duration::from_secs(1));
        let _ = reading;
    }
}
