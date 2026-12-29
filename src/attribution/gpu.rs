//! Decides who causes the load on the graphics cards.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::iter;
use std::time::{Duration, Instant};

use super::owner::{above, is_in};
use crate::gpu::{GpuCard, GpuProgram};
use crate::host::{Links, ProcId, ProcStat, ProcTable};
use crate::model::{Confidence, GpuUse, Owner, SessionKey};

/// How long a session counts as asking after it was last seen connected. Many
/// open a new connection for every question.
const ASKING: Duration = Duration::from_secs(6);

/// A program below both of these is left out.
const MIN_LOAD: f32 = 0.01;
const MIN_MEMORY: u64 = 100_000_000;

/// The one server whose helpers are known to do its work: Ollama starts a runner
/// for each model, and only the runner is on the card.
const OLLAMA: &str = "ollama";
/// The port of an Ollama server, by which it is known if it runs as another
/// user, whose sockets are hidden.
const OLLAMA_PORT: u16 = 11434;

/// Decides who uses a card, and remembers who asked its model servers.
///
/// A model server does the work, but a session asked for it. That session is
/// found by its connection to the program on the card, or to the Ollama server
/// that started that program. No other program above counts: a desktop or a
/// launcher can accept connections too, and looks the same as a server that
/// hands its work to a helper, but has nothing to do with what it started.
///
/// Known limits:
/// - A server other than Ollama or the local Basalt router that works through a helper program is not
///   recognised by the connections to it. The helper's use is `Unknown`, or
///   `Certain` if a session started it, even if another session asks.
/// - A server in a container with a network of its own cannot be linked to a
///   session either.
/// - A connection says who can ask, not who does. A session that only keeps one
///   open counts as asking.
/// - A browser that a session controls through its debugging port counts as used
///   by that session, including the user's own tabs.
/// - With an Ollama server of another user on port 11434, a program that the
///   user's own `ollama` command started, or a second Ollama of theirs, is taken
///   for that server. A session that asks the one counts as asking the other.
/// - The links can be 2 s old, so a session can count as asking for up to 8 s
///   after it disconnected.
#[derive(Default)]
pub struct GpuAskers {
    pub(crate) qwen: HashSet<ProcId>,
    /// When each session was last seen connected, by the program it was
    /// connected to.
    seen: HashMap<ProcId, HashMap<SessionKey, Instant>>,
}

impl GpuAskers {
    /// Who uses this card, one row per owner and how sure that is. `inferred`
    /// has the programs whose session is not certain. `now` must not go back
    /// from one call to the next.
    pub fn users(
        &mut self,
        card: &GpuCard,
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        inferred: &HashSet<i32>,
        links: &Links,
        now: Instant,
    ) -> Vec<GpuUse> {
        self.forget(table, now);
        let mut users: Vec<GpuUse> = Vec::new();
        for program in card.programs.iter().filter(|program| !is_idle(program)) {
            // It ended, or it cannot be seen.
            let Some((stat, owner)) = table.get(&program.pid).zip(owners.get(&program.pid)) else {
                continue;
            };
            let qwen = self.qwen.contains(&stat.id);
            let label;
            let owner = if (qwen || stat.name == "basalt") && matches!(owner, Owner::Program(_)) {
                label = Owner::Program(if qwen { "Qwen 4" } else { "basalt" }.into());
                &label
            } else {
                owner
            };
            let server = server(table, owners, stat);
            self.look(&server, table, owners, links, now);
            let askers = self.askers(&server);
            let mut new = GpuUse {
                load: program.load,
                memory_bytes: program.memory,
                ..who(owner, inferred.contains(&program.pid), &server, askers)
            };
            if qwen && matches!(owner, Owner::Session(_)) {
                new.through = Some("Qwen 4".into());
            }
            match users.iter_mut().find(|user| is_same_row(user, &new)) {
                Some(user) => {
                    user.load += new.load;
                    user.memory_bytes += new.memory_bytes;
                }
                None => users.push(new),
            }
        }
        // The driver measures programs and the card over different times.
        for user in &mut users {
            user.load = user.load.min(card.load);
        }
        users
    }

