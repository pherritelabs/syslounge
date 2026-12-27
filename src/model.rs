//! Every type that leaves the collector.
//!
//! The JSON form of these types is the feed. Raise [`FEED_VERSION`] when a
//! change would break a reader.

use serde::{Serialize, Serializer};

/// Version of the feed format.
pub const FEED_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Claude,
    Codex,
    /// The product writes its name as one word.
    #[serde(rename = "opencode")]
    OpenCode,
    Hermes,
    Grok,
    Antigravity,
}

impl AgentKind {
    /// The same name serde writes for this agent.
    fn name(self) -> &'static str {
        match self {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::OpenCode => "opencode",
            AgentKind::Hermes => "hermes",
            AgentKind::Grok => "grok",
            AgentKind::Antigravity => "antigravity",
        }
    }
}

/// An agent that is installed or running on this PC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AgentPresence {
    pub agent: AgentKind,
    pub is_open: bool,
}

/// How well a source of readings works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Found,
    Partly,
    Missing,
}

/// One source of readings, and what the last one said about it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    pub name: &'static str,
    pub state: State,
    /// Plain sentences with counts and product names only: no paths, IDs,
    /// project names, addresses or error texts.
    pub detail: String,
}

/// One session of one agent. Written as `"claude:<id>"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey {
    pub agent: AgentKind,
    pub id: String,
}

impl Serialize for SessionKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{}:{}", self.agent.name(), self.id))
    }
}

/// Who a load belongs to. Written as `{"session": ...}` or `{"program": ...}`.
/// Sorted, sessions come first.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Session(SessionKey),
    /// The kernel's process name, never a command line.
    Program(String),
}

/// How sure we are that a load belongs to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Certain,
    Likely,
    Shared,
    Unknown,
}

/// What kind of online work a session is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OnlineKind {
    Search,
    Page,
    Browser,
    App,
}

/// What a session or helper is doing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Activity {
    Files,
    Command,
    Online(OnlineKind),
    Thinking,
    Waiting,
}

/// The kind of a past step. It never carries text from a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    ReadFile,
    ChangedFile,
    SearchedFiles,
    RanCommand,
    SearchedWeb,
    ReadPage,
    UsedBrowser,
    UsedApp,
    StartedHelper,
    AskedYou,
    GotMessage,
    Finished,
    Other,
}

/// One past step, with how many times it happened in a row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    pub kind: StepKind,
    pub count: u32,
    pub at_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HelperKind {
    General,
    Explore,
    Plan,
    Other,
}

/// A helper that a session started.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Helper {
    pub id: String,
    pub kind: HelperKind,
    pub activity: Activity,
    pub since_ms: u64,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Session {
    pub key: SessionKey,
    /// Project name. The only user text that is shown.
    pub project: String,
    pub activity: Activity,
    pub since_ms: u64,
    pub seen_ms: u64,
    pub steps: Vec<Step>,
    pub helpers: Vec<Helper>,
}

/// Processor and memory use of one owner.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Usage {
    pub owner: Owner,
    pub confidence: Confidence,
    pub cpu_threads: f32,
    pub memory_bytes: u64,
    pub programs: u32,
}

/// Load of one processor thread, and the sessions that cause it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThreadLoad {
    pub load: f32,
    pub by: Vec<(SessionKey, f32)>,
}

/// One owner's use of a graphics card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GpuUse {
    pub owner: Owner,
    pub confidence: Confidence,
    /// Name of the program that uses the card for this owner, if any.
    pub through: Option<String>,
    pub shared_with: Vec<SessionKey>,
    pub load: f32,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GpuReading {
    pub name: String,
    pub load: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    pub temperature_c: Option<u32>,
    pub watts: Option<f32>,
    pub users: Vec<GpuUse>,
}

/// Network traffic of one owner.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProgramTraffic {
    pub owner: Owner,
    pub connections: u32,
    pub received_per_s: f64,
    pub sent_per_s: f64,
}

/// Network traffic of the whole PC, in bytes per second.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Network {
    pub received_per_s: f64,
    pub sent_per_s: f64,
    pub programs: Vec<ProgramTraffic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DriveKind {
    Ssd,
    Hdd,
}

/// One physical drive with at least one file system in use.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Drive {
    /// "System", "Home" or "Drive 2", never its label or path.
    pub name: String,
    pub kind: DriveKind,
    /// Bytes, over all its file systems in use.
    pub used: u64,
    pub total: u64,
    pub read_per_s: f64,
    pub written_per_s: f64,
}

/// How warm the processor is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CpuHeat {
    /// None if the PC does not report it.
    pub temperature_c: Option<u32>,
    /// Whether it slowed itself down to cool off since the last reading.
    pub slowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryState {
    Charging,
    Draining,
    /// Plugged in, and neither charging nor draining.
    Full,
}

/// The battery of this PC, or all of them together.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BatteryReading {
    /// From 0 to 1.
    pub level: f32,
    pub state: BatteryState,
    pub watts: Option<f32>,
    /// Only while it drains.
    pub minutes_left: Option<u32>,
}

