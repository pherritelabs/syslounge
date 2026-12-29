//! Manages a systemd user unit for starting SysLounge at login.
//!
//! Writes or removes `$XDG_CONFIG_HOME/systemd/user/syslounge.service`
//! (falling back to `$HOME/.config`). Never runs `systemctl` itself, and
//! never modifies a unit file that does not carry its first-line mark.

#[cfg(target_os = "linux")]
use std::env;
#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::io::ErrorKind;
use std::io::Write;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

/// First line of every unit file written by SysLounge.
#[cfg(target_os = "linux")]
const MARK: &str = "# Managed by syslounge";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    On,
    Off,
    Status,
}

#[cfg(target_os = "linux")]
enum UnitState {
    Absent,
    Managed,
    Foreign,
}

pub fn run(action: Action, out: &mut impl Write) -> Result<(), String> {
    // Windows has no systemd. A version that puts a link into the start-up
    // folder can follow.
    #[cfg(target_os = "windows")]
    {
        let _ = writeln!(out, "There is no autostart on Windows yet.");
        let _ = out.flush();
        let _ = action;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let path = unit_path()?;
        match action {
            Action::On => enable(&path, out),
            Action::Off => disable(&path, out),
            Action::Status => status(&path, out),
        }
    }
}

#[cfg(target_os = "linux")]
fn enable(path: &Path, out: &mut impl Write) -> Result<(), String> {
    if matches!(inspect(path)?, UnitState::Foreign) {
        return Err(format!(
            "Refusing to overwrite {}: it was not written by syslounge.",
            path.display()
        ));
    }
    let exe = env::current_exe()
        .map_err(|_| "Could not determine the path of this program.".to_string())?;
    let unit = render_unit(&exe)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|_| format!("Could not create {}.", parent.display()))?;
    }
    fs::write(path, unit).map_err(|_| format!("Could not write {}.", path.display()))?;
    let _ = writeln!(out, "Wrote {}.", path.display());
    let _ = writeln!(out, "Run these two commands to start it at login:");
    let _ = writeln!(out, "  systemctl --user daemon-reload");
    let _ = writeln!(out, "  systemctl --user enable --now syslounge.service");
    let _ = out.flush();
    Ok(())
}

#[cfg(target_os = "linux")]
fn disable(path: &Path, out: &mut impl Write) -> Result<(), String> {
    match inspect(path)? {
        UnitState::Absent => {
            let _ = writeln!(out, "Autostart is already off.");
            let _ = out.flush();
            Ok(())
        }
        UnitState::Foreign => Err(format!(
            "Refusing to remove {}: it was not written by syslounge.",
            path.display()
        )),
        UnitState::Managed => {
            fs::remove_file(path).map_err(|_| format!("Could not remove {}.", path.display()))?;
            // `systemctl enable` made this link, and `disable` needs the file.
            let link = path.with_file_name("default.target.wants/syslounge.service");
            if fs::symlink_metadata(&link).is_ok_and(|link| link.file_type().is_symlink()) {
                let _ = fs::remove_file(&link);
            }
            let _ = writeln!(out, "Removed {}.", path.display());
            let _ = writeln!(out, "Run these two commands to stop it:");
            let _ = writeln!(out, "  systemctl --user stop syslounge.service");
            let _ = writeln!(out, "  systemctl --user daemon-reload");
            let _ = out.flush();
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
fn status(path: &Path, out: &mut impl Write) -> Result<(), String> {
    match inspect(path)? {
        UnitState::Absent => {
            let _ = writeln!(out, "Autostart is off.");
        }
        UnitState::Managed => {
            let _ = writeln!(out, "Autostart unit is installed at {}.", path.display());
            let _ = writeln!(
                out,
                "Check if it is running with: systemctl --user status syslounge.service"
            );
        }
        UnitState::Foreign => {
            let _ = writeln!(
                out,
                "A unit exists at {}, but it was not written by syslounge.",
                path.display()
            );
        }
    }
    let _ = out.flush();
    Ok(())
}

#[cfg(target_os = "linux")]
fn unit_path() -> Result<PathBuf, String> {
    let config_dir = match env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => match env::var_os("HOME") {
            Some(home) if !home.is_empty() => PathBuf::from(home).join(".config"),
            _ => return Err("Neither XDG_CONFIG_HOME nor HOME is set.".to_string()),
        },
    };
    Ok(config_dir
        .join("systemd")
        .join("user")
        .join("syslounge.service"))
}

#[cfg(target_os = "linux")]
fn inspect(path: &Path) -> Result<UnitState, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(UnitState::Absent),
        Err(_) => return Err(format!("Could not inspect {}.", path.display())),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(UnitState::Foreign);
    }
    let content =
        fs::read_to_string(path).map_err(|_| format!("Could not read {}.", path.display()))?;
    if content.lines().next() == Some(MARK) {
        Ok(UnitState::Managed)
    } else {
        Ok(UnitState::Foreign)
    }
}

