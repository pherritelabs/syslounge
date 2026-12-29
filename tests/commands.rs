//! The three commands, as a user runs them.

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The program, with an empty home folder.
fn command(name: &str, home: &tempfile::TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_syslounge"));
    command
        .arg(name)
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("LOCALAPPDATA", home.path());
    command
}

fn text(output: &Output) -> (&str, &str) {
    let text = |bytes| std::str::from_utf8(bytes).unwrap();
    (text(&output.stdout), text(&output.stderr))
}

/// Waits for the program to end by itself.
fn wait(mut child: Child) -> Output {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            panic!("it did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn snapshot_prints_one_reading() {
    let home = tempfile::tempdir().unwrap();
    // Work of its own: a PC with nothing to do honestly shows a load of 0.
    let done = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&done);
    let work = std::thread::spawn(move || while !seen.load(Ordering::Relaxed) {});
    let output = command("snapshot", &home).output();
    done.store(true, Ordering::Relaxed);
    work.join().unwrap();
    let output = output.unwrap();
    let (out, err) = text(&output);
    assert!(output.status.success() && err.is_empty(), "{err}");
    assert!(out.starts_with(r#"{"version":1,"#));
    assert_eq!(out.lines().count(), 1);
    let reading: serde_json::Value = serde_json::from_str(out).unwrap();
    let threads = reading["threads"].as_array().unwrap();
    assert!(
        threads
            .iter()
            .any(|thread| thread["load"].as_f64() > Some(0.0))
    );
    assert!(reading["agents"].is_array());
    let sources = reading["sources"].as_array().unwrap();
    assert!(sources.len() >= 7);
}

#[test]
fn watch_prints_a_line_a_second_until_nobody_reads() {
    let home = tempfile::tempdir().unwrap();
    let mut child = command("watch", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut times = Vec::new();
    for _ in 0..4 {
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        assert!(line.starts_with(r#"{"version":1,"#) && line.ends_with("}\n"));
        times.push(Instant::now());
    }
    let passed = (times[3] - times[0]).as_secs_f64();
    assert!((2.5..3.5).contains(&passed), "{passed}");
    drop(out);
    let mut err = child.stderr.take().unwrap();
    assert!(wait(child).status.success());
    let mut said = String::new();
    err.read_to_string(&mut said).unwrap();
    assert_eq!(said, "");
}

#[test]
fn doctor_names_every_source() {
    let home = tempfile::tempdir().unwrap();
    for has_home in [true, false] {
        let mut command = command("doctor", &home);
        if !has_home {
            command
                .env_remove("HOME")
                .env_remove("USERPROFILE")
                .env_remove("LOCALAPPDATA");
        }
        let output = command.output().unwrap();
        let (out, err) = text(&output);
        assert!(output.status.success() && err.is_empty(), "{err}");
        for line in [
            "Programs: found.",
            "Processor and memory: found.",
            "Connections: found.",
            "Graphics cards: ",
            "Drives: ",
            "Processor temperature: ",
            "Claude Code: missing.",
        ] {
            assert_eq!(out.matches(line).count(), 1, "{line}\n{out}");
        }
        assert_eq!(out.lines().count(), 7);
        assert!(!out.contains(home.path().to_str().unwrap()));
    }
}