/// Facts about the PC that do not change while running.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Machine {
    pub cpu_name: String,
    /// Numbers of the threads that run on fast cores.
    pub fast_threads: Vec<u32>,
    pub memory_total: u64,
}

/// One reading of the whole PC.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    pub version: u32,
    pub at_ms: u64,
    pub machine: Machine,
    pub memory_used: u64,
    pub threads: Vec<ThreadLoad>,
    pub usage: Vec<Usage>,
    pub gpus: Vec<GpuReading>,
    pub cpu: CpuHeat,
    pub drives: Vec<Drive>,
    /// None on a PC without one.
    pub battery: Option<BatteryReading>,
    pub network: Network,
    pub sessions: Vec<Session>,
    pub agents: Vec<AgentPresence>,
    pub sources: Vec<Source>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(agent: AgentKind, id: &str) -> SessionKey {
        SessionKey {
            agent,
            id: id.to_string(),
        }
    }

    #[test]
    fn session_key_serialises_as_agent_colon_id() {
        let json = serde_json::to_value(key(AgentKind::Claude, "abc")).unwrap();
        assert_eq!(json, json!("claude:abc"));
    }

    #[test]
    fn agent_names_are_pinned() {
        for (agent, name) in [
            (AgentKind::Claude, "claude"),
            (AgentKind::Codex, "codex"),
            (AgentKind::OpenCode, "opencode"),
            (AgentKind::Hermes, "hermes"),
            (AgentKind::Grok, "grok"),
            (AgentKind::Antigravity, "antigravity"),
        ] {
            assert_eq!(serde_json::to_value(agent).unwrap(), json!(name));
            assert_eq!(
                serde_json::to_value(key(agent, "x")).unwrap(),
                json!(format!("{name}:x"))
            );
        }
    }

    #[test]
    fn session_key_prefix_matches_agent_kind_name() {
        for agent in [
            AgentKind::Claude,
            AgentKind::Codex,
            AgentKind::OpenCode,
            AgentKind::Hermes,
            AgentKind::Grok,
            AgentKind::Antigravity,
        ] {
            let name = serde_json::to_value(agent).unwrap();
            let expected = format!("{}:x", name.as_str().unwrap());
            let json = serde_json::to_value(key(agent, "x")).unwrap();
            assert_eq!(json, json!(expected));
        }
    }

    #[test]
    fn owner_serialises_with_a_tag() {
        let session = Owner::Session(key(AgentKind::Claude, "abc"));
        let program = Owner::Program("firefox".to_string());
        assert_eq!(
            serde_json::to_value(session).unwrap(),
            json!({"session": "claude:abc"})
        );
        assert_eq!(
            serde_json::to_value(program).unwrap(),
            json!({"program": "firefox"})
        );
    }

    #[test]
    fn snapshot_carries_feed_version() {
        let snapshot = Snapshot {
            version: FEED_VERSION,
            at_ms: 0,
            machine: Machine {
                cpu_name: String::new(),
                fast_threads: Vec::new(),
                memory_total: 0,
            },
            memory_used: 0,
            threads: Vec::new(),
            usage: Vec::new(),
            gpus: Vec::new(),
            cpu: CpuHeat {
                temperature_c: Some(41),
                slowed: false,
            },
            drives: vec![Drive {
                name: "System".to_string(),
                kind: DriveKind::Ssd,
                used: 1,
                total: 2,
                read_per_s: 0.0,
                written_per_s: 0.0,
            }],
            battery: Some(BatteryReading {
                level: 0.5,
                state: BatteryState::Draining,
                watts: None,
                minutes_left: Some(95),
            }),
            network: Network {
                received_per_s: 0.0,
                sent_per_s: 0.0,
                programs: Vec::new(),
            },
            sessions: Vec::new(),
            agents: vec![
                AgentPresence {
                    agent: AgentKind::Claude,
                    is_open: true,
                },
                AgentPresence {
                    agent: AgentKind::Antigravity,
                    is_open: false,
                },
            ],
            sources: vec![
                Source {
                    name: "Graphics cards",
                    state: State::Found,
                    detail: "Made-up card.".to_string(),
                },
                Source {
                    name: "Programs",
                    state: State::Partly,
                    detail: "Partly.".to_string(),
                },
                Source {
                    name: "Claude Code",
                    state: State::Missing,
                    detail: "Missing.".to_string(),
                },
            ],
        };
        let json = serde_json::to_value(snapshot).unwrap();
        assert_eq!(json["version"], 1);
        // The page looks for these names.
        assert_eq!(json["cpu"], json!({"temperature_c": 41, "slowed": false}));
        assert_eq!(json["drives"][0]["kind"], "ssd");
        assert_eq!(json["battery"]["state"], "draining");
        assert_eq!(
            json["agents"],
            json!([
                {"agent": "claude", "is_open": true},
                {"agent": "antigravity", "is_open": false}
            ])
        );
        assert_eq!(
            json["sources"],
            json!([
                {"name": "Graphics cards", "state": "found", "detail": "Made-up card."},
                {"name": "Programs", "state": "partly", "detail": "Partly."},
                {"name": "Claude Code", "state": "missing", "detail": "Missing."}
            ])
        );
    }
}
