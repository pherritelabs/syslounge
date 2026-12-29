//! Compares the processor time credited to sessions with what Linux counted.
#![cfg(target_os = "linux")]
//!
//! Each test runs made-up sessions as its own children, and takes a reading a
//! second meanwhile. The truth is the kernel's total for children that ended.
//! This program adopts what outlives its parent, so that total has everything.
//!
//! A session's agent stays until the last reading, as real ones do. What an
//! ended program used after the last reading that saw it is credited to
//! whoever waited for it. For a child of this program that is this program,
//! whose own row is not compared.

use std::io::{BufRead, BufReader};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::process::{
    Pid, Signal, WaitOptions, getpid, kill_process_group, set_child_subreaper, waitpgid,
};
use syslounge::collector::{Collector, Config};
use syslounge::model::{AgentKind, Owner, SessionKey, Snapshot};

mod common;

/// Made-up sessions.
const ONE: &str = "0a1b2c3d-0000-4000-8000-000000000021";
const TWO: &str = "0a1b2c3d-0000-4000-8000-000000000022";
const IDLE: &str = "0a1b2c3d-0000-4000-8000-000000000023";

/// How far the credited time may be off.
const TOLERANCE: f64 = 0.05;
/// The most that a session which does nothing may be shown with, in threads.
const NOTHING: f64 = 0.02;

/// An agent: it runs a command that carries the session's ID, and stays until
/// its input ends. Descriptor 3 is that input, for programs that stay as well.
const AGENT: &str = r#"exec 3<&0; CLAUDE_CODE_SESSION_ID="$1" sh -c "$2"; read _ <&3"#;

/// Three busy loops for 8 seconds.
const LOOPS: &str = "for i in 1 2 3; do \
    timeout --foreground 8 sh -c 'while :; do :; done' & done; wait";

/// A thousand commands, one after the other, of a few milliseconds each.
const SWARM: &str = "n=0; while [ $n -lt 1000 ]; do \
    sh -c 'i=0; while [ $i -lt 5000 ]; do i=$((i+1)); done'; n=$((n+1)); done";

/// Starts a command in a sandbox, as agents do. Its first program there adopts
/// what loses its parent.
const SANDBOX: &str = "bwrap --unshare-pid --dev-bind / / --proc /proc";

/// Three busy loops below a shell. After 8 seconds, the shell kills itself and
/// the loops all at once. The sandbox stays for two more readings. `timeout`
/// would not do: the one in Ubuntu 26.04 leaves the loops running.
const KILLED: &str = "setsid sh -c \
    'for i in 1 2 3; do sh -c \"while :; do :; done\" & done; sleep 8; kill -KILL 0'; \
    sleep 2.5";

/// The kernel's total is one for the whole test program.
static TURN: Mutex<()> = Mutex::new(());

/// A running agent with everything below it.
struct Session {
    agent: Child,
    group: Pid,
    /// Ends when the work does.
    work: JoinHandle<()>,
}

impl Session {
    /// `work` is a shell script that prints a line at its end.
    fn start(programs: &Path, id: &str, work: &str) -> Self {
        let mut agent = common::command(programs.join("claude"))
            .args(["-c", AGENT, "claude", id, work])
            .env("CODEX", programs.join("codex"))
            .env("PROGRAMS", programs)
            .env("LOOPS", LOOPS)
            .env("KILLED", KILLED)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(agent.stdout.take().unwrap());
        let work = thread::spawn(move || {
            out.read_line(&mut String::new()).unwrap();
        });
        Self {
            group: Pid::from_child(&agent),
            agent,
            work,
        }
    }

    /// Ends the agent and waits for all of the session's programs. Returns the
    /// seconds of processor time that Linux counted for them.
    fn end(mut self) -> f64 {
        let before = common::counted("self").children;
        drop(self.agent.stdin.take());
        let began = Instant::now();
        while let Ok(ended) = waitpgid(self.group, WaitOptions::NOHANG) {
            if ended.is_none() {
                assert!(began.elapsed() < Duration::from_secs(20), "it does not end");
                thread::sleep(Duration::from_millis(10));
            }
        }
        common::counted("self").children - before
    }

