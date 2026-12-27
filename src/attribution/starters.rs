//! Programs that only start other programs.
//!
//! When a program belongs to no session, SysLounge shows it under the
//! topmost program above it that is not in this list. The names are exact
//! kernel process names (`comm`), which Linux cuts to 15 bytes.

/// Sorted table of mere starters, in ASCII byte order for binary search.
///
/// Groups included:
/// - Login programs: `agetty`, `doas`, `gdm`, `gdm-session-wor` (`gdm-session-worker`),
///   `gdm-wayland-ses` (`gdm-wayland-session`), `gdm-x-session`, `gdm3`, `greetd`,
///   `lightdm`, `login`, `ly`, `pkexec`, `runuser`, `sddm`, `sddm-helper`, `sshd`,
///   `sshd-session`, `su`, `sudo`.
/// - Session starters: `Hyprland`, `cinnamon-launch` (`cinnamon-launcher`),
///   `cinnamon-sessio` (`cinnamon-session`), `cosmic-session`, `gnome-session`,
///   `gnome-session-b` (`gnome-session-binary`), `i3`, `lxqt-session`, `mate-session`,
///   `plasma_session`, `start-hyprland`, `startlxqt`, `startplasma-way`
///   (`startplasma-wayland`), `startplasma-x11`, `startx`, `startxfce4`, `sway`,
///   `xfce4-session`, `xinit`.
/// - Desktop shells and compositors that launch apps as children: `awesome`, `bspwm`,
///   `cinnamon`, `cosmic-comp`, `cosmic-launcher`, `cosmic-panel`, `dwm`,
///   `gnome-shell`, `kded5`, `kded6`, `ksmserver`, `kwin_wayland`, `kwin_x11`,
///   `labwc`, `lxqt-panel`, `mate-panel`, `niri`, `openbox`, `plasmashell`, `river`,
///   `wayfire`, `xfce4-panel`, `xfdesktop`.
/// - Terminals: `alacritty`, `blackbox`, `contour`, `cosmic-term`, `foot`, `ghostty`,
///   `gnome-terminal-` (`gnome-terminal-server`), `guake`, `kgx`, `kitty`, `konsole`,
///   `lxterminal`, `mate-terminal`, `ptyxis`, `qterminal`, `rio`, `rxvt`, `sakura`,
///   `st`, `terminator`, `terminology`, `tilix`, `urxvt`, `warp-terminal`,
///   `wezterm-gui`, `xfce4-terminal`, `xterm`, `yakuake`, `zutty`.
/// - Shells: `ash`, `bash`, `csh`, `dash`, `elvish`, `fish`, `ion`, `ksh`, `mksh`,
///   `nu`, `oil`, `osh`, `pwsh`, `sh`, `tcsh`, `xonsh`, `zsh`.
/// - Multiplexers: `dtach`, `screen`, `tmux`, `tmux: server`, `zellij`.
/// - Wrappers: `bwrap`, `chrt`, `containerd-shim` (also `containerd-shim-runc-v2`),
///   `dbus-launch`, `dbus-run-sessio` (`dbus-run-session`), `env`, `flatpak`,
///   `flatpak-session` (`flatpak-session-helper`), `flatpak-spawn`, `ionice`, `nice`,
///   `nohup`, `setsid`, `snap-confine`, `snap-exec`, `stdbuf`, `taskset`, `timeout`,
///   `unshare`, `xdg-dbus-proxy`, `xdg-open`.
pub(super) const STARTERS: &[&str] = &[
    "Hyprland",
    "agetty",
    "alacritty",
    "ash",
    "awesome",
    "bash",
    "blackbox",
    "bspwm",
    "bwrap",
    "chrt",
    "cinnamon",
    "cinnamon-launch",
    "cinnamon-sessio",
    "containerd-shim",
    "contour",
    "cosmic-comp",
    "cosmic-launcher",
    "cosmic-panel",
    "cosmic-session",
    "cosmic-term",
    "csh",
    "dash",
    "dbus-launch",
    "dbus-run-sessio",
    "doas",
    "dtach",
    "dwm",
    "elvish",
    "env",
    "fish",
    "flatpak",
    "flatpak-session",
    "flatpak-spawn",
    "foot",
    "gdm",
    "gdm-session-wor",
    "gdm-wayland-ses",
    "gdm-x-session",
    "gdm3",
    "ghostty",
    "gnome-session",
    "gnome-session-b",
    "gnome-shell",
    "gnome-terminal-",
    "greetd",
    "guake",
    "i3",
    "ion",
    "ionice",
    "kded5",
    "kded6",
    "kgx",
    "kitty",
    "konsole",
    "ksh",
    "ksmserver",
    "kwin_wayland",
    "kwin_x11",
    "labwc",
    "lightdm",
    "login",
    "lxqt-panel",
    "lxqt-session",
    "lxterminal",
    "ly",
    "mate-panel",
    "mate-session",
    "mate-terminal",
    "mksh",
    "nice",
    "niri",
    "nohup",
    "nu",
    "oil",
    "openbox",
    "osh",
    "pkexec",
    "plasma_session",
    "plasmashell",
    "ptyxis",
    "pwsh",
    "qterminal",
    "rio",
    "river",
    "runuser",
    "rxvt",
    "sakura",
    "screen",
    "sddm",
    "sddm-helper",
    "setsid",
    "sh",
    "snap-confine",
    "snap-exec",
    "sshd",
    "sshd-session",
    "st",
    "start-hyprland",
    "startlxqt",
    "startplasma-way",
    "startplasma-x11",
    "startx",
    "startxfce4",
    "stdbuf",
    "su",
    "sudo",
    "sway",
    "taskset",
    "tcsh",
    "terminator",
    "terminology",
    "tilix",
    "timeout",
    "tmux",
    "tmux: server",
    "unshare",
    "urxvt",
    "warp-terminal",
    "wayfire",
    "wezterm-gui",
    "xdg-dbus-proxy",
    "xdg-open",
    "xfce4-panel",
    "xfce4-session",
    "xfce4-terminal",
    "xfdesktop",
    "xinit",
    "xonsh",
    "xterm",
    "yakuake",
    "zellij",
    "zsh",
    "zutty",
];

/// Whether a program only starts others, and should be skipped when naming
/// its children.
pub(super) fn is_starter(name: &str) -> bool {
    STARTERS.binary_search(&name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_unique_and_within_kernel_limit() {
        assert!(!STARTERS.is_empty());
        for name in STARTERS {
            assert!(!name.is_empty(), "empty starter name");
            assert!(
                name.len() <= 15,
                "starter `{name}` exceeds Linux's 15-byte comm limit ({})",
                name.len()
            );
        }
        for pair in STARTERS.windows(2) {
            assert!(
                pair[0] < pair[1],
                "STARTERS is not strictly sorted: `{}` >= `{}`",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn lookup_matches_known_starters_and_rejects_apps() {
        for starter in [
            "greetd",
            "lightdm",
            "cosmic-session",
            "cosmic-comp",
            "cosmic-term",
            "bash",
            "tmux: server",
            "dbus-run-sessio",
            "containerd-shim",
        ] {
            assert!(is_starter(starter), "expected `{starter}` to be a starter");
        }
        for app in [
            "firefox-bin",
            "claude-desktop",
            "cosmic-files",
            "npm",
            "cargo",
            "postgres",
            "claude",
        ] {
            assert!(!is_starter(app), "expected `{app}` not to be a starter");
        }
    }
}
