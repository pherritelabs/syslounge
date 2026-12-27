//! Thread loads, memory, fast cores and network totals.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::host::MachineReading;
use crate::model::Machine;

/// Shown when the system names no processor.
const NO_NAME: &str = "Unknown processor";

/// The times of a thread in `/proc/stat`: user, nice, system, idle, iowait, irq,
/// softirq and steal. The guest times that follow are already part of the first
/// two.
type Ticks = [u64; 8];

/// Where idle and iowait stand in [`Ticks`].
const IDLE: [usize; 2] = [3, 4];
/// Where steal stands: time that passed, in which this PC did no work.
const STEAL: usize = 7;

/// Reads the whole PC. It keeps the last counters, to tell what happened since.
pub struct MachineReader {
    /// The folder that holds `proc` and `sys`.
    root: PathBuf,
    machine: Machine,
    /// How many threads are present, online or not.
    threads: usize,
    /// Times by thread number, for the threads that were online.
    ticks: HashMap<usize, Ticks>,
    /// Bytes received and sent, by network card.
    bytes: HashMap<OsString, (u64, u64)>,
}

impl Default for MachineReader {
    fn default() -> Self {
        Self::new()
    }
}

impl MachineReader {
    /// Reads the processor name, the fast threads and the memory total once.
    /// A fast core that is offline then may be left out of the fast threads.
    pub fn new() -> Self {
        Self::at(Path::new("/"))
    }

    fn at(root: &Path) -> Self {
        // Not `possible`: that also counts threads that may never exist.
        let present = parse_cpu_list(&text(root.join("sys/devices/system/cpu/present")));
        let threads = match present.iter().max() {
            Some(&last) => last as usize + 1,
            None => thread_count(&parse_ticks(&text(root.join("proc/stat")))),
        };
        let mut fast_threads = parse_cpu_list(&text(root.join("sys/devices/cpu_core/cpus")));
        // Only processors with two kinds of core say which are the fast ones.
        if fast_threads.is_empty() {
            fast_threads = (0..threads as u32).collect();
        }
        let meminfo = text(root.join("proc/meminfo"));
        let machine = Machine {
            cpu_name: cpu_name(&text(root.join("proc/cpuinfo"))),
            fast_threads,
            memory_total: memory(&meminfo, "MemTotal:").unwrap_or(0),
        };
        Self {
            root: root.to_path_buf(),
            machine,
            threads,
            ticks: HashMap::new(),
            bytes: HashMap::new(),
        }
    }

    pub fn machine(&self) -> Machine {
        self.machine.clone()
    }

    /// Loads and rates since the last call, `elapsed` ago. All are 0 on the
    /// first call.
    pub fn read(&mut self, elapsed: Duration) -> MachineReading {
        let loads = self.loads();
        let (received, sent) = self.traffic();
        let seconds = elapsed.as_secs_f64();
        let rate = |bytes: u64| {
            if elapsed.is_zero() {
                0.0
            } else {
                bytes as f64 / seconds
            }
        };
        MachineReading {
            loads,
            memory_used: memory_used(&text(self.root.join("proc/meminfo"))),
            received_per_s: rate(received),
            sent_per_s: rate(sent),
        }
    }

    /// The load of every thread, by thread number. An offline one reads 0.
    fn loads(&mut self) -> Vec<f32> {
        let now = parse_ticks(&text(self.root.join("proc/stat")));
        let mut loads = vec![0.0; self.threads.max(thread_count(&now))];
        for (cpu, ticks) in &now {
            if let Some(before) = self.ticks.get(cpu) {
                loads[*cpu] = load(before, ticks);
            }
        }
        self.ticks = now;
        loads
    }

    /// Bytes received and sent by the physical cards since the last call.
    fn traffic(&mut self) -> (u64, u64) {
        let now = card_bytes(&self.root.join("sys/class/net"));
        let mut total = (0, 0);
        for (card, &(received, sent)) in &now {
            let Some(&(old_received, old_sent)) = self.bytes.get(card) else {
                continue;
            };
            // A counter that fell was reset, so there is nothing to compare.
            let new = received.checked_sub(old_received);
            if let Some((received, sent)) = new.zip(sent.checked_sub(old_sent)) {
                total.0 += received;
                total.1 += sent;
            }
        }
        self.bytes = now;
        total
    }
}

