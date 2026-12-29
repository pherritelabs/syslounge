//! Reads the new lines of a growing log without ever holding much of it.
//!
//! Lines are the user's own text. They are handed to the caller and nothing of
//! them reaches an error message.

use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read};
#[cfg(unix)]
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A longer line is skipped, not stored.
const MAX_LINE: usize = 4 * 1024 * 1024;

/// If a log grew by more than this since the last reading, it is reread from
/// its tail instead.
const MAX_CATCH_UP: u64 = 8 * 1024 * 1024;

/// How much of what was already read is checked for changes.
const MARK_BYTES: u64 = 256;

/// Tells one state of a file from another without opening it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    len: u64,
    modified: Option<SystemTime>,
}

impl Stamp {
    /// Windows says neither device nor inode from plain metadata, so on it a
    /// stamp needs the opened file too.
    #[cfg(windows)]
    fn of(handle: &File, file: &Metadata) -> Self {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let identity =
            if unsafe { GetFileInformationByHandle(handle.as_raw_handle() as _, &mut info) } != 0 {
                (
                    info.dwVolumeSerialNumber as u64,
                    ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
                )
            } else {
                // A file system without numbers, such as a network drive: no check
                // by identity, but by time and length.
                (0, 0)
            };
        Stamp {
            device: identity.0,
            inode: identity.1,
            len: file.len(),
            modified: file.modified().ok(),
        }
    }

    #[cfg(unix)]
    fn of(file: &Metadata) -> Self {
        Stamp {
            device: file.dev(),
            inode: file.ino(),
            len: file.len(),
            modified: file.modified().ok(),
        }
    }

    fn is_same_file(&self, other: &Stamp) -> bool {
        (self.device, self.inode) == (other.device, other.inode)
    }
}

/// The stamp of the file at `path`, seen from the paths alone.
#[cfg(unix)]
fn current_stamp(path: &Path) -> io::Result<Stamp> {
    Ok(Stamp::of(&fs::symlink_metadata(path)?))
}

/// On Windows the identity of a file is read once, opened: that is what the
/// next readings are measured against.
#[cfg(windows)]
fn current_stamp(path: &Path) -> io::Result<Stamp> {
    let (file, opened) = open_plain(path)?;
    Ok(Stamp::of(&file, &opened))
}

/// The stamp of a file that is already open.
#[cfg(unix)]
fn stamp_of(_file: &File, opened: &Metadata) -> Stamp {
    Stamp::of(opened)
}

#[cfg(windows)]
fn stamp_of(file: &File, opened: &Metadata) -> Stamp {
    Stamp::of(file, opened)
}

/// Reads some bytes at an exact place in a file, without moving its cursor.
/// Nothing read means the file ended there.
#[cfg(unix)]
fn read_some_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    file.read_at(buffer, offset)
}

#[cfg(windows)]
fn read_some_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buffer, offset)
}

/// Reads full bytes at an exact place, or fails if the file ends first.
#[cfg(unix)]
fn read_all_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    file.read_exact_at(buffer, offset)
}

#[cfg(windows)]
fn read_all_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    let mut at = offset;
    let mut left = buffer;
    while !left.is_empty() {
        let read = read_some_at(file, left, at)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the file ended",
            ));
        }
        at += read as u64;
        let (_, rest) = left.split_at_mut(read);
        left = rest;
    }
    Ok(())
}

