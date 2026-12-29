//! Tests for `syslounge autostart on|off|status`.
#![cfg(target_os = "linux")]
//!
//! Uses temporary folders for `XDG_CONFIG_HOME` and `HOME`, and places a trap
//! `systemctl` in `PATH` to prove `systemctl` is never executed.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::command;

fn autostart_cmd(args: &[&str], home: &Path, xdg: Option<&Path>, bin_dir: &Path) -> Command {
    let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
    cmd.arg("autostart").args(args);
    cmd.env("HOME", home);
    match xdg {
        Some(dir) => {
            cmd.env("XDG_CONFIG_HOME", dir);
        }
        None => {
            cmd.env_remove("XDG_CONFIG_HOME");
        }
    }
    cmd.env("PATH", bin_dir);
    cmd
}

/// Puts a fake `systemctl` in a temp folder that records any call to `marker`.
fn trap_systemctl() -> (tempfile::TempDir, PathBuf) {
    let bin = tempfile::tempdir().unwrap();
    let marker = bin.path().join("systemctl-was-called");
    let script = bin.path().join("systemctl");
    fs::write(
        &script,
        format!("#!/bin/sh\necho \"$@\" >> '{}'\nexit 0\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    (bin, marker)
}

fn text(output: &Output) -> (String, String) {
    (
        String::from_utf8(output.stdout.clone()).unwrap(),
        String::from_utf8(output.stderr.clone()).unwrap(),
    )
}

#[test]
fn on_writes_hardened_unit_prints_commands_and_never_runs_systemctl() {
    let home = tempfile::tempdir().unwrap();
    let xdg = tempfile::tempdir().unwrap();
    let (bin, marker) = trap_systemctl();

    let output = autostart_cmd(&["on"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    let (out, err) = text(&output);
    assert!(output.status.success(), "stderr: {err}");
    assert!(!marker.exists(), "systemctl must never be run");

    let unit_path = xdg.path().join("systemd/user/syslounge.service");
    let unit = fs::read_to_string(&unit_path).unwrap();
    assert_eq!(
        unit.lines().next(),
        Some("# Managed by syslounge"),
        "{unit}"
    );
    assert!(unit.contains("serve --no-open"), "{unit}");
    // Each of these would put it in a user namespace, where it cannot match any
    // load to a session. Tried on a real PC: 0 rows of sessions instead of 19.
    for line in unit.lines() {
        let needs_namespace = ["Protect", "Private", "ReadOnly", "Inaccessible", "Bind"];
        let found = needs_namespace.iter().find(|name| line.starts_with(**name));
        assert_eq!(found, None, "{line}");
    }
    assert!(unit.contains("NoNewPrivileges=yes"), "{unit}");
    assert!(!unit.contains("PrivatePID"), "{unit}");
    assert!(!unit.contains("ProtectProc=invisible"), "{unit}");

    // Prints the two systemctl --user commands.
    let cmds: Vec<&str> = out
        .lines()
        .filter(|line| line.trim().starts_with("systemctl --user "))
        .collect();
    assert_eq!(cmds.len(), 2, "{out}");
    assert!(cmds[0].contains("daemon-reload"), "{out}");
    assert!(cmds[1].contains("enable --now syslounge.service"), "{out}");
}

#[test]
fn off_leaves_no_dead_link_behind() {
    let home = tempfile::tempdir().unwrap();
    let (bin, _) = trap_systemctl();
    let run = |action: &str| {
        let output = autostart_cmd(&[action], home.path(), None, bin.path()).output();
        assert!(output.unwrap().status.success());
    };
    run("on");
    // As `systemctl --user enable` does it.
    let units = home.path().join(".config/systemd/user");
    let wants = units.join("default.target.wants");
    fs::create_dir(&wants).unwrap();
    let link = wants.join("syslounge.service");
    std::os::unix::fs::symlink(units.join("syslounge.service"), &link).unwrap();
    run("off");
    assert!(fs::symlink_metadata(&link).is_err());
}

#[test]
fn falls_back_to_home_config_when_xdg_is_unset() {
    let home = tempfile::tempdir().unwrap();
    let (bin, marker) = trap_systemctl();

    let output = autostart_cmd(&["on"], home.path(), None, bin.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(!marker.exists());

    let unit_path = home.path().join(".config/systemd/user/syslounge.service");
    assert!(unit_path.is_file());
}

#[test]
fn never_overwrites_or_removes_a_foreign_unit() {
    let home = tempfile::tempdir().unwrap();
    let xdg = tempfile::tempdir().unwrap();
    let (bin, marker) = trap_systemctl();

    let unit_path = xdg.path().join("systemd/user/syslounge.service");
    fs::create_dir_all(unit_path.parent().unwrap()).unwrap();
    let original = "[Unit]\nDescription=Mine\n";
    fs::write(&unit_path, original).unwrap();

    // `on` refuses to overwrite.
    let on = autostart_cmd(&["on"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(!on.status.success());
    assert_eq!(fs::read_to_string(&unit_path).unwrap(), original);

    // `off` refuses to remove.
    let off = autostart_cmd(&["off"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(!off.status.success());
    assert_eq!(fs::read_to_string(&unit_path).unwrap(), original);

    // `status` reports that it was not written by syslounge.
    let status = autostart_cmd(&["status"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(status.status.success());
    let (out, _) = text(&status);
    assert!(out.contains("not written by syslounge"), "{out}");
    assert!(!marker.exists());
}

#[test]
fn status_and_off_lifecycle() {
    let home = tempfile::tempdir().unwrap();
    let xdg = tempfile::tempdir().unwrap();
    let (bin, marker) = trap_systemctl();

    // Initially off.
    let status = autostart_cmd(&["status"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(status.status.success());
    let (out, _) = text(&status);
    assert!(out.to_lowercase().contains("off"), "{out}");

    // Turn on, then check status.
    let on = autostart_cmd(&["on"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(on.status.success());

    // Calling `on` again overwrites its own managed unit cleanly.
    let on_again = autostart_cmd(&["on"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(on_again.status.success());

    let status = autostart_cmd(&["status"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(status.status.success());
    let (out, _) = text(&status);
    assert!(out.contains("syslounge.service"), "{out}");

    // Turn off: removes the unit and prints two systemctl --user commands.
    let off = autostart_cmd(&["off"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    let (out, err) = text(&off);
    assert!(off.status.success(), "{err}");
    let unit_path = xdg.path().join("systemd/user/syslounge.service");
    assert!(!unit_path.exists());
    let cmds: Vec<&str> = out
        .lines()
        .filter(|line| line.trim().starts_with("systemctl --user "))
        .collect();
    assert_eq!(cmds.len(), 2, "{out}");
    assert!(cmds[0].contains("stop syslounge.service"), "{out}");
    assert!(cmds[1].contains("daemon-reload"), "{out}");

    // Calling `off` when already off succeeds cleanly.
    let off_again = autostart_cmd(&["off"], home.path(), Some(xdg.path()), bin.path())
        .output()
        .unwrap();
    assert!(off_again.status.success());
    assert!(!marker.exists());
}
