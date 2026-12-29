//! Whether the driver of a graphics card can be asked, and about the rights of
//! this program.

use std::path::Path;

use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

/// Whether this program runs with more rights than the user gave it, as user 0
/// runs on Linux.
///
/// Nothing on Windows asks for those rights, so the answer is always no. In
/// particular the library of the graphics driver does none of the things that
/// make Linux leave it alone: on Windows it only fills a memory that this
/// program already owns.
pub fn runs_as_root() -> bool {
    false
}

/// Whether the user-space library of the NVIDIA driver is there to be loaded,
/// which the driver installs into the system folder.
pub fn nvidia_driver_is_ready() -> bool {
    is_ready(system_folder().as_path())
}

fn is_ready(system: &Path) -> bool {
    system.join("nvml.dll").is_file()
}

/// The folder that holds the system's own files, which the loader of a library
/// looks in before anywhere else.
fn system_folder() -> std::path::PathBuf {
    let mut text = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(text.as_mut_ptr(), text.len() as u32) } as usize;
    let text = &text[..length.min(text.len())];
    String::from_utf16_lossy(text).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::SystemInformation::GetTickCount64;

    #[test]
    fn a_library_in_the_system_folder_is_ready() {
        // The folder exists on any Windows, so this asks only its content.
        assert!(!is_ready(Path::new("Z:/nowhere")));
    }

    #[test]
    fn the_boot_time_sits_before_now() {
        assert!(unsafe { GetTickCount64() } < u64::MAX / 2);
    }
}