/// The unit's text.
///
/// It has only protections that need no namespace. For a user's own service,
/// `ProtectHome`, `ProtectSystem`, `PrivateTmp` and their like put the program in
/// a user namespace of its own. Linux then refuses it the environment of all
/// other programs, and without an error no load is matched to a session.
#[cfg(target_os = "linux")]
fn render_unit(exe: &Path) -> Result<String, String> {
    let exe_str = exe
        .to_str()
        .ok_or_else(|| "The path of this program is not valid UTF-8.".to_string())?;
    let quoted = quote_systemd_arg(exe_str);
    Ok(format!(
        "{MARK}\n\
         [Unit]\n\
         Description=SysLounge\n\
         After=default.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={quoted} serve --no-open\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         NoNewPrivileges=yes\n\
         RestrictSUIDSGID=yes\n\
         RestrictNamespaces=yes\n\
         LockPersonality=yes\n\
         RestrictRealtime=yes\n\
         RestrictAddressFamilies=AF_INET AF_NETLINK AF_UNIX\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    ))
}

/// Quotes an argument for a systemd `ExecStart=` line.
#[cfg(target_os = "linux")]
fn quote_systemd_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        match ch {
            '\\' | '"' => out.extend(['\\', ch]),
            // These would stand for something else.
            '%' | '$' => out.extend([ch, ch]),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
// The tests of the unit file are of systemd, which only Linux has.
#[cfg(target_os = "linux")]
mod tests {
    use super::*;

    #[test]
    fn quotes_spaces_and_special_characters_for_systemd() {
        assert_eq!(
            quote_systemd_arg("/usr/local/bin/syslounge"),
            "\"/usr/local/bin/syslounge\""
        );
        assert_eq!(
            quote_systemd_arg("/tmp/my \"bin\"/syslounge"),
            "\"/tmp/my \\\"bin\\\"/syslounge\""
        );
        assert_eq!(quote_systemd_arg("/50%/$x"), "\"/50%%/$$x\"");
    }

    #[test]
    fn rendered_unit_has_mark_and_safe_hardening() {
        let unit = render_unit(Path::new("/home/user/.local/bin/syslounge")).unwrap();
        assert_eq!(unit.lines().next(), Some(MARK));
        assert!(unit.contains("ExecStart=\"/home/user/.local/bin/syslounge\" serve --no-open"));
        assert!(unit.contains("NoNewPrivileges=yes"));
        // `tests/autostart.rs` says which protections may never be there.
    }

    #[cfg(unix)]
    #[test]
    fn symlink_unit_is_treated_as_foreign() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.service");
        fs::write(&target, format!("{MARK}\n")).unwrap();
        let link = dir.path().join("syslounge.service");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(matches!(inspect(&link).unwrap(), UnitState::Foreign));
    }
}
