//! The one place that reads a program's environment.
//!
//! An environment holds passwords and keys. Its bytes stay in a buffer that is
//! wiped when dropped, and only a checked session ID is ever copied out. No
//! error, log or `Debug` output may carry anything else from it.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};

use zeroize::{Zeroize, Zeroizing};

use crate::host::{ProcId, ProcTable, Tag};
use crate::model::AgentKind;

/// Takes a value as an ID, if it has the form of one and is nothing else.
type AsId = fn(&[u8]) -> Option<String>;

/// The variables that carry a session ID, and the form it has.
const VARIABLES: [(&[u8], AgentKind, AsId); 4] = [
    (b"CLAUDE_CODE_SESSION_ID=", AgentKind::Claude, uuid),
    (b"CODEX_THREAD_ID=", AgentKind::Codex, uuid),
    (b"OPENCODE_SESSION_ID=", AgentKind::OpenCode, opencode_id),
    (b"HERMES_SESSION_ID=", AgentKind::Hermes, hermes_id),
];

/// A program is read on each of its first readings, because it briefly shows
/// its parent's environment before it starts.
const EARLY_READS: u8 = 4;

/// The most readings between two tries of a program that cannot be read.
const LONGEST_WAIT: u8 = 64;

/// First size of the read buffer, and the most it grows to.
const FIRST_SIZE: usize = 64 * 1024;
const MAX_SIZE: usize = 8 * 1024 * 1024;

/// Picks the session IDs out of an environment block.
pub fn extract_tags(environ: &[u8]) -> Vec<Tag> {
    environ
        .split(|&byte| byte == 0)
        .filter_map(|entry| {
            VARIABLES.iter().find_map(|&(prefix, agent, as_id)| {
                let session = as_id(entry.strip_prefix(prefix)?)?;
                Some(Tag { agent, session })
            })
        })
        .collect()
}

/// The value as a lower-case ID, if it is a full UUID and nothing else.
fn uuid(value: &[u8]) -> Option<String> {
    let is_uuid = value.len() == 36
        && value.iter().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    is_uuid.then(|| {
        value
            .iter()
            .map(|byte| char::from(byte.to_ascii_lowercase()))
            .collect()
    })
}

/// `ses_` and 26 letters or digits, whose case counts.
fn opencode_id(value: &[u8]) -> Option<String> {
    let rest = value.strip_prefix(b"ses_")?;
    let is_id = rest.len() == 26 && rest.iter().all(u8::is_ascii_alphanumeric);
    is_id.then(|| String::from_utf8_lossy(value).into_owned())
}

/// Date, time, and 6 or 8 hexadecimal digits: `20261226_181500_0a1b2c`.
fn hermes_id(value: &[u8]) -> Option<String> {
    let mut parts = value.split(|&byte| byte == b'_');
    let mut next = |lengths: &[usize], is_right: fn(&u8) -> bool| {
        let part = parts.next();
        part.is_some_and(|part| lengths.contains(&part.len()) && part.iter().all(is_right))
    };
    let is_id = next(&[8], u8::is_ascii_digit)
        && next(&[6], u8::is_ascii_digit)
        && next(&[6, 8], u8::is_ascii_hexdigit);
    (is_id && parts.next().is_none()).then(|| String::from_utf8_lossy(value).into_owned())
}

/// Room for one environment at a time. What was read is wiped after each use,
/// and everything when it is dropped.
struct Buffer(Zeroizing<Vec<u8>>);

impl Buffer {
    fn new() -> Self {
        Self(Zeroizing::new(Vec::new()))
    }

    /// The tags of one program. `None` if its environment cannot be read: it is
    /// gone, hidden, not owned by `uid`, or has none, as in the moment before it
    /// starts.
    fn read_tags(&mut self, pid: i32, uid: u32) -> Option<Vec<Tag>> {
        use std::os::unix::fs::MetadataExt;

        if !fs::metadata(format!("/proc/{pid}")).is_ok_and(|dir| dir.uid() == uid) {
            return None;
        }
        let file = File::open(format!("/proc/{pid}/environ")).ok()?;
        if self.0.is_empty() {
            self.0 = Zeroizing::new(vec![0; FIRST_SIZE]);
        }
        let mut len = 0;
        let read = self.fill(file, &mut len);
        let tags = (read && len > 0).then(|| extract_tags(&self.0[..len]));
        // Wiping only what was used costs far less than wiping all of it.
        self.0[..len].zeroize();
        tags
    }

