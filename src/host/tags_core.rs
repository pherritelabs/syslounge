//! The bookkeeping that turns reading session IDs out of programs into tags.
//!
//! A program is read while it starts, then remembered until its name changes.
//! A read that failed keeps the last known tags, and is tried again after a
//! pause that grows, because some programs can never be read.
//!
//! Both systems share this: what they do apart is how the bytes of a program's
//! environment are fetched, which is in `linux/tags.rs` and `windows/tags.rs`.

use std::collections::HashMap;

use crate::host::{ProcId, ProcTable, Tag};
use crate::model::AgentKind;

/// The variables that carry a session ID, and the form it has.
pub const VARIABLES: [(&[u8], AgentKind, AsId); 4] = [
    (b"CLAUDE_CODE_SESSION_ID=", AgentKind::Claude, uuid),
    (b"CODEX_THREAD_ID=", AgentKind::Codex, uuid),
    (b"OPENCODE_SESSION_ID=", AgentKind::OpenCode, opencode_id),
    (b"HERMES_SESSION_ID=", AgentKind::Hermes, hermes_id),
];

/// Takes a value as an ID, if it has the form of one and is nothing else.
pub type AsId = fn(&[u8]) -> Option<String>;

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

pub const EARLY_READS: u8 = 4;

/// The most readings between two tries of a program that cannot be read.
const LONGEST_WAIT: u8 = 64;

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
/// name changes. The way the environment is fetched is the one part that the
/// systems do apart.
#[derive(Default)]
pub struct TagReader {
    seen: HashMap<ProcId, Seen>,
}