/// The numbers in a list such as `0-3,8`. Parts that are not numbers are left out.
pub fn parse_cpu_list(text: &str) -> Vec<u32> {
    text.trim()
        .split(',')
        .filter_map(|part| {
            let (first, last) = part.split_once('-').unwrap_or((part, part));
            Some(first.parse::<u32>().ok()?..=last.parse().ok()?)
        })
        .flatten()
        .collect()
}

/// The text of a file, or nothing if it cannot be read.
pub(super) fn text(path: PathBuf) -> String {
    fs::read(path).map_or_else(
        |_| String::new(),
        |bytes| String::from_utf8_lossy(&bytes).into_owned(),
    )
}

/// The times of every online thread, from the text of `/proc/stat`.
fn parse_ticks(stat: &str) -> HashMap<usize, Ticks> {
    stat.lines()
        .filter_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            // The line of all threads together has no number.
            let cpu = fields.next()?.strip_prefix("cpu")?.parse().ok()?;
            let mut ticks = Ticks::default();
            for (tick, field) in ticks.iter_mut().zip(fields) {
                *tick = field.parse().ok()?;
            }
            Some((cpu, ticks))
        })
        .collect()
}

/// Room needed to look every one of these threads up by its number.
fn thread_count(ticks: &HashMap<usize, Ticks>) -> usize {
    ticks.keys().max().map_or(0, |last| last + 1)
}

/// The busy share of the time between two readings, from 0 to 1.
fn load(before: &Ticks, now: &Ticks) -> f32 {
    let (mut busy, mut total) = (0, 0);
    for (field, (now, before)) in now.iter().zip(before).enumerate() {
        // The kernel lets some counters fall, iowait for one.
        let passed = now.saturating_sub(*before);
        total += passed;
        if !IDLE.contains(&field) && field != STEAL {
            busy += passed;
        }
    }
    if total == 0 {
        0.0
    } else {
        busy as f32 / total as f32
    }
}

/// One figure of `/proc/meminfo`, in bytes.
fn memory(meminfo: &str, name: &str) -> Option<u64> {
    let line = meminfo.lines().find_map(|line| line.strip_prefix(name))?;
    let kib: u64 = line.split_ascii_whitespace().next()?.parse().ok()?;
    Some(kib * 1024)
}

/// Total minus available memory, in bytes. 0 if either is missing.
fn memory_used(meminfo: &str) -> u64 {
    let total = memory(meminfo, "MemTotal:");
    let available = memory(meminfo, "MemAvailable:");
    total
        .zip(available)
        .map_or(0, |(total, available)| total.saturating_sub(available))
}

/// The first model name in the text of `/proc/cpuinfo`.
fn cpu_name(cpuinfo: &str) -> String {
    cpuinfo
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.trim() == "model name")
        .map(|(_, name)| name.trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(NO_NAME)
        .to_string()
}