    /// Drops the servers that ended, and the sessions seen too long ago.
    fn forget(&mut self, table: &ProcTable, now: Instant) {
        self.seen.retain(|id, sessions| {
            sessions.retain(|_, &mut at| now.saturating_duration_since(at) <= ASKING);
            is_in(table, id) && !sessions.is_empty()
        });
    }

    /// Notes which sessions are connected to each program of a server now.
    fn look(
        &mut self,
        server: &[&ProcStat],
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        links: &Links,
        now: Instant,
    ) {
        for asked in server {
            // Keep connections keyed by worker so a model switch clears them.
            let router = (asked.name == "basalt")
                .then(|| table.get(&asked.ppid))
                .flatten()
                .filter(|p| {
                    matches!(p.name.as_str(), "python" | "python3") && session(owners, p).is_none()
                })
                .map(|p| p.id);
            let port = (asked.name == OLLAMA).then_some(OLLAMA_PORT);
            for client in links.clients_of(asked.id, port, router) {
                if is_in(table, &client)
                    && let Some(Owner::Session(key)) = owners.get(&client.pid)
                {
                    let seen = self.seen.entry(asked.id).or_default();
                    seen.insert(key.clone(), now);
                }
            }
        }
    }

    /// The sessions seen connected to any program of this server a short time
    /// ago, in a stable order.
    fn askers(&self, server: &[&ProcStat]) -> BTreeSet<SessionKey> {
        let seen = server.iter().filter_map(|stat| self.seen.get(&stat.id));
        seen.flat_map(HashMap::keys).cloned().collect()
    }
}

/// The program on the card, and the Ollama server right above it, if any. One
/// that belongs to another session is left out.
fn server<'a>(
    table: &'a ProcTable,
    owners: &HashMap<i32, Owner>,
    on_card: &'a ProcStat,
) -> Vec<&'a ProcStat> {
    let own = session(owners, on_card);
    let belongs = |up: &&ProcStat| {
        let owner = session(owners, up);
        up.name == OLLAMA && (owner.is_none() || owner == own)
    };
    let above = above(table, on_card).take_while(belongs);
    iter::once(on_card).chain(above).collect()
}

/// Whose use this is, without any load or memory yet. `is_inferred` says that
/// the owner's session is not certain.
fn who(
    owner: &Owner,
    is_inferred: bool,
    server: &[&ProcStat],
    mut askers: BTreeSet<SessionKey>,
) -> GpuUse {
    let (owner, confidence, through) = match owner {
        Owner::Session(own) => {
            askers.insert(own.clone());
            if askers.len() == 1 {
                askers.clear();
                (owner.clone(), sureness(is_inferred), None)
            } else {
                let program = Owner::Program(top(server).name.clone());
                (program, Confidence::Shared, None)
            }
        }
        Owner::Program(_) if askers.is_empty() => (owner.clone(), Confidence::Unknown, None),
        Owner::Program(name) if askers.len() == 1 => {
            let asker = askers.pop_first().map_or(owner.clone(), Owner::Session);
            (asker, Confidence::Likely, Some(name.clone()))
        }
        Owner::Program(_) => (owner.clone(), Confidence::Shared, None),
    };
    GpuUse {
        owner,
        confidence,
        through,
        shared_with: askers.into_iter().collect(),
        load: 0.0,
        memory_bytes: 0,
    }
}

/// How sure it is that the load of a session's program is that session's.
pub(crate) fn sureness(is_inferred: bool) -> Confidence {
    if is_inferred {
        Confidence::Likely
    } else {
        Confidence::Certain
    }
}

