//! The programs of this PC, and the time they used.
//!
//! The list comes from the snapshots of the system, which hold every program
//! with its parent. The time of a program is asked of it directly, in 100 ns
//! steps, which are also the ticks of a reading.

use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::host::{ProcId, ProcStat, ProcTable};

/// Every program that runs now, by number, with the time it used.
pub fn read_table() -> ProcTable {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return ProcTable::new();
    }
    let boot = boot_time();
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut table = ProcTable::new();
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        table.insert(entry.th32ProcessID as i32, program(&entry, boot));
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    unsafe { CloseHandle(snapshot) };
    table
}

/// One program out of a row of the snapshot.
fn program(entry: &PROCESSENTRY32W, boot: u64) -> ProcStat {
    let pid = entry.th32ProcessID as i32;
    let (own_ticks, start) = times_of(pid).map_or((0, 0), |(ticks, creation)| {
        (ticks, creation.saturating_sub(boot))
    });
    ProcStat {
        id: ProcId { pid, start },
        ppid: entry.th32ParentProcessID as i32,
        name: name_of(&entry.szExeFile),
        own_ticks,
        // Windows does not tell the time of children that ended, so the time
        // of a program is lost with it, less the last reading caught.
        child_ticks: 0,
        // Which processor thread a program last ran on is not told, so the
        // room shares the load of a session over the threads.
        last_cpu: 0,
    }
}

/// The name of a program, lower case, without its file ending and path.
fn name_of(text: &[u16]) -> String {
    let end = text.iter().position(|&letter| letter == 0).unwrap_or(0);
    String::from_utf16_lossy(&text[..end])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// The time a program used and when it started, in 100 ns since the PC did.
fn times_of(pid: i32) -> Option<(u64, u64)> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if handle.is_null() {
        return None;
    }
    let times = times(handle);
    unsafe { CloseHandle(handle) };
    times
}

fn times(handle: HANDLE) -> Option<(u64, u64)> {
    // The times are handed over as file times, which count 100 ns.
    let mut creation = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut exit = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut entered = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let mut worked = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let done =
        unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut entered, &mut worked) };
    if done == 0 {
        return None;
    }
    let steps =
        |piece: &FILETIME| ((piece.dwHighDateTime as u64) << 32) | piece.dwLowDateTime as u64;
    Some((steps(&entered) + steps(&worked), steps(&creation)))
}

/// When the PC started, as a file time, which counts 100 ns since 1601.
///
/// It is worked out once, from the time now and the time since the PC started,
/// so that every reading of a program counts from the same moment.
fn boot_time() -> u64 {
    static BOOT: OnceLock<u64> = OnceLock::new();
    *BOOT.get_or_init(|| {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64 / 100);
        now.saturating_sub(unsafe { GetTickCount64().saturating_mul(10_000) })
    })
}

/// One list of the programs, read anew.
pub struct TableReader {}

impl Default for TableReader {
    fn default() -> Self {
        Self::new()
    }
}

impl TableReader {
    pub fn new() -> Self {
        Self {}
    }

    pub fn read(&mut self) -> ProcTable {
        read_table()
    }
}

/// The single tasks (the steps) of one program, which the room places on the
/// processor threads.
///
/// Windows does not say which thread a task last ran on, and sending them all
/// to one thread would put a session's whole load in one place wrongly. So the
/// room shares the load of a session over the threads instead.
pub fn read_tasks(_pid: i32) -> Vec<ProcStat> {
    Vec::new()
}

/// The memory that only a program holds, in bytes.
pub fn private_memory(pid: i32) -> u64 {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
    if handle.is_null() {
        return 0;
    }
    let mut memory = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..PROCESS_MEMORY_COUNTERS_EX::default()
    };
    let done = unsafe { GetProcessMemoryInfo(handle, &mut memory as *mut _ as *mut _, memory.cb) };
    unsafe { CloseHandle(handle) };
    if done == 0 {
        return 0;
    }
    memory.PrivateUsage as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &[u16]) -> String {
        name_of(text)
    }

    #[test]
    fn a_name_loses_its_path_and_case() {
        let text: Vec<u16> = "C:\\Program Files\\Code\\Code.exe\0"
            .encode_utf16()
            .collect();
        assert_eq!(name(&text), "code.exe");
    }

    #[test]
    fn a_name_without_a_path_stands() {
        assert_eq!(name(&"node\0".encode_utf16().collect::<Vec<u16>>()), "node");
        assert_eq!(name(&[]), "");
    }

    #[test]
    fn the_table_has_this_program() {
        let table = read_table();
        let own = std::process::id() as i32;
        assert!(table.contains_key(&own), "{own} is not in the table");
        let own = &table[&own];
        assert!(!own.name.is_empty());
        assert!(own.ppid > 0);
    }
}