/// Bytes received and sent by every card that has hardware behind it, which
/// leaves out loopback, bridges, containers and tunnels.
fn card_bytes(net: &Path) -> HashMap<OsString, (u64, u64)> {
    let cards = fs::read_dir(net).into_iter().flatten().flatten();
    cards
        .filter(|card| card.path().join("device").exists())
        .filter_map(|card| {
            let counter = |name| {
                let path = card.path().join("statistics").join(name);
                text(path).trim().parse().ok()
            };
            let bytes = (counter("rx_bytes")?, counter("tx_bytes")?);
            Some((card.file_name(), bytes))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    use tempfile::TempDir;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    const FIRST_STAT: &str = include_str!("../../../tests/fixtures/proc/stat-first");
    const SECOND_STAT: &str = include_str!("../../../tests/fixtures/proc/stat-second");
    const MEMINFO: &str = include_str!("../../../tests/fixtures/proc/meminfo");
    const CPUINFO: &str = include_str!("../../../tests/fixtures/proc/cpuinfo");
    const UNNAMED_CPUINFO: &str = include_str!("../../../tests/fixtures/proc/cpuinfo-unnamed");

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A made-up PC with four threads, of which number 2 is offline.
    fn pc() -> TempDir {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "proc/stat", FIRST_STAT);
        write(root.path(), "proc/meminfo", MEMINFO);
        write(root.path(), "proc/cpuinfo", CPUINFO);
        write(root.path(), "sys/devices/system/cpu/present", "0-3\n");
        root
    }

    fn counters(root: &Path, name: &str, received: u64, sent: u64) {
        let dir = format!("sys/class/net/{name}/statistics");
        write(root, &format!("{dir}/rx_bytes"), &format!("{received}\n"));
        write(root, &format!("{dir}/tx_bytes"), &format!("{sent}\n"));
    }

    /// A network card with hardware behind it.
    fn card(root: &Path, name: &str, received: u64, sent: u64) {
        fs::create_dir_all(root.join(format!("sys/class/net/{name}/device"))).unwrap();
        counters(root, name, received, sent);
    }

    #[track_caller]
    fn assert_loads(loads: &[f32], expected: &[f32]) {
        let same = loads.len() == expected.len()
            && loads
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-6);
        assert!(same, "{loads:?} is not {expected:?}");
    }

    #[test]
    fn cpu_list_ranges() {
        assert_eq!(parse_cpu_list("0-3,8"), [0, 1, 2, 3, 8]);
        assert_eq!(parse_cpu_list("5\n"), [5]);
        assert_eq!(parse_cpu_list("0-1,4-5\n"), [0, 1, 4, 5]);
        assert!(parse_cpu_list("").is_empty());
        assert!(parse_cpu_list("\n").is_empty());
        assert_eq!(parse_cpu_list("x,2,3-y"), [2]);
    }

    #[test]
    fn loads_between_two_stat_files() {
        let root = pc();
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        write(root.path(), "proc/stat", SECOND_STAT);
        // Thread 0: 60 busy of 100, with 10 of the rest waiting for disks.
        // Thread 1: 20 busy of 100; 30 were stolen, and guest time is in user.
        // Thread 3: 75 busy of 100; its waiting counter fell.
        assert_loads(&reader.read(SECOND).loads, &[0.6, 0.2, 0.0, 0.75]);
    }

    #[test]
    fn first_reading_is_all_zero() {
        let root = pc();
        card(root.path(), "eth0", 5000, 6000);
        let reading = MachineReader::at(root.path()).read(SECOND);
        assert_loads(&reading.loads, &[0.0; 4]);
        assert_eq!(reading.received_per_s, 0.0);
        assert_eq!(reading.sent_per_s, 0.0);
    }

    #[test]
    fn offline_thread_reads_zero() {
        let root = pc();
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        // Thread 1 goes offline; thread 3 keeps its number.
        let without: String = SECOND_STAT
            .lines()
            .filter(|line| !line.starts_with("cpu1 "))
            .map(|line| format!("{line}\n"))
            .collect();
        write(root.path(), "proc/stat", &without);
        assert_loads(&reader.read(SECOND).loads, &[0.6, 0.0, 0.0, 0.75]);
        // Back again, it has no earlier reading to compare with.
        write(root.path(), "proc/stat", SECOND_STAT);
        assert_loads(&reader.read(SECOND).loads, &[0.0; 4]);
    }

    #[test]
    fn counters_that_stand_still_or_fall_give_no_load() {
        let root = pc();
        write(root.path(), "proc/stat", SECOND_STAT);
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        assert_loads(&reader.read(SECOND).loads, &[0.0; 4]);
        write(root.path(), "proc/stat", FIRST_STAT);
        for load in reader.read(SECOND).loads {
            assert!((0.0..=1.0).contains(&load), "{load}");
        }
    }

    #[test]
    fn only_present_threads_are_counted() {
        let root = pc();
        write(root.path(), "sys/devices/system/cpu/possible", "0-127\n");
        // Thread 2 is offline: present, but not in the stat file.
        write(root.path(), "sys/devices/system/cpu/present", "0-3\n");
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        write(root.path(), "proc/stat", SECOND_STAT);
        assert_loads(&reader.read(SECOND).loads, &[0.6, 0.2, 0.0, 0.75]);
        assert_eq!(reader.machine().fast_threads, [0, 1, 2, 3]);
    }

    #[test]
    fn loads_grow_to_fit_a_thread_beyond_the_present_list() {
        let root = pc();
        write(root.path(), "sys/devices/system/cpu/present", "0-1\n");
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        write(root.path(), "proc/stat", SECOND_STAT);
        assert_loads(&reader.read(SECOND).loads, &[0.6, 0.2, 0.0, 0.75]);
    }

    #[test]
    fn loads_cover_the_listed_threads_without_a_present_list() {
        let root = pc();
        fs::remove_file(root.path().join("sys/devices/system/cpu/present")).unwrap();
        let mut reader = MachineReader::at(root.path());
        assert_eq!(reader.read(SECOND).loads.len(), 4);
        assert_eq!(reader.machine().fast_threads, [0, 1, 2, 3]);
    }

    #[test]
    fn memory_used_is_total_minus_available() {
        let root = pc();
        let mut reader = MachineReader::at(root.path());
        assert_eq!(reader.machine().memory_total, 16_000_000 * 1024);
        assert_eq!(reader.read(SECOND).memory_used, 6_000_000 * 1024);
    }

    #[test]
    fn memory_used_is_zero_without_the_available_figure() {
        let root = pc();
        write(root.path(), "proc/meminfo", "MemTotal: 16000000 kB\n");
        assert_eq!(MachineReader::at(root.path()).read(SECOND).memory_used, 0);
    }

    #[test]
    fn fast_threads_come_from_the_fast_core_list() {
        let root = pc();
        write(root.path(), "sys/devices/cpu_core/cpus", "0-1\n");
        let machine = MachineReader::at(root.path()).machine();
        assert_eq!(machine.fast_threads, [0, 1]);
    }

    #[test]
    fn no_fast_core_information_means_all_threads_are_fast() {
        let machine = MachineReader::at(pc().path()).machine();
        assert_eq!(machine.fast_threads, [0, 1, 2, 3]);
    }

    #[test]
    fn cpu_name_is_the_model_name_or_a_plain_one() {
        let root = pc();
        let name = |root: &Path| MachineReader::at(root).machine().cpu_name;
        assert_eq!(name(root.path()), "Example Processor 3000");
        write(root.path(), "proc/cpuinfo", UNNAMED_CPUINFO);
        assert_eq!(name(root.path()), "Unknown processor");
    }

    #[test]
    fn unreadable_files_leave_the_fallbacks() {
        let root = tempfile::tempdir().unwrap();
        let mut reader = MachineReader::at(root.path());
        let machine = reader.machine();
        assert_eq!(machine.cpu_name, "Unknown processor");
        assert!(machine.fast_threads.is_empty());
        assert_eq!(machine.memory_total, 0);
        let nothing = MachineReading {
            loads: Vec::new(),
            memory_used: 0,
            received_per_s: 0.0,
            sent_per_s: 0.0,
        };
        assert_eq!(reader.read(SECOND), nothing);
    }

    #[test]
    fn only_physical_network_cards_count() {
        let root = pc();
        card(root.path(), "eth0", 1000, 100);
        counters(root.path(), "docker0", 1000, 100);
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        card(root.path(), "eth0", 5000, 300);
        counters(root.path(), "docker0", 90_000, 90_000);
        let reading = reader.read(2 * SECOND);
        assert_eq!(reading.received_per_s, 2000.0);
        assert_eq!(reading.sent_per_s, 100.0);
    }

    #[test]
    fn a_new_or_reset_card_adds_nothing() {
        let root = pc();
        card(root.path(), "eth0", 1000, 1000);
        card(root.path(), "wlan0", 1000, 1000);
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        card(root.path(), "eth0", 1500, 1200);
        card(root.path(), "wlan0", 10, 2000);
        card(root.path(), "usb0", 70_000, 70_000);
        let reading = reader.read(SECOND);
        assert_eq!(reading.received_per_s, 500.0);
        assert_eq!(reading.sent_per_s, 200.0);
        // Both count from here on.
        card(root.path(), "wlan0", 30, 2000);
        card(root.path(), "usb0", 70_100, 70_000);
        assert_eq!(reader.read(SECOND).received_per_s, 120.0);
    }

    #[test]
    fn no_elapsed_time_gives_no_rate() {
        let root = pc();
        card(root.path(), "eth0", 1000, 1000);
        let mut reader = MachineReader::at(root.path());
        reader.read(SECOND);
        card(root.path(), "eth0", 2000, 1000);
        let reading = reader.read(Duration::ZERO);
        assert_eq!(reading.received_per_s, 0.0);
        assert_eq!(reading.sent_per_s, 0.0);
    }

    #[test]
    fn reads_this_machine() {
        let mut reader = MachineReader::new();
        let machine = reader.machine();
        reader.read(SECOND);
        let pause = Duration::from_millis(100);
        thread::sleep(pause);
        let reading = reader.read(pause);
        assert!(!reading.loads.is_empty());
        for load in &reading.loads {
            assert!((0.0..=1.0).contains(load), "{load}");
        }
        assert!(reading.memory_used > 0);
        assert!(reading.memory_used <= machine.memory_total);
    }
}
