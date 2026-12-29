//! The one place on Linux that reads a program's environment.
//!
//! The bookkeeping of reading them is shared with Windows, in
//! `host/tags_core.rs`; what stays here is how the environment is fetched: the
//! system hands it over as one file.
//!
//! An environment holds passwords and keys. Its bytes stay in a buffer that is
//! wiped when dropped, and only a checked session ID is ever copied out. No
//! error, log or `Debug` output may carry anything else from it.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};

use zeroize::{Zeroize, Zeroizing};

use crate::host::tags_core::TagReader as Reader;
use crate::host::{ProcId, ProcTable, Tag};

pub struct TagReader {
    reader: Reader,
}

impl Default for TagReader {
    fn default() -> Self {
        Self::new()
    }
}

impl TagReader {
    pub fn new() -> Self {
        Self {
            reader: Reader::new(),
        }
    }

    /// The tags of every program in `table` that has any.
    pub fn tags(&mut self, table: &ProcTable) -> HashMap<ProcId, Vec<Tag>> {
        self.update(table, |pid| {
            let mut buffer = Buffer::new();
            buffer.read_tags(pid, euid())
        })
    }

    /// Whether the environment of any program but this one could be read.
    pub fn can_read(&self) -> bool {
        self.reader.can_read()
    }

    /// The bookkeeping with a read of our own, for the tests.
    pub(crate) fn update(
        &mut self,
        table: &ProcTable,
        read: impl FnMut(i32) -> Option<Vec<Tag>>,
    ) -> HashMap<ProcId, Vec<Tag>> {
        self.reader.tags(table, read)
    }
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
        let tags = (read && len > 0).then(|| crate::host::tags_core::extract_tags(&self.0[..len]));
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

/// The euid of this program.
fn euid() -> u32 {
    use rustix::process::geteuid;
    geteuid().as_raw()
}

/// First size of the read buffer, and the most it grows to.
const FIRST_SIZE: usize = 64 * 1024;
const MAX_SIZE: usize = 8 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the tags of a real child. The child's environment may not be in
    /// place at once, so this uses the retries of the reader.
    fn tags_of(child: &std::process::Child) -> Vec<Tag> {
        let pid = child.id() as i32;
        let mut table = crate::host::read_table();
        table.retain(|&key, _| key == pid);
        let id = table[&pid].id;
        let mut reader = TagReader::new();
        for _ in 0..4 {
            if let Some(tags) = reader.tags(&table).remove(&id) {
                return tags;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Vec::new()
    }

    /// A child of this program that waits, with a large file before the ID.
    fn large_child() -> std::process::Child {
        std::process::Command::new("sleep")
            .arg("30")
            .env("A_FILLER", "x".repeat(100_000))
            .env("CLAUDE_CODE_SESSION_ID", ID)
            .spawn()
            .unwrap()
    }

    const ID: &str = "0a1b2c3d-0000-4000-8000-000000000009";

    fn claude_tag() -> Tag {
        Tag {
            agent: crate::model::AgentKind::Claude,
            session: ID.to_string(),
        }
    }

    #[test]
    fn reads_a_child_with_a_large_environment() {
        let mut child = large_child();
        let tags = tags_of(&child);
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(tags, vec![claude_tag()]);
    }

    #[test]
    fn nothing_is_left_in_the_buffer() {
        let mut child = large_child();
        let mut buffer = Buffer::new();
        let uid = euid();
        // The child's environment may not be in place at once.
        while buffer.read_tags(child.id() as i32, uid).is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(buffer.0.len() > 100_000);
        assert!(buffer.0.iter().all(|&byte| byte == 0));
    }

    #[test]
    fn a_program_without_an_environment_cannot_be_read() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .env_clear()
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        // Until it starts, it shows this program's environment.
        while crate::host::read_table()[&pid].name != "sleep" {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let tags = Buffer::new().read_tags(pid, euid());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(tags.is_none());
    }

    #[test]
    fn missing_program_has_no_environment() {
        assert!(Buffer::new().read_tags(i32::MAX, euid()).is_none());
    }

    #[test]
    fn other_users_programs_are_not_read() {
        let pid = std::process::id() as i32;
        let someone_else = euid().wrapping_add(1);
        assert!(Buffer::new().read_tags(pid, someone_else).is_none());
    }
}
