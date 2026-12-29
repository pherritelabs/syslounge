//! Readings of the machine. Platform code lives only under `linux/` or
//! `windows/`.

use std::collections::HashMap;

use crate::model::AgentKind;

/// One program. The start time tells it apart from a later one with the same PID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProcId {
    pub pid: i32,
    /// When it started, in clock ticks since boot.
    pub start: u64,
}

/// What the system says about one program or task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcStat {
    pub id: ProcId,
    pub ppid: i32,
    /// The kernel's process name, never a command line.
    pub name: String,
    /// Processor time it used itself, in clock ticks.
    pub own_ticks: u64,
    /// Processor time of the children it has waited for, in clock ticks.
    pub child_ticks: u64,
    /// The processor thread it last ran on.
    pub last_cpu: u32,
}

/// Programs by PID.
pub type ProcTable = HashMap<i32, ProcStat>;

/// What changes from one reading of the whole PC to the next.
#[derive(Clone, Debug, PartialEq)]
pub struct MachineReading {
    /// Busy share of every processor thread, from 0 to 1, by thread number.
    pub loads: Vec<f32>,
    /// Memory in use, in bytes.
    pub memory_used: u64,
    /// Bytes per second over all physical network cards.
    pub received_per_s: f64,
    pub sent_per_s: f64,
}

/// A session ID found on a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub agent: AgentKind,
    /// A full UUID in lower case, or an ID of one of the other forms.
    pub session: String,
}

/// The bookkeeping of reading tags, which both systems share.
mod tags_core;
pub use tags_core::extract_tags;

mod connections;
pub use connections::{Conn, Links, SocketReading, is_private};

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{
    BatteryReader, DriveReader, HeatReader, MachineReader, SocketReader, TableReader, TagReader,
    nvidia_driver_is_ready, parse_cpu_list, parse_stat, private_memory, read_table, read_tasks,
    runs_as_root, since_boot, ticks_per_second,
};

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{
    BatteryReader, DriveReader, HeatReader, MachineReader, SocketReader, TableReader, TagReader,
    nvidia_driver_is_ready, private_memory, read_table, read_tasks, runs_as_root, since_boot,
    ticks_per_second,
};
