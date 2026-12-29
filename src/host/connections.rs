//! What the connections of this PC say, whatever system they were read from.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use super::ProcId;

/// One end of an established TCP connection.
///
/// It has no `Debug`, so that its addresses cannot end up in a log line.
#[derive(Clone)]
pub struct Conn {
    pub local: SocketAddr,
    pub remote: SocketAddr,
    /// The number that programs hold the socket by. 0 until a program accepts
    /// the connection.
    pub inode: u64,
    /// Bytes since the connection was opened.
    pub sent: u64,
    pub received: u64,
}

/// Where programs on this PC accept connections.
///
/// It has no `Debug`, for the same reason as `Conn`.
#[derive(Default)]
pub(crate) struct Listeners(HashSet<SocketAddr>);

impl Listeners {
    pub(crate) fn add(&mut self, address: SocketAddr) {
        self.0.insert(plain(address));
    }

    /// Whether a program accepts connections at this address of this PC,
    /// which is in its plain form. One that listens on every address does, but
    /// `0.0.0.0` stands for IPv4 only. `::` usually takes both.
    pub(crate) fn has(&self, address: SocketAddr) -> bool {
        let at = |ip: IpAddr| self.0.contains(&SocketAddr::new(ip, address.port()));
        let every_v4 = address.is_ipv4() && at(Ipv4Addr::UNSPECIFIED.into());
        at(address.ip()) || every_v4 || at(Ipv6Addr::UNSPECIFIED.into())
    }
}

/// What is known about the program at one end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    Program(ProcId),
    /// Looked for, but no program that can be seen has it.
    Hidden,
    /// Not looked for yet, so it may still turn out to be a visible program.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Unknown,
}

/// One end of a connection, with its owner and its rates in bytes per second.
pub(crate) struct End {
    pub conn: Conn,
    pub owner: Owner,
    pub received_per_s: f64,
    pub sent_per_s: f64,
}

/// What the connections were doing at one moment.
#[derive(Debug, Default)]
pub struct SocketReading {
    /// Internet traffic by program: PID, connections, and bytes received and
    /// sent per second. The row without a PID holds the connections whose
    /// owner is hidden or not looked up yet.
    pub traffic: Vec<(Option<i32>, u32, f64, f64)>,
    pub links: Links,
}

impl SocketReading {
    pub(crate) fn new(ends: &[End], listeners: &Listeners) -> Self {
        let by_address: HashMap<_, _> = ends
            .iter()
            .map(|end| (addresses(&end.conn), end.owner))
            .collect();
        let mut rows = BTreeMap::new();
        let mut links = Links::default();
        for end in ends {
            let (local, remote) = addresses(&end.conn);
            let id = match end.owner {
                Owner::Program(id) => Some(id),
                Owner::Hidden | Owner::Unknown => None,
            };
            // The other end of a connection within this PC has the same two
            // addresses, the other way round.
            if let Some(&owner) = by_address.get(&(remote, local)) {
                // Only the end that connected is a client of the other one.
                let to_server = listeners.has(remote) && !listeners.has(local);
                if let Some(id) = id.filter(|_| to_server) {
                    let port = remote.port();
                    links.servers.entry(id).or_default().push((owner, port));
                }
            } else if !is_private(remote.ip()) {
                let row = rows.entry(id.map(|id| id.pid)).or_insert((0, 0.0, 0.0));
                row.0 += 1;
                row.1 += end.received_per_s;
                row.2 += end.sent_per_s;
            }
        }
        let traffic = rows
            .into_iter()
            .map(|(pid, (count, received, sent))| (pid, count, received, sent))
            .collect();
        Self { traffic, links }
    }
}

/// Which programs on this PC are connected to a server on this PC.
///
/// The server is the end whose address and port a program accepts connections
/// at. Connections where that is true of neither end, or of both, are left out.
///
/// Links can be older than the table of programs they are used with, so they
/// keep the start time of both programs. A later one with the same PID has none.
///
/// Known limit: a server that has stopped accepting connections loses its
/// links, even if old connections to it are still open.
#[derive(Debug, Default)]
pub struct Links {
    /// The owner and the port of every server, by client.
    servers: HashMap<ProcId, Vec<(Owner, u16)>>,
}

impl Links {
    /// Whether `client` has connected to one of `servers`, or to a program that
    /// cannot be seen and accepts connections at `port`. A server does not talk
    /// to its clients in this sense.
    pub fn talks_to(&self, client: ProcId, servers: &HashSet<ProcId>, port: Option<u16>) -> bool {
        let mut found = self.servers.get(&client).into_iter().flatten();
        found.any(|&(owner, server_port)| match owner {
            Owner::Program(id) => servers.contains(&id),
            Owner::Hidden => port == Some(server_port),
            Owner::Unknown => false,
        })
    }

