//! Reading and parsing processes, tasks and memory.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::mem;
use std::os::unix::fs::FileExt;
use std::path::Path;

use rustix::process::{Resource, getrlimit};

use crate::host::{ProcId, ProcStat, ProcTable};

/// Room for one stat or statm line.
const LINE: usize = 2048;

/// The most files that stay open, and how many this program may open besides,
/// for the other readers and the graphics driver's library.
const MOST_FILES: u64 = 768;
const OTHER_FILES: u64 = 256;

/// The first kernel thread, which starts all others. It stands for them all.
const KTHREADD: i32 = 2;
/// The flag of kernel threads (`PF_KTHREAD`), in field 9 of a stat line.
const IS_KERNEL_THREAD: u32 = 0x0020_0000;
/// A PID that was a kernel thread's is looked at again after this many readings.
const LOOK_AGAIN: u32 = 64;

/// Parses the text of a `/proc/<pid>/stat` file.
pub fn parse_stat(line: &str) -> Option<ProcStat> {
    // The name may hold spaces and brackets, so it ends at the last bracket.
    let (pid, rest) = line.split_once(" (")?;
    let (name, rest) = rest.rsplit_once(") ")?;
    let mut fields = rest.split_ascii_whitespace();
    // `nth` skips, so each step is relative to the field read before it.
    let ppid = fields.nth(1)?.parse().ok()?; // field 4
    let user: u64 = fields.nth(9)?.parse().ok()?; // field 14
    let system: u64 = fields.next()?.parse().ok()?;
    let child_user: i64 = fields.next()?.parse().ok()?;
    let child_system: i64 = fields.next()?.parse().ok()?;
    let start = fields.nth(4)?.parse().ok()?; // field 22
    let last_cpu = fields.nth(16)?.parse().ok()?; // field 39
    Some(ProcStat {
        id: ProcId {
            pid: pid.parse().ok()?,
            start,
        },
        ppid,
        name: name.to_string(),
        own_ticks: user + system,
        child_ticks: child_user.max(0) as u64 + child_system.max(0) as u64,
        last_cpu,
    })
}

/// Whether the text of a stat file is that of a kernel thread.
fn is_kernel_thread(line: &str) -> bool {
    let flags = line.rsplit_once(") ").and_then(|(_, rest)| {
        let flags = rest.split_ascii_whitespace().nth(6)?;
        flags.parse::<u32>().ok()
    });
    flags.is_some_and(|flags| flags & IS_KERNEL_THREAD != 0)
}

/// Reads a `/proc` file of one line from its start into `buf`. `None` if the
/// program is gone or hidden.
fn read_line<'a>(file: &File, buf: &'a mut [u8]) -> Option<&'a [u8]> {
    let mut len = 0;
    while len < buf.len() {
        match file.read_at(&mut buf[len..], len as u64).ok()? {
            0 => break,
            n => len += n,
        }
        // The line is complete, so asking for more would be a wasted call.
        if buf[..len].ends_with(b"\n") {
            break;
        }
    }
    Some(&buf[..len])
}

fn read_stat(file: &File) -> Option<ProcStat> {
    read_program(file).map(|(stat, _)| stat)
}

/// Also says whether it is a kernel thread.
fn read_program(file: &File) -> Option<(ProcStat, bool)> {
    let mut buf = [0; LINE];
    // A program may give itself a name that is not UTF-8.
    let line = String::from_utf8_lossy(read_line(file, &mut buf)?);
    Some((parse_stat(&line)?, is_kernel_thread(&line)))
}

fn open_stat(pid: i32) -> Option<File> {
    File::open(format!("/proc/{pid}/stat")).ok()
}

/// The numbered entries of a `/proc` directory.
fn numbers(dir: impl AsRef<Path>) -> impl Iterator<Item = i32> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
}

/// Every program that can be seen, and the first kernel thread.
pub fn read_table() -> ProcTable {
    TableReader::new().read()
}

/// Reads the table of programs again and again.
///
/// It keeps the files of most programs open, because opening and closing them
/// is about a third of the cost. An open file stays with its program: it gives
/// nothing once that has ended, even if the PID is used again.
///
/// Kernel threads are left out, but for the first one. They are often more than
/// half of all entries, and no agent's work.
pub struct TableReader {
    files: HashMap<i32, File>,
    /// The kernel threads that are left out.
    kernel: HashSet<i32>,
    /// Counts the readings, to look at some of `kernel` again in each. A PID that
    /// was used again between two readings can only be found that way.
    round: u32,
    /// How many files may stay open.
    room: usize,
}

