//! Readings of the graphics cards. Nothing here knows about agents.
//!
//! Known limit: only NVIDIA cards are read so far. AMD and Intel cards do not
//! show up yet.

pub(crate) mod models;
mod nvidia;

pub use nvidia::nvidia;

/// One program's use of a card.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuProgram {
    pub pid: i32,
    /// Share of the card's time, from 0 to 1.
    pub load: f32,
    /// Card memory in bytes. 0 if the driver cannot tell.
    pub memory: u64,
}

/// What one card is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuCard {
    /// The product name.
    pub name: String,
    /// Share of the time it was busy, from 0 to 1. 0 if the card cannot tell.
    pub load: f32,
    /// Memory in bytes. 0 if the card cannot tell.
    pub memory_used: u64,
    pub memory_total: u64,
    pub temperature_c: Option<u32>,
    pub watts: Option<f32>,
    /// Every program on the card once, by PID.
    pub programs: Vec<GpuProgram>,
}

/// Something that reads graphics cards.
pub trait GpuSource {
    /// The cards that answer now.
    fn read(&mut self) -> Vec<GpuCard>;
}
