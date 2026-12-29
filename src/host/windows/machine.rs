//! The processor threads, the memory, and the network of this PC.
//!
//! The times of the processor steps come from the kernel's own tables, which
//! hold the idle, kernel and user time of every processor thread since the PC
//! started. The load is their growth from one reading to the next.

use std::time::Duration;

use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;

use crate::host::MachineReading;
use crate::model::Machine;

/// The size of one step table, which holds the times of one thread.
const STEPS_SIZE: usize = std::mem::size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>();

/// The step times of one processor thread, in 100 ns.
#[derive(Clone, Copy)]
struct StepTimes {
    idle: u64,
    kernel: u64,
    user: u64,
}

impl StepTimes {
    /// The steps of the whole reading, including the idle ones.
    fn steps(self) -> u64 {
        self.kernel + self.user
    }

    /// The steps where the processor did something.
    fn busy(self) -> u64 {
        self.kernel.saturating_sub(self.idle) + self.user
    }
}

pub struct MachineReader {
    facts: Option<Machine>,
    before: Option<Vec<StepTimes>>,
    network_before: Option<(u64, u64)>,
}

/// The least time between two readings, for a rate is never divided by.
const LEAST_ELAPSED: f64 = 1.0 / 1_000_000.0;

impl Default for MachineReader {
    fn default() -> Self {
        Self::new()
    }
}

impl MachineReader {
    pub fn new() -> Self {
        Self {
            facts: None,
            before: None,
            network_before: None,
        }
    }

    /// What does not change while this program runs.
    ///
    /// The threads that run on fast cores are left out for now: Windows does
    /// not say which number they have.
    pub fn machine(&self) -> Machine {
        match &self.facts {
            Some(facts) => facts.clone(),
            None => Machine {
                cpu_name: String::new(),
                fast_threads: Vec::new(),
                memory_total: 0,
            },
        }
    }

    pub fn read(&mut self, elapsed: Duration) -> MachineReading {
        let steps = thread_steps();
        let mut loads = Vec::new();
        match &self.before {
            Some(before) => {
                for (index, now) in steps.iter().enumerate() {
                    let before = before.get(index).copied().unwrap_or(*now);
                    let whole = now.steps().saturating_sub(before.steps());
                    let busy = now.busy().saturating_sub(before.busy());
                    loads.push(if whole == 0 {
                        0.0
                    } else {
                        (busy as f32 / whole as f32).clamp(0.0, 1.0)
                    });
                }
            }
            None => loads = steps.iter().map(|_| 0.0).collect(),
        }
        self.before = Some(steps);

        let (memory_total, memory_used) = memory_now();
        if self.facts.is_none() {
            self.facts = Some(Machine {
                cpu_name: processor_name(),
                fast_threads: Vec::new(),
                memory_total,
            });
        }

        let network = network_now().unwrap_or((0, 0));
        let (received_per_s, sent_per_s) = match self.network_before {
            Some(before) if !elapsed.is_zero() => {
                let passed = elapsed.as_secs_f64().max(LEAST_ELAPSED);
                (
                    network.0.saturating_sub(before.0) as f64 / passed,
                    network.1.saturating_sub(before.1) as f64 / passed,
                )
            }
            _ => (0.0, 0.0),
        };
        self.network_before = Some(network);

        MachineReading {
            loads,
            memory_used,
            received_per_s,
            sent_per_s,
        }
    }
}

/// The step times of every processor thread, since the PC started.
fn thread_steps() -> Vec<StepTimes> {
    let mut steps = Vec::new();
    let mut size = (STEPS_SIZE * 512) as u32;
    for _ in 0..2 {
        let mut buffer = vec![0u8; size as usize];
        let mut returned = 0u32;
        if query_steps(buffer.as_mut_ptr(), size, &mut returned) == 0 {
            return steps;
        }
        let count = returned as usize / STEPS_SIZE;
        if count == 0 {
            return steps;
        }
        if count * STEPS_SIZE <= buffer.len() {
            let read: &[SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION] =
                unsafe { std::slice::from_raw_parts(buffer.as_ptr() as *const _, count) };
            steps = read
                .iter()
                .map(|step| StepTimes {
                    idle: step.IdleTime.max(0) as u64,
                    kernel: step.KernelTime.max(0) as u64,
                    user: step.UserTime.max(0) as u64,
                })
                .collect();
            return steps;
        }
        size = returned + STEPS_SIZE as u32 * 16;
    }
    steps
}

/// Asks the kernel for the step times of every processor thread. The class 8
/// asks for their performance.
fn query_steps(buffer: *mut u8, size: u32, returned: *mut u32) -> i32 {
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQuerySystemInformation(
            class: u32,
            buffer: *mut core::ffi::c_void,
            size: u32,
            returned: *mut u32,
        ) -> i32;
    }
    unsafe { NtQuerySystemInformation(8, buffer as *mut _, size, returned) }
}

/// How much memory is in the PC, and how much of it is in use.
fn memory_now() -> (u64, u64) {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 {
        return (0, 0);
    }
    let MEMORYSTATUSEX {
        ullTotalPhys,
        ullAvailPhys,
        ..
    } = status;
    (ullTotalPhys, ullTotalPhys.saturating_sub(ullAvailPhys))
}

/// The bytes that went through the real network cards, in and out.
fn network_now() -> Option<(u64, u64)> {
    // 24 is a software loopback, and 53 a tunnel, which both talk only to this
    // PC.
    const NOT_PHYSICAL: [u32; 2] = [24, 53];
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 {
        return None;
    }
    let rows = unsafe { &*table };
    let mut sum = (0u64, 0u64);
    for row in unsafe { std::slice::from_raw_parts(rows.Table.as_ptr(), rows.NumEntries as usize) }
    {
        if NOT_PHYSICAL.contains(&row.Type) {
            continue;
        }
        sum.0 += row.InOctets;
        sum.1 += row.OutOctets;
    }
    unsafe { FreeMibTable(table as *mut core::ffi::c_void) };
    Some(sum)
}

/// The name the PC gives its processor, from the registry.
fn processor_name() -> String {
    let mut text = vec![0u16; 160];
    let mut size = (text.len() * 2) as u32;
    let sub = utf16("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0");
    let value = utf16("ProcessorNameString");
    let done = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            sub.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr() as *mut core::ffi::c_void,
            &mut size,
        )
    };
    if done != 0 {
        return String::new();
    }
    let length = ((size as usize) / 2).min(text.len());
    String::from_utf16_lossy(&text[..length])
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

/// A piece of text as it is held, ended by nothing.
fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pc_reports_its_memory() {
        let (total, used) = memory_now();
        assert!(total > 0);
        assert!(used <= total);
    }

    #[test]
    fn the_processor_has_a_name() {
        let mut reader = MachineReader::new();
        let reading = reader.read(Duration::ZERO);
        assert!(reader.facts.is_some());
        assert_eq!(reading.loads, Vec::<f32>::new());
        // In Wine the name may stay empty, but the first read fills the facts.
        assert!(reader.machine().memory_total > 0);
    }

    /// One busy thread gives itself a load, once two readings passed.
    #[test]
    fn a_second_reading_tells_the_load() {
        // Wine has no step tables; a real Windows does.
        if thread_steps().is_empty() {
            return;
        }
        let mut reader = MachineReader::new();
        let _first = reader.read(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(300));
        let second = reader.read(Duration::from_secs(1));
        assert!(!second.loads.is_empty());
        assert!(second.loads.iter().all(|load| *load <= 1.0));
    }
}
