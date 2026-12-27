//! The clocks that readings are measured with.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// Time since this PC started, including the time it slept.
pub fn since_boot() -> Duration {
    // This clock never fails and is never negative.
    clock_gettime(ClockId::Boottime)
        .try_into()
        .unwrap_or_default()
}

/// How many clock ticks the kernel counts in a second of processor time.
pub fn ticks_per_second() -> u64 {
    rustix::param::clock_ticks_per_second()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_counts_since_boot() {
        let before = since_boot();
        let uptime = std::fs::read_to_string("/proc/uptime").unwrap();
        let after = since_boot();
        let seconds: f64 = uptime.split(' ').next().unwrap().parse().unwrap();
        // That file has two decimals and is rounded down.
        assert!(before.as_secs_f64() - 0.01 <= seconds && seconds <= after.as_secs_f64());
    }
}
