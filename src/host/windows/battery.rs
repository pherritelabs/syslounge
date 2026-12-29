//! The battery of this PC, as power management knows it.
//!
//! The power it takes is not reported, so that part of the room stays dark
//! where Linux can fill it.

use std::time::Duration;

use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

use crate::model::{BatteryReading, BatteryState};

const CHARGING: u8 = 8;
const NO_BATTERY: u8 = 128;
const NOT_KNOWN: u16 = 255;

pub struct BatteryReader {}

impl Default for BatteryReader {
    fn default() -> Self {
        Self::new()
    }
}

impl BatteryReader {
    pub fn new() -> Self {
        Self {}
    }

    pub fn read(&mut self, _elapsed: Duration) -> Option<BatteryReading> {
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
            return None;
        }
        if status.BatteryFlag & NO_BATTERY != 0 || status.BatteryFlag == NOT_KNOWN as u8 {
            return None;
        }
        if status.BatteryLifePercent == NOT_KNOWN as u8 {
            return None;
        }
        Some(BatteryReading {
            level: status.BatteryLifePercent as f32 / 100.0,
            state: state(&status),
            watts: None,
            minutes_left: minutes_left(&status),
        })
    }
}

fn state(status: &SYSTEM_POWER_STATUS) -> BatteryState {
    if status.BatteryFlag & CHARGING != 0 {
        BatteryState::Charging
    } else if status.ACLineStatus == 1 {
        // Plugged in and not filling: the power comes from the cable.
        BatteryState::Full
    } else {
        BatteryState::Draining
    }
}

fn minutes_left(status: &SYSTEM_POWER_STATUS) -> Option<u32> {
    // The seconds left are given only while the battery drains, and may be
    // unknown there too.
    (status.ACLineStatus == 0 && status.BatteryLifeTime != u32::MAX)
        .then_some(status.BatteryLifeTime / 60)
}