    /// Restrict the search to actual clients, even on a busy desktop.
    pub(crate) fn clients_of(
        &self,
        id: ProcId,
        hidden_port: Option<u16>,
        router: Option<ProcId>,
    ) -> impl Iterator<Item = ProcId> + '_ {
        self.servers.iter().filter_map(move |(&client, ends)| {
            ends.iter()
                .any(|&(owner, port)| match owner {
                    Owner::Program(server) => {
                        server == id
                            || (Some(server) == router && port == crate::gpu::models::BASALT_PORT)
                    }
                    Owner::Hidden => Some(port) == hidden_port,
                    Owner::Unknown => false,
                })
                .then_some(client)
        })
    }

    /// Every client with the server it has connected to, if both can be seen.
    pub(crate) fn programs(&self) -> impl Iterator<Item = (ProcId, ProcId)> {
        self.servers.iter().flat_map(|(&client, servers)| {
            servers.iter().filter_map(move |&(owner, _)| match owner {
                Owner::Program(server) => Some((client, server)),
                Owner::Hidden | Owner::Unknown => None,
            })
        })
    }
}

#[cfg(test)]
impl Links {
    /// Made-up connections: client, server and the port it listens on. A server
    /// that is `None` has a hidden owner. All programs started at tick 1.
    pub(crate) fn made_up(connections: &[(i32, Option<i32>, u16)]) -> Self {
        let mut listeners = Listeners::default();
        let mut ends = Vec::new();
        for (number, &(client, server, port)) in (1..).zip(connections) {
            let at = |port| SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
            let (from, to) = (at(40_000 + number), at(port));
            listeners.add(to);
            let program = |pid| Owner::Program(ProcId { pid, start: 1 });
            let server = server.map_or(Owner::Hidden, program);
            for (local, remote, owner) in [(from, to, program(client)), (to, from, server)] {
                ends.push(End {
                    conn: Conn {
                        local,
                        remote,
                        inode: 1,
                        sent: 0,
                        received: 0,
                    },
                    owner,
                    received_per_s: 0.0,
                    sent_per_s: 0.0,
                });
            }
        }
        SocketReading::new(&ends, &listeners).links
    }
}

/// Whether an address belongs to this PC or a private network, not to the
/// internet.
pub fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            // 100.64/10 is what providers and private tunnels share out.
            let shared = first == 100 && second & 0xc0 == 64;
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared
        }
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// The local and the remote address, with IPv4 addresses in their plain form.
fn addresses(conn: &Conn) -> (SocketAddr, SocketAddr) {
    (plain(conn.local), plain(conn.remote))
}

