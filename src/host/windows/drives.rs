//! The file systems of this PC, and how full they are.
//!
//! The speed of a drive is not read yet: it comes out of performance tables
//! that are the same on every language of Windows, but they need their own
//! reading. So a drive is shown full or empty, with no traffic for now.

use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetLogicalDriveStringsW};
use windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW;

use crate::model::{Drive, DriveKind};

pub struct DriveReader {}

impl Default for DriveReader {
    fn default() -> Self {
        Self::new()
    }
}

impl DriveReader {
    pub fn new() -> Self {
        Self {}
    }

    pub fn read(&mut self, _elapsed: std::time::Duration) -> Vec<Drive> {
        // "C:\0D:\0\0" is how the letters arrive.
        let mut text = vec![0u16; 512];
        let written = unsafe { GetLogicalDriveStringsW(512, text.as_mut_ptr()) } as usize;
        if written == 0 || written >= 512 {
            return Vec::new();
        }
        let windows = windows_root();
        text[..written]
            .split(|&letter| letter == 0)
            .filter(|volume| !volume.is_empty() && volume.len() == 3)
            .filter_map(|volume| drive(volume, &windows))
            .collect()
    }
}

/// One file system, if it can be read.
fn drive(volume: &[u16], windows: &[u16]) -> Option<Drive> {
    let mut total = 0u64;
    let mut free = 0u64;
    let mut avail = 0u64;
    let done = unsafe { GetDiskFreeSpaceExW(volume.as_ptr(), &mut avail, &mut total, &mut free) };
    if done == 0 || total == 0 {
        return None;
    }
    Some(Drive {
        name: name_of(volume, windows),
        kind: DriveKind::Ssd,
        used: total - free,
        total,
        read_per_s: 0.0,
        written_per_s: 0.0,
    })
}

/// "The system", for the file system Windows itself lives on, and "drive c"
/// and so on for the others.
fn name_of(volume: &[u16], windows: &[u16]) -> String {
    if windows.len() >= 2 && volume.len() >= 2 && volume[..2] == windows[..2] {
        return String::from("System");
    }
    let letter = String::from_utf16_lossy(&volume[..1]).to_lowercase();
    format!("drive {letter}")
}

/// The file system Windows lives on, as "C:\".
fn windows_root() -> Vec<u16> {
    let mut text = [0u16; 260];
    let written = unsafe { GetWindowsDirectoryW(text.as_mut_ptr(), 260) } as usize;
    if written == 0 || written >= 259 {
        return Vec::new();
    }
    // The path comes out as "C:\Windows"; only the file system stands above it.
    text[..written]
        .split(|&letter| letter == b'\\' as u16)
        .next()
        .map_or(Vec::new(), |part| [part, &[b'\\' as u16][..]].concat())
}

/// The path of the file systems, kept apart for the tests.
#[cfg(test)]
fn parse(text: &[u16]) -> Vec<String> {
    text.split(|&letter| letter == 0)
        .filter(|volume| volume.len() == 3)
        .map(String::from_utf16_lossy)
        .collect()
}

impl DriveReader {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letters_come_out_one_by_one() {
        let text: Vec<u16> = vec![
            'C' as u16,
            b':' as u16,
            b'\\' as u16,
            0,
            b'D' as u16,
            b':' as u16,
            b'\\' as u16,
            0,
            0,
        ];
        assert_eq!(parse(&text), [r"C:\", r"D:\"]);
    }

    #[test]
    fn the_system_drive_is_named_and_the_rest_not() {
        let system: Vec<u16> = "C:\\".encode_utf16().collect();
        assert_eq!(
            name_of(&"C:\\".encode_utf16().collect::<Vec<u16>>(), &system),
            "System"
        );
        assert_eq!(
            name_of(&"E:\\".encode_utf16().collect::<Vec<u16>>(), &system),
            "drive e"
        );
    }

    /// A volume that is not there reads as nothing.
    #[test]
    fn a_missing_volume_is_left_out() {
        assert!(drive(&"Z:\\".encode_utf16().collect::<Vec<u16>>(), &[0]).is_none());
    }

    #[test]
    fn the_pc_has_at_least_one_file_system() {
        let mut reader = DriveReader::new();
        assert!(!reader.read(std::time::Duration::ZERO).is_empty());
    }
}
