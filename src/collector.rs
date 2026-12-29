//! One reading of the whole PC: joins the readers with the agents' logs.
//!
//! Everything in a reading uses the same process table and the same owners. The
//! readers do the reading. Only the clocks, the home folder's name and whether
//! the log folder exists are asked for here.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::agents::{Agent, Claude, Codex, Hermes, OpenCode};
use crate::attribution::{
    CpuLedger, GpuAskers, Interval, LONGEST_GAP, Ownership, RackLedger, SYSTEM, TaskTicks,
    has_kernel, is_in, sureness,
};
use crate::gpu::{GpuCard, GpuSource, nvidia};
use crate::host::{
    BatteryReader, DriveReader, HeatReader, Links, MachineReader, ProcId, ProcStat, ProcTable,
    SocketReader, TableReader, Tag, TagReader, private_memory, read_tasks, runs_as_root,
    since_boot, ticks_per_second,
};
use crate::model::{
    AgentKind, AgentPresence, Confidence, CpuHeat, FEED_VERSION, GpuReading, Network, Owner,
    ProgramTraffic, Session, SessionKey, Snapshot, Usage,
};
pub use crate::model::{Source, State};

/// The number of the program that the system itself runs first, which stands
/// in every whole table of programs. Linux counts its init from 1.
#[cfg(target_os = "linux")]
pub(crate) fn first_program_pid() -> i32 {
    1
}

/// Windows gives no table row to pid 1; its System program is 4.
#[cfg(target_os = "windows")]
pub(crate) fn first_program_pid() -> i32 {
    4
}
use crate::places::Places;

/// A session that is silent for longer is shown only while something of it runs.
const SESSION_QUIET_MS: u64 = 30 * 60 * 1000;
/// The memory of a program that does nothing is read again after this long.
const MEMORY_AGE: Duration = Duration::from_secs(5);
/// How often to look for a graphics driver that was not there.
const DRIVER_PAUSE: Duration = Duration::from_secs(60);
/// How often to look for installed agents' places.
const PRESENCE_PAUSE: Duration = Duration::from_secs(60);

const GROK_PROGRAMS: &[&str] = &["grok"];
const ANTIGRAVITY_PROGRAMS: &[&str] = &["antigravity", "agy"];

/// How many helpers can be above one another.
const MOST_LEVELS: usize = 8;

/// Stands for the programs whose connections cannot be matched to them.
const HIDDEN_PROGRAM: &str = "Unknown program";

const NO_PROGRAMS: &str =
    "The list of running programs could not be read, so the last reading is shown again.";
const NO_CLAUDE_LOGS: &str = "There is no folder with Claude Code's logs, \
                              so its sessions are not shown.";

const NO_IDS: &str = "No program's session ID could be read. \
                      Without one, no load can be matched to a session.";
const NO_CARDS_AS_ROOT: &str = "They are not read when run as root.";

/// Where to find what is not in a fixed place. Empty paths are not known.
pub struct Config {
    /// Claude Code's log folder.
    pub claude_projects: PathBuf,
    /// Codex's log folder.
    pub codex_sessions: PathBuf,
    /// The databases of OpenCode and Hermes.
    pub opencode_database: PathBuf,
    pub hermes_database: PathBuf,
    /// Grok's sessions folder.
    pub grok_sessions: PathBuf,
    /// Antigravity's folder.
    pub antigravity: PathBuf,
    /// More home folders with logs of agents, such as that of a sandbox.
    pub more_homes: Vec<PathBuf>,
}

impl Config {
    /// Knows no place at all.
    pub fn nothing() -> Self {
        Self::in_home(None)
    }