/// An IPv4 address that is written as an IPv6 one, in its plain form.
fn plain(address: SocketAddr) -> SocketAddr {
    SocketAddr::new(address.ip().to_canonical(), address.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: u16 = 8080;

    /// The program with this PID, which started at tick 1.
    fn id(pid: i32) -> ProcId {
        ProcId { pid, start: 1 }
    }

    fn program(pid: i32) -> Owner {
        Owner::Program(id(pid))
    }

    /// One end of a connection, without traffic.
    fn end(local: &str, remote: &str, owner: Owner) -> End {
        End {
            conn: Conn {
                local: local.parse().unwrap(),
                remote: remote.parse().unwrap(),
                inode: 1,
                sent: 0,
                received: 0,
            },
            owner,
            received_per_s: 0.0,
            sent_per_s: 0.0,
        }
    }

    /// Both ends of a connection from program 10 to port 8080 on this PC.
    fn pair(server: Owner) -> [End; 2] {
        [
            end("127.0.0.1:5000", "127.0.0.1:8080", program(10)),
            end("127.0.0.1:8080", "127.0.0.1:5000", server),
        ]
    }

    fn listeners(addresses: &[&str]) -> Listeners {
        let mut listeners = Listeners::default();
        for address in addresses {
            listeners.add(address.parse().unwrap());
        }
        listeners
    }

    /// The links between these ends, with a server that accepts IPv4 on port 8080.
    fn links(ends: &[End]) -> Links {
        links_at(ends, &["0.0.0.0:8080"])
    }

    fn links_at(ends: &[End], listening: &[&str]) -> Links {
        SocketReading::new(ends, &listeners(listening)).links
    }

    /// Whether the client in `pair` talks to the server, and the other way round.
    fn both_ways(listening: &[&str]) -> (bool, bool) {
        let links = links_at(&pair(program(20)), listening);
        let talks = |client, server| links.talks_to(id(client), &HashSet::from([id(server)]), None);
        (talks(10, 20), talks(20, 10))
    }

    #[test]
    fn private_ranges() {
        for ip in [
            "127.0.0.1",
            "127.255.255.255",
            "10.0.0.0",
            "10.255.255.255",
            "172.16.0.0",
            "172.31.255.255",
            "192.168.0.0",
            "192.168.255.255",
            "169.254.0.0",
            "169.254.255.255",
            "100.64.0.0",
            "100.127.255.255",
            "::1",
            "fc00::",
            "fdff:ffff::1",
            "fe80::1",
            "febf::1",
            "::ffff:127.0.0.1",
            "::ffff:10.1.2.3",
            "::ffff:100.64.0.1",
        ] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "9.255.255.255",
            "11.0.0.0",
            "126.255.255.255",
            "128.0.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "192.167.255.255",
            "192.169.0.0",
            "169.253.255.255",
            "169.255.0.0",
            "100.63.255.255",
            "100.128.0.0",
            "::ffff:8.8.8.8",
            "2001:4860:4860::8888",
            "fbff::1",
            "fe00::1",
            "fec0::1",
        ] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn a_link_joins_the_client_to_the_server() {
        let links = links(&pair(program(20)));
        assert!(links.talks_to(id(10), &HashSet::from([id(20)]), None));
        assert!(links.talks_to(id(10), &HashSet::from([id(19), id(20)]), Some(PORT)));
        assert!(!links.talks_to(id(10), &HashSet::from([id(21)]), None));
        assert!(!links.talks_to(id(11), &HashSet::from([id(20)]), None));
        assert!(!links.talks_to(id(10), &HashSet::new(), None));
    }

    #[test]
    fn both_ends_must_be_on_this_pc() {
        let [client, server] = pair(program(20));
        assert!(!links(&[client]).talks_to(id(10), &HashSet::from([id(20)]), Some(PORT)));
        // The same server, but talking to another client.
        let other = end("127.0.0.1:8080", "127.0.0.1:5001", server.owner);
        let [client, _] = pair(program(20));
        assert!(!links(&[client, other]).talks_to(id(10), &HashSet::from([id(20)]), Some(PORT)));
    }

    #[test]
    fn a_later_program_with_the_same_pid_has_no_link() {
        let links = links(&pair(program(20)));
        let later = |pid| ProcId { pid, start: 2 };
        assert!(links.talks_to(id(10), &HashSet::from([id(20)]), None));
        assert!(!links.talks_to(id(10), &HashSet::from([later(20)]), None));
        assert!(!links.talks_to(later(10), &HashSet::from([id(20)]), None));
    }

    #[test]
    fn a_server_does_not_talk_to_its_client() {
        assert_eq!(both_ways(&["127.0.0.1:8080"]), (true, false));
        // The program that was asked about is the one that opened the connection,
        // as a browser does that shows a page from this PC.
        assert_eq!(both_ways(&["127.0.0.1:5000"]), (false, true));
    }

    #[test]
    fn a_wildcard_listener_takes_every_local_address() {
        for wildcard in ["0.0.0.0:8080", "[::]:8080", "[::ffff:0.0.0.0]:8080"] {
            assert_eq!(both_ways(&[wildcard]), (true, false), "{wildcard}");
        }
        let ends = [
            end("[::1]:5000", "[::1]:8080", program(10)),
            end("[::1]:8080", "[::1]:5000", program(20)),
        ];
        let talks = |listening| {
            links_at(&ends, &[listening]).talks_to(id(10), &HashSet::from([id(20)]), Some(PORT))
        };
        assert!(talks("[::]:8080"));
        // This one takes IPv4 only.
        assert!(!talks("0.0.0.0:8080"));
    }

    #[test]
    fn two_servers_may_share_a_port_on_different_addresses() {
        // One listens on 127.0.0.1 only, and the other on every address.
        let mut ends = Vec::new();
        for (address, client, server) in [("127.0.0.1", 10, 20), ("192.168.1.5", 11, 30)] {
            let (from, to) = (format!("{address}:5000"), format!("{address}:8080"));
            ends.push(end(&from, &to, program(client)));
            ends.push(end(&to, &from, program(server)));
        }
        let links = links_at(&ends, &["127.0.0.1:8080", "0.0.0.0:8080"]);
        for (client, server, linked) in [
            (10, 20, true),
            (10, 30, false),
            (11, 20, false),
            (11, 30, true),
        ] {
            let talks = links.talks_to(id(client), &HashSet::from([id(server)]), None);
            assert_eq!(talks, linked, "{client} to {server}");
        }
    }

    #[test]
    fn without_a_clear_server_there_is_no_link() {
        // Nobody listens, only others do, or both ends seem to.
        for listening in [
            &[][..],
            &[
                "127.0.0.2:8080",
                "127.0.0.1:8081",
                "0.0.0.0:80",
                "[::1]:8080",
            ],
            &["127.0.0.1:8080", "127.0.0.1:5000"],
            &["0.0.0.0:8080", "[::]:5000"],
        ] {
            assert_eq!(both_ways(listening), (false, false), "{listening:?}");
        }
    }

    #[test]
    fn any_local_address_links() {
        for (client, server) in [
            ("192.168.1.5:5000", "192.168.1.5:8080"),
            ("127.0.0.1:5000", "127.0.1.1:8080"),
            ("[::1]:5000", "[::1]:8080"),
            ("[fe80::1]:5000", "[fe80::1]:8080"),
        ] {
            let ends = [
                end(client, server, program(10)),
                end(server, client, program(20)),
            ];
            let linked =
                links_at(&ends, &[server]).talks_to(id(10), &HashSet::from([id(20)]), None);
            assert!(linked, "{client}");
        }
    }

    #[test]
    fn mapped_addresses_link_to_plain_ones() {
        let ends = [
            end("127.0.0.1:5000", "127.0.0.1:8080", program(10)),
            end(
                "[::ffff:127.0.0.1]:8080",
                "[::ffff:127.0.0.1]:5000",
                program(20),
            ),
        ];
        for listening in ["127.0.0.1:8080", "[::ffff:127.0.0.1]:8080"] {
            let links = links_at(&ends, &[listening]);
            assert!(links.talks_to(id(10), &HashSet::from([id(20)]), None));
        }
    }

    #[test]
    fn a_hidden_server_matches_by_its_port() {
        let links = links(&pair(Owner::Hidden));
        assert!(links.talks_to(id(10), &HashSet::new(), Some(PORT)));
        assert!(!links.talks_to(id(10), &HashSet::new(), Some(PORT + 1)));
        assert!(!links.talks_to(id(10), &HashSet::new(), None));
        // The port of the client's own end does not count.
        assert!(!links.talks_to(id(10), &HashSet::new(), Some(5000)));
        // Nor does a hidden program that does not listen there.
        let links = links_at(&pair(Owner::Hidden), &["127.0.0.1:5000"]);
        assert!(!links.talks_to(id(10), &HashSet::new(), Some(PORT)));
    }

    #[test]
    fn a_visible_program_never_matches_by_port() {
        let links = links(&pair(program(30)));
        assert!(!links.talks_to(id(10), &HashSet::from([id(20)]), Some(PORT)));
    }

    #[test]
    fn an_owner_not_looked_up_yet_never_matches_by_port() {
        let links = links(&pair(Owner::Unknown));
        assert!(!links.talks_to(id(10), &HashSet::from([id(20)]), Some(PORT)));
    }

    #[test]
    fn traffic_adds_up_per_program() {
        let internet = |local: &str, remote: &str, owner, received, sent| End {
            received_per_s: received,
            sent_per_s: sent,
            ..end(local, remote, owner)
        };
        let ends = [
            internet("10.0.0.2:1", "8.8.8.8:443", program(10), 100.0, 10.0),
            internet(
                "[2001:db8::2]:2",
                "[2001:4860:4860::8888]:443",
                program(10),
                50.0,
                5.0,
            ),
            internet("10.0.0.2:3", "8.8.8.8:443", Owner::Hidden, 7.0, 1.0),
            internet("10.0.0.2:4", "8.8.8.8:443", Owner::Unknown, 3.0, 1.0),
            internet("10.0.0.2:5", "10.0.0.3:22", program(10), 900.0, 90.0),
            internet(
                "[::ffff:10.0.0.2]:6",
                "[::ffff:10.0.0.3]:22",
                program(10),
                900.0,
                90.0,
            ),
        ];
        assert_eq!(
            SocketReading::new(&ends, &Listeners::default()).traffic,
            [(None, 2, 10.0, 2.0), (Some(10), 2, 150.0, 15.0)]
        );
    }

    #[test]
    fn a_local_pair_over_a_public_address_is_a_link_and_not_traffic() {
        let (client, server) = ("[2001:4860::5]:5000", "[2001:4860::5]:8080");
        let ends = [
            end(client, server, program(10)),
            end(server, client, program(20)),
            end("[2001:4860::5]:6000", "[2001:4860::6]:443", program(10)),
        ];
        // Which end is the server, if any, makes no difference to the traffic.
        for (listening, linked) in [(&[server][..], true), (&[client], false), (&[], false)] {
            let reading = SocketReading::new(&ends, &listeners(listening));
            let talks = reading
                .links
                .talks_to(id(10), &HashSet::from([id(20)]), None);
            assert_eq!(talks, linked);
            assert_eq!(reading.traffic, [(Some(10), 1, 0.0, 0.0)]);
        }
    }

    #[test]
    fn output_shows_no_address() {
        let reading = SocketReading::new(&pair(program(20)), &listeners(&["127.0.0.1:8080"]));
        assert!(!format!("{reading:?}").contains("127.0.0.1"));
    }
}