    /// Reads a file up to the largest size. `len` is how much was read, even if
    /// that fails halfway, which returns false.
    fn fill(&mut self, mut file: File, len: &mut usize) -> bool {
        loop {
            if *len == self.0.len() {
                if *len >= MAX_SIZE {
                    return true;
                }
                // Not `resize`: that would free the old bytes without wiping them.
                let mut bigger = Zeroizing::new(vec![0; *len * 2]);
                bigger[..*len].copy_from_slice(&self.0);
                self.0 = bigger;
            }
            match file.read(&mut self.0[*len..]) {
                Ok(0) => return true,
                Ok(n) => *len += n,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
    }
}

/// What is known about one program.
#[derive(Default)]
struct Seen {
    /// From the last read that worked.
    tags: Vec<Tag>,
    /// Whether any read worked.
    was_read: bool,
    reads: u8,
    /// The program's name at the last read. A new name means it may have
    /// started another program, which keeps its `ProcId`.
    name: String,
    /// Set if the last read failed.
    retry: Option<Retry>,
}

/// When to try a program again that could not be read, in readings.
struct Retry {
    wait: u8,
    left: u8,
}

impl Retry {
    /// Waits twice as long as after the failure before, if there was one.
    fn after(before: Option<Self>) -> Self {
        let wait = before.map_or(1, |before| (before.wait * 2).min(LONGEST_WAIT));
        Self { wait, left: wait }
    }
}

impl Seen {
    /// Whether to read the program in this reading, in which it has this name.
    fn is_due(&mut self, name: &str) -> bool {
        if self.reads < EARLY_READS || self.name != name {
            self.retry = None;
            return true;
        }
        self.retry.as_mut().is_some_and(|retry| {
            retry.left -= 1;
            retry.left == 0
        })
    }

    /// Takes over what a read found. One that failed says nothing new.
    fn take(&mut self, name: &str, read: Option<Vec<Tag>>) {
        self.reads = self.reads.saturating_add(1).min(EARLY_READS);
        if self.name != name {
            self.name = name.to_string();
        }
        self.retry = match read {
            Some(tags) => {
                self.tags = tags;
                self.was_read = true;
                None
            }
            None => Some(Retry::after(self.retry.take())),
        };
    }
}

/// Reads each program's tags while it starts, then remembers them until its
/// name changes. A failed read keeps the last known tags, and is tried again
/// after a pause that grows, because some programs can never be read.
#[derive(Default)]
pub struct TagReader {
    seen: HashMap<ProcId, Seen>,
}

impl TagReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tags of every program in `table` that has any.
    pub fn tags(&mut self, table: &ProcTable) -> HashMap<ProcId, Vec<Tag>> {
        let uid = rustix::process::geteuid().as_raw();
        let mut buffer = Buffer::new();
        self.update(table, |pid| buffer.read_tags(pid, uid))
    }

    /// Whether the environment of any program but this one could be read, among
    /// those in the last table.
    pub fn can_read(&self) -> bool {
        let own = std::process::id() as i32;
        let mut others = self.seen.iter().filter(|(id, _)| id.pid != own);
        others.any(|(_, seen)| seen.was_read)
    }

    fn update(
        &mut self,
        table: &ProcTable,
        mut read: impl FnMut(i32) -> Option<Vec<Tag>>,
    ) -> HashMap<ProcId, Vec<Tag>> {
        self.seen
            .retain(|id, _| table.get(&id.pid).is_some_and(|stat| stat.id == *id));
        let mut found = HashMap::new();
        for stat in table.values() {
            let seen = self.seen.entry(stat.id).or_default();
            if seen.is_due(&stat.name) {
                seen.take(&stat.name, read(stat.id.pid));
            }
            if !seen.tags.is_empty() {
                found.insert(stat.id, seen.tags.clone());
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{ProcStat, read_table};
    use std::process::{Child, Command};
    use std::time::Duration;

    const ID: &str = "0a1b2c3d-0000-4000-8000-000000000009";

    fn claude_tag() -> Tag {
        Tag {
            agent: AgentKind::Claude,
            session: ID.to_string(),
        }
    }

    fn table_of(pid: i32, start: u64) -> ProcTable {
        let stat = ProcStat {
            id: ProcId { pid, start },
            ppid: 1,
            name: "x".to_string(),
            own_ticks: 0,
            child_ticks: 0,
            last_cpu: 0,
        };
        ProcTable::from([(pid, stat)])
    }

    #[test]
    fn extracts_only_known_ids() {
        let environ = format!("API_KEY=MARKER\0CLAUDE_CODE_SESSION_ID={ID}\0");
        let tags = extract_tags(environ.as_bytes());
        assert_eq!(tags, vec![claude_tag()]);
        assert!(!format!("{tags:?}").contains("MARKER"));
    }

    #[test]
    fn variable_must_match_whole_name() {
        let environ = format!("XCLAUDE_CODE_SESSION_ID={ID}\0CLAUDE_CODE_SESSION_ID_X={ID}\0");
        assert!(extract_tags(environ.as_bytes()).is_empty());
    }

    #[test]
    fn value_must_be_a_uuid() {
        for value in [
            "../../etc",
            "",
            "0a1b2c3d-0000-4000-8000-00000000000",
            "0a1b2c3d-0000-4000-8000-000000000009x",
            "0a1b2c3d-0000-4000-8000-00000000000g",
            "0a1b2c3d00000-4000-8000-000000000009",
        ] {
            let environ = format!("CLAUDE_CODE_SESSION_ID={value}\0");
            assert!(extract_tags(environ.as_bytes()).is_empty(), "{value}");
        }
    }

    #[test]
    fn session_id_is_lower_cased() {
        let environ = format!("CLAUDE_CODE_SESSION_ID={}\0", ID.to_uppercase());
        assert_eq!(extract_tags(environ.as_bytes()), vec![claude_tag()]);
    }

    #[test]
    fn codex_thread_id_is_recognised() {
        let environ = format!("CODEX_THREAD_ID={ID}\0");
        let tags = extract_tags(environ.as_bytes());
        assert_eq!(tags[0].agent, AgentKind::Codex);
        assert_eq!(tags[0].session, ID);
    }

    #[test]
    fn ids_of_opencode_and_hermes_are_recognised_by_their_form() {
        let open = "ses_0a1b2c3d4e5fABCDEFGHijklmn";
        for (variable, agent, right, wrong) in [
            (
                "OPENCODE_SESSION_ID",
                AgentKind::OpenCode,
                &[open][..],
                &[
                    "",
                    "ses_",
                    "ses_short",
                    "xes_0a1b2c3d4e5fABCDEFGHijklmn",
                    "ses_0a1b2c3d4e5fABCDEFGHijklmnX",
                    "ses_0a1b2c3d4e5f/BCDEFGHijklmn",
                ][..],
            ),
            (
                "HERMES_SESSION_ID",
                AgentKind::Hermes,
                &["20261226_181500_0a1b2c", "20261226_181500_0a1b2c3d"],
                &[
                    "",
                    "20261226_181500",
                    "20261226_181500_0a1b2",
                    "20261226_181500_0a1b2g",
                    "20261226_1815x0_0a1b2c",
                    "20261226_181500_0a1b2c_",
                    "cron_MARKER_20261226_181500",
                ],
            ),
        ] {
            for value in right {
                let session = value.to_string();
                let tags = extract_tags(format!("{variable}={value}\0").as_bytes());
                assert_eq!(tags, [Tag { agent, session }]);
            }
            for value in wrong {
                let tags = extract_tags(format!("{variable}={value}\0").as_bytes());
                assert!(tags.is_empty(), "{value}");
            }
        }
    }

    fn tag(session: &str) -> Vec<Tag> {
        vec![Tag {
            agent: AgentKind::Claude,
            session: session.to_string(),
        }]
    }

    const PROGRAM: ProcId = ProcId { pid: 10, start: 1 };

    /// A reader that has had its early readings of program 10, all giving `tags`.
    fn settled_reader(table: &ProcTable, tags: Vec<Tag>) -> TagReader {
        let mut reader = TagReader::new();
        for _ in 0..4 {
            reader.update(table, |_| Some(tags.clone()));
        }
        reader
    }

    #[test]
    fn a_later_early_reading_replaces_the_session() {
        let table = table_of(10, 1);
        let mut reader = TagReader::new();
        reader.update(&table, |_| Some(tag("a")));
        let tags = reader.update(&table, |_| Some(tag("b")));
        assert_eq!(tags[&PROGRAM], tag("b"));
    }

    #[test]
    fn each_of_the_first_four_readings_reads_and_no_later_one() {
        for result in [Vec::new(), tag("a")] {
            let table = table_of(10, 1);
            let mut reader = TagReader::new();
            let mut reads = 0;
            for _ in 0..7 {
                reader.update(&table, |_| {
                    reads += 1;
                    Some(result.clone())
                });
            }
            assert_eq!(reads, 4);
        }
    }

    #[test]
    fn a_later_name_change_reads_once_more() {
        let mut table = table_of(10, 1);
        let mut reader = settled_reader(&table, tag("a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        let mut reads = 0;
        for _ in 0..3 {
            let tags = reader.update(&table, |_| {
                reads += 1;
                Some(tag("b"))
            });
            assert_eq!(tags[&PROGRAM], tag("b"));
        }
        assert_eq!(reads, 1);
    }

    #[test]
    fn a_failed_read_keeps_the_last_known_tags() {
        // While it starts, and after its name changed.
        let mut table = table_of(10, 1);
        let mut reader = TagReader::new();
        reader.update(&table, |_| Some(tag("a")));
        assert_eq!(reader.update(&table, |_| None)[&PROGRAM], tag("a"));
        let mut reader = settled_reader(&table, tag("a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        assert_eq!(reader.update(&table, |_| None)[&PROGRAM], tag("a"));
        // One that worked and found nothing is different.
        let mut reader = settled_reader(&table, tag("a"));
        table.get_mut(&10).unwrap().name = "z".to_string();
        assert!(reader.update(&table, |_| Some(Vec::new())).is_empty());
    }

    #[test]
    fn a_failed_read_is_tried_again_until_it_works() {
        let mut table = table_of(10, 1);
        let mut reader = settled_reader(&table, tag("a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        reader.update(&table, |_| None);
        assert_eq!(
            reader.update(&table, |_| Some(tag("b")))[&PROGRAM],
            tag("b")
        );
        let tags = reader.update(&table, |_| panic!("it was read already"));
        assert_eq!(tags[&PROGRAM], tag("b"));
    }

    #[test]
    fn a_program_that_can_never_be_read_is_tried_ever_less_often() {
        let table = table_of(10, 1);
        let mut reader = TagReader::new();
        let mut tried = Vec::new();
        for reading in 0..300 {
            reader.update(&table, |_| {
                tried.push(reading);
                None
            });
        }
        assert_eq!(tried, [0, 1, 2, 3, 4, 6, 10, 18, 34, 66, 130, 194, 258]);
    }

    #[test]
    fn a_program_without_an_environment_cannot_be_read() {
        let mut child = Command::new("sleep").arg("30").env_clear().spawn().unwrap();
        let pid = child.id() as i32;
        // Until it starts, it shows this program's environment.
        while read_table()[&pid].name != "sleep" {
            std::thread::sleep(Duration::from_millis(5));
        }
        let tags = Buffer::new().read_tags(pid, rustix::process::geteuid().as_raw());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(tags.is_none());
    }

    #[test]
    fn reused_pid_is_read_afresh() {
        // The first one is no longer read, and the later one has the same name.
        let mut reader = settled_reader(&table_of(10, 1), tag("a"));
        let later = ProcId { pid: 10, start: 2 };
        let tags = reader.update(&table_of(10, 2), |_| Some(tag("b")));
        assert_eq!(tags, HashMap::from([(later, tag("b"))]));
    }

    #[test]
    fn it_says_whether_any_other_program_can_be_read() {
        let own = std::process::id() as i32;
        let mut table = table_of(10, 1);
        table.extend(table_of(own, 1));
        let mut reader = TagReader::new();
        assert!(!reader.can_read());
        reader.update(&table, |pid| (pid == own).then(Vec::new));
        assert!(!reader.can_read());
        // An environment without an ID is one that can be read.
        reader.update(&table, |_| Some(Vec::new()));
        assert!(reader.can_read());
        reader.update(&table_of(own, 1), |_| None);
        assert!(!reader.can_read());
    }

    #[test]
    fn programs_that_left_are_forgotten() {
        let mut reader = TagReader::new();
        reader.update(&table_of(10, 1), |_| Some(vec![claude_tag()]));
        reader.update(&ProcTable::new(), |_| Some(Vec::new()));
        assert!(reader.seen.is_empty());
    }

    /// Reads the tags of a real child. The child's environment may not be in
    /// place at once, so this uses the reader's retries.
    fn tags_of(child: &Child) -> Vec<Tag> {
        let pid = child.id() as i32;
        let mut table = read_table();
        table.retain(|&key, _| key == pid);
        let id = table[&pid].id;
        let mut reader = TagReader::new();
        for _ in 0..4 {
            if let Some(tags) = reader.tags(&table).remove(&id) {
                return tags;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Vec::new()
    }

    #[test]
    fn reads_a_child_with_a_large_environment() {
        let mut child = Command::new("sleep")
            .arg("30")
            .env_clear()
            // Sorted before the ID, so the buffer has to grow to reach it.
            .env("A_FILLER", "x".repeat(100_000))
            .env("CLAUDE_CODE_SESSION_ID", ID)
            .spawn()
            .unwrap();
        let tags = tags_of(&child);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(tags, vec![claude_tag()]);
    }

    #[test]
    fn nothing_is_left_in_the_buffer() {
        let mut child = Command::new("sleep")
            .arg("30")
            .env("A_FILLER", "x".repeat(100_000))
            .spawn()
            .unwrap();
        let mut buffer = Buffer::new();
        let uid = rustix::process::geteuid().as_raw();
        // The child's environment may not be in place at once.
        while buffer.read_tags(child.id() as i32, uid).is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(buffer.0.len() > 100_000);
        assert!(buffer.0.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn missing_program_has_no_environment() {
        assert!(
            Buffer::new()
                .read_tags(i32::MAX, rustix::process::geteuid().as_raw())
                .is_none()
        );
    }

    #[test]
    fn other_users_programs_are_not_read() {
        let pid = std::process::id() as i32;
        let someone_else = rustix::process::geteuid().as_raw().wrapping_add(1);
        assert!(Buffer::new().read_tags(pid, someone_else).is_none());
    }
}