    fn reap(&self) {
        while waitpgid(self.group, WaitOptions::empty()).is_ok() {}
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Nothing is left to end, unless the test failed.
        if kill_process_group(self.group, Signal::KILL).is_ok() {
            self.reap();
        }
    }
}

/// What the collector showed while some sessions ran, and what Linux counted.
struct Run {
    /// With the moment each one began.
    readings: Vec<(Instant, Snapshot)>,
    /// Seconds of processor time by session, in the order they were given.
    counted: Vec<f64>,
}

impl Run {
    /// Runs these sessions, given as ID and work, and an idle one beside them.
    fn new(sessions: &[(&str, &str)]) -> Self {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        set_child_subreaper(Some(getpid())).unwrap();
        let folder = tempfile::tempdir().unwrap();
        // The kernel names a program after the link it was started by.
        for agent in ["claude", "codex", "opencode", "hermes"] {
            symlink("/bin/sh", folder.path().join(agent)).unwrap();
        }
        let mut collector = Collector::new(Config {
            claude_projects: folder.path().to_path_buf(),
            ..Config::nothing()
        });

        let mut read = || (Instant::now(), collector.sample());
        let mut readings = vec![read()];
        let start = |&(id, work): &(&str, &str)| Session::start(folder.path(), id, work);
        let running: Vec<Session> = sessions.iter().map(start).collect();
        let idle = start(&(IDLE, "echo done; read _ <&3"));
        let began = Instant::now();
        // Time can show up a reading late, so two follow the end of the work.
        let mut left = 2;
        while left > 0 {
            assert!(began.elapsed() < Duration::from_secs(120), "it hangs");
            thread::sleep(Duration::from_secs(1));
            if running.iter().all(|session| session.work.is_finished()) {
                left -= 1;
            }
            readings.push(read());
        }
        let counted = running.into_iter().map(Session::end).collect();
        idle.end();
        Self { readings, counted }
    }

    /// Checks the time credited to one session against the time counted for it,
    /// and that the idle session has none.
    fn check(&self, session: &SessionKey, counted: f64) {
        assert!(counted > 1.0, "there was no work: {counted} s");
        let credited = self.credited(session);
        let share = credited / counted;
        println!("{credited:.2} s of {counted:.2} s credited: {share:.4}");
        assert!((share - 1.0).abs() <= TOLERANCE, "{share}");
        self.check_racks(session, credited);
        self.check_idle(&claude(IDLE));
    }

    fn check_idle(&self, session: &SessionKey) {
        let rows = self.readings.iter().flat_map(|(_, reading)| &reading.usage);
        let is_shown = rows.filter(|usage| usage.owner == owner(session)).count() > 0;
        assert!(is_shown, "the idle session is not shown");
        let seconds: f64 = self.intervals().map(|(seconds, _)| seconds).sum();
        let threads = self.credited(session) / seconds;
        assert!(threads < NOTHING, "{threads} threads for doing nothing");
    }

    /// The parts of a session on the processor threads add up to its figure,
    /// and no thread shows more than it can do.
    fn check_racks(&self, session: &SessionKey, credited: f64) {
        let mut placed = 0.0;
        for (seconds, reading) in self.intervals() {
            for thread in &reading.threads {
                let sum: f32 = thread.by.iter().map(|(_, part)| part).sum();
                assert!(thread.load <= 1.0 && sum <= thread.load + 0.001);
                let parts = thread.by.iter().filter(|(by, _)| by == session);
                placed += parts.map(|(_, part)| f64::from(*part)).sum::<f64>() * seconds;
            }
        }
        let share = placed / credited;
        println!("{placed:.2} s of it on the threads: {share:.4}");
        assert!((share - 1.0).abs() <= TOLERANCE, "{share}");
    }

