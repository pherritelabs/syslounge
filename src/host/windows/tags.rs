//! The environment of a program on Windows, and the tags in it.
//!
//! An environment holds passwords and keys. Its bytes stay in a buffer that is
//! wiped when dropped, and only a checked session ID is ever copied out. No
//! error, log or `Debug` output may carry anything else from it.
//!
//! The environment is found through the memory of the program, which needs the
//! rights to read it: another user's programs, and the ones that run with more
//! rights, are turned away, as on Linux only the programs of one user are.
//!
//! A program that runs in 32-bit mode has an environment laid out the other
//! way, and is not read. Its sessions stay unattributed.

use std::collections::HashMap;

use zeroize::Zeroizing;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};

use crate::host::tags_core::{TagReader as Reader, extract_tags};
use crate::host::{ProcId, ProcTable, Tag};

/// The most an environment may fill.
const MAX_SIZE: usize = 8 * 1024 * 1024;
/// What is read at once when the size is not told.
const CHUNK: usize = 64 * 1024;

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
        self.reader.tags(table, tags_of)
    }

    /// Whether the environment of any program but this one could be read.
    pub fn can_read(&self) -> bool {
        self.reader.can_read()
    }
}

/// The tags in the environment of one program, if it can be read.
fn tags_of(pid: i32) -> Option<Vec<Tag>> {
    let block = environment(pid)?;
    bytes_tags(&block)
    // The block and the lines it held are wiped as their buffers are dropped.
}

/// The tags in an environment block, already read. The bytes are wiped as the
/// buffer is dropped.
fn bytes_tags(block: &[u8]) -> Option<Vec<Tag>> {
    // A line holds a name and a value together, and the text of the others is
    // let go, and only what an ID may be is kept. The lines are wiped with the
    // buffer they were joined in.
    let joined: Zeroizing<Vec<u8>> = Zeroizing::new(lines_of(block));
    Some(extract_tags(&joined))
}

/// The lines of a block of wide text, as bytes, one after the other and ended
/// by nothing but an empty one.
fn lines_of(block: &[u8]) -> Vec<u8> {
    let wide: Vec<u16> = block
        .as_chunks::<2>()
        .0
        .iter()
        .map(|piece| u16::from_le_bytes(*piece))
        .collect();
    let mut lines = Vec::new();
    for line in wide.split(|&letter| letter == 0) {
        if line.is_empty() {
            continue;
        }
        lines.extend_from_slice(String::from_utf16_lossy(line).into_bytes().as_slice());
        lines.push(0);
    }
    lines
}

/// The environment of one program, or nothing if it cannot be read. The bytes
/// are wiped as the buffer is dropped.
fn environment(pid: i32) -> Option<Zeroizing<Vec<u8>>> {
    let handle = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
            0,
            pid as u32,
        )
    };
    if handle.is_null() {
        return None;
    }
    let found = whole_environment(handle);
    unsafe { CloseHandle(handle) };
    found
}

/// The environment bytes of an open program. The size of the environment
/// stands in the parameters, and is read exactly; where that is not told, the
/// memory is read in pieces until the block ends. A read that crosses the end
/// of its pieces still holds the bytes that were reached.
fn whole_environment(handle: HANDLE) -> Option<Zeroizing<Vec<u8>>> {
    let peb = peb_of(handle)?;
    // The parameters of the program come out of the peb, and the environment
    // comes out of the parameters. Each step asks for a place in the memory of
    // the program.
    let parameters = pointer_at(handle, unsafe { peb.add(0x20) })?;
    let block = pointer_at(handle, unsafe { parameters.add(0x80) })?;
    if block.is_null() {
        return None;
    }
    let told = pointer_at(handle, unsafe { parameters.add(0x3F0) })
        .map(|place| place as usize)
        .filter(|&size| size > 0 && size < MAX_SIZE)
        .unwrap_or(CHUNK);
    let mut read = read_bytes(handle, block, told)?;
    while read.len() == told && told == CHUNK && read.len() < MAX_SIZE && !ended(&read) {
        let Some(piece) = read_bytes(handle, unsafe { block.add(read.len()) }, CHUNK) else {
            return Some(Zeroizing::new(read));
        };
        read.extend_from_slice(&piece);
    }
    Some(Zeroizing::new(read))
}

/// Whether a piece of memory holds the two empty steps that end an environment
/// block. One of a block that ends there is a piece with two in a row.
fn ended(piece: &[u8]) -> bool {
    piece
        .as_chunks::<2>()
        .0
        .windows(2)
        .any(|pair| pair[0] == [0u8; 2] && pair[1] == [0u8; 2])
}