/// Opens a file for reading, unless it is a link or not a plain file.
pub(super) fn open_plain(path: &Path) -> io::Result<(File, Metadata)> {
    let refused = || io::Error::new(io::ErrorKind::InvalidInput, "not a plain file");
    let expected = fs::symlink_metadata(path)?;
    if !expected.is_file() {
        return Err(refused());
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    // It may have become a link in between.
    #[cfg(unix)]
    if !Stamp::of(&opened).is_same_file(&Stamp::of(&expected)) {
        return Err(refused());
    }
    // On Windows, whether it is a link was refused above, and a change in
    // between is caught by the next reading, whose stamp of the path then no
    // longer holds what this reading read.
    #[cfg(windows)]
    let _ = (&file, &opened, &expected);
    Ok((file, opened))
}

/// The whole lines in the first `max_bytes` of a file.
pub(super) fn first_lines(path: &Path, max_bytes: u64) -> io::Result<Vec<Vec<u8>>> {
    let (file, _) = open_plain(path)?;
    let mut start = Vec::new();
    file.take(max_bytes).read_to_end(&mut start)?;
    let mut lines: Vec<Vec<u8>> = start.split(|&byte| byte == b'\n').map(Vec::from).collect();
    lines.pop();
    Ok(lines)
}

/// Follows one log, starting near its end.
pub(crate) struct LogTail {
    path: PathBuf,
    tail_bytes: u64,
    /// The file as it was at the last reading. `None` before the first one.
    stamp: Option<Stamp>,
    /// Up to where the file was read.
    offset: u64,
    /// Hash of the bytes just before `offset`.
    mark: u64,
    /// The start of a line whose end is not written yet.
    partial: Vec<u8>,
    /// Whether to drop everything up to the next line end.
    skipping: bool,
    restarts: u32,
    began_at_the_start: bool,
}

impl LogTail {
    /// Follows the log at `path`, starting with its last `tail_bytes`. The file
    /// is not opened until its lines are asked for.
    pub fn open(path: PathBuf, tail_bytes: u64) -> Self {
        LogTail {
            path,
            tail_bytes,
            stamp: None,
            offset: 0,
            mark: 0,
            partial: Vec::new(),
            skipping: false,
            restarts: 0,
            began_at_the_start: false,
        }
    }

    /// How often reading began at the tail. A change means that the new lines
    /// do not continue the earlier ones.
    pub fn restarts(&self) -> u32 {
        self.restarts
    }

    /// Whether reading began at the first byte of the log.
    pub(super) fn began_at_the_start(&self) -> bool {
        self.began_at_the_start
    }

    /// The whole lines written since the last call, without their line ends.
    pub fn new_lines(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let current = current_stamp(&self.path)?;
        if self.stamp == Some(current) {
            return Ok(Vec::new());
        }
        let result = self.read();
        if result.is_err() {
            // Some lines may be lost, so do not continue from here.
            self.stamp = None;
        }
        result
    }

    fn read(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let (file, opened) = open_plain(&self.path)?;
        let stamp = stamp_of(&file, &opened);
        if !self.continues(&file, &stamp)? {
            self.restart(stamp.len);
        }
        let mut lines = Vec::new();
        let mut chunk = vec![0; 64 * 1024];
        while self.offset < stamp.len {
            let wanted = chunk.len().min((stamp.len - self.offset) as usize);
            match read_some_at(&file, &mut chunk[..wanted], self.offset) {
                Ok(0) => break,
                Ok(read) => {
                    self.offset += read as u64;
                    self.split(&chunk[..read], &mut lines);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        self.mark = mark(&file, self.offset)?;
        self.stamp = Some(stamp);
        Ok(lines)
    }

    /// Whether the file still holds what was read before, and not too much more.
    fn continues(&self, file: &File, now: &Stamp) -> io::Result<bool> {
        let Some(before) = &self.stamp else {
            return Ok(false);
        };
        Ok(before.is_same_file(now)
            && now.len >= self.offset
            && now.len - self.offset <= MAX_CATCH_UP
            && mark(file, self.offset)? == self.mark)
    }

    fn restart(&mut self, len: u64) {
        self.restarts = self.restarts.wrapping_add(1);
        self.partial = Vec::new();
        let start = len.saturating_sub(self.tail_bytes);
        // Begin one byte early: if that is a line end, no line is cut.
        self.skipping = start > 0;
        self.began_at_the_start = start == 0;
        self.offset = start.saturating_sub(1);
    }

    /// Adds the whole lines in `chunk` to `lines` and keeps the rest.
    fn split(&mut self, chunk: &[u8], lines: &mut Vec<Vec<u8>>) {
        let mut parts = chunk.split(|&byte| byte == b'\n');
        let rest = parts.next_back().unwrap_or_default();
        for part in parts {
            self.keep(part);
            let line = std::mem::take(&mut self.partial);
            if !self.skipping && !line.is_empty() {
                lines.push(line);
            }
            self.skipping = false;
        }
        self.keep(rest);
    }

    /// Adds to the unfinished line, or gives it up if it gets too long.
    fn keep(&mut self, part: &[u8]) {
        let len = self.partial.len() + part.len();
        if self.skipping || len > MAX_LINE {
            self.skipping = true;
            self.partial = Vec::new();
            return;
        }
        if len > self.partial.capacity() {
            // Grow in steps, but never beyond the longest line.
            let capacity = (self.partial.capacity() * 2).clamp(len, MAX_LINE);
            self.partial.reserve_exact(capacity - self.partial.len());
        }
        self.partial.extend_from_slice(part);
    }
}

/// Hash of the bytes just before `offset`.
fn mark(file: &File, offset: u64) -> io::Result<u64> {
    let len = offset.min(MARK_BYTES);
    let mut bytes = vec![0; len as usize];
    match read_all_at(file, &mut bytes, offset - len) {
        Ok(()) => {}
        // Cut off meanwhile. The next reading starts over.
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
        Err(error) => return Err(error),
    }
    let mut hasher = DefaultHasher::new();
    hasher.write(&bytes);
    Ok(hasher.finish())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;

    fn append(path: &Path, bytes: &[u8]) {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(bytes).unwrap();
    }

    fn lines(tail: &mut LogTail) -> Vec<String> {
        tail.new_lines()
            .unwrap()
            .into_iter()
            .map(|line| String::from_utf8(line).unwrap())
            .collect()
    }

    /// A folder with a log that holds `text`.
    fn log(text: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        append(&path, text.as_bytes());
        (dir, path)
    }

    #[test]
    fn starts_near_the_end_and_drops_the_partial_first_line() {
        let (_dir, path) = log("first\nsecond\nthird\n");
        let mut tail = LogTail::open(path, 10);
        assert_eq!(lines(&mut tail), ["third"]);
    }

    #[test]
    fn a_line_that_starts_exactly_at_the_tail_is_kept() {
        let (_dir, path) = log("first\nsecond\nthird\n");
        let mut tail = LogTail::open(path, 13);
        assert_eq!(lines(&mut tail), ["second", "third"]);
    }

    #[test]
    fn only_new_lines_are_returned() {
        let (_dir, path) = log("one\n");
        let mut tail = LogTail::open(path.clone(), 100);
        assert_eq!(lines(&mut tail), ["one"]);
        assert!(lines(&mut tail).is_empty());
        append(&path, b"two\n\nthree\n");
        assert_eq!(lines(&mut tail), ["two", "three"]);
        assert_eq!(tail.restarts(), 1);
    }

    #[test]
    fn half_written_line_waits_for_its_end() {
        let (_dir, path) = log("one\ntw");
        let mut tail = LogTail::open(path.clone(), 100);
        assert_eq!(lines(&mut tail), ["one"]);
        append(&path, b"o");
        assert!(lines(&mut tail).is_empty());
        append(&path, b"\nthree\n");
        assert_eq!(lines(&mut tail), ["two", "three"]);
    }

    #[test]
    fn file_replaced_by_a_shorter_one_is_reread() {
        let (_dir, path) = log("one\ntwo\nhalf");
        let mut tail = LogTail::open(path.clone(), 100);
        lines(&mut tail);
        fs::write(&path, "new\n").unwrap();
        assert_eq!(lines(&mut tail), ["new"]);
        assert_eq!(tail.restarts(), 2);
    }

    #[test]
    fn file_replaced_by_a_longer_one_is_reread() {
        let (dir, path) = log("one\n");
        let mut tail = LogTail::open(path.clone(), 100);
        lines(&mut tail);
        // Another file under the same name, which starts with the same bytes.
        let other = dir.path().join("other");
        fs::write(&other, "one\nb\nc\n").unwrap();
        fs::rename(&other, &path).unwrap();
        assert_eq!(lines(&mut tail), ["one", "b", "c"]);
        // The same file with other content.
        fs::write(&path, "d\ne\nf\ng\nh\n").unwrap();
        assert_eq!(lines(&mut tail), ["d", "e", "f", "g", "h"]);
        assert_eq!(tail.restarts(), 3);
    }

    #[test]
    fn huge_line_is_skipped_and_memory_stays_bounded() {
        let (_dir, path) = log("one\n");
        let mut tail = LogTail::open(path.clone(), 100);
        assert_eq!(lines(&mut tail), ["one"]);
        append(&path, &[b'x'; 1000]);
        lines(&mut tail);
        let part = vec![b'x'; 700 * 1024];
        for _ in 0..10 {
            append(&path, &part);
            assert!(lines(&mut tail).is_empty());
            assert!(tail.partial.capacity() <= MAX_LINE);
        }
        assert_eq!(tail.partial.capacity(), 0, "a skipped line is not stored");
        append(&path, b"\ntwo\n");
        assert_eq!(lines(&mut tail), ["two"]);
        assert_eq!(tail.restarts(), 1);
    }

    #[test]
    fn a_line_of_exactly_the_cap_is_kept_and_one_more_byte_is_not() {
        let (_dir, path) = log("");
        let mut tail = LogTail::open(path.clone(), 100);
        lines(&mut tail);
        let mut line = vec![b'x'; MAX_LINE];
        line.push(b'\n');
        append(&path, &line);
        assert_eq!(lines(&mut tail)[0].len(), MAX_LINE);
        line.insert(0, b'x');
        append(&path, &line);
        assert!(lines(&mut tail).is_empty());
    }

    #[test]
    fn a_huge_unfinished_line_at_the_start_is_skipped() {
        let (_dir, path) = log(&"x".repeat(1000));
        let mut tail = LogTail::open(path.clone(), 100);
        assert!(lines(&mut tail).is_empty());
        assert_eq!(tail.partial.capacity(), 0);
        append(&path, b"end\nnext\n");
        assert_eq!(lines(&mut tail), ["next"]);
    }

    #[test]
    fn a_log_that_grew_too_much_is_reread_from_its_tail() {
        let (_dir, path) = log("one\n");
        let mut tail = LogTail::open(path.clone(), 8);
        lines(&mut tail);
        append(&path, &b"line\n".repeat(MAX_CATCH_UP as usize / 5 + 1));
        assert_eq!(lines(&mut tail), ["line"]);
        assert_eq!(tail.restarts(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_followed() {
        let (dir, path) = log("secret\n");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(LogTail::open(link.clone(), 100).new_lines().is_err());
        assert!(first_lines(&link, 100).is_err());
        assert!(open_plain(Path::new("/dev/null")).is_err());
    }

    #[test]
    fn a_missing_file_is_an_error_until_it_appears() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log");
        let mut tail = LogTail::open(path.clone(), 100);
        let error = tail.new_lines().unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        append(&path, b"one\n");
        assert_eq!(lines(&mut tail), ["one"]);
    }

    #[test]
    fn first_lines_stops_at_the_limit() {
        let (_dir, path) = log("one\ntwo\nthree\n");
        assert_eq!(
            first_lines(&path, 10).unwrap(),
            [b"one".to_vec(), b"two".to_vec()]
        );
    }
}
