//! Reads what each AI agent is doing from its own logs.
//!
//! Logs hold prompts, commands and file contents. An adapter turns them into
//! kinds, times, counts and IDs, and passes no text on except the project name.
//! Nothing here knows about programs, processors or other hardware.

mod claude;
mod codex;
mod grok;
mod hermes;
mod opencode;
mod tail;

pub use claude::Claude;
pub use codex::Codex;
pub use grok::Grok;
pub use hermes::Hermes;
pub use opencode::OpenCode;

use crate::model::{AgentKind, Session};

/// Reads the sessions of one kind of agent.
pub trait Agent {
    fn kind(&self) -> AgentKind;

    /// Process names of the programs that run this agent's sessions.
    fn host_programs(&self) -> &'static [&'static str];

    /// Whether one of these programs can run several sessions at a time.
    ///
    /// Known limit: once its commands have shown two, also one after the other,
    /// its own load and that of what it started without an ID belong to neither,
    /// for as long as it runs. In these cases the result can be wrong, so it is
    /// marked as likely, and with it all of that session's load and memory:
    /// - Before a second session shows a command, all of that goes to the first
    ///   one. This is worst in `snapshot`, which takes only three readings.
    /// - A helper that detached stays with the first session, if its parent
    ///   without an ID ended before the second one showed up.
    /// - A shared program that a Claude command started counts for that Claude
    ///   session, whoever uses it. So does what it started with that session's ID
    ///   and none of its own.
    fn shares_programs(&self) -> bool {
        false
    }

    /// The sessions that may still run at `now_ms`, in a stable order. The logs
    /// cannot tell for sure, and the collector shows only some of them. Helpers
    /// come in an order that never changes, oldest first if the agent tells it.
    fn sessions(&mut self, now_ms: u64) -> Vec<Session>;

    /// The session that started this one, if it is a helper with an ID of its own.
    /// Commands of such a helper carry that ID. It knows those that the last
    /// `sessions` looked at.
    fn parent_of(&self, _id: &str) -> Option<&str> {
        None
    }

    /// What went wrong in the last reading, in plain sentences without names,
    /// paths or log text.
    fn problems(&self) -> Vec<String>;
}