impl Default for TableReader {
    fn default() -> Self {
        Self::new()
    }
}

impl TableReader {
    pub fn new() -> Self {
        // Usually 1024. None means any number.
        let limit = getrlimit(Resource::Nofile).current;
        let room = limit.map_or(MOST_FILES, |limit| limit.saturating_sub(OTHER_FILES));
        Self {
            files: HashMap::new(),
            kernel: HashSet::new(),
            round: 0,
            room: room.min(MOST_FILES) as usize,
        }
    }

    /// Every program that can be seen, and the first kernel thread.
    pub fn read(&mut self) -> ProcTable {
        self.read_these(numbers("/proc"))
    }

    fn read_these(&mut self, pids: impl IntoIterator<Item = i32>) -> ProcTable {
        let mut before = mem::take(&mut self.files);
        let kernel = mem::take(&mut self.kernel);
        self.round = (self.round + 1) % LOOK_AGAIN;
        let mut table = ProcTable::with_capacity(before.len());
        for pid in pids {
            if kernel.contains(&pid) && pid as u32 % LOOK_AGAIN != self.round {
                self.kernel.insert(pid);
                continue;
            }
            let read = |file: File| Some((read_program(&file)?, file));
            let known = before.remove(&pid).and_then(read);
            if let Some(((stat, is_kernel), file)) = known.or_else(|| read(open_stat(pid)?)) {
                if is_kernel && pid != KTHREADD {
                    self.kernel.insert(pid);
                    continue;
                }
                table.insert(pid, stat);
                // Files of ended programs stay open until the end of this loop.
                if before.len() + self.files.len() < self.room {
                    self.files.insert(pid, file);
                }
            }
        }
        table
    }
}

/// One entry per task (thread) of a program; `id.pid` is the task's ID.
///
/// `child_ticks` belongs to the whole program and repeats on every task.
pub fn read_tasks(pid: i32) -> Vec<ProcStat> {
    let dir = format!("/proc/{pid}/task");
    numbers(&dir)
        .filter_map(|task| read_stat(&File::open(format!("{dir}/{task}/stat")).ok()?))
        .collect()
}

/// Resident memory that is not shared, in bytes. 0 if it cannot be read.
pub fn private_memory(pid: i32) -> u64 {
    let mut buf = [0; 128];
    File::open(format!("/proc/{pid}/statm"))
        .ok()
        .and_then(|file| private_pages(read_line(&file, &mut buf)?))
        .map_or(0, |pages| pages * rustix::param::page_size() as u64)
}