impl TagReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The tags of every program in `table` that has any.
    pub fn tags(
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

    /// Whether the environment of any program but this one could be read, among
    /// those in the last table.
    pub fn can_read(&self) -> bool {
        let own = std::process::id() as i32;
        let mut others = self.seen.iter().filter(|(id, _)| id.pid != own);
        others.any(|(_, seen)| seen.was_read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::ProcStat;

    const ID: &str = "0a1b2c3d-0000-4000-8000-000000000009";

    fn claude_tag() -> Tag {
        Tag {
            agent: AgentKind::Claude,
            session: ID.to_string(),
        }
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
                &["20261226_181500_0a1b2c", "20261226_181500_0a1b2c3d"][..],
                &[
                    "",
                    "20261226_181500",
                    "20261226_181500_0a1b2",
                    "20261226_181500_0a1b2g",
                    "20261226_1815x0_0a1b2c",
                    "20261226_181500_0a1b2c_",
                    "cron_MARKER_20261226_181500",
                ][..],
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

    fn tag(agent: AgentKind, session: &str) -> Vec<Tag> {
        vec![Tag {
            agent,
            session: session.to_string(),
        }]
    }

    /// A table with one program of a certain number and start.
    fn table_of(pid: i32, start: u64, name: &str) -> ProcTable {
        let stat = ProcStat {
            id: ProcId { pid, start },
            ppid: 1,
            name: name.to_string(),
            own_ticks: 0,
            child_ticks: 0,
            last_cpu: 0,
        };
        ProcTable::from([(pid, stat)])
    }

    const PROGRAM: ProcId = ProcId { pid: 10, start: 1 };

    /// A reader that has had its early readings of program 10, all giving `tags`.
    fn settled_reader(table: &ProcTable, tags: Vec<Tag>) -> TagReader {
        let mut reader = TagReader::new();
        for _ in 0..4 {
            reader.tags(table, |_| Some(tags.clone()));
        }
        reader
    }

    #[test]
    fn a_later_early_reading_replaces_the_session() {
        let table = table_of(10, 1, "x");
        let mut reader = TagReader::new();
        reader.tags(&table, |_| Some(tag(AgentKind::Claude, "a")));
        let tags = reader.tags(&table, |_| Some(tag(AgentKind::Claude, "b")));
        assert_eq!(tags[&PROGRAM], tag(AgentKind::Claude, "b"));
    }

    #[test]
    fn each_of_the_first_four_readings_reads_and_no_later_one() {
        for result in [Vec::new(), tag(AgentKind::Claude, "a")] {
            let table = table_of(10, 1, "x");
            let mut reader = TagReader::new();
            let mut reads = 0;
            for _ in 0..7 {
                reader.tags(&table, |_| {
                    reads += 1;
                    Some(result.clone())
                });
            }
            assert_eq!(reads, 4);
        }
    }

    #[test]
    fn a_later_name_change_reads_once_more() {
        let mut table = table_of(10, 1, "x");
        let mut reader = settled_reader(&table, tag(AgentKind::Claude, "a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        let mut reads = 0;
        for _ in 0..3 {
            let tags = reader.tags(&table, |_| {
                reads += 1;
                Some(tag(AgentKind::Claude, "b"))
            });
            assert_eq!(tags[&PROGRAM], tag(AgentKind::Claude, "b"));
        }
        assert_eq!(reads, 1);
    }

    #[test]
    fn a_failed_read_keeps_the_last_known_tags() {
        // While it starts, and after its name changed.
        let mut table = table_of(10, 1, "x");
        let mut reader = TagReader::new();
        reader.tags(&table, |_| Some(tag(AgentKind::Claude, "a")));
        assert_eq!(
            reader.tags(&table, |_| None)[&PROGRAM],
            tag(AgentKind::Claude, "a")
        );
        let mut reader = settled_reader(&table, tag(AgentKind::Claude, "a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        assert_eq!(
            reader.tags(&table, |_| None)[&PROGRAM],
            tag(AgentKind::Claude, "a")
        );
        // One that worked and found nothing is different.
        let mut reader = settled_reader(&table, tag(AgentKind::Claude, "a"));
        table.get_mut(&10).unwrap().name = "z".to_string();
        assert!(reader.tags(&table, |_| Some(Vec::new())).is_empty());
    }

    #[test]
    fn a_failed_read_is_tried_again_until_it_works() {
        let mut table = table_of(10, 1, "x");
        let mut reader = settled_reader(&table, tag(AgentKind::Claude, "a"));
        table.get_mut(&10).unwrap().name = "y".to_string();
        reader.tags(&table, |_| None);
        assert_eq!(
            reader.tags(&table, |_| Some(tag(AgentKind::Claude, "b")))[&PROGRAM],
            tag(AgentKind::Claude, "b")
        );
        let tags = reader.tags(&table, |_| panic!("it was read already"));
        assert_eq!(tags[&PROGRAM], tag(AgentKind::Claude, "b"));
    }

    #[test]
    fn a_program_that_can_never_be_read_is_tried_ever_less_often() {
        let table = table_of(10, 1, "x");
        let mut reader = TagReader::new();
        let mut tried = Vec::new();
        for reading in 0..300 {
            reader.tags(&table, |_| {
                tried.push(reading);
                None
            });
        }
        assert_eq!(tried, [0, 1, 2, 3, 4, 6, 10, 18, 34, 66, 130, 194, 258]);
    }

    #[test]
    fn reused_pid_is_read_afresh() {
        // The first one is no longer read, and the later one has the same name.
        let mut reader = settled_reader(&table_of(10, 1, "x"), tag(AgentKind::Claude, "a"));
        let later = ProcId { pid: 10, start: 2 };
        let tags = reader.tags(&table_of(10, 2, "x"), |_| Some(tag(AgentKind::Claude, "b")));
        assert_eq!(tags, HashMap::from([(later, tag(AgentKind::Claude, "b"))]));
    }

    #[test]
    fn it_says_whether_any_other_program_can_be_read() {
        let own = std::process::id() as i32;
        let mut table = table_of(10, 1, "x");
        table.extend(table_of(own, 1, "x"));
        let mut reader = TagReader::new();
        assert!(!reader.can_read());
        reader.tags(&table, |pid| (pid == own).then(Vec::new));
        assert!(!reader.can_read());
        // An environment without an ID is one that can be read.
        reader.tags(&table, |_| Some(Vec::new()));
        assert!(reader.can_read());
        reader.tags(&table_of(own, 1, "x"), |_| None);
        assert!(!reader.can_read());
    }

    #[test]
    fn programs_that_left_are_forgotten() {
        let mut reader = TagReader::new();
        reader.tags(&table_of(10, 1, "x"), |_| Some(tag(AgentKind::Claude, "a")));
        reader.tags(&ProcTable::new(), |_| Some(Vec::new()));
        assert!(reader.seen.is_empty());
    }
}
