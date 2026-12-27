//! Joins readings of the machine with sessions: who owns what.
//!
//! Pure functions and in-memory state only: no files, no clock.

mod cpu;
mod gpu;
mod owner;
mod racks;
mod starters;

pub(crate) use cpu::LONGEST_GAP;
pub use cpu::{CpuLedger, Interval};
pub use gpu::GpuAskers;
pub(crate) use gpu::sureness;
pub use owner::Ownership;
pub(crate) use owner::{SYSTEM, has_kernel, is_in};
pub use racks::{RackLedger, TaskTicks};
