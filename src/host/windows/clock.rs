//! How long the PC has been on, and how long one tick is.

use std::time::Duration;

use windows_sys::Win32::System::SystemInformation::GetTickCount64;

/// Since this PC was started, also counting the time it slept.
pub fn since_boot() -> Duration {
    Duration::from_millis(unsafe { GetTickCount64() })
}

/// The ticks of a reading are 100 ns each, as the times of programs and of the
/// processor steps are handed over.
pub fn ticks_per_second() -> u64 {
    10_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_reading_is_not_earlier() {
        let first = since_boot();
        let second = since_boot();
        assert!(second >= first);
    }
}
