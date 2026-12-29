//! Tests for `install.sh`.
#![cfg(target_os = "linux")]
//!
//! Uses temporary folders and `SYSLOUNGE_FROM`, never touching the real
//! home folder or the network.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn installer() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("install.sh")
}

fn current_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        other => panic!("unsupported test arch: {other}"),
    }
}

fn archive_name(version: &str) -> String {
    format!("syslounge-{version}-linux-{}.tar.gz", current_arch())
}

fn sha256_of(path: &Path) -> String {
    let output = Command::new("sha256sum").arg(path).output().unwrap();
    assert!(output.status.success());
    let line = String::from_utf8(output.stdout).unwrap();
    line.split_whitespace().next().unwrap().to_string()
}

/// Builds a valid release folder with a fake `syslounge` binary and `SHA256SUMS`.
fn make_release(version: &str) -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("stage");
    fs::create_dir_all(&staging).unwrap();
    let bin = staging.join("syslounge");
    fs::write(&bin, "#!/bin/sh\necho 'syslounge-test-ok'\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(staging.join("LICENSE"), "Apache-2.0\n").unwrap();
    fs::write(staging.join("NOTICE"), "Pherrite Labs\n").unwrap();
    fs::write(staging.join("README.md"), "# SysLounge\n").unwrap();

    let name = archive_name(version);
    let archive = dir.path().join(&name);
    let status = Command::new("tar")
        .args(["-czf"])
        .arg(&archive)
        .arg("-C")
        .arg(&staging)
        .args(["syslounge", "LICENSE", "NOTICE", "README.md"])
        .status()
        .unwrap();
    assert!(status.success());

    let sum = sha256_of(&archive);
    fs::write(dir.path().join("SHA256SUMS"), format!("{sum}  {name}\n")).unwrap();
    (dir, name)
}

fn run_installer(
    args: &[&str],
    home: &Path,
    from: &Path,
    path_env: &str,
    prefix: Option<&Path>,
) -> Output {
    let mut cmd = Command::new("sh");
    cmd.arg(installer())
        .args(args)
        .env("HOME", home)
        .env("SYSLOUNGE_FROM", from)
        .env("PATH", path_env);
    match prefix {
        Some(p) => {
            cmd.env("PREFIX", p);
        }
        None => {
            cmd.env_remove("PREFIX");
        }
    }
    cmd.output().unwrap()
}

fn text(output: &Output) -> (String, String) {
    (
        String::from_utf8(output.stdout.clone()).unwrap(),
        String::from_utf8(output.stderr.clone()).unwrap(),
    )
}

#[test]
fn installs_with_right_sum_and_uninstalls() {
    let home = tempfile::tempdir().unwrap();
    let (release, _) = make_release("v0.1.0");
    let bin_dir = home.path().join(".local/bin");
    let path_env = format!("{}:/usr/bin:/bin", bin_dir.display());

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        release.path(),
        &path_env,
        None,
    );
    let (out, err) = text(&output);
    assert!(output.status.success(), "stdout: {out}\nstderr: {err}");
    assert!(out.contains("syslounge"), "{out}");
    assert!(out.contains("--uninstall") || out.contains("rm "), "{out}");

    let installed = bin_dir.join("syslounge");
    assert!(installed.is_file());
    let ran = Command::new(&installed).output().unwrap();
    assert!(ran.status.success());
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap().trim(),
        "syslounge-test-ok"
    );

    // Uninstall removes it.
    let uninstall = run_installer(
        &["--uninstall"],
        home.path(),
        release.path(),
        &path_env,
        None,
    );
    let (out, err) = text(&uninstall);
    assert!(uninstall.status.success(), "stdout: {out}\nstderr: {err}");
    assert!(!installed.exists());
}