    /// The usual places in this home folder.
    fn in_home(home: Option<OsString>) -> Self {
        let home = home.filter(|home| !home.is_empty());
        let place = |path| {
            let home = home.as_ref();
            home.map_or_else(PathBuf::new, |home| Path::new(home).join(path))
        };
        Self {
            claude_projects: place(".claude/projects"),
            codex_sessions: place(".codex/sessions"),
            opencode_database: place(".local/share/opencode/opencode.db"),
            hermes_database: place(".hermes/state.db"),
            grok_sessions: place(".grok/sessions"),
            antigravity: place(".gemini/antigravity"),
            more_homes: Vec::new(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::in_home(env::var_os("HOME"))
    }
}

/// The time of a reading.
#[derive(Clone, Copy)]
struct Now {
    /// Also counts while the PC sleeps.
    since_boot: Duration,
    epoch_ms: u64,
}

impl Now {
    fn read() -> Self {
        let since_epoch = SystemTime::now().duration_since(UNIX_EPOCH);
        Self {
            since_boot: since_boot(),
            epoch_ms: since_epoch.map_or(0, |time| time.as_millis() as u64),
        }
    }

    /// The time since an earlier reading. Zero if there was none.
    fn since(&self, earlier: Option<Duration>) -> Duration {
        earlier.map_or(Duration::ZERO, |at| self.since_boot.saturating_sub(at))
    }
}

/// Which of the two costly sources are read, by the number of readings since the
/// first one, or since the first after a sleep. That one reads both, and no other
/// does. Connections cost the most, so they are read half as often.
#[derive(Clone, Copy, Default)]
struct Turn(u32);

impl Turn {
    fn has_connections(self) -> bool {
        // The second reading too, because rates need two.
        self.0 == 0 || self.0 % 4 == 1
    }

    fn has_cards(self) -> bool {
        self.0.is_multiple_of(2)
    }

    fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// Reads the PC and says which session causes which load.
///
/// Between two readings of the connections or the cards, their last figures are
/// shown, which are then up to three readings old, or one.
pub struct Collector {
    claude_projects: PathBuf,
    /// The other agents' names, and where their logs are.
    other_logs: [(AgentKind, &'static str, PathBuf); 3],
    agents: Vec<Box<dyn Agent>>,
    presence: Presence,
    /// The session that started a helper, for helpers whose commands still run.
    parents: HashMap<SessionKey, String>,
    places: Places,
    table: TableReader,
    tags: TagReader,
    ownership: Ownership,
    cpu: CpuLedger,
    racks: RackLedger,
    tasks: Tasks,
    memory: Memory,
    machine: MachineReader,
    drives: DriveReader,
    heat: HeatReader,
    battery: BatteryReader,
    connections: Connections,
    cards: Cards,
    turn: Turn,
    /// When the last reading was, since boot.
    read_at: Option<Duration>,
    last: Snapshot,
    /// Whether the last reading had no process table.
    failed: bool,
    /// Whether the last table lacked the first program, and so other users' too.
    others_are_hidden: bool,
    ids: Ids,
    is_root: bool,
}

/// How well session IDs could be read in the last reading.
#[derive(Clone, Copy, PartialEq)]
enum Ids {
    /// At least one was found.
    Found,
    /// No program has one that could be read.
    NoneFound,
    /// Not even one program could be asked.
    Unreadable,
}

/// One reader for each kind of agent, for the logs in these places.
fn agents(places: &Config) -> Vec<Box<dyn Agent>> {
    vec![
        Box::new(Claude::new(places.claude_projects.clone())),
        Box::new(Codex::new(places.codex_sessions.clone())),
        Box::new(OpenCode::new(places.opencode_database.clone())),
        Box::new(Hermes::new(places.hermes_database.clone())),
    ]
}

impl Collector {
    pub fn new(config: Config) -> Self {
        let mut agents = agents(&config);
        let presence = Presence::new(&config, &agents);
        for home in &config.more_homes {
            agents.extend(self::agents(&Config::in_home(Some(home.into()))));
        }
        let hosts = |are_shared| -> Vec<_> {
            let agents = agents.iter();
            let agents = agents.filter(|agent| agent.shares_programs() == are_shared);
            let hosts = agents.flat_map(|agent| {
                let names = agent.host_programs().iter();
                names.map(|name| (*name, agent.kind()))
            });
            hosts.collect()
        };
        let ownership = Ownership::new(&hosts(false), &hosts(true));
        let machine = MachineReader::new();
        let last = Snapshot {
            version: FEED_VERSION,
            at_ms: Now::read().epoch_ms,
            machine: machine.machine(),
            memory_used: 0,
            threads: Vec::new(),
            usage: Vec::new(),
            gpus: Vec::new(),
            cpu: CpuHeat {
                temperature_c: None,
                slowed: false,
            },
            drives: Vec::new(),
            battery: None,
            network: Network {
                received_per_s: 0.0,
                sent_per_s: 0.0,
                programs: Vec::new(),
            },
            sessions: Vec::new(),
            agents: Vec::new(),
            sources: Vec::new(),
        };
        Self {
            claude_projects: config.claude_projects,
            other_logs: [
                (AgentKind::Codex, "Codex", config.codex_sessions),
                (AgentKind::OpenCode, "OpenCode", config.opencode_database),
                (AgentKind::Hermes, "Hermes", config.hermes_database),
            ],
            ownership,
            agents,
            presence,
            parents: HashMap::new(),
            places: Places::default(),
            table: TableReader::new(),
            tags: TagReader::new(),
            cpu: CpuLedger::new(ticks_per_second()),
            racks: RackLedger::default(),
            tasks: Tasks::default(),
            memory: Memory::default(),
            machine,
            drives: DriveReader::new(),
            heat: HeatReader::new(),
            battery: BatteryReader::new(),
            connections: Connections::default(),
            cards: Cards::new(Box::new(nvidia)),
            turn: Turn::default(),
            read_at: None,
            last,
            failed: false,
            others_are_hidden: false,
            ids: Ids::Unreadable,
            is_root: runs_as_root(),
        }
    }

    /// Reads the PC now. Loads and rates cover the time since the last call.
    ///
    /// Without a process table nothing can be told apart, so the last reading
    /// is given again, with the time it was made.
    pub fn sample(&mut self) -> Snapshot {
        // The time comes first: a program that starts while the table is read
        // may be missing from it, and is then new in the next reading.
        let now = Now::read();
        let table = self.table.read();
        self.sample_from(now, table)
    }

    /// What does not work, in plain sentences. A PC without a graphics card is
    /// no problem.
    pub fn problems(&self) -> Vec<String> {
        let programs = self.failed.then(|| NO_PROGRAMS.to_string());
        let connections = self.connections.reader.problem().map(str::to_string);
        let mut problems: Vec<String> = programs.into_iter().chain(connections).collect();
        problems.extend(self.agent_problems());
        problems
    }

    /// Every source of readings, and how it did in the last one.
    pub fn sources(&self) -> Vec<Source> {
        let mut sources = vec![
            self.programs_source(),
            self.machine_source(),
            self.connections_source(),
            self.cards.source(self.is_root),
            self.drives_source(),
            self.heat_source(),
            self.claude_source(),
        ];
        sources.extend(self.other_agents_sources());
        sources
    }

    fn sample_from(&mut self, now: Now, table: ProcTable) -> Snapshot {
        self.failed = table.is_empty();
        if self.failed {
            return self.last.clone();
        }
        let tags = self.tags.tags(&table);
        self.ids = match (tags.is_empty(), self.tags.can_read()) {
            (false, _) => Ids::Found,
            (true, true) => Ids::NoneFound,
            (true, false) => Ids::Unreadable,
        };
        self.join(now, &table, &tags)
    }

    fn join(&mut self, now: Now, table: &ProcTable, tags: &HashMap<ProcId, Vec<Tag>>) -> Snapshot {
        let elapsed = now.since(self.read_at.replace(now.since_boot));
        // The logs come first: they say which session a helper works for.
        let mut sessions: Vec<Session> = Vec::new();
        for agent in &mut self.agents {
            sessions.extend(agent.sessions(now.epoch_ms));
        }
        let tags = self.without_helpers(tags);
        let owners = self.ownership.resolve(table, &tags);
        // None in the first reading and after sleep: there is no load to tell.
        let interval = Interval {
            start: now.since_boot.saturating_sub(elapsed),
            length: elapsed,
        };
        let loads = self.cpu.update(table, &owners, interval);
        let tasks = self.tasks.update(table, &owners, read_tasks);
        self.memory.update(table, now.since_boot, private_memory);
        let machine = self.machine.read(elapsed);
        let mut loads = loads.unwrap_or_default();
        // Empty if there is no load to tell.
        if has_kernel(table) && !loads.is_empty() {
            give_rest_to_system(&mut loads, &machine.loads);
        }

        // After a sleep, neither shows figures from before it.
        if elapsed > LONGEST_GAP {
            self.turn = Turn::default();
        }
        if self.turn.has_connections() {
            self.connections.read(now, table, &owners);
        }
        if self.turn.has_cards() {
            self.cards.read(now, table);
        }
        self.turn = self.turn.next();
        let links = &self.connections.links;
        let inferred = self.ownership.inferred(table, &owners, links);

        // Dead ones must go first, or they would take the places of others.
        sessions.retain(|session| is_shown(session, &owners, now.epoch_ms));
        let sessions = self.places.fill(sessions);
        let agents = self.presence.update(now, table);

        // The program that the system itself runs stands in every whole table.
        // A table without it was read only in part, so others may be hidden.
        self.others_are_hidden = !table.contains_key(&first_program_pid());
        self.last = Snapshot {
            version: FEED_VERSION,
            at_ms: now.epoch_ms,
            machine: self.machine.machine(),
            memory_used: machine.memory_used,
            threads: self.racks.update(
                &tasks,
                &owners,
                &session_loads(&loads),
                &machine.loads,
                interval,
                ticks_per_second(),
            ),
            usage: usage(table, &owners, &inferred, &loads, &self.memory),
            gpus: self
                .cards
                .readings(now, table, &owners, &inferred, &self.connections.links),
            cpu: self.heat.read(elapsed),
            drives: self.drives.read(elapsed),
            battery: self.battery.read(elapsed),
            network: Network {
                received_per_s: machine.received_per_s,
                sent_per_s: machine.sent_per_s,
                programs: self.connections.programs.clone(),
            },
            sessions,
            agents,
            sources: Vec::new(),
        };
        self.last.sources = self.sources();
        self.last.clone()
    }

    /// The same tags, with a helper's own ID replaced by that of the session it
    /// works for. Its commands may outlast what the logs still tell about it.
    fn without_helpers(&mut self, tags: &HashMap<ProcId, Vec<Tag>>) -> HashMap<ProcId, Vec<Tag>> {
        let mut parents = HashMap::new();
        let mut main_session = |tag: &Tag| {
            let mut tag = tag.clone();
            // A helper can have helpers. The limit is for a loop in the logs.
            for _ in 0..MOST_LEVELS {
                let key = SessionKey {
                    agent: tag.agent,
                    id: tag.session.clone(),
                };
                let agents = self.agents.iter();
                let mut agents = agents.filter(|agent| agent.kind() == tag.agent);
                let parent = agents.find_map(|agent| agent.parent_of(&tag.session));
                let parent = parent.map(str::to_string);
                let Some(parent) = parent.or_else(|| self.parents.get(&key).cloned()) else {
                    break;
                };
                tag.session.clone_from(&parent);
                parents.insert(key, parent);
            }
            tag
        };
        let tags = tags
            .iter()
            .map(|(id, tags)| (*id, tags.iter().map(&mut main_session).collect()))
            .collect();
        self.parents = parents;
        tags
    }

    fn agent_problems(&self) -> Vec<String> {
        let others = self.agents.iter();
        let others = others.filter(|agent| agent.kind() != AgentKind::Claude);
        let others = others.flat_map(|agent| agent.problems());
        self.claude_problems().into_iter().chain(others).collect()
    }

    fn claude_problems(&self) -> Vec<String> {
        // One that exists but cannot be read is the adapter's to report.
        let is_missing = matches!(self.claude_projects.try_exists(), Ok(false));
        let missing = is_missing.then(|| NO_CLAUDE_LOGS.to_string());
        let found = self.problems_of(AgentKind::Claude);
        missing.into_iter().chain(found).collect()
    }

    fn problems_of(&self, kind: AgentKind) -> Vec<String> {
        let agents = self.agents.iter().filter(|agent| agent.kind() == kind);
        agents.flat_map(|agent| agent.problems()).collect()
    }

    fn shown_sessions(&self, kind: AgentKind) -> String {
        let sessions = self.last.sessions.iter();
        let shown = sessions.filter(|session| session.key.agent == kind).count();
        format!("Sessions shown now: {shown}.")
    }

    /// Only those that are on this PC. Nobody has all of them.
    fn other_agents_sources(&self) -> Vec<Source> {
        let is_here = |logs: &Path| !matches!(logs.try_exists(), Ok(false));
        let agents = self.other_logs.iter().filter(|(.., logs)| is_here(logs));
        let source = |&(kind, name, _): &(AgentKind, &'static str, PathBuf)| {
            let problems = self.problems_of(kind);
            let (state, detail) = if problems.is_empty() {
                (State::Found, self.shown_sessions(kind))
            } else {
                (State::Partly, problems.join(" "))
            };
            Source {
                name,
                state,
                detail,
            }
        };
        agents.map(source).collect()
    }

    fn programs_source(&self) -> Source {
        let running: u32 = self.last.usage.iter().map(|usage| usage.programs).sum();
        let (state, mut detail) = if self.failed {
            (State::Missing, NO_PROGRAMS.to_string())
        } else if self.others_are_hidden {
            let hidden = "Programs of other users are hidden, so their load has no name.";
            (State::Partly, hidden.to_string())
        } else {
            (State::Found, format!("Programs running: {running}."))
        };
        // Without an agent at work there is no ID to find, which is no fault.
        // But user 0 cannot tell that from IDs on other users' programs.
        let is_blind = self.ids == Ids::Unreadable || self.ids == Ids::NoneFound && self.is_root;
        let state = if state == State::Found && is_blind {
            State::Partly
        } else {
            state
        };
        if !self.failed && self.ids != Ids::Found {
            detail.push(' ');
            detail.push_str(NO_IDS);
        }
        Source {
            name: "Programs",
            state,
            detail,
        }
    }

    fn machine_source(&self) -> Source {
        let threads = self.last.threads.len();
        let has_memory = self.last.memory_used > 0 && self.last.machine.memory_total > 0;
        let (state, detail) = match (threads, has_memory) {
            (0, false) => (State::Missing, "Neither can be read.".to_string()),
            (0, true) => (State::Partly, "The processor cannot be read.".to_string()),
            (_, false) => (State::Partly, "The memory cannot be read.".to_string()),
            _ => {
                let name = &self.last.machine.cpu_name;
                (State::Found, format!("{name}, {threads} threads."))
            }
        };
        Source {
            name: "Processor and memory",
            state,
            detail,
        }
    }

    fn drives_source(&self) -> Source {
        let drives = self.last.drives.len();
        let (state, detail) = match drives {
            0 => (State::Missing, "No drive in use was found.".to_string()),
            _ => (State::Found, format!("Drives in use: {drives}.")),
        };
        Source {
            name: "Drives",
            state,
            detail,
        }
    }

    fn heat_source(&self) -> Source {
        let (state, detail) = match self.last.cpu.temperature_c {
            Some(degrees) => (State::Found, format!("{degrees} degrees Celsius.")),
            None => {
                let none = "This PC does not report it, or not in a known way.";
                (State::Missing, none.to_string())
            }
        };
        Source {
            name: "Processor temperature",
            state,
            detail,
        }
    }

    fn connections_source(&self) -> Source {
        let programs = &self.connections.programs;
        let open: u32 = programs.iter().map(|program| program.connections).sum();
        let (state, detail) = match self.connections.reader.problem() {
            Some(problem) => (State::Missing, problem.to_string()),
            None => (
                State::Found,
                format!("Connections to the internet: {open}."),
            ),
        };
        Source {
            name: "Connections",
            state,
            detail,
        }
    }

    fn claude_source(&self) -> Source {
        let problems = self.claude_problems();
        let (state, detail) = if problems.is_empty() {
            (State::Found, self.shown_sessions(AgentKind::Claude))
        } else if problems[0] == NO_CLAUDE_LOGS {
            (State::Missing, NO_CLAUDE_LOGS.to_string())
        } else {
            (State::Partly, problems.join(" "))
        };
        Source {
            name: "Claude Code",
            state,
            detail,
        }
    }
}

/// One known agent's places and program names, for checking presence.
struct KnownAgent {
    kind: AgentKind,
    places: Vec<PathBuf>,
    programs: &'static [&'static str],
}

/// Which known agents live on this PC, and which have a program running.
struct Presence {
    known: [KnownAgent; 6],
    installed: [bool; 6],
    /// When the places were last looked at, since boot.
    looked_at: Option<Duration>,
}

impl Presence {
    fn new(config: &Config, adapters: &[Box<dyn Agent>]) -> Self {
        let extra: Vec<Config> = config
            .more_homes
            .iter()
            .map(|home| Config::in_home(Some(home.into())))
            .collect();
        let places = |pick: fn(&Config) -> &PathBuf| {
            std::iter::once(pick(config))
                .chain(extra.iter().map(pick))
                .filter(|path| !path.as_os_str().is_empty())
                .cloned()
                .collect()
        };
        let programs = |kind| {
            adapters
                .iter()
                .find(|agent| agent.kind() == kind)
                .map_or(&[][..], |agent| agent.host_programs())
        };
        let known = [
            KnownAgent {
                kind: AgentKind::Claude,
                places: places(|c| &c.claude_projects),
                programs: programs(AgentKind::Claude),
            },
            KnownAgent {
                kind: AgentKind::Codex,
                places: places(|c| &c.codex_sessions),
                programs: programs(AgentKind::Codex),
            },
            KnownAgent {
                kind: AgentKind::OpenCode,
                places: places(|c| &c.opencode_database),
                programs: programs(AgentKind::OpenCode),
            },
            KnownAgent {
                kind: AgentKind::Hermes,
                places: places(|c| &c.hermes_database),
                programs: programs(AgentKind::Hermes),
            },
            KnownAgent {
                kind: AgentKind::Grok,
                places: places(|c| &c.grok_sessions),
                programs: GROK_PROGRAMS,
            },
            KnownAgent {
                kind: AgentKind::Antigravity,
                places: places(|c| &c.antigravity),
                programs: ANTIGRAVITY_PROGRAMS,
            },
        ];
        Self {
            known,
            installed: [false; 6],
            looked_at: None,
        }
    }

    fn update(&mut self, now: Now, table: &ProcTable) -> Vec<AgentPresence> {
        let is_due = self.looked_at.is_none() || now.since(self.looked_at) >= PRESENCE_PAUSE;
        if is_due {
            self.looked_at = Some(now.since_boot);
            for (agent, is_installed) in self.known.iter().zip(&mut self.installed) {
                *is_installed = agent.places.iter().any(|path| place_exists(path));
            }
        }
        let mut open = [false; 6];
        for stat in table.values() {
            for (agent, is_open) in self.known.iter().zip(&mut open) {
                if !*is_open && agent.programs.contains(&stat.name.as_str()) {
                    *is_open = true;
                }
            }
        }
        self.known
            .iter()
            .enumerate()
            .filter_map(|(i, agent)| {
                let is_open = open[i];
                (self.installed[i] || is_open).then_some(AgentPresence {
                    agent: agent.kind,
                    is_open,
                })
            })
            .collect()
    }
}

/// Whether `path` exists itself, without following links or opening it.
fn place_exists(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && fs::symlink_metadata(path).is_ok_and(|meta| !meta.file_type().is_symlink())
}

fn session_loads(loads: &HashMap<Owner, f32>) -> HashMap<SessionKey, f32> {
    let of_session = |(owner, load): (&Owner, &f32)| match owner {
        Owner::Session(key) => Some((key.clone(), *load)),
        Owner::Program(_) => None,
    };
    loads.iter().filter_map(of_session).collect()
}

/// Gives the system the load of the PC's threads that no program accounts for.
/// Most kernel threads are not in the table, and interrupts are no program.
fn give_rest_to_system(loads: &mut HashMap<Owner, f32>, threads: &[f32]) {
    if threads.is_empty() {
        return;
    }
    let system = Owner::Program(SYSTEM.to_string());
    loads.remove(&system);
    let rest = threads.iter().sum::<f32>() - loads.values().sum::<f32>();
    loads.insert(system, rest.max(0.0));
}

/// One row per owner, in a stable order. A session's row is only as sure as the
/// least sure of its programs.
fn usage(
    table: &ProcTable,
    owners: &HashMap<i32, Owner>,
    inferred: &HashSet<i32>,
    loads: &HashMap<Owner, f32>,
    memory: &Memory,
) -> Vec<Usage> {
    // Bytes, programs, and whether any of these is inferred.
    let mut rows: BTreeMap<&Owner, (u64, u32, bool)> = BTreeMap::new();
    for stat in table.values() {
        if let Some(owner) = owners.get(&stat.id.pid) {
            let row = rows.entry(owner).or_default();
            row.0 += memory.of(stat);
            row.1 += 1;
            row.2 |= inferred.contains(&stat.id.pid);
        }
    }
    let row = |(owner, (memory_bytes, programs, is_inferred)): (&Owner, _)| Usage {
        owner: owner.clone(),
        confidence: match owner {
            Owner::Session(_) => sureness(is_inferred),
            Owner::Program(_) => Confidence::Unknown,
        },
        cpu_threads: loads.get(owner).copied().unwrap_or(0.0),
        memory_bytes,
        programs,
    };
    rows.into_iter().map(row).collect()
}

/// Whether a session that its agent lists may be shown. The logs cannot tell a silent
/// one from one that was ended, but something of it would still run.
fn is_shown(session: &Session, owners: &HashMap<i32, Owner>, now_ms: u64) -> bool {
    let owns = |owner: &Owner| matches!(owner, Owner::Session(key) if *key == session.key);
    now_ms.saturating_sub(session.seen_ms) <= SESSION_QUIET_MS
        || !session.helpers.is_empty()
        || owners.values().any(owns)
}

/// The tasks of the programs that belong to a session, as last read. Nobody
/// needs the others.
#[derive(Default)]
struct Tasks {
    /// With the program's own time then, in clock ticks.
    known: HashMap<ProcId, (u64, Vec<TaskTicks>)>,
}

impl Tasks {
    /// Reads the programs whose time grew. In the others no task did anything:
    /// what one used of a tick not yet full is seen once the program's time grows.
    fn update(
        &mut self,
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        mut read: impl FnMut(i32) -> Vec<ProcStat>,
    ) -> Vec<TaskTicks> {
        let mut before = mem::take(&mut self.known);
        let mut all = Vec::new();
        for stat in table.values() {
            if !matches!(owners.get(&stat.id.pid), Some(Owner::Session(_))) {
                continue;
            }
            let known = before.remove(&stat.id);
            let known = known.filter(|(ticks, _)| *ticks == stat.own_ticks);
            let (ticks, tasks) = known.unwrap_or_else(|| {
                let tasks = read(stat.id.pid).into_iter().map(|task| TaskTicks {
                    pid: stat.id.pid,
                    task: task.id.pid,
                    start: task.id.start,
                    ticks: task.own_ticks,
                    cpu: task.last_cpu,
                });
                (stat.own_ticks, tasks.collect())
            });
            all.extend_from_slice(&tasks);
            self.known.insert(stat.id, (ticks, tasks));
        }
        all
    }
}

/// The memory of every program, as last read.
#[derive(Default)]
struct Memory {
    known: HashMap<ProcId, ProgramMemory>,
}

struct ProgramMemory {
    bytes: u64,
    /// The program's own time, and the time since boot, when it was read.
    own_ticks: u64,
    read_at: Duration,
}

impl Memory {
    /// Reads the programs that did something since they were last read, and
    /// those last read some time ago.
    fn update(&mut self, table: &ProcTable, now: Duration, mut read: impl FnMut(i32) -> u64) {
        self.known.retain(|id, _| is_in(table, id));
        for stat in table.values() {
            let is_current = self.known.get(&stat.id).is_some_and(|known| {
                known.own_ticks == stat.own_ticks && now.saturating_sub(known.read_at) <= MEMORY_AGE
            });
            if !is_current {
                let memory = ProgramMemory {
                    bytes: read(stat.id.pid),
                    own_ticks: stat.own_ticks,
                    read_at: now,
                };
                self.known.insert(stat.id, memory);
            }
        }
    }

    fn of(&self, stat: &ProcStat) -> u64 {
        self.known.get(&stat.id).map_or(0, |known| known.bytes)
    }
}

/// The connections of this PC, as last read.
#[derive(Default)]
struct Connections {
    reader: SocketReader,
    /// When the last attempt was, since boot. The reader starts afresh after one
    /// that failed.
    read_at: Option<Duration>,
    links: Links,
    programs: Vec<ProgramTraffic>,
}

impl Connections {
    fn read(&mut self, now: Now, table: &ProcTable, owners: &HashMap<i32, Owner>) {
        let elapsed = now.since(self.read_at.replace(now.since_boot));
        let reading = self.reader.read(table, elapsed);
        self.programs = by_owner(&reading.traffic, owners);
        self.links = reading.links;
    }
}

/// Adds the traffic of programs up to one row per owner, in a stable order.
fn by_owner(
    traffic: &[(Option<i32>, u32, f64, f64)],
    owners: &HashMap<i32, Owner>,
) -> Vec<ProgramTraffic> {
    let hidden = Owner::Program(HIDDEN_PROGRAM.to_string());
    let mut rows: BTreeMap<&Owner, ProgramTraffic> = BTreeMap::new();
    for &(pid, connections, received_per_s, sent_per_s) in traffic {
        let owner = pid.and_then(|pid| owners.get(&pid)).unwrap_or(&hidden);
        let row = rows.entry(owner).or_insert_with(|| ProgramTraffic {
            owner: owner.clone(),
            connections: 0,
            received_per_s: 0.0,
            sent_per_s: 0.0,
        });
        row.connections += connections;
        row.received_per_s += received_per_s;
        row.sent_per_s += sent_per_s;
    }
    rows.into_values().collect()
}

type FindCards = Box<dyn FnMut() -> Option<Box<dyn GpuSource>>>;

/// The graphics cards, as last read.
struct Cards {
    find: FindCards,
    reader: Option<Box<dyn GpuSource>>,
    /// When a driver was last looked for, since boot.
    looked_at: Option<Duration>,
    last: Vec<GpuCard>,
    /// The programs that were on the cards then.
    programs: HashSet<ProcId>,
    models: crate::gpu::models::Probe,
    askers: GpuAskers,
    /// Stands for the start of the PC. Unlike the system's own, instants
    /// counted from here also pass while it sleeps.
    boot: Instant,
}

impl Cards {
    fn new(find: FindCards) -> Self {
        Self {
            find,
            reader: None,
            looked_at: None,
            last: Vec::new(),
            programs: HashSet::new(),
            models: Default::default(),
            askers: GpuAskers::default(),
            boot: Instant::now(),
        }
    }

    fn read(&mut self, now: Now, table: &ProcTable) {
        let is_due = self.looked_at.is_none() || now.since(self.looked_at) >= DRIVER_PAUSE;
        if self.reader.is_none() && is_due {
            self.looked_at = Some(now.since_boot);
            self.reader = (self.find)();
        }
        self.last = self
            .reader
            .as_mut()
            .map_or_else(Vec::new, |reader| reader.read());
        let on_cards = self.last.iter().flat_map(|card| &card.programs);
        self.programs = on_cards
            .filter_map(|program| Some(table.get(&program.pid)?.id))
            .collect();
        self.askers.qwen = self.models.qwen(&self.programs, table, now.since_boot);
    }

    /// The last figures, with those who cause them now.
    fn readings(
        &mut self,
        now: Now,
        table: &ProcTable,
        owners: &HashMap<i32, Owner>,
        inferred: &HashSet<i32>,
        links: &Links,
    ) -> Vec<GpuReading> {
        let Self {
            last,
            programs,
            askers,
            boot,
            ..
        } = self;
        let is_same = |pid| {
            let stat = table.get(&pid);
            stat.is_some_and(|stat| programs.contains(&stat.id))
        };
        for card in last.iter_mut() {
            card.programs.retain(|program| is_same(program.pid));
        }
        let now = *boot + now.since_boot;
        let reading = |card: &GpuCard| GpuReading {
            name: card.name.clone(),
            load: card.load,
            memory_used: card.memory_used,
            memory_total: card.memory_total,
            temperature_c: card.temperature_c,
            watts: card.watts,
            users: askers.users(card, table, owners, inferred, links, now),
        };
        last.iter().map(reading).collect()
    }

    fn source(&self, is_root: bool) -> Source {
        let names: Vec<&str> = self.last.iter().map(|card| card.name.as_str()).collect();
        let (state, detail) = if is_root {
            (State::Missing, NO_CARDS_AS_ROOT.to_string())
        } else if self.reader.is_none() {
            let none = "No NVIDIA card with a loaded driver. Others are not read yet.";
            (State::Missing, none.to_string())
        } else if names.is_empty() {
            let silent = "The NVIDIA driver is loaded, but no card answers.";
            (State::Partly, silent.to_string())
        } else {
            (State::Found, format!("{}.", names.join(", ")))
        };
        Source {
            name: "Graphics cards",
            state,
            detail,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::process::{Child, Command};
    use std::rc::Rc;
    use std::thread;

    use super::*;
    use crate::gpu::GpuProgram;
    use crate::host::read_table;
    use crate::model::{Activity, AgentKind, Helper, HelperKind};

    /// Tests run at the same time and see each other's programs, so each has a
    /// session of its own.
    const LEFT: &str = "0a1b2c3d-0000-4000-8000-000000000011";
    const BUSY: &str = "0a1b2c3d-0000-4000-8000-000000000012";
    const SEEN: &str = "0a1b2c3d-0000-4000-8000-000000000014";
    const KEPT: &str = "0a1b2c3d-0000-4000-8000-000000000013";
    const MINUTE_MS: u64 = 60 * 1000;
    /// The time of day in made-up readings.
    const NOW_MS: u64 = 1_000 * MINUTE_MS;

    fn key(id: &str) -> SessionKey {
        SessionKey {
            agent: AgentKind::Claude,
            id: id.to_string(),
        }
    }

    // ---- This PC ----

    /// A collector without agents' logs or graphics cards.
    fn collector() -> Collector {
        let mut collector = without_cards(Config {
            claude_projects: env::temp_dir(),
            ..Config::nothing()
        });
        collector.agents = Vec::new();
        collector
    }

    fn without_cards(config: Config) -> Collector {
        let mut collector = Collector::new(config);
        collector.cards = Cards::new(Box::new(|| None));
        collector
    }

    /// A program with a session's ID, which ends with the test.
    struct Tagged(Child);

    impl Tagged {
        fn run(session: &str, program: &str, arguments: &[&str]) -> Self {
            // Windows has neither of the two programs of a test; its twins
            // answer the same way: one that just lives, one that works.
            // Use full System32 paths because `env_clear()` drops `PATH`.
            #[cfg(target_os = "windows")]
            let (program, arguments, waited_for) = {
                let sys32 = std::env::var_os("SystemRoot")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                    .join("System32");
                match (program, arguments) {
                    ("sleep", _) => (
                        sys32.join("PING.EXE"),
                        vec!["-n", "30", "127.0.0.1"],
                        "ping.exe".to_string(),
                    ),
                    ("sh", _) => (
                        sys32.join("cmd.exe"),
                        vec!["/C", "for /L %i in (1,0,2) do @rem"],
                        "cmd.exe".to_string(),
                    ),
                    _ => (
                        PathBuf::from(program),
                        arguments.to_vec(),
                        program.to_string(),
                    ),
                }
            };
            #[cfg(target_os = "linux")]
            let waited_for = program;
            let child = Command::new(program)
                .args(arguments)
                .env_clear()
                .env("CLAUDE_CODE_SESSION_ID", session)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let tagged = Self(child);
            // Until it starts, it shows this program's environment.
            while read_table()
                .get(&tagged.pid())
                .is_none_or(|p| p.name != waited_for)
            {
                thread::sleep(Duration::from_millis(5));
            }
            tagged
        }

        fn pid(&self) -> i32 {
            self.0.id() as i32
        }

        fn end(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Drop for Tagged {
        fn drop(&mut self) {
            self.end();
        }
    }

    fn usage_of<'a>(snapshot: &'a Snapshot, id: &str) -> Option<&'a Usage> {
        let owner = Owner::Session(key(id));
        snapshot.usage.iter().find(|usage| usage.owner == owner)
    }

    #[test]
    fn sample_without_agents_or_cards_is_valid() {
        let folder = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config {
            claude_projects: folder.path().to_path_buf(),
            ..Config::nothing()
        });
        collector.sample();
        thread::sleep(Duration::from_millis(50));
        let snapshot = collector.sample();
        assert_eq!(snapshot.version, 1);
        assert!(snapshot.at_ms > 0);
        assert!(snapshot.sessions.is_empty() && snapshot.gpus.is_empty());
        assert!(!snapshot.threads.is_empty());
        assert!(snapshot.memory_used > 0 && snapshot.memory_used < snapshot.machine.memory_total);
        assert!(!snapshot.usage.is_empty());
        for usage in &snapshot.usage {
            // The sessions are those that happen to run on this PC.
            let expected: &[_] = match usage.owner {
                Owner::Session(_) => &[Confidence::Certain, Confidence::Likely],
                Owner::Program(_) => &[Confidence::Unknown],
            };
            assert!(expected.contains(&usage.confidence));
            assert!(usage.programs > 0);
        }
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(json.starts_with(r#"{"version":1,"#));
        assert_eq!(collector.problems(), Vec::<String>::new());
    }

    #[test]
    fn finished_session_still_owns_what_it_left_running() {
        let mut collector = collector();
        let mut left = Tagged::run(LEFT, "sleep", &["30"]);
        let snapshot = collector.sample();
        assert!(snapshot.sessions.is_empty());
        let usage = usage_of(&snapshot, LEFT).unwrap();
        assert_eq!((usage.confidence, usage.programs), (Confidence::Certain, 1));
        assert!(usage.memory_bytes > 0);
        left.end();
        assert_eq!(usage_of(&collector.sample(), LEFT), None);
    }

    #[test]
    fn load_of_a_session_is_on_the_threads_too() {
        let mut collector = collector();
        let _busy = Tagged::run(BUSY, "sh", &["-c", "while :; do :; done"]);
        collector.sample();
        thread::sleep(Duration::from_millis(400));
        let snapshot = collector.sample();
        let used = usage_of(&snapshot, BUSY).unwrap().cpu_threads;
        assert!((0.2..1.5).contains(&used), "{used}");
        let parts = snapshot.threads.iter().flat_map(|thread| &thread.by);
        let placed: f32 = parts
            .filter(|(by, _)| *by == key(BUSY))
            .map(|part| part.1)
            .sum();
        assert!((placed - used).abs() < 0.2, "{placed} of {used}");
    }

    #[test]
    fn an_empty_process_table_is_a_failed_reading() {
        let mut collector = collector();
        let left = Tagged::run(KEPT, "sleep", &["30"]);
        let mut table = read_table();
        let first = collector.sample_from(at(10), table.clone());
        assert!(usage_of(&first, KEPT).is_some());
        assert_eq!(collector.sample_from(at(11), ProcTable::new()), first);
        assert_eq!(collector.problems().len(), 1);
        // It goes on from the reading before, over all the time that passed.
        table.get_mut(&left.pid()).unwrap().own_ticks += 2 * ticks_per_second();
        let snapshot = collector.sample_from(at(12), table);
        assert_eq!(usage_of(&snapshot, KEPT).unwrap().cpu_threads, 1.0);
        assert!(collector.problems().is_empty());
    }

    #[test]
    fn missing_projects_folder_is_a_problem_not_a_crash() {
        let folder = tempfile::tempdir().unwrap();
        for projects in [folder.path().join("MARKER/projects"), PathBuf::new()] {
            let mut collector = without_cards(Config {
                claude_projects: projects,
                ..Config::nothing()
            });
            assert!(collector.sample().sessions.is_empty());
            let problems = collector.problems();
            assert_eq!(problems.len(), 1);
            assert!(!problems[0].contains("MARKER") && !problems[0].contains('/'));
        }
    }

    #[test]
    fn projects_are_in_the_home_folder() {
        let folder = |home: &str| Config::in_home(Some(home.into())).claude_projects;
        assert_eq!(folder("/home/x"), Path::new("/home/x/.claude/projects"));
        assert_eq!(folder(""), Path::new(""));
        assert_eq!(Config::in_home(None).claude_projects, Path::new(""));
    }

    // ---- Made-up readings ----

    /// This many seconds after the start of a made-up PC.
    fn at(seconds: u64) -> Now {
        Now {
            since_boot: Duration::from_secs(seconds),
            epoch_ms: NOW_MS,
        }
    }

    /// PID, name, start and ticks. PIDs are too high to be real programs.
    type Row<'a> = (i32, &'a str, u64, u64);
    const A: i32 = i32::MAX - 1;
    const B: i32 = i32::MAX - 2;

    fn table(rows: &[Row]) -> ProcTable {
        let stat = |&(pid, name, start, own_ticks): &Row| ProcStat {
            id: ProcId { pid, start },
            ppid: 1,
            name: name.to_string(),
            own_ticks,
            child_ticks: 0,
            last_cpu: 0,
        };
        rows.iter().map(|row| (row.0, stat(row))).collect()
    }

    /// Tags program `pid`, which started at tick 1, with a session.
    fn tagged(pid: i32, session: &str) -> HashMap<ProcId, Vec<Tag>> {
        let tag = Tag {
            agent: AgentKind::Claude,
            session: session.to_string(),
        };
        HashMap::from([(ProcId { pid, start: 1 }, vec![tag])])
    }

    #[test]
    fn after_a_night_asleep_usage_stays_without_load() {
        let mut collector = collector();
        let tags = tagged(A, "a");
        let mut read = |seconds, ticks| {
            let table = table(&[(A, "node", 1, ticks), (B, "firefox", 1, 0)]);
            let snapshot = collector.join(at(seconds), &table, &tags);
            assert_eq!(snapshot.usage.len(), 2);
            snapshot.usage[0].cpu_threads
        };
        let second = ticks_per_second();
        assert_eq!(read(10, 500 * second), 0.0);
        assert_eq!(read(11, 501 * second), 1.0);
        assert_eq!(read(11 + 3 * 3600, 600 * second), 0.0);
        assert_eq!(read(12 + 3 * 3600, 602 * second), 2.0);
    }

    #[test]
    fn a_program_missing_from_one_table_brings_no_past_load() {
        let mut collector = collector();
        let hour = 3600 * ticks_per_second();
        let (idle, other) = ((A, "node", 1, hour), (B, "firefox", 1, 0));
        let mut read = |seconds, rows: &[Row], tags: &HashMap<_, _>| {
            let snapshot = collector.join(at(seconds), &table(rows), tags);
            usage_of(&snapshot, "a").map(|usage| usage.cpu_threads)
        };
        let nothing = HashMap::new();
        assert_eq!(read(4000, &[idle, other], &tagged(A, "a")), Some(0.0));
        assert_eq!(read(4001, &[other], &nothing), None);
        assert_eq!(read(4002, &[idle, other], &nothing), Some(0.0));
        let busy = (A, "node", 1, hour + ticks_per_second());
        assert_eq!(read(4003, &[busy, other], &nothing), Some(1.0));
    }

    #[test]
    fn work_of_codex_inside_claude_belongs_to_codex() {
        let mut collector = collector();
        let rows = [
            (A, "claude", 1, 0),
            (B, "codex", 1, 0),
            (B - 1, "make", 1, 0),
        ];
        let mut table = table(&rows);
        table.get_mut(&B).unwrap().ppid = A;
        table.get_mut(&(B - 1)).unwrap().ppid = B;
        // Codex passes on the ID it was started with, and adds its own.
        let mut tags = tagged(B, "a");
        tags.extend(tagged(B - 1, "a"));
        let command = ProcId {
            pid: B - 1,
            start: 1,
        };
        tags.get_mut(&command).unwrap().push(Tag {
            agent: AgentKind::Codex,
            session: "x".to_string(),
        });
        let snapshot = collector.join(at(1), &table, &tags);
        let owner = Owner::Session(SessionKey {
            agent: AgentKind::Codex,
            id: "x".to_string(),
        });
        let usage = snapshot.usage.iter().find(|usage| usage.owner == owner);
        let usage = usage.map(|usage| (usage.programs, usage.confidence));
        // One of them is Codex's own program, which can have several threads.
        assert_eq!(usage, Some((2, Confidence::Likely)));
        let around = usage_of(&snapshot, "a").unwrap();
        assert_eq!(around.confidence, Confidence::Certain);
    }

    #[test]
    fn work_of_a_helper_belongs_to_the_session_that_started_it() {
        struct WithHelpers(Vec<(&'static str, &'static str)>);
        impl Agent for WithHelpers {
            fn kind(&self) -> AgentKind {
                AgentKind::Claude
            }
            fn host_programs(&self) -> &'static [&'static str] {
                &[]
            }
            fn sessions(&mut self, _: u64) -> Vec<Session> {
                Vec::new()
            }
            fn parent_of(&self, id: &str) -> Option<&str> {
                let mut helpers = self.0.iter();
                helpers.find(|(helper, _)| *helper == id).map(|row| row.1)
            }
            fn problems(&self) -> Vec<String> {
                Vec::new()
            }
        }
        let mut collector = collector();
        let table = table(&[(A, "make", 1, 0)]);
        let owner = |collector: &mut Collector, second| {
            let snapshot = collector.join(at(second), &table, &tagged(A, "helper"));
            snapshot.usage[0].owner.clone()
        };
        for (second, helpers, expected) in [
            (1, vec![], "helper"),
            (2, vec![("helper", "main")], "main"),
            // The logs say no more about it, but its command still runs.
            (3, vec![], "main"),
            // A helper of a helper, and a loop, which only has to end.
            (4, vec![("helper", "above"), ("above", "top")], "top"),
            (5, vec![("helper", "x"), ("x", "helper")], "helper"),
        ] {
            collector.agents = vec![Box::new(WithHelpers(helpers))];
            let expected = Owner::Session(key(expected));
            assert_eq!(owner(&mut collector, second), expected, "{second}");
        }
        // Nothing is kept once the command has ended.
        collector.join(at(6), &self::table(&[(B, "zsh", 1, 0)]), &HashMap::new());
        assert!(collector.parents.is_empty());
    }

    #[test]
    fn sessions_in_another_home_are_shown_too() {
        let (own, sandbox) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let now_ms = Now::read().epoch_ms;
        let projects = own.path().join(".claude/projects");
        write_log(&projects, LEFT, now_ms, 5);
        write_log(&sandbox.path().join(".claude/projects"), BUSY, now_ms, 5);
        let mut collector = without_cards(Config {
            claude_projects: projects,
            more_homes: vec![sandbox.path().to_path_buf(), PathBuf::from("/nowhere")],
            ..Config::nothing()
        });
        let sessions = collector.sample().sessions;
        let mut ids: Vec<_> = sessions.iter().map(|s| s.key.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [LEFT, BUSY]);
        assert!(collector.problems().is_empty());
    }

    #[test]
    fn only_agents_on_this_pc_are_sources() {
        let folder = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config {
            codex_sessions: folder.path().to_path_buf(),
            opencode_database: folder.path().join("MARKER"),
            ..Config::nothing()
        });
        collector.sample();
        let sources = collector.sources();
        let names: Vec<_> = sources.iter().map(|source| source.name).collect();
        assert_eq!(names[6..], ["Claude Code", "Codex"]);
        assert_eq!(sources[7].state, State::Found);
        assert_eq!(sources[7].detail, "Sessions shown now: 0.");
    }

    #[test]
    fn a_codex_program_with_two_threads_belongs_to_neither() {
        let mut collector = collector();
        let rows = [
            (A, "codex", 1, 0),
            (B, "node", 1, 0),
            (B - 1, "make", 1, 0),
            (B - 2, "make", 1, 0),
        ];
        let mut table = table(&rows);
        let mut tags = HashMap::new();
        for (pid, thread) in [(B, None), (B - 1, Some("x")), (B - 2, Some("y"))] {
            table.get_mut(&pid).unwrap().ppid = A;
            let tag = thread.map(|thread| Tag {
                agent: AgentKind::Codex,
                session: thread.to_string(),
            });
            tags.insert(ProcId { pid, start: 1 }, tag.into_iter().collect());
        }
        let snapshot = collector.join(at(1), &table, &tags);
        let rows = snapshot.usage.into_iter().map(|usage| {
            let owner = match usage.owner {
                Owner::Session(key) => key.id,
                Owner::Program(name) => name,
            };
            (owner, usage.confidence, usage.programs)
        });
        let expected = [
            ("x", Confidence::Certain, 1),
            ("y", Confidence::Certain, 1),
            ("codex", Confidence::Unknown, 2),
        ];
        let expected = expected.map(|(owner, sure, programs)| (owner.to_string(), sure, programs));
        assert_eq!(rows.collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_server_that_another_session_uses_makes_its_row_likely() {
        let mut collector = collector();
        let table = table(&[(A, "server", 1, 0), (B, "curl", 1, 0)]);
        let mut tags = tagged(A, "a");
        tags.extend(tagged(B, "b"));
        let mut read = |second, table: &ProcTable, links: Option<Links>| {
            // Connections are read in the first reading, and then in every other.
            if let Some(links) = links {
                collector.connections.links = links;
            }
            let snapshot = collector.join(at(second), table, &tags);
            ["a", "b"].map(|id| usage_of(&snapshot, id).map(|usage| usage.confidence))
        };
        let (certain, likely) = (Some(Confidence::Certain), Some(Confidence::Likely));
        assert_eq!(read(1, &table, None), [certain, certain]);
        assert_eq!(read(2, &table, None), [certain, certain]);
        let links = Links::made_up(&[(B, Some(A), 8080)]);
        assert_eq!(read(3, &table, Some(links)), [likely, certain]);
        // Long after the client has gone.
        let mut alone = table.clone();
        alone.remove(&B);
        for second in 4..20 {
            assert_eq!(read(second, &alone, None), [likely, None]);
        }
    }

    #[test]
    fn usage_is_one_row_per_owner_with_sessions_first() {
        let mut collector = collector();
        let rows = [
            (A, "node", 1, 0),
            (B, "zsh", 1, 0),
            (B - 1, "zsh", 1, 0),
            (B - 2, "bash", 1, 0),
        ];
        let snapshot = collector.join(at(1), &table(&rows), &tagged(A, "a"));
        let rows: Vec<_> = snapshot
            .usage
            .into_iter()
            .map(|usage| (usage.owner, usage.confidence, usage.programs))
            .collect();
        let program = |name: &str| Owner::Program(name.to_string());
        assert_eq!(
            rows,
            [
                (Owner::Session(key("a")), Confidence::Certain, 1),
                (program("bash"), Confidence::Unknown, 1),
                (program("zsh"), Confidence::Unknown, 2),
            ]
        );
    }

    #[test]
    fn traffic_is_one_row_per_owner() {
        let session = Owner::Session(key("a"));
        let owners = HashMap::from([
            (1, session.clone()),
            (2, session.clone()),
            (3, Owner::Program("firefox".to_string())),
        ]);
        let traffic = [
            (None, 2, 5.0, 6.0),
            (Some(1), 1, 10.0, 1.0),
            (Some(2), 2, 20.0, 2.0),
            (Some(3), 4, 30.0, 3.0),
        ];
        let row = |owner: &Owner, connections, received_per_s, sent_per_s| ProgramTraffic {
            owner: owner.clone(),
            connections,
            received_per_s,
            sent_per_s,
        };
        let hidden = Owner::Program("Unknown program".to_string());
        assert_eq!(
            by_owner(&traffic, &owners),
            [
                row(&session, 3, 30.0, 3.0),
                row(&hidden, 2, 5.0, 6.0),
                row(&owners[&3], 4, 30.0, 3.0),
            ]
        );
    }

    #[test]
    fn memory_is_read_again_after_work_or_five_seconds() {
        let mut memory = Memory::default();
        let mut read = |seconds, ticks, start| {
            let mut reads = 0;
            let table = table(&[(A, "node", start, ticks)]);
            memory.update(&table, Duration::from_secs(seconds), |_| {
                reads += 1;
                seconds
            });
            (reads, memory.of(&table[&A]))
        };
        assert_eq!(read(10, 0, 1), (1, 10));
        assert_eq!(read(15, 0, 1), (0, 10));
        assert_eq!(read(16, 0, 1), (1, 16));
        assert_eq!(read(17, 1, 1), (1, 17));
        assert_eq!(read(18, 1, 1), (0, 17));
        // Another program with the same PID.
        assert_eq!(read(19, 1, 2), (1, 19));
    }

    #[test]
    fn tasks_are_read_again_only_after_work() {
        let mut tasks = Tasks::default();
        let mut read = |ticks, start, owner: Owner| {
            let table = table(&[(A, "node", start, ticks)]);
            let mut reads = 0;
            let all = tasks.update(&table, &HashMap::from([(A, owner)]), |_| {
                reads += 1;
                table.values().cloned().collect()
            });
            (reads, all.iter().map(|task| task.ticks).collect::<Vec<_>>())
        };
        let session = || Owner::Session(key("a"));
        assert_eq!(read(5, 1, session()), (1, vec![5]));
        // One that did nothing is still listed, or its time would count anew.
        assert_eq!(read(5, 1, session()), (0, vec![5]));
        assert_eq!(read(6, 1, session()), (1, vec![6]));
        // Another program with the same PID, then one without a session.
        assert_eq!(read(6, 2, session()), (1, vec![6]));
        let program = Owner::Program("node".to_string());
        assert_eq!(read(7, 2, program), (0, vec![]));
    }

    // ---- Sessions ----

    struct MadeUpAgent(Vec<Session>);

    impl Agent for MadeUpAgent {
        fn kind(&self) -> AgentKind {
            AgentKind::Claude
        }
        fn host_programs(&self) -> &'static [&'static str] {
            &["claude"]
        }
        fn sessions(&mut self, _: u64) -> Vec<Session> {
            self.0.clone()
        }
        fn problems(&self) -> Vec<String> {
            Vec::new()
        }
    }

    fn session(id: &str, silent_ms: u64, helpers: usize) -> Session {
        let helper = Helper {
            id: "1".to_string(),
            kind: HelperKind::General,
            activity: Activity::Thinking,
            since_ms: 0,
            steps: Vec::new(),
        };
        Session {
            key: key(id),
            project: "robot".to_string(),
            activity: Activity::Command,
            since_ms: 0,
            seen_ms: NOW_MS - silent_ms,
            steps: Vec::new(),
            helpers: vec![helper; helpers],
        }
    }

    #[test]
    fn a_silent_session_without_programs_or_helpers_is_left_out() {
        let mut collector = collector();
        collector.agents = vec![Box::new(MadeUpAgent(vec![
            session("gone", 30 * MINUTE_MS + 1, 0),
            session("a", 30 * MINUTE_MS + 1, 0),
            session("helped", 30 * MINUTE_MS + 1, 1),
            session("recent", 30 * MINUTE_MS, 0),
        ]))];
        let mut shown = |rows: &[Row]| {
            let snapshot = collector.join(at(1), &table(rows), &tagged(A, "a"));
            let ids = snapshot.sessions.into_iter().map(|session| session.key.id);
            ids.collect::<Vec<_>>()
        };
        assert_eq!(shown(&[(A, "node", 1, 0)]), ["recent", "a", "helped"]);
        assert_eq!(shown(&[(B, "node", 1, 0)]), ["recent", "helped"]);
    }

    /// A log whose only entry is a command that has not ended, written this many
    /// seconds before `now_ms`.
    fn write_log(projects: &Path, id: &str, now_ms: u64, seconds_ago: u64) {
        let folder = projects.join("-work-robot");
        std::fs::create_dir_all(&folder).unwrap();
        let time = UNIX_EPOCH + Duration::from_millis(now_ms - seconds_ago * 1000);
        let path = folder.join(format!("{id}.jsonl"));
        let entry = r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":
            [{"type":"tool_use","id":"1","name":"Bash","input":{}}]}}"#;
        std::fs::write(&path, entry.replace('\n', "") + "\n").unwrap();
        let file = std::fs::File::options().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    #[test]
    fn dead_sessions_do_not_hide_a_live_one() {
        let folder = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config {
            claude_projects: folder.path().to_path_buf(),
            ..Config::nothing()
        });
        let mut shown = |second| {
            let mut now = at(second);
            now.epoch_ms += second * 1000;
            let table = table(&[(A, "node", 1, 0)]);
            let snapshot = collector.join(now, &table, &HashMap::new());
            let ids = snapshot.sessions.into_iter().map(|session| session.key.id);
            ids.collect::<Vec<_>>()
        };
        // Killed in the middle of a command 31 minutes ago, so nothing of them runs.
        for n in 0..12 {
            let id = format!("{n:08}-0000-4000-8000-000000000000");
            write_log(folder.path(), &id, NOW_MS, 31 * 60);
        }
        assert_eq!(shown(1), Vec::<String>::new());
        write_log(folder.path(), BUSY, NOW_MS, 0);
        assert_eq!(shown(7), [BUSY]);
    }

    // ---- Cards and connections ----

    struct MadeUpCards {
        reads: Rc<Cell<u32>>,
        programs: Vec<i32>,
    }

    impl GpuSource for MadeUpCards {
        fn read(&mut self) -> Vec<GpuCard> {
            self.reads.set(self.reads.get() + 1);
            let program = |&pid| GpuProgram {
                pid,
                load: 0.5,
                memory: 0,
            };
            vec![GpuCard {
                name: "Made-up card".to_string(),
                load: 0.9,
                memory_used: 1,
                memory_total: 2,
                temperature_c: Some(40),
                watts: None,
                programs: self.programs.iter().map(program).collect(),
            }]
        }
    }

    /// Puts a card with these programs into the PC. Returns how often it is read.
    fn add_card(collector: &mut Collector, programs: &[i32]) -> Rc<Cell<u32>> {
        let reads = Rc::new(Cell::new(0));
        let source = MadeUpCards {
            reads: Rc::clone(&reads),
            programs: programs.to_vec(),
        };
        let mut source = Some(Box::new(source) as Box<dyn GpuSource>);
        collector.cards = Cards::new(Box::new(move || source.take()));
        reads
    }

    #[test]
    fn connections_are_read_every_four_seconds_and_cards_every_two() {
        let mut collector = collector();
        let cards = add_card(&mut collector, &[]);
        let table = table(&[(A, "node", 1, 0)]);
        let (mut connections_at, mut cards_at) = (Vec::new(), Vec::new());
        for second in 1..=10 {
            let before = cards.get();
            let snapshot = collector.join(at(second), &table, &HashMap::new());
            if collector.connections.read_at == Some(at(second).since_boot) {
                connections_at.push(second);
            }
            if cards.get() > before {
                cards_at.push(second);
            }
            assert_eq!(snapshot.gpus[0].load, 0.9);
        }
        // Both at first, and never together again. The second reading has the
        // connections, so that there are rates as early as possible.
        assert_eq!(connections_at, [1, 2, 6, 10]);
        assert_eq!(cards_at, [1, 3, 5, 7, 9]);
    }

    #[test]
    fn the_system_gets_the_load_that_no_program_accounts_for() {
        let system = || Owner::Program("System".to_string());
        let firefox = || Owner::Program("firefox".to_string());
        // Load of the PC's threads, what the ledger gave firefox and the
        // system, and what is left for the system.
        for (threads, of_firefox, of_system, expected) in [
            (&[0.5, 0.75][..], 1.0, 0.0, 0.25),
            // What the ledger saw of it is part of the rest already.
            (&[0.5, 0.75], 1.0, 0.125, 0.25),
            // The two are not counted at the very same moment.
            (&[0.5, 0.25], 1.0, 0.0, 0.0),
            // The threads could not be read.
            (&[], 1.0, 0.125, 0.125),
        ] {
            let mut loads = HashMap::from([(firefox(), of_firefox), (system(), of_system)]);
            give_rest_to_system(&mut loads, threads);
            assert_eq!(loads[&system()], expected);
            assert_eq!(loads[&firefox()], of_firefox);
        }
    }

    #[test]
    fn the_system_has_a_row_only_where_the_kernel_shows_its_threads() {
        for has_kernel in [true, false] {
            let mut collector = collector();
            let mut table = table(&[(A, "node", 1, 0), (2, "kthreadd", 0, 0)]);
            table.get_mut(&2).unwrap().ppid = 0;
            if !has_kernel {
                table.remove(&2);
            }
            collector.join(at(1), &table, &HashMap::new());
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(200) {}
            let snapshot = collector.join(at(2), &table, &HashMap::new());
            let all: f32 = snapshot.threads.iter().map(|thread| thread.load).sum();
            assert!(all > 0.0);
            let system = Owner::Program("System".to_string());
            let row = snapshot.usage.iter().find(|usage| usage.owner == system);
            assert_eq!(row.map(|row| row.cpu_threads), has_kernel.then_some(all));
        }
    }

    #[test]
    fn after_a_sleep_both_are_read() {
        let mut collector = collector();
        let cards = add_card(&mut collector, &[]);
        let table = table(&[(A, "node", 1, 0)]);
        // Asleep before a turn of the connections, and before one of the cards.
        let mut time = 0;
        for awake in [1, 2, 3] {
            for _ in 0..awake {
                time += 1;
                collector.join(at(time), &table, &HashMap::new());
            }
            time += 3600;
            let before = cards.get();
            collector.join(at(time), &table, &HashMap::new());
            assert_eq!(collector.connections.read_at, Some(at(time).since_boot));
            assert_eq!(cards.get(), before + 1, "{awake}");
        }
    }

    #[test]
    fn card_rows_between_readings_name_only_what_still_runs() {
        let both = [(A, "vllm", 1, 0), (B, "blender", 1, 0)];
        for (then, expected) in [
            (&both[..], &["vllm", "blender"][..]),
            (&both[..1], &["vllm"]),
            // Another program with the same PID.
            (&[(A, "vllm", 1, 0), (B, "firefox", 9, 0)], &["vllm"]),
            // One that has started another program.
            (&[(A, "python", 1, 0)], &["python"]),
        ] {
            let mut collector = collector();
            let reads = add_card(&mut collector, &[A, B]);
            collector.join(at(1), &table(&both), &HashMap::new());
            let snapshot = collector.join(at(2), &table(then), &HashMap::new());
            assert_eq!(reads.get(), 1);
            let users = &snapshot.gpus[0].users;
            let names: Vec<_> = users.iter().map(|user| user.owner.clone()).collect();
            let expected = expected.iter().map(|name| Owner::Program(name.to_string()));
            assert_eq!(names, expected.collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_driver_is_looked_for_once_a_minute() {
        let mut collector = collector();
        let looks = Rc::new(Cell::new(0));
        let count = Rc::clone(&looks);
        collector.cards = Cards::new(Box::new(move || {
            count.set(count.get() + 1);
            // It is loaded in the third minute.
            (count.get() == 3).then(|| {
                let reads = Rc::default();
                let programs = Vec::new();
                Box::new(MadeUpCards { reads, programs }) as Box<dyn GpuSource>
            })
        }));
        let table = table(&[(A, "node", 1, 0)]);
        let mut seen = Vec::new();
        for second in 1..=300 {
            let before = looks.get();
            let snapshot = collector.join(at(second), &table, &HashMap::new());
            if looks.get() > before {
                seen.push((second, snapshot.gpus.len()));
            }
        }
        assert_eq!(seen, [(1, 0), (61, 0), (121, 1)]);
    }

    // ---- Sources ----

    #[test]
    fn every_source_has_a_state_and_a_sentence() {
        let folder = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config {
            claude_projects: folder.path().join("MARKER"),
            ..Config::nothing()
        });
        collector.sample();
        let state = |collector: &Collector, name: &str| {
            let sources = collector.sources();
            sources
                .iter()
                .find(|source| source.name == name)
                .unwrap()
                .state
        };
        assert_eq!(state(&collector, "Programs"), State::Found);
        assert_eq!(state(&collector, "Processor and memory"), State::Found);
        assert_eq!(state(&collector, "Graphics cards"), State::Missing);
        assert_eq!(state(&collector, "Claude Code"), State::Missing);
        std::fs::create_dir(folder.path().join("MARKER")).unwrap();
        assert_eq!(state(&collector, "Claude Code"), State::Found);
        // The first program of this PC is not in the list.
        collector.join(at(1), &table(&[(A, "node", 1, 0)]), &HashMap::new());
        assert_eq!(state(&collector, "Programs"), State::Partly);
        collector.sample_from(at(2), ProcTable::new());
        assert_eq!(state(&collector, "Programs"), State::Missing);
        for source in collector.sources() {
            assert!(source.detail.ends_with('.'), "{}", source.detail);
            assert!(!source.detail.contains("MARKER"), "{}", source.detail);
        }
    }

    #[test]
    fn it_says_when_no_session_id_could_be_read() {
        let mut collector = collector();
        let programs = |collector: &Collector| {
            let source = collector.programs_source();
            (source.state, source.detail)
        };
        collector.is_root = false;
        let table = || {
            let first = first_program_pid();
            let mut table = table(&[(A, "node", 1, 0)]);
            table.insert(first, read_table()[&first].clone());
            table
        };
        // None of these programs can be asked.
        collector.sample_from(at(1), table());
        let said = "Programs running: 2. No program's session ID could be read. \
                    Without one, no load can be matched to a session.";
        assert_eq!(programs(&collector), (State::Partly, said.to_string()));
        // Some can, but have none. That is no fault, unless run as root.
        collector.ids = Ids::NoneFound;
        assert_eq!(programs(&collector), (State::Found, said.to_string()));
        collector.is_root = true;
        assert_eq!(programs(&collector), (State::Partly, said.to_string()));
        collector.ids = Ids::Found;
        let said = "Programs running: 2.".to_string();
        assert_eq!(programs(&collector), (State::Found, said));

        let cards = collector.cards.source(true);
        assert_eq!(cards.state, State::Missing);
        assert_eq!(cards.detail, "They are not read when run as root.");
    }

    #[test]
    fn a_session_id_on_a_program_is_found() {
        let mut collector = collector();
        let _tagged = Tagged::run(SEEN, "sleep", &["30"]);
        collector.sample();
        assert!(collector.ids == Ids::Found);
    }

    #[test]
    fn cards_are_listed_by_name() {
        let mut collector = collector();
        collector.is_root = false;
        add_card(&mut collector, &[]);
        collector.sample();
        let sources = collector.sources();
        let cards = sources
            .iter()
            .find(|source| source.name == "Graphics cards");
        assert_eq!(cards.unwrap().state, State::Found);
        assert_eq!(cards.unwrap().detail, "Made-up card.");
    }

    // ---- Agent presence and snapshot sources ----

    #[test]
    fn no_agents_installed_or_running_gives_empty_agents() {
        let home = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let snapshot = collector.join(at(1), &table(&[(A, "node", 1, 0)]), &HashMap::new());
        assert!(snapshot.agents.is_empty());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["agents"], serde_json::json!([]));
    }

    #[test]
    fn all_installed_agents_are_listed_in_fixed_order() {
        let home = tempfile::tempdir().unwrap();
        for dir in [
            ".claude/projects",
            ".codex/sessions",
            ".grok/sessions",
            ".gemini/antigravity",
        ] {
            std::fs::create_dir_all(home.path().join(dir)).unwrap();
        }
        for file in [".local/share/opencode/opencode.db", ".hermes/state.db"] {
            let path = home.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let snapshot = collector.join(at(1), &table(&[(A, "claude", 1, 0)]), &HashMap::new());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            json["agents"],
            serde_json::json!([
                {"agent": "claude", "is_open": true},
                {"agent": "codex", "is_open": false},
                {"agent": "opencode", "is_open": false},
                {"agent": "hermes", "is_open": false},
                {"agent": "grok", "is_open": false},
                {"agent": "antigravity", "is_open": false},
            ])
        );
    }

    #[test]
    fn place_in_second_home_lists_agent_once() {
        let own = tempfile::tempdir().unwrap();
        let extra = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(own.path().join(".claude/projects")).unwrap();
        std::fs::create_dir_all(extra.path().join(".claude/projects")).unwrap();
        std::fs::create_dir_all(extra.path().join(".gemini/antigravity")).unwrap();
        let mut config = Config::in_home(Some(own.path().into()));
        config.more_homes.push(extra.path().to_path_buf());
        let mut collector = without_cards(config);
        let snapshot = collector.join(at(1), &table(&[(A, "node", 1, 0)]), &HashMap::new());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            json["agents"],
            serde_json::json!([
                {"agent": "claude", "is_open": false},
                {"agent": "antigravity", "is_open": false},
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_or_unreadable_place_is_not_listed() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let home = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        // A symlink to an existing folder, and a broken symlink.
        std::fs::create_dir_all(home.path().join(".claude")).unwrap();
        symlink(target.path(), home.path().join(".claude/projects")).unwrap();
        std::fs::create_dir_all(home.path().join(".grok")).unwrap();
        symlink(
            home.path().join("missing"),
            home.path().join(".grok/sessions"),
        )
        .unwrap();
        // A parent folder that cannot be looked into.
        let sealed = home.path().join(".gemini");
        std::fs::create_dir_all(sealed.join("antigravity")).unwrap();
        std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o000)).unwrap();

        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let snapshot = collector.join(at(1), &table(&[(A, "node", 1, 0)]), &HashMap::new());
        // Restore permissions before any assertion so tempdir always cleans up.
        let _ = std::fs::set_permissions(&sealed, std::fs::Permissions::from_mode(0o700));
        assert!(snapshot.agents.is_empty(), "{:?}", snapshot.agents);
    }

    #[test]
    fn running_agent_without_place_is_listed_and_grok_antigravity_are_not_hosts() {
        let home = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let rows = [
            (A, "grok", 1, 0),
            (B, "agy", 1, 0),
            (B - 1, "opencode-cli", 1, 0),
        ];
        let mut proc_table = table(&rows);
        // A tagged child below grok must not turn grok into a session host.
        proc_table.insert(
            B - 2,
            ProcStat {
                id: ProcId {
                    pid: B - 2,
                    start: 1,
                },
                ppid: A,
                name: "bash".to_string(),
                own_ticks: 0,
                child_ticks: 0,
                last_cpu: 0,
            },
        );
        let tags = HashMap::from([(
            ProcId {
                pid: B - 2,
                start: 1,
            },
            vec![Tag {
                agent: AgentKind::Grok,
                session: "g".to_string(),
            }],
        )]);
        let snapshot = collector.join(at(1), &proc_table, &tags);
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            json["agents"],
            serde_json::json!([
                {"agent": "opencode", "is_open": true},
                {"agent": "grok", "is_open": true},
                {"agent": "antigravity", "is_open": true},
            ])
        );
        // grok stays an ordinary program, not a host of session grok:g.
        assert!(
            snapshot
                .usage
                .iter()
                .any(|row| { row.owner == Owner::Program("grok".to_string()) })
        );
        // `antigravity` process name also counts as Antigravity open.
        let snapshot = collector.join(at(2), &table(&[(A, "antigravity", 1, 0)]), &HashMap::new());
        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(
            json["agents"],
            serde_json::json!([{"agent": "antigravity", "is_open": true}])
        );
    }

    #[test]
    fn places_are_checked_once_a_minute_while_programs_update_every_reading() {
        let home = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let idle = table(&[(A, "node", 1, 0)]);
        let open = table(&[(A, "claude", 1, 0)]);
        // First reading: nothing installed.
        let s1 = collector.join(at(1), &idle, &HashMap::new());
        assert!(s1.agents.is_empty());
        // Create place right after first reading: not seen before a minute passes.
        std::fs::create_dir_all(home.path().join(".claude/projects")).unwrap();
        let s2 = collector.join(at(30), &idle, &HashMap::new());
        assert!(s2.agents.is_empty());
        // Running program is seen at once, even before the minute passes.
        let s3 = collector.join(at(31), &open, &HashMap::new());
        assert_eq!(s3.agents.len(), 1);
        assert!(s3.agents[0].is_open);
        // Program closes at second 32 -> not listed again until minute passes.
        let s4 = collector.join(at(32), &idle, &HashMap::new());
        assert!(s4.agents.is_empty());
        // At second 61 (60s after first check), place is discovered.
        let s5 = collector.join(at(61), &idle, &HashMap::new());
        assert_eq!(s5.agents.len(), 1);
        assert!(!s5.agents[0].is_open);
    }

    #[test]
    fn snapshot_sources_match_collector_sources() {
        let home = tempfile::tempdir().unwrap();
        let mut collector = without_cards(Config::in_home(Some(home.path().into())));
        let snapshot = collector.sample();
        assert_eq!(snapshot.sources, collector.sources());
        let json = serde_json::to_value(&snapshot).unwrap();
        let sources = json["sources"].as_array().unwrap();
        assert!(sources.len() >= 7);
        for source in sources {
            assert!(source["name"].is_string());
            let state = source["state"].as_str().unwrap();
            assert!(["found", "partly", "missing"].contains(&state), "{state}");
            assert!(source["detail"].as_str().unwrap().ends_with('.'));
        }
    }
}
