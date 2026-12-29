//! Checks that nothing private gets into what the program prints.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

mod common;

/// Stands for everything private. The logs in the fixtures hold it wherever a
/// real one holds text of the user.
const MARKER: &str = "MARKER-7f3a";

/// The session of a program that runs meanwhile. It has no log.
const RUNNING: &str = "0a1b2c3d-0000-4000-8000-000000000031";

/// The program, in a home folder and with a variable that hold the marker.
fn program(name: &str, home: &Path) -> Command {
    let mut command = common::command(env!("CARGO_BIN_EXE_syslounge"));
    command.arg(name).env("HOME", home).env("TOKEN", MARKER);
    command
}

/// The name of the programs that belong to no session.
const ALONE: &str = "alone";

/// Starts `alone` twice, each time with the marker in place of an ID. Whatever
/// is no ID must not be taken for one. Their parent ends at once, so there is
/// no program above them whose name would be shown instead of theirs. Then this
/// goes on as a program of a session.
const PROGRAMS: &str = r#"
    exec 3<&0
    for id in CLAUDE_CODE_SESSION_ID CODEX_THREAD_ID; do
        (env -u CLAUDE_CODE_SESSION_ID "$id=$1" "$ALONE" -c 'echo ready; read _' "$1" <&3 &)
    done
    read _"#;

/// Three programs with the marker in all that can be seen of them but their
/// names: variables, command line, path and folder. They end with their
/// input, and so with this test.
struct Programs(Child);

impl Programs {
    fn start(home: &Path) -> Self {
        for name in ["sh", ALONE] {
            symlink("/bin/sh", home.join(name)).unwrap();
        }
        let child = common::command(home.join("sh"))
            .args(["-c", PROGRAMS, MARKER, MARKER])
            .current_dir(home)
            .env("API_KEY", MARKER)
            .env(MARKER, MARKER)
            .env("ALONE", home.join(ALONE))
            .env("CLAUDE_CODE_SESSION_ID", RUNNING)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        let mut programs = Self(child.unwrap());
        let out = BufReader::new(programs.0.stdout.take().unwrap());
        let ready = out.lines().take(2).map(Result::unwrap);
        assert_eq!(ready.collect::<Vec<_>>(), ["ready", "ready"]);
        programs
    }
}

impl Drop for Programs {
    fn drop(&mut self) {
        // This closes their input first.
        let _ = self.0.wait();
    }
}

/// Copies the logs to `to`, as if written in the last minutes: a log that is
/// silent for longer is not shown.
fn copy_logs(from: &Path, to: &Path, minute: &str) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_logs(&entry.path(), &target, minute);
        } else {
            let log = fs::read_to_string(entry.path()).unwrap();
            fs::write(target, log.replace("2026-12-25T11:00", minute)).unwrap();
        }
    }
}

/// The minute before this one, as the logs write it.
fn last_minute() -> String {
    let mut date = Command::new("date");
    let output = date.args(["-u", "-d", "1 minute ago", "+%Y-%m-%dT%H:%M"]);
    let minute = String::from_utf8(output.output().unwrap().stdout).unwrap();
    assert_eq!(minute.trim().len(), "2026-12-25T11:00".len());
    minute.trim().to_string()
}

/// `command` is what printed the text. The text itself is not repeated,
/// because it holds IDs of real sessions.
fn assert_private(command: &str, text: &[u8]) {
    let text = String::from_utf8_lossy(text).to_lowercase();
    let is_private = !text.contains(&MARKER.to_lowercase());
    assert!(is_private, "the output of {command} holds the marker");
}

/// Runs a command that ends by itself.
fn run(name: &str, home: &Path) -> String {
    let Output { stdout, stderr, .. } = program(name, home).output().unwrap();
    assert_private(name, &stdout);
    assert_private(name, &stderr);
    String::from_utf8(stdout).unwrap()
}

/// The first readings of `watch`.
fn watch(home: &Path) -> Vec<String> {
    let mut child = program("watch", home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let out = BufReader::new(child.stdout.take().unwrap());
    let lines: Vec<String> = out.lines().take(3).map(Result::unwrap).collect();
    // It ends once nobody reads its output any more.
    let mut errors = Vec::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut errors)
        .unwrap();
    child.wait().unwrap();
    assert_private("watch", lines.concat().as_bytes());
    assert_private("watch", &errors);
    lines
}

/// Whether everything with the marker in it was read. If not, its absence
/// means nothing.
fn assert_read(reading: &str) {
    let reading: serde_json::Value = serde_json::from_str(reading).unwrap();
    let rows = |name: &str| reading[name].as_array().unwrap().clone();
    let running = format!("claude:{RUNNING}");
    let owners: Vec<_> = rows("usage")
        .iter()
        .map(|row| row["owner"].clone())
        .collect();
    assert!(owners.iter().any(|owner| owner["session"] == running));
    assert!(
        owners.iter().any(|owner| owner["program"] == ALONE),
        "`{ALONE}` is not shown. This test needs a system where programs whose \
         parent ended go to PID 1 or to the user's systemd."
    );
    let sessions = rows("sessions");
    assert_eq!(sessions.len(), 5);
    assert!(sessions.iter().any(|session| session["project"] == "robot"));
    let helpers = sessions.iter().map(|s| s["helpers"].as_array().unwrap());
    assert_eq!(helpers.map(Vec::len).sum::<usize>(), 3);
}

#[test]
fn nothing_private_leaves() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join(MARKER);
    let logs = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/projects");
    copy_logs(&logs, &home.join(".claude/projects"), &last_minute());
    // Put MARKER as a file name inside places whose existence is checked.
    for place in [".grok/sessions", ".gemini/antigravity"] {
        let dir = home.join(place);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MARKER), MARKER).unwrap();
    }
    let _programs = Programs::start(&home);

    assert_read(&run("snapshot", &home));
    let readings = watch(&home);
    assert_eq!(readings.len(), 3);
    readings.iter().for_each(|reading| assert_read(reading));
    let doctor = run("doctor", &home);
    assert!(doctor.contains("2 Claude logs have a format"), "{doctor}");
}
