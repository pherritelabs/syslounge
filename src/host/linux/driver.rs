//! Whether the driver of a graphics card is ready to be asked.

use std::fs;
use std::path::Path;

use rustix::process::geteuid;

/// Whether this program runs as user 0, the administrator.
pub fn runs_as_root() -> bool {
    geteuid().is_root()
}

/// Whether the NVIDIA driver is loaded and has made its device files, and this
/// program does not run as user 0.
///
/// Without the files, the driver's library may start a helper program that loads
/// the driver and makes them. As user 0, it renews links and makes a folder in
/// `/dev`, which Linux refuses to others. Both would change this PC, so the
/// library must then be left alone.
pub fn nvidia_driver_is_ready() -> bool {
    is_ready(Path::new("/"), geteuid().as_raw())
}

fn is_ready(root: &Path, user: u32) -> bool {
    if user == 0 {
        return false;
    }
    let exists = |path| root.join(path).exists();
    exists("proc/driver/nvidia/version") && exists("dev/nvidiactl") && has_card(&root.join("dev"))
}

/// Whether there is a device file `nvidia<number>`.
fn has_card(dev: &Path) -> bool {
    let is_card = |name: &str| {
        let number = name.strip_prefix("nvidia").unwrap_or_default();
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    };
    let mut entries = fs::read_dir(dev).into_iter().flatten().flatten();
    entries.any(|entry| entry.file_name().to_str().is_some_and(is_card))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VERSION: &str = "proc/driver/nvidia/version";
    const CONTROL: &str = "dev/nvidiactl";

    /// Whether a made-up PC with only these files is ready.
    fn ready(files: &[&str]) -> bool {
        ready_for(1000, files)
    }

    fn ready_for(user: u32, files: &[&str]) -> bool {
        let root = tempfile::tempdir().unwrap();
        for file in files {
            let path = root.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        is_ready(root.path(), user)
    }

    #[test]
    fn a_loaded_driver_with_a_card_is_ready() {
        assert!(ready(&[VERSION, CONTROL, "dev/nvidia0"]));
        assert!(ready(&[VERSION, CONTROL, "dev/nvidia12", "dev/nvidia-uvm"]));
    }

    #[test]
    fn it_is_never_ready_for_the_administrator() {
        let files = [VERSION, CONTROL, "dev/nvidia0"];
        assert!(ready_for(1, &files));
        assert!(!ready_for(0, &files));
    }

    #[test]
    fn a_missing_file_means_not_ready() {
        assert!(!ready(&[]));
        assert!(!ready(&[CONTROL, "dev/nvidia0"]));
        assert!(!ready(&[VERSION, "dev/nvidia0"]));
        assert!(!ready(&[VERSION, CONTROL]));
    }

    #[test]
    fn other_device_files_are_no_card() {
        for other in [
            "nvidia",
            "nvidia-uvm",
            "nvidia-modeset",
            "nvidia0x",
            "xnvidia0",
        ] {
            assert!(
                !ready(&[VERSION, CONTROL, &format!("dev/{other}")]),
                "{other}"
            );
        }
        assert!(!ready(&[VERSION, CONTROL, "dev/nvidia-caps/nvidia-cap1"]));
    }
}
