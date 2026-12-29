//! Checks that the program costs next to nothing.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use syslounge::host::read_table;

mod common;

/// Shares of one processor thread: in normal use, and while the PC is busy.
/// The same work takes longer then.
const MOST_THREADS: f64 = 0.02;
const MOST_THREADS_BUSY: f64 = 0.05;
/// The PC counts as busy above this share of all its threads. On a PC with 28,
/// the runs up to there stayed under the lower limit, at most 2.00% rounded.
/// Only one that was tied to an efficient thread did not: it took 2.43%.
const BUSY: f64 = 1.0 / 8.0;
const MOST_MEMORY: u64 = 60_000_000;

/// The first readings cost more, because nothing is known yet.
const START: Duration = Duration::from_secs(6);
const LENGTH: Duration = Duration::from_secs(20);

/// `watch` with this user's own logs, because those are part of the cost.
struct Watch(Child);

impl Watch {
    fn start(out: Stdio) -> Self {
        let mut command = common::command(env!("CARGO_BIN_EXE_syslounge"));
        Self(command.arg("watch").stdout(out).spawn().unwrap())
    }

    fn pid(&self) -> String {
        self.0.id().to_string()
    }

    /// Seconds of processor time so far, with that of all it started.
    fn seconds(&self) -> f64 {
        let counted = common::counted(&self.pid());
        counted.own + counted.children
    }

    /// The most memory it ever had, in bytes.
    fn memory(&self) -> u64 {
        let status = fs::read_to_string(format!("/proc/{}/status", self.pid())).unwrap();
        let peak = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
        let kib = peak.unwrap().trim().strip_suffix(" kB").unwrap();
        kib.parse::<u64>().unwrap() * 1024
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The time that all processor threads together have worked and existed, in
/// clock ticks.
fn machine_ticks() -> (u64, u64) {
    let stat = fs::read_to_string("/proc/stat").unwrap();
    let line = stat.lines().next().unwrap().strip_prefix("cpu ").unwrap();
    let fields = line.split_ascii_whitespace();
    // User, nice, system, idle, waiting for disks, two for interrupts, stolen.
    let ticks: Vec<u64> = fields.take(8).map(|field| field.parse().unwrap()).collect();
    let all: u64 = ticks.iter().sum();
    (all - ticks[3] - ticks[4] - ticks[7], all)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "NOT CHECKED: only a release build shows the cost"
)]
fn stays_light() {
    let watch = Watch::start(Stdio::null());
    thread::sleep(START);
    let (before, start) = (watch.seconds(), Instant::now());
    let machine = machine_ticks();
    thread::sleep(LENGTH);
    let threads = (watch.seconds() - before) / start.elapsed().as_secs_f64();
    let (worked, all) = machine_ticks();
    let busy = (worked - machine.0) as f64 / (all - machine.1) as f64;
    let memory = watch.memory();

    let most = if busy > BUSY {
        MOST_THREADS_BUSY
    } else {
        MOST_THREADS
    };
    let said = format!(
        "{:.2}% of a thread, at most {:.0}% with {:.0}% of the PC busy; {:.1} MB",
        threads * 100.0,
        most * 100.0,
        busy * 100.0,
        memory as f64 / 1e6
    );
    println!("{said}");
    assert!(threads > 0.0, "it did nothing");
    assert!(threads < most, "{said}");
    assert!(memory < MOST_MEMORY, "{said}");
}

#[test]
fn starts_no_helpers() {
    let mut watch = Watch::start(Stdio::piped());
    let mut out = BufReader::new(watch.0.stdout.take().unwrap());
    // By now it has looked at every source.
    let readings = out.by_ref().lines().take(4);
    assert_eq!(readings.map(Result::unwrap).count(), 4);
    let pid = watch.0.id() as i32;
    let table = read_table();
    let running = table.values().filter(|stat| stat.ppid == pid).count();
    assert_eq!(running, 0);
    // Not even one that has ended: it would have left page faults behind.
    assert_eq!(common::counted(&watch.pid()).child_faults, 0);
}