    /// Seconds of processor time credited to a session.
    fn credited(&self, session: &SessionKey) -> f64 {
        let owner = owner(session);
        let credit = |(seconds, reading): (f64, &Snapshot)| {
            let usage = reading.usage.iter().find(|usage| usage.owner == owner);
            usage.map_or(0.0, |usage| f64::from(usage.cpu_threads) * seconds)
        };
        self.intervals().map(credit).sum()
    }

    /// Every reading but the first, with the seconds it covers. The time of day
    /// in a reading would not do, because it can be set back.
    fn intervals(&self) -> impl Iterator<Item = (f64, &Snapshot)> {
        self.readings.windows(2).map(|pair| {
            let passed = pair[1].0 - pair[0].0;
            (passed.as_secs_f64(), &pair[1].1)
        })
    }
}

fn owner(session: &SessionKey) -> Owner {
    Owner::Session(session.clone())
}

fn session(agent: AgentKind, id: &str) -> SessionKey {
    SessionKey {
        agent,
        id: id.to_string(),
    }
}

fn claude(id: &str) -> SessionKey {
    session(AgentKind::Claude, id)
}

#[test]
fn steady() {
    let run = Run::new(&[(ONE, &format!("{LOOPS}; echo done"))]);
    run.check(&claude(ONE), run.counted[0]);
}

#[test]
fn swarm() {
    let run = Run::new(&[(ONE, &format!("{SWARM}; echo done"))]);
    run.check(&claude(ONE), run.counted[0]);
}

#[test]
fn two_sessions_at_once() {
    let loops = format!("{LOOPS}; echo done");
    let swarm = format!("{SWARM}; echo done");
    let run = Run::new(&[(ONE, &loops), (TWO, &swarm)]);
    run.check(&claude(ONE), run.counted[0]);
    run.check(&claude(TWO), run.counted[1]);
}

#[test]
fn nested_agents() {
    // Codex's commands carry the ID of the Claude session around it as well.
    let codex = r#""$CODEX" -c 'CODEX_THREAD_ID="$1" sh -c "$LOOPS; echo done"; read _ <&3' codex"#;
    let run = Run::new(&[(ONE, &format!("{codex} {TWO}"))]);
    run.check(&session(AgentKind::Codex, TWO), run.counted[0]);
    run.check_idle(&claude(ONE));
}

#[test]
fn opencode_and_hermes_inside_claude() {
    let (open, hermes) = ("ses_0a1b2c3d4e5fABCDEFGHijklmn", "20261226_181500_0a1b2c");
    let work = |program: &str, variable: &str, id: &str| {
        let command = format!(r#"{variable}="$1" sh -c "$LOOPS; echo done"; read _ <&3"#);
        format!(r#""$PROGRAMS/{program}" -c '{command}' {program} {id}"#)
    };
    let run = Run::new(&[
        (ONE, &work("opencode", "OPENCODE_SESSION_ID", open)),
        (TWO, &work("hermes", "HERMES_SESSION_ID", hermes)),
    ]);
    run.check(&session(AgentKind::OpenCode, open), run.counted[0]);
    run.check(&session(AgentKind::Hermes, hermes), run.counted[1]);
    run.check_idle(&claude(ONE));
    run.check_idle(&claude(TWO));
}

#[test]
fn detached() {
    // The command ends after two seconds, and its work goes on.
    let work = format!("({LOOPS}; echo done; read _) <&3 & sleep 2");
    let run = Run::new(&[(ONE, &work)]);
    run.check(&claude(ONE), run.counted[0]);
}

#[test]
fn killed_in_a_sandbox() {
    let mut sandbox = SANDBOX.split(' ');
    let mut bwrap = common::command(sandbox.next().unwrap());
    let bwrap = bwrap.args(sandbox).arg("true").output();
    if !bwrap.is_ok_and(|output| output.status.success()) {
        println!("NOT CHECKED: bwrap is missing, or may not make namespaces");
        return;
    }
    let work = format!("{SANDBOX} sh -c \"$KILLED\"; echo done");
    let run = Run::new(&[(ONE, &work)]);
    run.check(&claude(ONE), run.counted[0]);
}