#[test]
fn refuses_wrong_checksum_before_unpacking() {
    let home = tempfile::tempdir().unwrap();
    let (release, name) = make_release("v0.1.0");
    fs::write(
        release.path().join("SHA256SUMS"),
        format!("0000000000000000000000000000000000000000000000000000000000000000  {name}\n"),
    )
    .unwrap();

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        release.path(),
        "/usr/bin:/bin",
        None,
    );
    assert!(!output.status.success());
    assert!(!home.path().join(".local/bin/syslounge").exists());
}

#[test]
fn refuses_cut_off_archive() {
    let home = tempfile::tempdir().unwrap();
    let (release, name) = make_release("v0.1.0");
    let archive = release.path().join(&name);
    let mut bytes = fs::read(&archive).unwrap();
    bytes.truncate(bytes.len() / 3);
    fs::write(&archive, &bytes).unwrap();
    // Even if SHA256SUMS matched the truncated file, unpacking must fail cleanly.
    let sum = sha256_of(&archive);
    fs::write(
        release.path().join("SHA256SUMS"),
        format!("{sum}  {name}\n"),
    )
    .unwrap();

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        release.path(),
        "/usr/bin:/bin",
        None,
    );
    assert!(!output.status.success());
    assert!(!home.path().join(".local/bin/syslounge").exists());
}

#[test]
fn warns_when_install_dir_is_not_in_path_without_editing_shell_files() {
    let home = tempfile::tempdir().unwrap();
    let (release, _) = make_release("v0.1.0");
    let profile = home.path().join(".profile");
    fs::write(&profile, "# untouched\n").unwrap();

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        release.path(),
        "/usr/bin:/bin",
        None,
    );
    let (out, err) = text(&output);
    assert!(output.status.success(), "stdout: {out}\nstderr: {err}");
    assert!(out.contains("PATH"), "{out}");
    assert!(out.contains("Start it now with: "), "{out}");
    assert!(out.contains("log out"), "{out}");
    assert_eq!(fs::read_to_string(&profile).unwrap(), "# untouched\n");
}

#[test]
fn refuses_archive_with_parent_traversal_entry() {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let name = archive_name("v0.1.0");
    let archive = dir.path().join(&name);

    // Build a valid gzipped tar containing `../escaped` using python3 (stdlib tarfile).
    let py = [
        "import io, sys, tarfile",
        "with tarfile.open(sys.argv[1], 'w:gz') as tf:",
        "    info = tarfile.TarInfo('../escaped')",
        "    data = b'bad'",
        "    info.size = len(data)",
        "    tf.addfile(info, io.BytesIO(data))",
        "    bin_info = tarfile.TarInfo('syslounge')",
        "    bin_data = b'#!/bin/sh\\necho hi\\n'",
        "    bin_info.size = len(bin_data)",
        "    bin_info.mode = 0o755",
        "    tf.addfile(bin_info, io.BytesIO(bin_data))",
    ]
    .join("\n");
    let status = Command::new("python3")
        .arg("-c")
        .arg(py)
        .arg(&archive)
        .status()
        .unwrap();
    assert!(status.success());

    let sum = sha256_of(&archive);
    fs::write(dir.path().join("SHA256SUMS"), format!("{sum}  {name}\n")).unwrap();

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        dir.path(),
        "/usr/bin:/bin",
        None,
    );
    assert!(!output.status.success());
    assert!(!home.path().join(".local/bin/syslounge").exists());
}

#[test]
fn refuses_unsupported_os_and_arch_in_one_sentence() {
    let home = tempfile::tempdir().unwrap();
    let (release, _) = make_release("v0.1.0");
    let fake_bin = tempfile::tempdir().unwrap();
    let fake_uname = fake_bin.path().join("uname");
    fs::write(&fake_uname, "#!/bin/sh\necho Darwin\n").unwrap();
    fs::set_permissions(&fake_uname, fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.path().display());

    let output = run_installer(
        &["--version", "v0.1.0"],
        home.path(),
        release.path(),
        &path_env,
        None,
    );
    let (_, err) = text(&output);
    assert!(!output.status.success());
    assert_eq!(err.lines().count(), 1, "{err}");
    assert!(err.contains("Linux"), "{err}");
}