/// Resident pages minus shared pages, from the text of a statm file.
fn private_pages(statm: &[u8]) -> Option<u64> {
    let mut fields = std::str::from_utf8(statm).ok()?.split_ascii_whitespace();
    let resident: u64 = fields.nth(1)?.parse().ok()?;
    let shared: u64 = fields.next()?.parse().ok()?;
    Some(resident.saturating_sub(shared))
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    /// Fields 3 to 39 of a stat line, after the name.
    const AFTER_NAME: &str = "S 7 42 42 0 -1 4194560 100 0 0 0 11 12 13 14 20 0 1 0 \
                              555 1000 200 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 3 0 0";

    #[test]
    fn parses_names_with_spaces_and_brackets() {
        let stat = parse_stat(&format!("42 (a) b) (c) {AFTER_NAME}")).unwrap();
        assert_eq!(stat.name, "a) b) (c");
        assert_eq!(stat.ppid, 7);
    }

    #[test]
    fn parses_ids_times_and_processor() {
        let stat = parse_stat(&format!("42 (x) {AFTER_NAME}\n")).unwrap();
        assert_eq!(
            stat.id,
            ProcId {
                pid: 42,
                start: 555
            }
        );
        assert_eq!(stat.own_ticks, 11 + 12);
        assert_eq!(stat.child_ticks, 13 + 14);
        assert_eq!(stat.last_cpu, 3);
    }

    #[test]
    fn a_kernel_thread_is_known_by_its_flag() {
        // The flags of a real program, and of a real kernel thread.
        for (flags, expected) in [("4194560", false), ("69238880", true)] {
            let line = format!("42 (a) b) {AFTER_NAME}").replace("4194560", flags);
            assert_eq!(is_kernel_thread(&line), expected);
        }
        assert!(!is_kernel_thread("42 (x) S 7"));
    }

    #[test]
    fn of_the_kernel_threads_only_the_first_is_in_the_table() {
        let mut reader = TableReader::new();
        // Known from the first reading on, and not seen as new in later ones.
        for _ in 0..2 {
            let table = reader.read();
            assert!(table.contains_key(&(std::process::id() as i32)));
            for pid in table.keys().filter(|pid| **pid != KTHREADD) {
                let line = fs::read_to_string(format!("/proc/{pid}/stat"));
                assert!(!is_kernel_thread(&line.unwrap_or_default()), "{pid}");
            }
            // A container has none of them.
            let first = fs::read_to_string("/proc/2/stat").unwrap_or_default();
            if is_kernel_thread(&first) {
                assert_eq!(table[&KTHREADD].name, "kthreadd");
                assert!(!reader.kernel.is_empty());
            }
        }
    }

    #[test]
    fn a_program_with_the_pid_of_an_ended_kernel_thread_is_found() {
        let me = std::process::id() as i32;
        let mut reader = TableReader::new();
        // The PID was free in one reading, so it is another program's now.
        reader.kernel.insert(me);
        assert!(reader.read_these([]).is_empty());
        assert!(reader.read_these([me]).contains_key(&me));
        // It was never seen free, so only a later look can tell.
        reader.kernel.insert(me);
        let found = (0..LOOK_AGAIN).filter(|_| reader.read_these([me]).contains_key(&me));
        assert!(found.count() > 0);
        assert!(reader.read_these([me]).contains_key(&me));
    }

    #[test]
    fn truncated_line_is_none() {
        assert_eq!(parse_stat("42 (x) S 7 42 42 0 -1"), None);
        assert_eq!(parse_stat("42 (x"), None);
        assert_eq!(parse_stat(""), None);
    }

    #[test]
    fn missing_process_is_empty_not_error() {
        assert!(read_tasks(i32::MAX).is_empty());
        assert_eq!(private_memory(i32::MAX), 0);
    }

    #[test]
    fn reads_itself() {
        let pid = std::process::id() as i32;
        let table = read_table();
        assert_eq!(table[&pid].id.pid, pid);
        assert!(private_memory(pid) > 0);
    }

    #[test]
    fn a_table_read_again_is_up_to_date() {
        let mut reader = TableReader::new();
        let me = std::process::id() as i32;
        let before = reader.read_these([me])[&me].own_ticks;
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        assert_eq!(reader.read_these([me, pid])[&pid].ppid, me);
        assert!(reader.files.contains_key(&me) && reader.files.contains_key(&pid));
        while reader.read_these([me, pid])[&me].own_ticks == before {}
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!reader.read_these([me, pid]).contains_key(&pid));
        assert!(!reader.files.contains_key(&pid));
    }

    #[test]
    fn files_of_ended_programs_count_until_they_are_closed() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let me = std::process::id() as i32;
        let mut reader = TableReader::new();
        reader.room = 2;
        // Two programs that ended since, which fill all the room.
        for ended in [i32::MAX - 1, i32::MAX] {
            reader.files.insert(ended, open_stat(pid).unwrap());
        }
        let mut kept = Vec::new();
        for _ in 0..2 {
            assert_eq!(reader.read_these([me, pid]).len(), 2);
            kept.push(reader.files.len());
        }
        child.kill().unwrap();
        child.wait().unwrap();
        // Those are closed at the end of the first reading, so there is room
        // only in the second.
        assert_eq!(kept, [0, 2]);
    }

    #[test]
    fn programs_beyond_the_room_for_files_are_read_too() {
        let mut reader = TableReader::new();
        reader.room = 1;
        let me = std::process::id() as i32;
        for _ in 0..2 {
            let table = reader.read();
            assert!(table.len() > 1 && table.contains_key(&me));
            assert_eq!(reader.files.len(), 1);
        }
    }

    #[test]
    fn an_open_file_never_shows_a_later_program_with_the_same_pid() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let old = open_stat(pid).unwrap();
        assert!(read_stat(&old).is_some());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(read_stat(&old), None);
        // As if the PID were this program's now.
        let me = std::process::id() as i32;
        let mut reader = TableReader::new();
        reader.files.insert(me, old);
        assert_eq!(reader.read()[&me].id, read_table()[&me].id);
    }

    #[test]
    fn lists_each_task_under_its_own_id() {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || wait.recv());
        let pid = std::process::id() as i32;
        let tasks = read_tasks(pid);
        drop(done);
        let _ = thread.join();

        let mut ids: Vec<i32> = tasks.iter().map(|task| task.id.pid).collect();
        assert!(ids.contains(&pid));
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), tasks.len());
        assert!(tasks.len() >= 2);
    }
}
