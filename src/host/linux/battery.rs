//! The battery of the PC, or all of them together.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::machine::text;
use crate::model::{BatteryReading, BatteryState};

/// How long since the last search before the batteries are looked for again,
/// where there are none.
const SEARCH_EVERY: Duration = Duration::from_secs(60);
/// The µW in one watt, the µAh in one Ah, and the µWh in one Wh.
const WATT: u64 = 1_000_000;
/// The most minutes that are told: 48 hours.
const MOST_MINUTES: f64 = 48.0 * 60.0;

/// What one battery folder says, in the units of the reader: energy in µWh
/// and power in µW.
struct Battery {
    /// The energy now and full.
    now: Option<u64>,
    full: Option<u64>,
    /// The capacity in percent, where the energies are missing.
    capacity: Option<u32>,
    /// The power now.
    power: Option<u64>,
    draining: bool,
    charging: bool,
}

impl Battery {
    fn at(folder: &Path) -> Self {
        // A figure that is missing or nonsense is nothing.
        let figure = |name: &str| text(folder.join(name)).trim().parse::<u64>().ok();
        // Power and current are negative on some: take the absolute value.
        let signed = |name: &str| {
            text(folder.join(name))
                .trim()
                .parse::<i64>()
                .ok()
                .map(i64::unsigned_abs)
        };
        let voltage = figure("voltage_now");
        // Some give charge instead of energy: each times the voltage, divided
        // by 1,000,000.
        let charge = |name: &str| {
            voltage
                .zip(figure(name))
                .and_then(|(v, ah)| ah.checked_mul(v))
                .map(|uw| uw / WATT)
        };
        let status = text(folder.join("status")).trim().to_string();
        Self {
            now: figure("energy_now").or_else(|| charge("charge_now")),
            full: figure("energy_full")
                .or_else(|| charge("charge_full"))
                .filter(|full| *full > 0),
            capacity: text(folder.join("capacity")).trim().parse::<u32>().ok(),
            power: signed("power_now").or_else(|| {
                voltage
                    .zip(signed("current_now"))
                    .and_then(|(v, ua)| ua.checked_mul(v))
                    .map(|uw| uw / WATT)
            }),
            draining: status == "Discharging",
            charging: status == "Charging",
        }
    }
}

/// Reads the battery. It keeps the batteries of the last search.
pub struct BatteryReader {
    /// The folder that holds `sys`.
    root: PathBuf,
    /// The battery folders of the last search.
    batteries: Vec<PathBuf>,
    /// The time since the last search. `None` before the first.
    since: Option<Duration>,
}

impl Default for BatteryReader {
    fn default() -> Self {
        Self::new()
    }
}

impl BatteryReader {
    pub fn new() -> Self {
        Self::at(Path::new("/"))
    }

