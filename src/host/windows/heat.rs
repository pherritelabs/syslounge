//! How warm the processor is.
//!
//! Windows hands out a temperature only through the thermal zones of a few
//! machines, which this program cannot ask without more rights. So the warmth
//! is not shown, and the room leaves the meter dark.

use std::time::Duration;

use crate::model::CpuHeat;

pub struct HeatReader {}

impl Default for HeatReader {
    fn default() -> Self {
        Self::new()
    }
}

impl HeatReader {
    pub fn new() -> Self {
        Self {}
    }

    pub fn read(&mut self, _elapsed: Duration) -> CpuHeat {
        CpuHeat {
            temperature_c: None,
            slowed: false,
        }
    }
}