/// The facts about a program that stand in the memory it was started with. Only
/// the peb is read out of them. The system asks for the whole 48 bytes of this
/// table; one short is one turned-away read.
#[repr(C)]
struct Basic {
    exit: i32,
    spare: u32,
    peb: *mut u8,
    affinity: usize,
    priority: i32,
    spare_two: u32,
    id: usize,
    from: usize,
}

/// The peb of a program, from the tables of the system.
fn peb_of(handle: HANDLE) -> Option<*mut u8> {
    use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
    let mut basic = Basic {
        exit: 0,
        spare: 0,
        peb: std::ptr::null_mut(),
        affinity: 0,
        priority: 0,
        spare_two: 0,
        id: 0,
        from: 0,
    };
    let mut returned = 0u32;
    let done = unsafe {
        NtQueryInformationProcess(
            handle,
            0,
            &mut basic as *mut _ as *mut _,
            size_of::<Basic>() as u32,
            &mut returned,
        )
    };
    (done == 0).then_some(basic.peb)
}

/// One address that another program holds in its memory.
fn pointer_at(handle: HANDLE, at: *mut u8) -> Option<*mut u8> {
    let mut bytes = [0u8; 8];
    let mut read = 0usize;
    let done = unsafe {
        ReadProcessMemory(
            handle,
            at as *const _,
            bytes.as_mut_ptr() as *mut _,
            8,
            &mut read,
        )
    };
    if done == 0 || read != 8 {
        return None;
    }
    Some(usize::from_le_bytes(bytes) as *mut u8)
}

/// Some of the memory of another program. The read is asked for all of
/// `size`, but what was reached before the read was turned away also counts
/// as a reading; only a whole nothing does not.
fn read_bytes(handle: HANDLE, at: *mut u8, size: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0u8; size];
    let mut read = 0usize;
    let done = unsafe {
        ReadProcessMemory(
            handle,
            at as *const _,
            bytes.as_mut_ptr() as *mut _,
            size,
            &mut read,
        )
    };
    let _ = done;
    if read == 0 {
        return None;
    }
    bytes.truncate(read);
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AgentKind;
    use std::process::{Child, Command};

    const ID: &str = "0a1b2c3d-0000-4000-8000-000000000009";

    /// A wide line, as an environment block holds one.
    fn line(name: &str, value: &str) -> Vec<u8> {
        let text: Vec<u16> = format!("{name}={value}")
            .encode_utf16()
            .chain([0])
            .collect();
        text.iter()
            .flat_map(|letter| letter.to_le_bytes())
            .collect()
    }

    /// A block with a hidden key and one session ID in it.
    fn block() -> Vec<u8> {
        let mut block = line("API_KEY", "MARKER");
        block.extend(line("CLAUDE_CODE_SESSION_ID", ID));
        block.extend([0, 0]);
        block
    }

    #[test]
    fn the_lines_come_out_of_the_wide_bytes() {
        let lines = lines_of(&block());
        let text = String::from_utf8_lossy(&lines);
        assert_eq!(text.matches('\0').count(), 2);
        assert!(text.contains("MARKER")); // The lines still hold everything.
        assert!(text.contains(&format!("CLAUDE_CODE_SESSION_ID={ID}")));
    }

    #[test]
    fn only_the_session_id_is_copied_out() {
        let tags = bytes_tags(&block());
        assert_eq!(
            tags,
            Some(vec![Tag {
                agent: AgentKind::Claude,
                session: ID.to_string(),
            }])
        );
        assert!(!format!("{tags:?}").contains("MARKER"));
    }

    /// A child that waits, with a session ID in its environment.
    fn child_with_session() -> Option<Child> {
        let shell = std::env::var_os("COMSPEC").unwrap_or_default();
        Command::new(shell)
            .env("CLAUDE_CODE_SESSION_ID", ID)
            .env("CLAUDE_CODE", "1")
            .spawn()
            .ok()
    }

    /// The environment of a child of this reading, found while it waits.
    #[test]
    fn reads_the_environment_of_a_child() {
        let Some(mut child) = child_with_session() else {
            return;
        };
        let tags = {
            let mut found = None;
            for _ in 0..25 {
                if let Some(tags) = tags_of(child.id() as i32) {
                    found = Some(tags);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            found
        };
        let _ = child.kill();
        let _ = child.wait();
        let tags = tags.expect("the session of the child was not found");
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].agent, AgentKind::Claude);
    }

    /// A program that is not there has no environment.
    #[test]
    fn a_gone_program_has_no_environment() {
        assert!(environment(i32::MAX).is_none());
    }

    #[test]
    fn a_gone_program_is_not_readable_in_other_ways() {
        // Both the peb and the memory of a program that left are turned away.
        assert_eq!(peb_of(std::ptr::null_mut()), None);
    }
}
