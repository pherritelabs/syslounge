//! What the tests against the real system share.
#![allow(dead_code)] // No test file needs all of it.

use std::ffi::OsStr;
#[cfg(unix)]
use std::fs;
use std::process::Command;

/// A command without the session of the agent that may be running the tests.
/// What it starts would otherwise be credited to that session.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("CODEX_THREAD_ID")
        .env_remove("OPENCODE_SESSION_ID")
        .env_remove("HERMES_SESSION_ID");
    command
}

/// What Linux counted for one program. Read here without the parser that is
/// under test.
pub struct Counted {
    /// Processor time in seconds: its own, and that of the children it has
    /// waited for. The latter is what `RUSAGE_CHILDREN` gives.
    pub own: f64,
    pub children: f64,
    /// Page faults of those children. Every program has some, however short.
    pub child_faults: u64,
}

/// `pid` is a number or `self`.
#[cfg(unix)]
pub fn counted(pid: &str) -> Counted {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let after_name = stat.rsplit_once(") ").unwrap().1;
    // The first of these is field 3 in the manual.
    let fields: Vec<&str> = after_name.split(' ').collect();
    let field = |number: usize| fields[number - 3].parse::<u64>().unwrap();
    let ticks = rustix::param::clock_ticks_per_second() as f64;
    Counted {
        own: (field(14) + field(15)) as f64 / ticks,
        children: (field(16) + field(17)) as f64 / ticks,
        child_faults: field(11) + field(13),
    }
}