/// The topmost program of a server, which always has at least one.
fn top<'a>(server: &[&'a ProcStat]) -> &'a ProcStat {
    server[server.len() - 1]
}

fn is_idle(program: &GpuProgram) -> bool {
    program.load < MIN_LOAD && program.memory < MIN_MEMORY
}

fn is_same_row(one: &GpuUse, other: &GpuUse) -> bool {
    one.owner == other.owner
        && one.confidence == other.confidence
        && one.through == other.through
        && one.shared_with == other.shared_with
}

/// The session a program belongs to, if any.
fn session<'a>(owners: &'a HashMap<i32, Owner>, stat: &ProcStat) -> Option<&'a SessionKey> {
    match owners.get(&stat.id.pid)? {
        Owner::Session(key) => Some(key),
        Owner::Program(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentKind;

    const MB: u64 = 1_000_000;
    const SERVER: i32 = 50;

    fn key(id: &str) -> SessionKey {
        SessionKey {
            agent: AgentKind::Claude,
            id: id.to_string(),
        }
    }

    fn session(id: &str) -> Owner {
        Owner::Session(key(id))
    }

    fn program(name: &str) -> Owner {
        Owner::Program(name.to_string())
    }

    /// A made-up PC. Programs 10, 20 and 30 belong to the sessions a, b and c.
    struct Pc {
        table: ProcTable,
        owners: HashMap<i32, Owner>,
        inferred: HashSet<i32>,
        askers: GpuAskers,
        start: Instant,
    }

    impl Pc {
        fn new() -> Self {
            let mut pc = Self {
                table: ProcTable::new(),
                owners: HashMap::new(),
                inferred: HashSet::new(),
                askers: GpuAskers::default(),
                start: Instant::now(),
            };
            for (pid, id) in [(10, "a"), (20, "b"), (30, "c")] {
                pc.add(pid, 1, "curl", session(id));
            }
            pc
        }

        /// With an Ollama server as program 50, which a service manager started.
        fn with_ollama() -> Self {
            let mut pc = Self::new();
            pc.add(SERVER, 1, "ollama", program("ollama"));
            pc
        }

        fn add(&mut self, pid: i32, ppid: i32, name: &str, owner: Owner) {
            let stat = ProcStat {
                id: ProcId { pid, start: 1 },
                ppid,
                name: name.to_string(),
                own_ticks: 0,
                child_ticks: 0,
                last_cpu: 0,
            };
            self.table.insert(pid, stat);
            self.owners.insert(pid, owner);
        }

        fn remove(&mut self, pid: i32) {
            self.table.remove(&pid);
            self.owners.remove(&pid);
        }

        /// The users of a card, this many seconds after the start.
        fn read(&mut self, card: &GpuCard, links: &Links, seconds: f32) -> Vec<GpuUse> {
            let now = self.start + Duration::from_secs_f32(seconds);
            self.askers
                .users(card, &self.table, &self.owners, &self.inferred, links, now)
        }

        /// The one user of a card with only this program on it, while these
        /// clients are connected to these servers.
        fn user(&mut self, on_card: i32, talking: &[(i32, i32)], seconds: f32) -> Found {
            let links: Vec<_> = talking
                .iter()
                .map(|&(client, server)| (client, Some(server), 8080 + server as u16))
                .collect();
            self.user_of(on_card, &links, seconds)
        }

        fn user_of(
            &mut self,
            on_card: i32,
            links: &[(i32, Option<i32>, u16)],
            seconds: f32,
        ) -> Found {
            let card = card(&[(on_card, 0.5, 500 * MB)]);
            let mut users = self.read(&card, &Links::made_up(links), seconds);
            assert_eq!(users.len(), 1);
            let user = users.remove(0);
            assert_eq!((user.load, user.memory_bytes), (0.5, 500 * MB));
            (user.owner, user.confidence, user.through, user.shared_with)
        }
    }

    type Found = (Owner, Confidence, Option<String>, Vec<SessionKey>);

    #[test]
    fn basalt_router_connects_a_session_only_on_its_model_port() {
        let mut pc = Pc::new();
        pc.add(50, 1, "python", program("python"));
        pc.add(51, 50, "basalt", program("python"));
        assert_eq!(
            pc.user_of(51, &[(10, Some(50), 8000)], 0.),
            unknown("basalt")
        );
        pc.askers.qwen.insert(pc.table[&51].id);
        assert_eq!(pc.user(51, &[], 0.), unknown("Qwen 4"));
        assert_eq!(
            pc.user_of(51, &[(10, Some(50), 18088)], 1.),
            likely("a", "Qwen 4")
        );
        assert_eq!(
            pc.user_of(51, &[(20, Some(50), 18088)], 2.),
            shared("Qwen 4", &["a", "b"])
        );
    }

    #[test]
    fn qwen_label_survives_direct_and_ollama_connections() {
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "llama-server", program("ollama"));
        pc.askers.qwen.insert(pc.table[&51].id);
        assert_eq!(pc.user(51, &[(10, SERVER)], 0.), likely("a", "Qwen 4"));
        pc.add(52, 1, "llama-server", program("llama-server"));
        pc.askers.qwen.insert(pc.table[&52].id);
        assert_eq!(pc.user(52, &[], 0.), unknown("Qwen 4"));
        assert_eq!(pc.user(52, &[(20, 52)], 1.), likely("b", "Qwen 4"));
    }

    fn certain(id: &str) -> Found {
        (session(id), Confidence::Certain, None, Vec::new())
    }

    fn likely(id: &str, through: &str) -> Found {
        let through = Some(through.to_string());
        (session(id), Confidence::Likely, through, Vec::new())
    }

    fn shared(name: &str, ids: &[&str]) -> Found {
        let with = ids.iter().map(|id| key(id)).collect();
        (program(name), Confidence::Shared, None, with)
    }

    fn unknown(name: &str) -> Found {
        (program(name), Confidence::Unknown, None, Vec::new())
    }

    /// A card that is 90% busy, with these programs: PID, load and memory.
    fn card(programs: &[(i32, f32, u64)]) -> GpuCard {
        let program = |&(pid, load, memory)| GpuProgram { pid, load, memory };
        GpuCard {
            name: "Made-up card".to_string(),
            load: 0.9,
            memory_used: 4000 * MB,
            memory_total: 8000 * MB,
            temperature_c: None,
            watts: None,
            programs: programs.iter().map(program).collect(),
        }
    }

    // ---- Who asked ----

    #[test]
    fn own_program_is_certain() {
        assert_eq!(Pc::new().user(10, &[], 0.0), certain("a"));
        // Its own programs may be connected to it.
        let mut pc = Pc::new();
        pc.add(11, 1, "python", session("a"));
        assert_eq!(pc.user(11, &[(10, 11)], 0.0), certain("a"));
    }

    #[test]
    fn own_program_whose_session_is_inferred_is_likely() {
        let mut pc = Pc::new();
        pc.inferred.insert(10);
        let likely = (session("a"), Confidence::Likely, None, Vec::new());
        assert_eq!(pc.user(10, &[], 0.0), likely);
        pc.add(11, 1, "python", session("a"));
        assert_eq!(pc.user(11, &[], 0.0), certain("a"));
        // While another session asks, it is shared as ever.
        assert_eq!(pc.user(10, &[(20, 10)], 1.0), shared("curl", &["a", "b"]));
    }

    #[test]
    fn own_server_that_another_session_asks_is_shared() {
        let mut pc = Pc::new();
        pc.add(40, 1, "ollama", session("b"));
        pc.add(41, 40, "llama-server", session("b"));
        assert_eq!(pc.user(41, &[], 0.0), certain("b"));
        // The one it belongs to is listed, whether it is connected or not.
        assert_eq!(pc.user(41, &[(10, 40)], 1.0), shared("ollama", &["a", "b"]));
        assert_eq!(
            pc.user(41, &[(10, 40), (20, 40)], 2.0),
            shared("ollama", &["a", "b"])
        );
        assert_eq!(pc.user(41, &[], 9.0), certain("b"));
    }

    #[test]
    fn own_program_that_another_session_asks_is_shared() {
        let mut pc = Pc::new();
        pc.add(40, 1, "vllm", session("b"));
        assert_eq!(pc.user(40, &[], 0.0), certain("b"));
        assert_eq!(pc.user(40, &[(10, 40)], 1.0), shared("vllm", &["a", "b"]));
    }

    #[test]
    fn one_connected_session_is_likely() {
        let mut pc = Pc::with_ollama();
        assert_eq!(pc.user(SERVER, &[(10, SERVER)], 0.0), likely("a", "ollama"));
    }

    #[test]
    fn any_program_of_a_session_may_ask() {
        let mut pc = Pc::with_ollama();
        pc.add(11, 10, "python", session("a"));
        let talking = [(11, SERVER), (10, SERVER)];
        assert_eq!(pc.user(SERVER, &talking[..1], 0.0), likely("a", "ollama"));
        assert_eq!(pc.user(SERVER, &talking, 0.0), likely("a", "ollama"));
    }

    #[test]
    fn two_connected_sessions_are_shared() {
        let mut pc = Pc::with_ollama();
        let talking = [(30, SERVER), (20, SERVER), (10, SERVER)];
        let user = pc.user(SERVER, &talking[1..], 0.0);
        assert_eq!(user, shared("ollama", &["a", "b"]));
        let user = pc.user(SERVER, &talking, 0.0);
        assert_eq!(user, shared("ollama", &["a", "b", "c"]));
    }

    #[test]
    fn nobody_connected_is_unknown() {
        let mut pc = Pc::with_ollama();
        assert_eq!(pc.user(SERVER, &[], 0.0), unknown("ollama"));
        // The user's own program asks, not a session.
        pc.add(60, 1, "firefox", program("firefox"));
        let user = pc.user(SERVER, &[(60, SERVER)], 0.0);
        assert_eq!(user, unknown("ollama"));
    }

    #[test]
    fn a_browser_with_a_page_from_a_session_is_not_blamed_on_it() {
        let mut pc = Pc::new();
        pc.add(60, 1, "firefox", program("firefox"));
        let user = pc.user(60, &[(60, 10), (60, 20)], 0.0);
        assert_eq!(user, unknown("firefox"));
    }

    // ---- For how long ----

    #[test]
    fn quick_handover_is_shared_not_blamed() {
        let mut pc = Pc::with_ollama();
        assert_eq!(pc.user(SERVER, &[(10, SERVER)], 0.0), likely("a", "ollama"));
        let b = [(20, SERVER)];
        assert_eq!(pc.user(SERVER, &b, 2.0), shared("ollama", &["a", "b"]));
        assert_eq!(pc.user(SERVER, &b, 7.0), likely("b", "ollama"));
    }

    #[test]
    fn a_session_counts_for_six_seconds_after_the_last_time() {
        let mut pc = Pc::with_ollama();
        pc.user(SERVER, &[(10, SERVER)], 0.0);
        pc.user(SERVER, &[(10, SERVER)], 3.0);
        assert_eq!(pc.user(SERVER, &[], 9.0), likely("a", "ollama"));
        assert_eq!(pc.user(SERVER, &[], 9.1), unknown("ollama"));
    }

    #[test]
    fn each_server_has_its_own_askers() {
        let mut pc = Pc::with_ollama();
        pc.add(70, 1, "vllm", program("vllm"));
        let card = card(&[(SERVER, 0.5, 0), (70, 0.4, 0)]);
        let links = Links::made_up(&[(10, Some(SERVER), 11434), (20, Some(70), 8000)]);
        for (links, seconds) in [(links, 0.0), (Links::default(), 1.0)] {
            let users = pc.read(&card, &links, seconds);
            let owners: Vec<_> = users.into_iter().map(|user| user.owner).collect();
            assert_eq!(owners, [session("a"), session("b")]);
        }
    }

    #[test]
    fn a_reused_pid_starts_fresh() {
        let mut pc = Pc::with_ollama();
        pc.user(SERVER, &[(10, SERVER)], 0.0);
        pc.table.get_mut(&SERVER).unwrap().id.start = 9;
        assert_eq!(pc.user(SERVER, &[], 1.0), unknown("ollama"));
    }

    #[test]
    fn a_new_runner_of_the_same_server_keeps_its_askers() {
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "llama-server", program("ollama"));
        pc.user(51, &[(10, SERVER)], 0.0);
        pc.remove(51);
        pc.add(52, SERVER, "llama-server", program("ollama"));
        assert_eq!(pc.user(52, &[], 1.0), likely("a", "ollama"));
    }

    #[test]
    fn asking_one_runner_says_nothing_about_another() {
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "llama-server", program("ollama"));
        pc.add(52, SERVER, "llama-server", program("ollama"));
        let a = [(10, 51)];
        assert_eq!(pc.user(51, &a, 0.0), likely("a", "ollama"));
        assert_eq!(pc.user(52, &a, 0.0), unknown("ollama"));
    }

    #[test]
    fn nothing_is_kept_for_ever() {
        let mut pc = Pc::with_ollama();
        pc.add(70, 1, "vllm", program("vllm"));
        pc.user(SERVER, &[(10, SERVER), (20, SERVER)], 0.0);
        pc.user(70, &[(10, 70)], 1.0);
        assert_eq!(pc.askers.seen.len(), 2);
        // The first server ended. Its card shows nothing any more.
        pc.remove(SERVER);
        pc.read(&card(&[]), &Links::default(), 2.0);
        assert_eq!(pc.askers.seen.len(), 1);
        // The other one still runs, but nobody asks it.
        pc.read(&card(&[]), &Links::default(), 7.1);
        assert!(pc.askers.seen.is_empty());
        // Nor is there an entry for a server that nobody ever asked.
        pc.user(70, &[], 8.0);
        assert!(pc.askers.seen.is_empty());
    }

    #[test]
    fn a_reused_pid_inherits_nothing_through_old_links() {
        let links = Links::made_up(&[(10, Some(SERVER), 8080)]);
        let card = card(&[(SERVER, 0.5, 500 * MB)]);
        // The links are still those of the programs that had these PIDs before.
        for reused in [SERVER, 10] {
            let mut pc = Pc::with_ollama();
            assert_eq!(pc.read(&card, &links, 0.0)[0].owner, session("a"));
            let mut pc = Pc::with_ollama();
            pc.table.get_mut(&reused).unwrap().id.start = 9;
            let users = pc.read(&card, &links, 0.0);
            assert_eq!(users[0].owner, program("ollama"), "{reused}");
        }
    }

    // ---- Programs with the same parent ----

    /// A desktop that started a model server and a browser. No session runs
    /// below it.
    fn desktop() -> Pc {
        let mut pc = Pc::new();
        for (pid, ppid, name) in [
            (40, 1, "gnome-shell"),
            (41, 40, "lm-studio"),
            (42, 40, "firefox"),
        ] {
            pc.add(pid, ppid, name, program("gnome-shell"));
        }
        pc
    }

    #[test]
    fn asking_a_server_says_nothing_about_the_programs_beside_it() {
        let mut pc = desktop();
        let a = [(10, 41)];
        assert_eq!(pc.user(41, &a, 0.0), likely("a", "gnome-shell"));
        assert_eq!(pc.user(42, &a, 0.0), unknown("gnome-shell"));
    }

    #[test]
    fn asking_a_server_says_nothing_about_its_parent() {
        let mut pc = desktop();
        let a = [(10, 41)];
        assert_eq!(pc.user(41, &a, 0.0), likely("a", "gnome-shell"));
        assert_eq!(pc.user(40, &a, 0.0), unknown("gnome-shell"));
    }

    #[test]
    fn the_next_program_of_the_parent_does_not_inherit_the_askers() {
        let mut pc = desktop();
        pc.user(41, &[(10, 41)], 0.0);
        pc.remove(41);
        pc.add(43, 40, "blender", program("gnome-shell"));
        assert_eq!(pc.user(43, &[], 1.0), unknown("gnome-shell"));
    }

    #[test]
    fn a_session_that_starts_below_the_parent_changes_no_handover() {
        let mut pc = desktop();
        pc.user(41, &[(10, 41)], 0.0);
        pc.add(44, 40, "bash", session("c"));
        let user = pc.user(41, &[(20, 41)], 2.0);
        assert_eq!(user, shared("gnome-shell", &["a", "b"]));
    }

    #[test]
    fn asking_the_parent_says_nothing_about_what_it_started() {
        let mut pc = desktop();
        let a = [(10, 40)];
        assert_eq!(pc.user(41, &a, 0.0), unknown("gnome-shell"));
        assert_eq!(pc.user(42, &a, 0.0), unknown("gnome-shell"));
        assert_eq!(pc.user(40, &a, 0.0), likely("a", "gnome-shell"));
        // The same if the parent belongs to a session.
        let mut pc = Pc::new();
        pc.add(50, 1, "node", session("a"));
        pc.add(51, 50, "python", session("a"));
        assert_eq!(pc.user(51, &[(20, 50)], 0.0), certain("a"));
    }

    // ---- What belongs to the server ----

    #[test]
    fn a_runner_is_found_by_the_server_above_it() {
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "llama-server", program("ollama"));
        assert_eq!(pc.user(51, &[(10, SERVER)], 0.0), likely("a", "ollama"));
    }

    #[test]
    fn no_other_program_above_counts() {
        for name in ["uv", "vllm", "bash", "claude", "ollama-app"] {
            let mut pc = Pc::new();
            pc.add(50, 1, name, program(name));
            pc.add(51, 50, "python", program(name));
            assert_eq!(pc.user(51, &[(10, 50)], 0.0), unknown(name));
            assert_eq!(pc.user(51, &[(10, 51)], 0.0), likely("a", name));
        }
        // Not even Ollama, if there is another program between.
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "bash", program("ollama"));
        pc.add(52, 51, "python", program("ollama"));
        assert_eq!(pc.user(52, &[(10, SERVER)], 0.0), unknown("ollama"));
    }

    #[test]
    fn the_ollama_server_of_another_session_does_not_count() {
        let mut pc = Pc::new();
        pc.add(50, 1, "ollama", session("b"));
        pc.add(51, 50, "llama-server", session("a"));
        assert_eq!(pc.user(51, &[(30, 50)], 0.0), certain("a"));
        pc.add(51, 50, "llama-server", program("llama-server"));
        assert_eq!(pc.user(51, &[(30, 50)], 0.0), unknown("llama-server"));
    }

    #[test]
    fn a_service_manager_is_no_server() {
        let mut pc = Pc::new();
        pc.add(1, 0, "systemd", program("systemd"));
        pc.add(5, 1, "systemd", program("systemd"));
        pc.add(50, 5, "llama-server", program("llama-server"));
        assert_eq!(
            pc.user(50, &[(20, 5), (10, 1)], 0.0),
            unknown("llama-server")
        );
    }

    #[test]
    fn deep_and_looping_trees_are_no_problem() {
        let mut pc = Pc::new();
        pc.add(100, 1, "ollama", program("ollama"));
        for pid in 101..=141 {
            pc.add(pid, pid - 1, "ollama", program("ollama"));
        }
        assert_eq!(pc.user(140, &[(10, 100)], 0.0), likely("a", "ollama"));
        assert_eq!(pc.user(141, &[(10, 100)], 20.0), unknown("ollama"));
        pc.add(200, 201, "ollama", program("ollama"));
        pc.add(201, 200, "ollama", program("ollama"));
        assert_eq!(pc.user(200, &[(10, 201)], 40.0), likely("a", "ollama"));
    }

    // ---- Ollama as another user ----

    #[test]
    fn a_hidden_ollama_is_known_by_its_port() {
        let mut pc = Pc::with_ollama();
        pc.add(51, SERVER, "llama-server", program("ollama"));
        let user = pc.user_of(51, &[(10, None, 11434)], 0.0);
        assert_eq!(user, likely("a", "ollama"));
        let mut pc = Pc::with_ollama();
        let user = pc.user_of(SERVER, &[(10, None, 8080)], 0.0);
        assert_eq!(user, unknown("ollama"));
    }

    #[test]
    fn the_port_says_nothing_about_other_programs() {
        let mut pc = Pc::new();
        // The owner's name is not enough.
        pc.add(49, 1, "ollama", program("ollama"));
        pc.add(50, 49, "bash", program("ollama"));
        pc.add(51, 50, "vllm", program("ollama"));
        let user = pc.user_of(51, &[(10, None, 11434)], 0.0);
        assert_eq!(user, unknown("ollama"));
    }

    // ---- The rows ----

    #[test]
    fn idle_program_is_left_out() {
        let mut pc = Pc::with_ollama();
        let links = Links::default();
        assert_eq!(pc.read(&card(&[(10, 0.009, 99 * MB)]), &links, 0.0), []);
        for (load, memory) in [(0.01, 0), (0.0, 100 * MB)] {
            let users = pc.read(&card(&[(10, load, memory)]), &links, 0.0);
            assert_eq!(users.len(), 1);
        }
    }

    #[test]
    fn rows_of_the_same_kind_are_merged() {
        let mut pc = Pc::with_ollama();
        pc.add(11, 10, "python", session("a"));
        pc.add(51, SERVER, "llama-server", program("ollama"));
        pc.add(52, SERVER, "llama-server", program("ollama"));
        let card = card(&[
            (10, 0.25, 100 * MB),
            (51, 0.5, 300 * MB),
            (11, 0.25, 200 * MB),
            (52, 0.75, 400 * MB),
        ]);
        let links = Links::made_up(&[(10, Some(SERVER), 11434)]);
        let rows: Vec<_> = pc
            .read(&card, &links, 0.0)
            .into_iter()
            .map(|user| (user.owner, user.confidence, user.load, user.memory_bytes))
            .collect();
        // The same session, but not equally sure. No row has more than the card.
        assert_eq!(
            rows,
            [
                (session("a"), Confidence::Certain, 0.5, 300 * MB),
                (session("a"), Confidence::Likely, 0.9, 700 * MB),
            ]
        );
    }

    #[test]
    fn a_single_program_never_exceeds_the_card() {
        let users = Pc::new().read(&card(&[(10, 1.0, 0)]), &Links::default(), 0.0);
        assert_eq!(users[0].load, 0.9);
    }

    #[test]
    fn no_card_is_fine() {
        let mut pc = Pc::with_ollama();
        let nothing = GpuCard {
            load: 0.0,
            memory_used: 0,
            memory_total: 0,
            ..card(&[])
        };
        assert_eq!(pc.read(&nothing, &Links::default(), 0.0), []);
    }

    #[test]
    fn a_program_that_just_ended_is_skipped() {
        let users = Pc::new().read(&card(&[(99, 0.5, 500 * MB)]), &Links::default(), 0.0);
        assert_eq!(users, []);
    }
}