    fn at(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            batteries: Vec::new(),
            since: None,
        }
    }

    /// The battery of this PC, or all of them together, or `None` where there
    /// is none.
    pub fn read(&mut self, elapsed: Duration) -> Option<BatteryReading> {
        self.since = self.since.map(|time| time.saturating_add(elapsed));
        // Without a battery, look again only every 60 s of elapsed.
        let due = self.since.is_none_or(|time| time >= SEARCH_EVERY);
        if due && self.batteries.is_empty() {
            self.since = Some(Duration::ZERO);
            self.batteries = find_batteries(&self.root);
        }
        let reading = self.reading();
        if reading.is_none() {
            // It may have been taken out, and can come back as another one.
            self.batteries.clear();
        }
        reading
    }

    /// The reading of the batteries of the last search.
    fn reading(&self) -> Option<BatteryReading> {
        let batteries: Vec<Battery> = self
            .batteries
            .iter()
            .map(|folder| Battery::at(folder))
            .collect();
        if batteries.is_empty() {
            return None;
        }
        // Any battery Discharging makes the state Draining; otherwise any
        // Charging makes it Charging; everything else is Full.
        let state = if batteries.iter().any(|battery| battery.draining) {
            BatteryState::Draining
        } else if batteries.iter().any(|battery| battery.charging) {
            BatteryState::Charging
        } else {
            BatteryState::Full
        };
        // The level: the sum of the energies, at most 1. Where any battery
        // lacks them, the mean of the capacities in percent; one with neither
        // is left out.
        let level = if batteries
            .iter()
            .all(|battery| battery.now.is_some() && battery.full.is_some())
        {
            let now = sum(batteries.iter().filter_map(|battery| battery.now));
            let full = sum(batteries.iter().filter_map(|battery| battery.full));
            (now as f64 / full as f64).min(1.0) as f32
        } else {
            let capacities: Vec<u32> = batteries
                .iter()
                .filter_map(|battery| battery.capacity)
                .collect();
            if capacities.is_empty() {
                return None;
            }
            let mean = capacities.iter().sum::<u32>() as f32 / capacities.len() as f32 / 100.0;
            mean.min(1.0)
        };
        // The watts: the sum of the powers, none where no battery tells it.
        let powers: Vec<u64> = batteries
            .iter()
            .filter_map(|battery| battery.power)
            .collect();
        let watts = (!powers.is_empty()).then(|| sum(powers.iter().copied()) as f32 / WATT as f32);
        // The minutes left: the energy left over the power, told only while
        // it drains, where both are known and the power is over 0.1 W, and
        // not over 48 hours.
        let minutes_left = if state == BatteryState::Draining
            && batteries.iter().all(|battery| battery.now.is_some())
            && !powers.is_empty()
        {
            let now = sum(batteries.iter().filter_map(|battery| battery.now));
            let power = sum(powers.iter().copied());
            if power > WATT / 10 {
                let minutes = now as f64 / power as f64 * 60.0;
                if minutes <= MOST_MINUTES {
                    Some(minutes.round() as u32)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        Some(BatteryReading {
            level,
            state,
            watts,
            minutes_left,
        })
    }
}

/// The sum of the figures, never overflowing.
fn sum(numbers: impl IntoIterator<Item = u64>) -> u64 {
    numbers
        .into_iter()
        .fold(0, |total, number| total.saturating_add(number))
}

/// The battery folders of the PC: `type` = `Battery`, no `scope` = `Device`
/// (that is a mouse or headset), and no `present` = `0`.
fn find_batteries(root: &Path) -> Vec<PathBuf> {
    let mut batteries: Vec<PathBuf> = fs::read_dir(root.join("sys/class/power_supply"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|folder| {
            text(folder.join("type")).trim() == "Battery"
                && text(folder.join("scope")).trim() != "Device"
                && text(folder.join("present")).trim() != "0"
        })
        .collect();
    // In a known order.
    batteries.sort_unstable();
    batteries
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A folder under `sys/class/power_supply` with the given files.
    fn supply(root: &Path, name: &str, files: &[(&str, &str)]) {
        let dir = format!("sys/class/power_supply/{name}");
        std::fs::create_dir_all(root.join(&dir)).unwrap();
        for (file, value) in files {
            write(root, &format!("{dir}/{file}"), value);
        }
    }

    /// A battery of the PC with energy files: now and full in µWh, power in
    /// µW where given, and a status.
    fn battery(root: &Path, name: &str, now: u64, full: u64, power: Option<u64>, status: &str) {
        let now = now.to_string();
        let full = full.to_string();
        let power = power.map(|power| power.to_string());
        let mut files = vec![
            ("type", "Battery\n"),
            ("energy_now", &now),
            ("energy_full", &full),
            ("status", status),
        ];
        if let Some(power) = power.as_ref() {
            files.push(("power_now", power));
        }
        supply(root, name, &files);
    }

    #[test]
    fn the_level_is_the_sum_of_the_energies_at_most_one() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 50, None, "Discharging\n");
        battery(root.path(), "BAT1", 10, 50, None, "Discharging\n");
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        // (30 + 10) of (50 + 50).
        assert!((reading.level - 0.4).abs() < 1e-6, "{}", reading.level);
        assert_eq!(reading.state, BatteryState::Draining);
        // Where the energy now is more than the full, it is at most 1.
        battery(root.path(), "BAT0", 80, 50, None, "Discharging\n");
        battery(root.path(), "BAT1", 60, 50, None, "Discharging\n");
        let reading = reader.read(SECOND).unwrap();
        assert_eq!(reading.level, 1.0);
    }

    #[test]
    fn a_charge_battery_gives_energy_and_power() {
        let root = tempfile::tempdir().unwrap();
        // Some give charge instead: each times the voltage, divided by
        // 1,000,000. Power and current are negative on some.
        supply(
            root.path(),
            "BAT0",
            &[
                ("type", "Battery\n"),
                ("charge_now", "3000000\n"),
                ("charge_full", "5000000\n"),
                ("current_now", "-2000000\n"),
                ("voltage_now", "12000000\n"),
                ("status", "Discharging\n"),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        // 3 Ah of 5 Ah at 12 V: 36 Wh of 60 Wh, and 24 W.
        assert!((reading.level - 0.6).abs() < 1e-6, "{}", reading.level);
        assert!((reading.watts.unwrap() - 24.0).abs() < 1e-6);
        // 36 Wh at 24 W is 1.5 h, which is 90 minutes.
        assert_eq!(reading.minutes_left, Some(90));
    }

    #[test]
    fn where_energy_is_lacking_the_capacities_mean() {
        let root = tempfile::tempdir().unwrap();
        supply(
            root.path(),
            "BAT0",
            &[
                ("type", "Battery\n"),
                ("capacity", "80\n"),
                ("status", "Discharging\n"),
            ],
        );
        supply(
            root.path(),
            "BAT1",
            &[
                ("type", "Battery\n"),
                ("capacity", "60\n"),
                ("status", "Discharging\n"),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        assert!((reading.level - 0.7).abs() < 1e-6, "{}", reading.level);
    }

    #[test]
    fn a_battery_with_neither_energy_nor_capacity_is_left_out() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 60, None, "Full\n");
        // Neither energy files nor a capacity: left out.
        supply(
            root.path(),
            "BAT1",
            &[("type", "Battery\n"), ("status", "Full\n")],
        );
        supply(
            root.path(),
            "BAT2",
            &[
                ("type", "Battery\n"),
                ("capacity", "40\n"),
                ("status", "Full\n"),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        // BAT1 lacks the energies, so the capacities mean; only BAT2 has one.
        assert!((reading.level - 0.4).abs() < 1e-6, "{}", reading.level);
    }

    #[test]
    fn a_full_energy_of_zero_is_not_known() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 0, 0, None, "Full\n");
        write(root.path(), "sys/class/power_supply/BAT0/capacity", "80\n");
        let reading = BatteryReader::at(root.path()).read(SECOND).unwrap();
        assert!((reading.level - 0.8).abs() < 1e-6, "{}", reading.level);
    }

    #[test]
    fn a_battery_put_back_under_another_name_is_found() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 60, None, "Full\n");
        let mut reader = BatteryReader::at(root.path());
        assert!(reader.read(SECOND).is_some());
        fs::remove_dir_all(root.path().join("sys/class/power_supply/BAT0")).unwrap();
        assert!(reader.read(SECOND).is_none());
        battery(root.path(), "BAT1", 30, 60, None, "Full\n");
        assert!(reader.read(SEARCH_EVERY).is_some());
    }

    #[test]
    fn batteries_without_figures_give_no_reading() {
        let root = tempfile::tempdir().unwrap();
        supply(
            root.path(),
            "BAT0",
            &[("type", "Battery\n"), ("status", "Full\n")],
        );
        let mut reader = BatteryReader::at(root.path());
        assert!(reader.read(SECOND).is_none());
    }

    #[test]
    fn any_discharging_battery_drains_the_reading() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 60, None, "Full\n");
        supply(
            root.path(),
            "BAT1",
            &[
                ("type", "Battery\n"),
                ("energy_now", "10\n"),
                ("energy_full", "50\n"),
                ("status", "Discharging\n"),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        assert_eq!(reader.read(SECOND).unwrap().state, BatteryState::Draining);
        // Otherwise any Charging makes it Charging, and everything else is
        // Full.
        write(
            root.path(),
            "sys/class/power_supply/BAT1/status",
            "Charging\n",
        );
        assert_eq!(reader.read(SECOND).unwrap().state, BatteryState::Charging);
        write(
            root.path(),
            "sys/class/power_supply/BAT1/status",
            "Not charging\n",
        );
        assert_eq!(reader.read(SECOND).unwrap().state, BatteryState::Full);
        write(
            root.path(),
            "sys/class/power_supply/BAT1/status",
            "Unknown\n",
        );
        assert_eq!(reader.read(SECOND).unwrap().state, BatteryState::Full);
    }

    #[test]
    fn watts_are_the_sum_of_the_powers() {
        let root = tempfile::tempdir().unwrap();
        battery(
            root.path(),
            "BAT0",
            30,
            60,
            Some(10_000_000),
            "Discharging\n",
        );
        battery(
            root.path(),
            "BAT1",
            30,
            60,
            Some(5_000_000),
            "Discharging\n",
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        assert!((reading.watts.unwrap() - 15.0).abs() < 1e-6);
        // None where no battery tells it.
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 60, None, "Discharging\n");
        let mut reader = BatteryReader::at(root.path());
        assert!(reader.read(SECOND).unwrap().watts.is_none());
    }

    #[test]
    fn minutes_left_is_told_only_while_draining() {
        let root = tempfile::tempdir().unwrap();
        // 36 Wh of energy at 24 W: 90 minutes.
        battery(
            root.path(),
            "BAT0",
            36_000_000,
            60_000_000,
            Some(24_000_000),
            "Discharging\n",
        );
        let mut reader = BatteryReader::at(root.path());
        assert_eq!(reader.read(SECOND).unwrap().minutes_left, Some(90));
        // Not while it charges or is full.
        write(
            root.path(),
            "sys/class/power_supply/BAT0/status",
            "Charging\n",
        );
        assert!(reader.read(SECOND).unwrap().minutes_left.is_none());
        write(
            root.path(),
            "sys/class/power_supply/BAT0/status",
            "Discharging\n",
        );
        // Not where the power is not over 0.1 W.
        write(
            root.path(),
            "sys/class/power_supply/BAT0/power_now",
            "1000\n",
        );
        assert!(reader.read(SECOND).unwrap().minutes_left.is_none());
        // Not over 48 hours.
        write(
            root.path(),
            "sys/class/power_supply/BAT0/power_now",
            "100001\n",
        );
        assert!(reader.read(SECOND).unwrap().minutes_left.is_none());
        // At the edge it is still told: 100001 µW of 100001 µWh is one hour.
        write(
            root.path(),
            "sys/class/power_supply/BAT0/energy_now",
            "100001\n",
        );
        assert_eq!(reader.read(SECOND).unwrap().minutes_left, Some(60));
    }

    #[test]
    fn only_the_batteries_of_the_pc_count() {
        let root = tempfile::tempdir().unwrap();
        // A mouse or headset has the Device scope, and a battery that is not
        // there has present 0.
        supply(root.path(), "ACAD", &[("type", "Mains\n")]);
        supply(
            root.path(),
            "BAT0",
            &[
                ("type", "Battery\n"),
                ("scope", "Device\n"),
                ("energy_now", "30\n"),
                ("energy_full", "60\n"),
                ("status", "Discharging\n"),
            ],
        );
        supply(
            root.path(),
            "BAT1",
            &[
                ("type", "Battery\n"),
                ("present", "0\n"),
                ("energy_now", "30\n"),
                ("energy_full", "60\n"),
                ("status", "Discharging\n"),
            ],
        );
        supply(
            root.path(),
            "BAT2",
            &[
                ("type", "Battery\n"),
                ("energy_now", "30\n"),
                ("energy_full", "60\n"),
                ("status", "Discharging\n"),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        // Only BAT2 counts: 30 of 60.
        assert!((reading.level - 0.5).abs() < 1e-6, "{}", reading.level);
    }

    /// A battery that appears is seen only after the time given.
    #[test]
    fn batteries_are_searched_rarely() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = BatteryReader::at(root.path());
        assert!(reader.read(SECOND).is_none());
        // A battery appears.
        battery(root.path(), "BAT0", 30, 60, None, "Discharging\n");
        assert!(reader.read(SECOND).is_none());
        assert!(reader.read(58 * SECOND).is_none());
        // After 60 s of elapsed it is found.
        assert!(reader.read(2 * SECOND).is_some());
    }

    #[test]
    fn a_battery_is_read_on_every_call() {
        let root = tempfile::tempdir().unwrap();
        battery(root.path(), "BAT0", 30, 60, None, "Discharging\n");
        let mut reader = BatteryReader::at(root.path());
        assert!((reader.read(SECOND).unwrap().level - 0.5).abs() < 1e-6);
        // With one, it is read on every call: the level follows at once.
        write(
            root.path(),
            "sys/class/power_supply/BAT0/energy_now",
            "15\n",
        );
        assert!((reader.read(SECOND).unwrap().level - 0.25).abs() < 1e-6);
    }

    #[test]
    fn an_empty_root_gives_no_battery() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = BatteryReader::at(root.path());
        assert!(reader.read(SECOND).is_none());
        assert!(reader.read(SECOND).is_none());
    }

    #[test]
    fn nonsense_files_give_no_battery() {
        let root = tempfile::tempdir().unwrap();
        supply(
            root.path(),
            "BAT0",
            &[
                ("type", "nonsense\n"),
                ("energy_now", "nonsense\n"),
                ("energy_full", ""),
                ("capacity", "-5\n"),
                ("status", "nonsense\n"),
            ],
        );
        supply(
            root.path(),
            "BAT1",
            &[("type", "Battery\n"), ("status", "nonsense\n")],
        );
        let mut reader = BatteryReader::at(root.path());
        // BAT0 is no battery, and BAT1 has no figures.
        assert!(reader.read(SECOND).is_none());
    }

    #[test]
    fn nothing_private_leaves() {
        const MARKER: &str = "MARKER-7f3a";
        let root = tempfile::tempdir().unwrap();
        // The marker stands for everything private: a folder name and a
        // serial.
        supply(
            root.path(),
            &format!("BAT{MARKER}"),
            &[
                ("type", "Battery\n"),
                ("energy_now", "30\n"),
                ("energy_full", "60\n"),
                ("status", "Discharging\n"),
                ("serial_number", MARKER),
            ],
        );
        let mut reader = BatteryReader::at(root.path());
        let reading = reader.read(SECOND).unwrap();
        assert!((reading.level - 0.5).abs() < 1e-6);
        assert!(!format!("{reading:?}").contains(MARKER), "{reading:?}");
    }
}
