//! The Windows readers.
//!
//! They speak to the system through its own interfaces, not through FFI
//! helpers of a library, and need no more rights than this program was
//! started with.

mod battery;
mod clock;
mod driver;
mod drives;
mod heat;
mod machine;
mod process;
mod sockets;
mod tags;

pub use battery::BatteryReader;
pub use clock::{since_boot, ticks_per_second};
pub use driver::{nvidia_driver_is_ready, runs_as_root};
pub use drives::DriveReader;
pub use heat::HeatReader;
pub use machine::MachineReader;
pub use process::{TableReader, private_memory, read_table, read_tasks};
pub use sockets::SocketReader;
pub use tags::TagReader;
