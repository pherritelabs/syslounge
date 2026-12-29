//! Reads what Grok sessions are doing, from the logs in its sessions folder.
//!
//! The folder `~/.grok/sessions/<project>/<uuid>/` holds `events.jsonl`, a
//! line per event. Only the fields the task lists are read, and each line is
//! reduced to a kind, a time or a count while it is parsed, so no text of it
//! reaches this code. The one user text is the project name, decoded from the
//! session's folder name.
//!
//! A real PC holds tens of thousands of session folders, nearly all empty: one
//! with an `events.jsonl` but no `updates.jsonl` and no turn. They are never
//! shown and their files are never opened. A session is kept once its
//! `updates.jsonl` appears.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::Agent;
use super::tail::{LogTail, first_lines};
use crate::model::{Activity, AgentKind, OnlineKind, Session, SessionKey, Step, StepKind};

const MINUTE_MS: u64 = 60 * 1000;
/// A session leaves the view when its newest record is this old.
const SESSION_QUIET_MS: u64 = 30 * MINUTE_MS;
/// The same while a tool runs or the session waits for the user.
const TOOL_QUIET_MS: u64 = 120 * MINUTE_MS;
/// A record dated further ahead than this does not count.
const FUTURE_MS: u64 = MINUTE_MS;

const MAX_SESSIONS: usize = 8;
/// The last steps of a session are kept.
const MAX_STEPS: usize = 8;
/// Only a broken log has more tools running at once.
const MAX_RUNNING: usize = 64;
/// How much of the end of `events.jsonl` decides what a session does.
const TAIL_BYTES: u64 = 512 * 1024;
/// How much of the start of `events.jsonl` is searched for the first message.
const HEAD_BYTES: u64 = 64 * 1024;
/// How often the folder is looked at again.
const SCAN_EVERY_MS: u64 = 5 * 1000;
/// How often everything is checked once more.
const FULL_SCAN_EVERY_MS: u64 = 5 * 60 * 1000;
/// Session folders without an `updates.jsonl` that are looked at again each
/// scan, the newest first of them.
const PENDING_LIMIT: usize = 200;

/// The problem reported when the sessions cannot be read.
const UNREADABLE: &str = "Grok's sessions could not be read.";

/// The sessions of Grok, from the folders in its sessions directory.
pub struct Grok {
    /// `~/.grok/sessions`, normally given by the caller.
    sessions_dir: PathBuf,
    /// The folder that holds `.grok`.
    home: Option<PathBuf>,
    unreadable: bool,
    /// The last scan and the last full one.
    scanned_ms: Option<u64>,
    full_ms: Option<u64>,
    /// The project folders, by their encoded name: when the folder itself
    /// last changed, as at the listing.
    projects: BTreeMap<String, u64>,
    /// The session folders, by project and UUID.
    sessions: BTreeMap<(String, String), SessionFolder>,
    /// The sessions without an `updates.jsonl`, oldest found first.
    pending: Vec<(String, String)>,
}

/// One session folder, as it is kept.
struct SessionFolder {
    /// The encoded name of the project folder it stands in.
    project: String,
    folder: PathBuf,
    /// Whether it has an `updates.jsonl`, so that it is used.
    kept: bool,
    /// When `updates.jsonl` last changed, if it was looked at.
    updates_ms: Option<u64>,
    /// When `events.jsonl` last changed, if it was looked at.
    events_ms: Option<u64>,
    /// The tail of `events.jsonl`, once it was opened.
    tail: Option<LogTail>,
    /// The tail's restarts that `progress` belongs to.
    restarts: u32,
    /// Whether the head of the log was searched for the first message.
    head_checked: bool,
    progress: Progress,
}

impl SessionFolder {
    fn new(project: &str, folder: PathBuf, kept: bool, updates_ms: Option<u64>) -> Self {
        SessionFolder {
            project: project.to_string(),
            folder,
            kept,
            updates_ms,
            events_ms: None,
            tail: None,
            restarts: 0,
            head_checked: false,
            progress: Progress::new(0),
        }
    }

    fn events_path(&self) -> PathBuf {
        self.folder.join("events.jsonl")
    }

    fn updates_path(&self) -> PathBuf {
        self.folder.join("updates.jsonl")
    }
}

/// What a session's events say so far.
struct Progress {
    activity: Activity,
    since_ms: u64,
    /// Whether `since_ms` is when something happened, not a stand-in.
    since_known: bool,
    /// The time of the newest record that counts.
    seen_ms: u64,
    steps: Vec<Step>,
    /// Tools that have started and not completed, oldest first.
    running: Vec<Running>,
    /// When `permission_requested` came, until it is resolved.
    awaiting: Option<u64>,
    /// What the session does when nothing runs and no permission is awaited.
    idle: Activity,
    idle_since: u64,
    /// A `turn_started` has been seen: the session has a user message.
    has_message: bool,
    /// A line of `events.jsonl` was read.
    saw_line: bool,
    /// A line of the expected form was read.
    saw_form: bool,
}

/// A tool that has started and not completed.
struct Running {
    /// The hash of the tool's name, to match completions to starts.
    key: u64,
    activity: Activity,
    at_ms: u64,
}

impl Progress {
    /// Nothing is known yet, except that the log last changed at `at_ms`.
    fn new(at_ms: u64) -> Self {
        Progress {
            activity: Activity::Thinking,
            since_ms: at_ms,
            since_known: false,
            seen_ms: at_ms,
            steps: Vec::new(),
            running: Vec::new(),
            awaiting: None,
            idle: Activity::Thinking,
            idle_since: at_ms,
            has_message: false,
            saw_line: false,
            saw_form: false,
        }
    }

    /// Reads one line of `events.jsonl`.
    fn add_line(&mut self, line: &[u8], now_ms: u64) {
        self.saw_line = true;
        let Some(event) = parse(line) else {
            // A damaged record is skipped.
            return;
        };
        self.saw_form = true;
        if event.kind == EventKind::Other {
            // A type that says nothing about the session.
            return;
        }
        let Some(at_ms) = event
            .at_ms
            .filter(|at| *at <= now_ms.saturating_add(FUTURE_MS))
        else {
            // A record without a usable time, or dated too far ahead, does
            // not count.
            return;
        };
        self.follow(&event, at_ms);
        self.seen_ms = at_ms;
        self.settle();
    }

    fn follow(&mut self, event: &Event, at_ms: u64) {
        match event.kind {
            EventKind::TurnStarted => {
                self.running.clear();
                self.awaiting = None;
                self.has_message = true;
                self.idle = Activity::Thinking;
                self.idle_since = at_ms;
                self.add_step(StepKind::GotMessage, at_ms);
            }
            EventKind::PhaseChanged => {
                if self.idle != Activity::Thinking {
                    self.idle = Activity::Thinking;
                    self.idle_since = at_ms;
                }
            }
            EventKind::ToolStarted => {
                if self.running.len() == MAX_RUNNING {
                    self.running.remove(0);
                }
                self.add_step(event.tool.step, at_ms);
                self.running.push(Running {
                    key: event.tool.key,
                    activity: event.tool.activity,
                    at_ms,
                });
            }
            EventKind::ToolCompleted => {
                // Several tools can run at once; one completion finishes the
                // oldest one of that name.
                if let Some(at) = self
                    .running
                    .iter()
                    .position(|tool| tool.key == event.tool.key)
                {
                    self.running.remove(at);
                }
            }
            EventKind::PermissionRequested => self.awaiting = Some(at_ms),
            EventKind::PermissionResolved => self.awaiting = None,
            EventKind::TurnEnded => {
                self.running.clear();
                self.awaiting = None;
                self.idle = Activity::Waiting;
                self.idle_since = at_ms;
                if event.completed {
                    self.add_step(StepKind::Finished, at_ms);
                }
            }
            EventKind::Other => {}
        }
    }

    /// What the session does now: the user is asked, then the newest tool
    /// that runs, then what the last turn left it doing.
    fn settle(&mut self) {
        let (activity, began_ms) = match self.awaiting {
            Some(at_ms) => (Activity::Waiting, at_ms),
            None => match self.running.last() {
                Some(tool) => (tool.activity, tool.at_ms),
                None => (self.idle, self.idle_since),
            },
        };
        if activity != self.activity || !self.since_known {
            self.activity = activity;
            self.since_ms = began_ms;
            self.since_known = true;
        }
    }

    /// The same kind in a row is one step with a count and the latest time.
    fn add_step(&mut self, kind: StepKind, at_ms: u64) {
        if let Some(last) = self.steps.last_mut()
            && last.kind == kind
        {
            last.count = last.count.saturating_add(1);
            last.at_ms = at_ms;
            return;
        }
        if self.steps.len() == MAX_STEPS {
            self.steps.remove(0);
        }
        self.steps.push(Step {
            kind,
            count: 1,
            at_ms,
        });
    }
}

impl Agent for Grok {
    fn kind(&self) -> AgentKind {
        AgentKind::Grok
    }

    fn host_programs(&self) -> &'static [&'static str] {
        &["grok"]
    }

    fn sessions(&mut self, now_ms: u64) -> Vec<Session> {
        self.unreadable = false;
        match fs::symlink_metadata(&self.sessions_dir) {
            Err(_) => {
                // Grok is not installed.
                self.forget();
                return Vec::new();
            }
            Ok(entry) if entry.is_dir() => {}
            Ok(_) => {
                // The folder is there but is not one; it cannot be read.
                self.forget();
                self.unreadable = true;
                return Vec::new();
            }
        }
        let full_due = self
            .full_ms
            .is_none_or(|last| now_ms.abs_diff(last) >= FULL_SCAN_EVERY_MS);
        let scan_due = self
            .scanned_ms
            .is_none_or(|last| now_ms.abs_diff(last) >= SCAN_EVERY_MS);
        if full_due {
            self.full_scan(now_ms);
            self.full_ms = Some(now_ms);
            self.scanned_ms = Some(now_ms);
        } else if scan_due {
            self.light_scan(now_ms);
            self.scanned_ms = Some(now_ms);
        }
        self.shown(now_ms)
    }

    fn problems(&self) -> Vec<String> {
        self.unreadable
            .then(|| UNREADABLE.to_string())
            .into_iter()
            .collect()
    }
}

impl Grok {
    /// Reads sessions from `sessions_dir`, normally `~/.grok/sessions`.
    pub fn new(sessions_dir: PathBuf) -> Self {
        // The user's home is the folder that holds `.grok`.
        let home = sessions_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Grok {
            sessions_dir,
            home,
            unreadable: false,
            scanned_ms: None,
            full_ms: None,
            projects: BTreeMap::new(),
            sessions: BTreeMap::new(),
            pending: Vec::new(),
        }
    }

    /// Drops everything that was found.
    fn forget(&mut self) {
        self.scanned_ms = None;
        self.full_ms = None;
        self.projects.clear();
        self.sessions.clear();
        self.pending.clear();
    }

    /// Lists everything once: the sessions directory and every session
    /// folder in every project folder.
    fn full_scan(&mut self, now_ms: u64) {
        let dir = self.sessions_dir.clone();
        if let Some(entries) = self.list(&dir) {
            self.note_projects(&entries, &dir, true);
        }
        // Everything is checked once more, every pending folder included.
        self.refresh(now_ms, usize::MAX);
    }

    /// Looks at the times of what is known. A project folder is listed
    /// again only when it changed; the sessions directory is listed only at
    /// the full scan.
    fn light_scan(&mut self, now_ms: u64) {
        let dir = self.sessions_dir.clone();
        // A project folder that changed holds new session folders; one that
        // is gone or no longer a folder takes its sessions with it.
        let mut relist: Vec<String> = Vec::new();
        let mut gone: Vec<String> = Vec::new();
        for (name, changed) in &self.projects {
            match folder_changed_ms(&dir.join(name)) {
                Some(ms) if ms != *changed => relist.push(name.clone()),
                Some(_) => {}
                None => gone.push(name.clone()),
            }
        }
        for name in gone {
            self.drop_project(&name);
        }
        for name in relist {
            let path = dir.join(&name);
            let changed_ms = folder_changed_ms(&path).unwrap_or_default();
            if let Some(entries) = self.list(&path) {
                self.list_project(&name, changed_ms, &entries);
            }
        }
        // Only the newest pending folders are looked at again; the rest wait
        // for the full scan.
        self.refresh(now_ms, PENDING_LIMIT);
    }

    /// Notes the project folders in a listing of the sessions directory:
    /// ones that are gone are dropped, new ones are listed. With
    /// `list_known`, the folders already known are listed again too.
    fn note_projects(&mut self, entries: &[fs::DirEntry], dir: &Path, list_known: bool) {
        let mut listed: Vec<String> = entries
            .iter()
            .filter(|entry| is_folder(entry))
            .filter_map(|entry| entry.file_name().to_str().map(String::from))
            .collect();
        listed.sort();
        let listed: HashSet<String> = listed.iter().cloned().collect();
        self.projects.retain(|name, _| listed.contains(name));
        self.sessions
            .retain(|(project, _), _| listed.contains(project));
        self.pending.retain(|(project, _)| listed.contains(project));
        for name in &listed {
            if list_known || !self.projects.contains_key(name) {
                let path = dir.join(name);
                let changed_ms = folder_changed_ms(&path).unwrap_or_default();
                if let Some(entries) = self.list(&path) {
                    self.list_project(name, changed_ms, &entries);
                }
            }
        }
    }

    /// Notes the session folders in a listing of a project folder: new ones
    /// are discovered, gone ones dropped.
    fn list_project(&mut self, name: &str, changed_ms: u64, entries: &[fs::DirEntry]) {
        let mut known: HashSet<String> = HashSet::new();
        let mut fresh: Vec<(String, PathBuf)> = Vec::new();
        for entry in entries {
            let file_name = entry.file_name();
            let Some(folder) = file_name.to_str() else {
                continue;
            };
            // A session folder is a folder itself, not a link to one.
            if !is_folder(entry) {
                continue;
            }
            known.insert(folder.to_string());
            if !self
                .sessions
                .contains_key(&(name.to_string(), folder.to_string()))
            {
                fresh.push((folder.to_string(), entry.path()));
            }
        }
        self.sessions
            .retain(|(project, id), _| project != name || known.contains(id));
        self.pending
            .retain(|(project, id)| project != name || known.contains(id));
        self.projects.insert(name.to_string(), changed_ms);
        for (folder, path) in fresh {
            // A session folder without an `updates.jsonl` is empty: its
            // files are never opened until it is used.
            let updates_ms = plain_changed(&path.join("updates.jsonl"));
            let kept = updates_ms.is_some();
            let session = SessionFolder::new(name, path, kept, updates_ms);
            if !kept {
                self.pending.push((name.to_string(), folder.clone()));
            }
            self.sessions.insert((name.to_string(), folder), session);
        }
    }

    /// Drops a project folder and its sessions.
    fn drop_project(&mut self, name: &str) {
        self.projects.remove(name);
        self.sessions.retain(|(project, _), _| project != name);
        self.pending.retain(|(project, _)| project != name);
    }

    /// Looks at the times of the kept sessions and reads what is new in
    /// their events, then looks again at the newest pending folders.
    fn refresh(&mut self, now_ms: u64, pending_limit: usize) {
        // The kept sessions: when their files last changed decides whether
        // their events are opened.
        let kept: Vec<(String, String)> = self
            .sessions
            .iter()
            .filter(|(_, session)| session.kept)
            .map(|(key, _)| key.clone())
            .collect();
        let mut unreadable = false;
        for key in kept {
            let looks = {
                let Some(session) = self.sessions.get(&key) else {
                    continue;
                };
                let updates_ms = plain_changed(&session.updates_path());
                let events_ms = plain_changed(&session.events_path());
                let gone = updates_ms.is_none() && events_ms.is_none();
                (updates_ms, events_ms, gone)
            };
            let (updates_ms, events_ms, gone) = looks;
            if gone {
                // Both files are gone: the folder is gone.
                self.sessions.remove(&key);
                continue;
            }
            let Some(session) = self.sessions.get_mut(&key) else {
                continue;
            };
            session.updates_ms = updates_ms;
            session.events_ms = events_ms;
            let fresh = [updates_ms, events_ms]
                .into_iter()
                .flatten()
                .max()
                .is_some_and(|ms| now_ms.saturating_sub(ms) <= TOOL_QUIET_MS);
            if fresh {
                unreadable |= read_events(session, now_ms);
            }
        }
        // The pending folders: the newest ones are looked at again, so that
        // a session that gets used is seen soon.
        let start = self.pending.len().saturating_sub(pending_limit);
        let mut promote: Vec<((String, String), u64)> = Vec::new();
        let mut gone: Vec<(String, String)> = Vec::new();
        for key in &self.pending[start..] {
            let folder = self.sessions_dir.join(&key.0).join(&key.1);
            match plain_changed(&folder.join("updates.jsonl")) {
                Some(ms) => promote.push((key.clone(), ms)),
                None if folder_changed_ms(&folder).is_some() => {}
                // The updates file is not there; so is the folder.
                None => gone.push(key.clone()),
            }
        }
        if !gone.is_empty() {
            let gone: HashSet<(String, String)> = gone.into_iter().collect();
            self.sessions.retain(|key, _| !gone.contains(key));
            self.pending.retain(|key| !gone.contains(key));
        }
        let promoted: HashSet<(String, String)> =
            promote.iter().map(|(key, _)| key.clone()).collect();
        for (key, updates_ms) in promote {
            let Some(session) = self.sessions.get_mut(&key) else {
                continue;
            };
            session.kept = true;
            session.updates_ms = Some(updates_ms);
            session.events_ms = plain_changed(&session.events_path());
            let fresh = [session.updates_ms, session.events_ms]
                .into_iter()
                .flatten()
                .max()
                .is_some_and(|ms| now_ms.saturating_sub(ms) <= TOOL_QUIET_MS);
            if fresh {
                unreadable |= read_events(session, now_ms);
            }
        }
        if !promoted.is_empty() {
            self.pending.retain(|key| !promoted.contains(key));
        }
        self.unreadable |= unreadable;
    }

    /// What is shown at `now_ms`: the sessions with work, the newest first,
    /// at most eight, sorted by ID.
    fn shown(&mut self, now_ms: u64) -> Vec<Session> {
        let mut unrecognised = false;
        let mut candidates: Vec<(u64, String, Session)> = Vec::new();
        for (key, session) in &self.sessions {
            let progress = &session.progress;
            if progress.saw_line && !progress.saw_form {
                // Nothing in the log has the expected form.
                unrecognised = true;
            }
            if !session.kept || !progress.has_message {
                // Empty sessions are never shown.
                continue;
            }
            let quiet = if progress.activity == Activity::Thinking {
                SESSION_QUIET_MS
            } else {
                TOOL_QUIET_MS
            };
            if now_ms.saturating_sub(progress.seen_ms) > quiet {
                continue;
            }
            candidates.push((
                progress.seen_ms,
                key.1.clone(),
                Session {
                    key: SessionKey {
                        agent: AgentKind::Grok,
                        id: key.1.clone(),
                    },
                    project: project_name(&session.project, self.home.as_deref()),
                    activity: progress.activity,
                    since_ms: progress.since_ms,
                    seen_ms: progress.seen_ms,
                    steps: progress.steps.clone(),
                    helpers: Vec::new(),
                },
            ));
        }
        self.unreadable |= unrecognised;
        // The newest eight, then sorted by ID.
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        candidates.truncate(MAX_SESSIONS);
        candidates.sort_by(|a, b| a.1.cmp(&b.1));
        candidates
            .into_iter()
            .map(|(_, _, session)| session)
            .collect()
    }

    /// The entries of a folder. `None` when it could not be read; what it
    /// would list is then kept as it is.
    fn list(&mut self, folder: &Path) -> Option<Vec<fs::DirEntry>> {
        match fs::read_dir(folder) {
            Ok(entries) => Some(entries.flatten().collect()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
            Err(_) => {
                self.unreadable = true;
                None
            }
        }
    }
}

/// Reads what is new in a session's `events.jsonl`. Whether the file could
/// not be read is returned, without any of its text.
fn read_events(session: &mut SessionFolder, now_ms: u64) -> bool {
    if session.tail.is_none() {
        session.tail = Some(LogTail::open(session.events_path(), TAIL_BYTES));
        session.progress = Progress::new(session.events_ms.unwrap_or(now_ms));
        session.head_checked = false;
    }
    let Some(tail) = session.tail.as_mut() else {
        return false;
    };
    let lines = match tail.new_lines() {
        Ok(lines) => lines,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // No events file: nothing to read yet.
            return false;
        }
        Err(_) => return true,
    };
    if session.restarts != tail.restarts() {
        // The file was replaced: what was read before does not belong to it.
        session.restarts = tail.restarts();
        session.progress = Progress::new(session.events_ms.unwrap_or(now_ms));
        session.head_checked = false;
    }
    for line in &lines {
        session.progress.add_line(line, now_ms);
    }
    if !session.head_checked && !tail.began_at_the_start() && !session.progress.has_message {
        // The first message may be older than the tail.
        session.head_checked = true;
        for line in first_lines(&session.events_path(), HEAD_BYTES).unwrap_or_default() {
            if parse(&line).is_some_and(|event| event.kind == EventKind::TurnStarted) {
                session.progress.has_message = true;
                break;
            }
        }
    }
    false
}

/// The project name: the last folder name of the session's folder, decoded
/// from its percent-encoded name. A session in the folder that holds `.grok`
/// is in the user's home.
fn project_name(encoded: &str, home: Option<&Path>) -> String {
    let Some(decoded) = decode_percent(encoded) else {
        return "Project".to_string();
    };
    let path = Path::new(&decoded);
    if let Some(home) = home.filter(|home| !home.as_os_str().is_empty())
        && path == home
    {
        return "Home".to_string();
    }
    path.file_name().map_or_else(
        || "Project".to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Decodes a folder name written as a percent-encoded path, like
/// `%2Fhome%2Fx%2Fdemo`. `None` if it is not one.
fn decode_percent(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hi = hex(*bytes.get(at + 1)?)?;
            let lo = hex(*bytes.get(at + 2)?)?;
            decoded.push(hi << 4 | lo);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Whether an entry is a folder itself, not a link to one.
fn is_folder(entry: &fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

/// When a folder last changed. `None` if it is missing or no longer a folder.
fn folder_changed_ms(path: &Path) -> Option<u64> {
    let entry = fs::symlink_metadata(path).ok()?;
    if !entry.is_dir() {
        return None;
    }
    Some(since_epoch_ms(entry.modified().ok()?))
}

/// When a plain file last changed. `None` if it is missing, a link or not a
/// plain file.
fn plain_changed(path: &Path) -> Option<u64> {
    let file = fs::symlink_metadata(path).ok()?;
    let modified = file.is_file().then(|| file.modified().ok())??;
    Some(since_epoch_ms(modified))
}

fn since_epoch_ms(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// What one line of `events.jsonl` says. The line is reduced to this while it
/// is parsed, so that no text of it reaches the code around.
struct Event {
    kind: EventKind,
    /// The time of the event, if the line has a usable one.
    at_ms: Option<u64>,
    /// The tool a `tool_started` or `tool_completed` names.
    tool: Tool,
    /// Whether a `turn_ended` reports the outcome `completed`.
    completed: bool,
}

/// What a line says by its `type`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EventKind {
    TurnStarted,
    PhaseChanged,
    ToolStarted,
    ToolCompleted,
    PermissionRequested,
    PermissionResolved,
    TurnEnded,
    /// Of a type that says nothing about the session.
    Other,
}

/// What a tool counts as. Its name is reduced to this while the line is
/// parsed and is never kept; the key matches completions to starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tool {
    /// A hash of the tool's name.
    key: u64,
    activity: Activity,
    step: StepKind,
}

impl Default for Tool {
    fn default() -> Self {
        Tool {
            key: hash_of(""),
            activity: Activity::Thinking,
            step: StepKind::Other,
        }
    }
}

impl Tool {
    fn named(name: &str) -> Self {
        let (activity, step) = match name {
            "run_terminal_command"
            | "monitor"
            | "get_command_or_subagent_output"
            | "kill_command_or_subagent" => (Activity::Command, StepKind::RanCommand),
            "read_file" => (Activity::Files, StepKind::ReadFile),
            "search_replace" | "write" => (Activity::Files, StepKind::ChangedFile),
            "grep" | "list_dir" => (Activity::Files, StepKind::SearchedFiles),
            "web_search" => (Activity::Online(OnlineKind::Search), StepKind::SearchedWeb),
            "web_fetch" => (Activity::Online(OnlineKind::Page), StepKind::ReadPage),
            "spawn_subagent" => (Activity::Thinking, StepKind::StartedHelper),
            "ask_user_question" | "exit_plan_mode" => (Activity::Waiting, StepKind::AskedYou),
            _ if name.contains("browser") => {
                (Activity::Online(OnlineKind::Browser), StepKind::UsedBrowser)
            }
            _ if name == "use_tool" || name.contains("__") => {
                (Activity::Online(OnlineKind::App), StepKind::UsedApp)
            }
            _ => (Activity::Thinking, StepKind::Other),
        };
        Tool {
            key: hash_of(name),
            activity,
            step,
        }
    }
}

/// Reads one line. `None` if it is not of the expected form; a damaged
/// record is skipped where it is read.
fn parse(line: &[u8]) -> Option<Event> {
    #[derive(Deserialize)]
    struct Line {
        // Without a string of its own, a line is not of the expected form.
        #[serde(rename = "type", deserialize_with = "kind")]
        kind: EventKind,
        #[serde(default, rename = "ts", deserialize_with = "time")]
        at_ms: Option<u64>,
        #[serde(default, rename = "tool_name", deserialize_with = "tool")]
        tool: Tool,
        #[serde(default, rename = "outcome", deserialize_with = "completed")]
        completed: bool,
    }

    let line: Line = serde_json::from_slice(line).ok()?;
    Some(Event {
        kind: line.kind,
        at_ms: line.at_ms,
        tool: line.tool,
        completed: line.completed,
    })
}

/// The `type` of a record. Anything but a string is an error, which makes the
/// line a damaged record.
fn kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<EventKind, D::Error> {
    let text = <&str>::deserialize(deserializer)?;
    Ok(match text {
        "turn_started" => EventKind::TurnStarted,
        "phase_changed" => EventKind::PhaseChanged,
        "tool_started" => EventKind::ToolStarted,
        "tool_completed" => EventKind::ToolCompleted,
        "permission_requested" => EventKind::PermissionRequested,
        "permission_resolved" => EventKind::PermissionResolved,
        "turn_ended" => EventKind::TurnEnded,
        _ => EventKind::Other,
    })
}

/// Defines functions for `deserialize_with` that read a value from a string
/// and give the default for anything else.
macro_rules! reduce {
    ($($name:ident: $type:ty = $reduce:expr;)*) => {$(
        fn $name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<$type, D::Error> {
            deserializer.deserialize_any(Reduce($reduce))
        }
    )*};
}

reduce! {
    time: Option<u64> = parse_time;
    tool: Tool = Tool::named;
    completed: bool = |outcome| outcome == "completed";
}

/// Reads a string and reduces it, so that the string itself is never kept.
/// Anything else gives the default, after being read and dropped.
struct Reduce<T>(fn(&str) -> T);

impl<'de, T: Default> Visitor<'de> for Reduce<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any value")
    }

    fn visit_str<E>(self, value: &str) -> Result<T, E> {
        Ok((self.0)(value))
    }

    fn visit_bool<E>(self, _: bool) -> Result<T, E> {
        Ok(T::default())
    }

    fn visit_i64<E>(self, _: i64) -> Result<T, E> {
        Ok(T::default())
    }

    fn visit_u64<E>(self, _: u64) -> Result<T, E> {
        Ok(T::default())
    }

    fn visit_f64<E>(self, _: f64) -> Result<T, E> {
        Ok(T::default())
    }

    fn visit_unit<E>(self) -> Result<T, E> {
        Ok(T::default())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<T, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(T::default())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(T::default())
    }
}

/// Milliseconds since 1970 for a time like `2026-01-31T12:00:00.123Z`, the
/// only form these logs use.
fn parse_time(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let shape = b"dddd-dd-ddTdd:dd:dd.dddZ";
    let fits = bytes.len() == shape.len()
        && bytes.iter().zip(shape).all(|(byte, shape)| match shape {
            b'd' => byte.is_ascii_digit(),
            _ => byte == shape,
        });
    if !fits {
        return None;
    }
    let number = |from: usize, to: usize| {
        let digits = bytes[from..to].iter();
        digits.fold(0, |number, digit| number * 10 + u64::from(digit - b'0'))
    };
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let (hour, minute, second) = (number(11, 13), number(14, 16), number(17, 19));
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let february = if is_leap(year) { 29 } else { 28 };
    let months = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let days_in_month = *months.get(usize::try_from(month).ok()?.checked_sub(1)?)?;
    if year < 1970 || !(1..=days_in_month).contains(&day) || hour > 23 || minute > 59 || second > 60
    {
        return None;
    }
    let of_years: u64 = (1970..year)
        .map(|y| if is_leap(y) { 366 } else { 365 })
        .sum();
    let of_months: u64 = months[..month as usize - 1].iter().sum();
    let days = of_years + of_months + day - 1;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + number(20, 23))
}

/// A hash of text that must not be kept, like the name of a tool.
fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::time::{Duration, UNIX_EPOCH};

    /// 2026-12-25T12:00:00Z. Times in these tests are seconds from here.
    const NOW_MS: u64 = 1_798_200_000_000;
    const MARKER: &str = "MARKER-7f3a";

    /// The home folder with a Grok sessions directory in it.
    struct Home {
        dir: tempfile::TempDir,
    }

    impl Home {
        fn new() -> Self {
            let home = Home {
                dir: tempfile::tempdir().unwrap(),
            };
            fs::create_dir_all(home.sessions()).unwrap();
            home
        }

        fn sessions(&self) -> PathBuf {
            self.dir.path().join(".grok/sessions")
        }

        fn grok(&self) -> Grok {
            Grok::new(self.sessions())
        }

        /// The encoded folder name of a start folder.
        fn encoded(&self, path: &str) -> String {
            path.replace('/', "%2F")
        }

        /// A session folder of the project `/home/x/demo`, with an empty
        /// `events.jsonl` and nothing else.
        fn session(&self, id: &str) -> PathBuf {
            let folder = self.sessions().join(self.encoded("/home/x/demo")).join(id);
            fs::create_dir_all(&folder).unwrap();
            let events = folder.join("events.jsonl");
            fs::write(&events, "").unwrap();
            touch(&events, 0);
            folder
        }

        /// A session that is used: it has an `updates.jsonl`.
        fn used(&self, id: &str) -> PathBuf {
            let folder = self.session(id);
            let updates = folder.join("updates.jsonl");
            fs::write(&updates, "").unwrap();
            touch(&updates, 0);
            folder
        }

        /// Writes records to a session's events, last changed at `seconds`.
        fn events(&self, folder: &Path, records: &[(&str, i64, &str)], at: i64) {
            let path = folder.join("events.jsonl");
            fs::write(&path, records_text(records)).unwrap();
            touch(&path, at);
        }

        /// Adds records to a session's events, last changed at `seconds`.
        fn append_events(&self, folder: &Path, records: &[(&str, i64, &str)], at: i64) {
            let path = folder.join("events.jsonl");
            let mut file = OpenOptions::new().append(true).open(&path).unwrap();
            file.write_all(records_text(records).as_bytes()).unwrap();
            touch(&path, at);
        }
    }

    fn records_text(records: &[(&str, i64, &str)]) -> String {
        let mut text = String::new();
        for (kind, seconds, extra) in records {
            text.push_str(&line(kind, *seconds, extra));
            text.push('\n');
        }
        text
    }

    fn touch(path: &Path, seconds: i64) {
        let time = UNIX_EPOCH + Duration::from_millis(ms(seconds));
        let file = OpenOptions::new().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.key.id.as_str()).collect()
    }

    /// A session folder name that sorts by `n`.
    fn id(n: usize) -> String {
        format!("{n:08}-0000-4000-8000-000000000000")
    }

    #[test]
    fn quiet_sessions_leave() {
        // A quiet session leaves after 30 minutes, one second to each side.
        let home = Home::new();
        let a = home.used(&id(0));
        let b = home.used(&id(1));
        home.events(&a, &[("turn_started", -(30 * 60) + 1, "")], 0);
        home.events(&b, &[("turn_started", -(30 * 60) - 1, "")], 0);
        assert_eq!(ids(&home.grok().sessions(NOW_MS)), [id(0)]);
        // At the limit it still stays.
        let home = Home::new();
        let a = home.used(&id(0));
        home.events(&a, &[("turn_started", -(30 * 60), "")], 0);
        assert_eq!(ids(&home.grok().sessions(NOW_MS)), [id(0)]);

        // A running tool keeps its session for 120 minutes.
        let home = Home::new();
        let a = home.used(&id(0));
        let b = home.used(&id(1));
        let tool = r#","tool_name":"run_terminal_command""#;
        home.events(
            &a,
            &[
                ("turn_started", -(120 * 60 + 10), ""),
                ("tool_started", -(120 * 60 - 1), tool),
            ],
            0,
        );
        home.events(
            &b,
            &[
                ("turn_started", -(120 * 60 + 10), ""),
                ("tool_started", -(120 * 60 + 1), tool),
            ],
            0,
        );
        assert_eq!(ids(&home.grok().sessions(NOW_MS)), [id(0)]);

        // So does one that waits for the user.
        let home = Home::new();
        let a = home.used(&id(0));
        let b = home.used(&id(1));
        home.events(
            &a,
            &[
                ("turn_started", -(120 * 60 + 10), ""),
                ("permission_requested", -(120 * 60 - 1), ""),
            ],
            0,
        );
        home.events(
            &b,
            &[
                ("turn_started", -(120 * 60 + 10), ""),
                ("permission_requested", -(120 * 60 + 1), ""),
            ],
            0,
        );
        assert_eq!(ids(&home.grok().sessions(NOW_MS)), [id(0)]);
    }

    #[test]
    fn at_most_eight_newest() {
        let home = Home::new();
        // The newest is s9, the oldest s0.
        for n in 0..10 {
            let folder = home.used(&id(n));
            home.events(&folder, &[("turn_started", -((10 - n) as i64), "")], 0);
        }
        let sessions = home.grok().sessions(NOW_MS);
        // The eight newest, sorted by ID: s2 comes first, s9 last.
        let expected: Vec<String> = (2..10).map(id).collect();
        assert_eq!(ids(&sessions), expected);
    }

    #[test]
    fn steps_merge_and_stop_at_eight() {
        // The same kind in a row is one step, with the latest time.
        let home = Home::new();
        let folder = home.used(&id(0));
        let read = r#","tool_name":"read_file""#;
        let write = r#","tool_name":"write""#;
        home.events(
            &folder,
            &[
                ("turn_started", -100, ""),
                ("tool_started", -90, read),
                ("tool_started", -85, read),
                ("tool_completed", -84, read),
                ("tool_started", -80, write),
                ("turn_ended", -60, r#","outcome":"completed""#),
            ],
            0,
        );
        let sessions = home.grok().sessions(NOW_MS);
        assert_eq!(
            kinds(&sessions[0].steps),
            [
                (StepKind::GotMessage, 1),
                (StepKind::ReadFile, 2),
                (StepKind::ChangedFile, 1),
                (StepKind::Finished, 1),
            ]
        );
        assert_eq!(sessions[0].steps[1].at_ms, ms(-85));
        // A helper that was started is a step, but there are no helpers.
        assert!(sessions[0].helpers.is_empty());

        // Only the last eight steps are kept, oldest first.
        let home = Home::new();
        let folder = home.used(&id(0));
        let names = [
            "read_file",
            "write",
            "grep",
            "web_search",
            "web_fetch",
            "browser_x",
            "mcp__x",
            "run_terminal_command",
            "spawn_subagent",
            "ask_user_question",
        ];
        let extras: Vec<String> = names
            .iter()
            .map(|name| format!(r#","tool_name":"{name}""#))
            .collect();
        let mut records: Vec<(&str, i64, &str)> = vec![("turn_started", -20, "")];
        for (n, extra) in extras.iter().enumerate() {
            records.push(("tool_started", -((19 - n) as i64), extra));
        }
        home.events(&folder, &records, 0);
        let sessions = home.grok().sessions(NOW_MS);
        assert_eq!(
            kinds(&sessions[0].steps),
            [
                (StepKind::SearchedFiles, 1),
                (StepKind::SearchedWeb, 1),
                (StepKind::ReadPage, 1),
                (StepKind::UsedBrowser, 1),
                (StepKind::UsedApp, 1),
                (StepKind::RanCommand, 1),
                (StepKind::StartedHelper, 1),
                (StepKind::AskedYou, 1),
            ]
        );
        assert_eq!(sessions[0].steps.len(), 8);
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn the_project_name_is_the_last_folder_of_the_decoded_path() {
        let home = Home::new();
        let project = |encoded: &str| -> String {
            let project_dir = home.sessions().join(encoded);
            let folder = project_dir.join(id(0));
            fs::create_dir_all(&folder).unwrap();
            let updates = folder.join("updates.jsonl");
            fs::write(&updates, "").unwrap();
            touch(&updates, 0);
            let events = folder.join("events.jsonl");
            fs::write(&events, line("turn_started", 0, "") + "\n").unwrap();
            touch(&events, 0);
            let project = Grok::new(home.sessions())
                .sessions(NOW_MS)
                .remove(0)
                .project;
            fs::remove_dir_all(&project_dir).unwrap();
            project
        };
        // A session in the folder that holds `.grok` is in the home.
        let home_path = home.dir.path().to_str().unwrap().to_string();
        assert_eq!(project(&home.encoded(&home_path)), "Home");
        // The last folder name of the decoded path.
        assert_eq!(project(&home.encoded("/home/x/demo")), "demo");
        // The root has no last folder name; what cannot be decoded is none.
        assert_eq!(project("%2F"), "Project");
        assert_eq!(project("x%2Gy"), "Project");
        assert_eq!(project("%FF"), "Project");
    }

    #[test]
    fn the_agent_is_named() {
        let grok = Grok::new(PathBuf::new());
        assert_eq!(grok.kind(), AgentKind::Grok);
        assert_eq!(grok.host_programs(), &["grok"]);
    }

    #[test]
    fn new_records_are_seen_when_the_folder_is_looked_at_again() {
        let home = Home::new();
        let a = home.used(&id(0));
        home.events(&a, &[("turn_started", 0, "")], 0);
        let mut grok = home.grok();
        assert_eq!(ids(&grok.sessions(NOW_MS)), [id(0)]);
        // A tool runs while we wait.
        home.append_events(&a, &[("tool_started", 1, r#","tool_name":"read_file""#)], 1);
        // Within the five seconds, nothing is looked at again.
        let sessions = grok.sessions(ms(4));
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(0));
        // At five seconds, the new record is read.
        let sessions = grok.sessions(ms(5));
        assert_eq!(sessions[0].activity, Activity::Files);
        assert_eq!(sessions[0].seen_ms, ms(1));
    }

    #[test]
    fn an_empty_folder_that_gets_used_appears_within_five_seconds() {
        let home = Home::new();
        let folder = home.session(&id(0));
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        // The session gets used: an updates file appears, and a turn starts.
        let updates = folder.join("updates.jsonl");
        fs::write(&updates, "").unwrap();
        touch(&updates, 1);
        home.events(
            &folder,
            &[("turn_started", 1, ""), ("phase_changed", 2, "")],
            2,
        );
        // Not within the five seconds.
        assert!(grok.sessions(ms(4)).is_empty());
        // Within five seconds.
        let sessions = grok.sessions(ms(5));
        assert_eq!(ids(&sessions), [id(0)]);
        assert_eq!(sessions[0].seen_ms, ms(2));
        assert_eq!(sessions[0].activity, Activity::Thinking);
    }

    #[test]
    fn a_new_project_is_listed_and_a_gone_one_dropped() {
        let home = Home::new();
        let a = home.used(&id(0));
        home.events(&a, &[("turn_started", 0, "")], 0);
        let mut grok = home.grok();
        assert_eq!(ids(&grok.sessions(NOW_MS)), [id(0)]);
        // A second project folder appears, with a used session of its own.
        let other = home.sessions().join(home.encoded("/home/y/other"));
        let folder = other.join(id(1));
        fs::create_dir_all(&folder).unwrap();
        let updates = folder.join("updates.jsonl");
        fs::write(&updates, "").unwrap();
        touch(&updates, 0);
        let events = folder.join("events.jsonl");
        fs::write(&events, line("turn_started", 0, "") + "\n").unwrap();
        touch(&events, 0);
        // The sessions directory is listed again at the full scan.
        assert_eq!(ids(&grok.sessions(ms(5))), [id(0)]);
        let sessions = grok.sessions(ms(5 * 60));
        assert_eq!(ids(&sessions), [id(0), id(1)]);
        assert_eq!(sessions[1].project, "other");
        // The project folder of the first session goes away.
        fs::remove_dir_all(home.sessions().join(home.encoded("/home/x/demo"))).unwrap();
        let sessions = grok.sessions(ms(10 * 60));
        assert_eq!(ids(&sessions), [id(1)]);
        assert!(grok.problems().is_empty());
    }

    #[test]
    fn the_full_scan_checks_every_pending_folder() {
        let home = Home::new();
        // More pending folders than the newest ones looked at again.
        for n in 0..(PENDING_LIMIT + 5) {
            home.session(&id(n));
        }
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        // The folder found first in the listing gets used; it is not among
        // the newest looked at again.
        let listed: Vec<String> = fs::read_dir(home.sessions().join(home.encoded("/home/x/demo")))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let oldest = home.session(&listed[0]);
        let updates = oldest.join("updates.jsonl");
        fs::write(&updates, "").unwrap();
        touch(&updates, 1);
        home.events(&oldest, &[("turn_started", 1, "")], 1);
        // Within the five seconds it is not seen.
        assert!(grok.sessions(ms(5)).is_empty());
        // At the full scan, everything is checked once more.
        let sessions = grok.sessions(ms(5 * 60));
        assert_eq!(ids(&sessions), [listed[0].as_str()]);
    }

    #[test]
    fn nothing_private_leaves() {
        let home = Home::new();
        // MARKER sits in the events, in the name of an unknown tool, in an
        // outcome, in a type that says nothing, and in a parent folder of
        // the project.
        let project = home.encoded(&format!("/home/{MARKER}/demo"));
        let folder = home.sessions().join(&project).join(id(0));
        fs::create_dir_all(&folder).unwrap();
        let updates = folder.join("updates.jsonl");
        fs::write(&updates, "").unwrap();
        touch(&updates, 0);
        home.events(
            &folder,
            &[
                ("turn_started", -60, &format!(r#","message":"{MARKER}""#)),
                ("phase_changed", -50, &format!(r#","text":"{MARKER}""#)),
                ("tool_started", -40, &format!(r#","tool_name":"{MARKER}""#)),
                (
                    "tool_completed",
                    -30,
                    &format!(r#","tool_name":"{MARKER}","outcome":"{MARKER}""#),
                ),
                (&format!("some_{MARKER}"), -20, ""),
            ],
            0,
        );
        let mut grok = home.grok();
        let sessions = grok.sessions(NOW_MS);
        let problems = grok.problems();
        assert_eq!(ids(&sessions), [id(0)]);
        assert_eq!(sessions[0].project, "demo");
        let output = format!("{sessions:?}{problems:?}");
        assert!(!output.contains(MARKER), "{output}");
        assert!(output.contains("demo"));
    }

    #[test]
    fn damaged_and_half_written_events_are_handled() {
        let home = Home::new();
        let folder = home.used(&id(0));
        let path = folder.join("events.jsonl");
        // A good record, a damaged one, and a half-written line.
        fs::write(
            &path,
            line("turn_started", -60, "") + "\nnonsense\n" + r#"{"type":"phase_c"#,
        )
        .unwrap();
        touch(&path, 0);
        let mut grok = home.grok();
        let sessions = grok.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id(0)]);
        assert_eq!(sessions[0].seen_ms, ms(-60));
        assert!(grok.problems().is_empty());
        // The half-written line is finished; it counts then.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(format!("hanged\",\"ts\":\"{}\"}}\n", stamp(0)).as_bytes())
            .unwrap();
        touch(&path, 0);
        let sessions = grok.sessions(ms(5));
        assert_eq!(sessions[0].seen_ms, ms(0));
        assert!(grok.problems().is_empty());
    }

    #[test]
    fn a_log_without_the_expected_form_is_a_problem() {
        let home = Home::new();
        let folder = home.used(&id(0));
        let path = folder.join("events.jsonl");
        fs::write(&path, "garbage\nmore garbage\n").unwrap();
        touch(&path, 0);
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        assert_eq!(grok.problems(), [UNREADABLE]);
        // One good record among the garbage takes the problem away.
        home.events(&folder, &[("turn_started", 0, ""), ("garbage", 0, "")], 0);
        let mut grok = home.grok();
        assert_eq!(ids(&grok.sessions(NOW_MS)), [id(0)]);
        assert!(grok.problems().is_empty());
    }

    #[test]
    fn old_files_are_not_opened() {
        let home = Home::new();
        let folder = home.used(&id(0));
        home.events(&folder, &[("turn_started", -(121 * 60), "")], -(121 * 60));
        touch(&folder.join("updates.jsonl"), -(121 * 60));
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        // The files were not opened: no tail was made for the session.
        assert!(grok.sessions.values().all(|session| session.tail.is_none()));
        assert!(grok.problems().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_events_file_is_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let folder = home.used(&id(0));
        home.events(&folder, &[("turn_started", 0, "")], 0);
        let events = folder.join("events.jsonl");
        fs::set_permissions(&events, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&events).is_ok() {
            return; // The administrator can read everything.
        }
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        assert_eq!(grok.problems(), [UNREADABLE]);
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_cannot_be_read_are_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        // The sessions directory in its place: a file.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".grok")).unwrap();
        let sessions = dir.path().join(".grok/sessions");
        fs::write(&sessions, "not a folder").unwrap();
        let mut grok = Grok::new(sessions);
        assert!(grok.sessions(NOW_MS).is_empty());
        assert_eq!(grok.problems(), [UNREADABLE]);
        // The next call finds the same.
        assert!(grok.sessions(NOW_MS).is_empty());
        assert_eq!(grok.problems(), [UNREADABLE]);

        // A directory that cannot be listed.
        let home = Home::new();
        let folder = home.used(&id(0));
        home.events(&folder, &[("turn_started", 0, "")], 0);
        fs::set_permissions(home.sessions(), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(home.sessions()).is_ok() {
            return; // The administrator can read everything.
        }
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        assert_eq!(grok.problems(), [UNREADABLE]);
        // The folder can be removed afterwards.
        fs::set_permissions(home.sessions(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn a_replaced_log_starts_over() {
        let home = Home::new();
        let folder = home.used(&id(0));
        let read = r#","tool_name":"read_file""#;
        home.events(
            &folder,
            &[("turn_started", -9, ""), ("tool_started", -8, read)],
            0,
        );
        let mut grok = home.grok();
        assert_eq!(grok.sessions(NOW_MS)[0].activity, Activity::Files);
        // The log is replaced by another one.
        home.events(
            &folder,
            &[
                ("turn_started", 1, ""),
                ("tool_started", 2, r#","tool_name":"write""#),
            ],
            2,
        );
        let session = grok.sessions(ms(5)).remove(0);
        assert_eq!(session.activity, Activity::Files);
        assert_eq!(
            kinds(&session.steps),
            [(StepKind::GotMessage, 1), (StepKind::ChangedFile, 1)]
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        let outside = home.dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();

        // A linked events file is not opened.
        let folder = home.used(&id(0));
        let real_events = outside.join("events.jsonl");
        fs::write(&real_events, line("turn_started", 0, "") + "\n").unwrap();
        fs::remove_file(folder.join("events.jsonl")).unwrap();
        symlink(&real_events, folder.join("events.jsonl")).unwrap();
        touch(&folder.join("updates.jsonl"), 0);

        // A linked session folder is not a session folder.
        let real_session = outside.join(id(1));
        fs::create_dir_all(&real_session).unwrap();
        fs::write(real_session.join("updates.jsonl"), "").unwrap();
        fs::write(
            real_session.join("events.jsonl"),
            line("turn_started", 0, "") + "\n",
        )
        .unwrap();
        symlink(
            &real_session,
            home.sessions()
                .join(home.encoded("/home/x/demo"))
                .join(id(1)),
        )
        .unwrap();

        // A linked updates file does not make a session used.
        let pending = home.session(&id(2));
        let real_updates = outside.join("updates.jsonl");
        fs::write(&real_updates, "").unwrap();
        symlink(&real_updates, pending.join("updates.jsonl")).unwrap();

        // A linked project folder is not listed.
        symlink(
            &outside,
            home.sessions().join(home.encoded("/home/z/linked")),
        )
        .unwrap();

        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        // The linked events file is there but cannot be read.
        assert_eq!(grok.problems(), [UNREADABLE]);
    }

    #[test]
    fn nothing_is_written() {
        let home = Home::new();
        let a = home.used(&id(0));
        home.events(&a, &[("turn_started", 0, "")], 0);
        let before = snapshot(&home.sessions());
        let mut grok = home.grok();
        // Over scans and full scans.
        for at in [NOW_MS, ms(5), ms(5 * 60), ms(5 * 60 + 1)] {
            assert_eq!(ids(&grok.sessions(at)), [id(0)]);
        }
        assert_eq!(snapshot(&home.sessions()), before);
    }

    /// Every file under `root`, with its bytes, sorted by name.
    fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if entry.file_type().unwrap().is_dir() {
                    stack.push(path);
                } else {
                    let name = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned();
                    files.push((name, fs::read(&path).unwrap()));
                }
            }
        }
        files.sort();
        files
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn a_big_case_is_fast() {
        use std::time::Instant;
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join(".grok/sessions");
        let project = sessions.join("%2Fhome%2Fx%2Fdemo");
        fs::create_dir_all(&project).unwrap();
        // Five thousand empty session folders...
        for n in 0..5000 {
            let folder = project.join(format!("{n:08}-0000-4000-8000-000000000000"));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("events.jsonl"), "").unwrap();
        }
        // ...and three that are used, with long logs.
        for n in 0..3 {
            let folder = project.join(format!("f{:07}-0000-4000-8000-000000000000", n));
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("updates.jsonl"), "").unwrap();
            let mut text = line("turn_started", -60, "") + "\n";
            // A long session has tens of thousands of phase changes.
            for _ in 0..20_000 {
                text.push_str(&line("phase_changed", -30, ""));
                text.push('\n');
            }
            let events = folder.join("events.jsonl");
            fs::write(&events, text).unwrap();
            touch(&events, 0);
            touch(&folder.join("updates.jsonl"), 0);
        }
        let mut grok = Grok::new(sessions);
        // The first call does the work of finding the sessions.
        let started = Instant::now();
        let sessions = grok.sessions(NOW_MS);
        let first = started.elapsed();
        assert_eq!(sessions.len(), 3);
        assert!(first < Duration::from_millis(500), "first {first:?}");
        // Calls in between take well under five milliseconds.
        let mut slowest = Duration::default();
        for at in [ms(1), ms(2), ms(3), ms(4), ms(5)] {
            let started = Instant::now();
            let sessions = grok.sessions(at);
            let elapsed = started.elapsed();
            assert_eq!(sessions.len(), 3);
            assert!(elapsed < Duration::from_millis(5), "at {at}: {elapsed:?}");
            slowest = slowest.max(elapsed);
        }
        // The full scan checks everything once more, every pending folder
        // included; it does the work of the first call.
        let started = Instant::now();
        let sessions = grok.sessions(NOW_MS + 5 * 60 * 1000);
        let full = started.elapsed();
        assert_eq!(sessions.len(), 3);
        assert!(full < Duration::from_millis(500), "full {full:?}");
        eprintln!(
            "big case: first {first:?}, slowest between-call {slowest:?}, full scan {full:?}"
        );
    }

    #[test]
    fn a_missing_folder_is_no_problem() {
        let dir = tempfile::tempdir().unwrap();
        let mut grok = Grok::new(dir.path().join(".grok/sessions"));
        assert!(grok.sessions(NOW_MS).is_empty());
        assert!(grok.problems().is_empty());
    }

    #[test]
    fn a_used_session_is_shown() {
        let home = Home::new();
        let folder = home.used("aaaaaaaa-0000-4000-8000-000000000001");
        home.events(
            &folder,
            &[("turn_started", -60, ""), ("phase_changed", -30, "")],
            0,
        );
        let mut grok = home.grok();
        let sessions = grok.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["aaaaaaaa-0000-4000-8000-000000000001"]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ms(-60));
        assert_eq!(sessions[0].seen_ms, ms(-30));
        assert!(sessions[0].helpers.is_empty());
        assert!(grok.problems().is_empty());
    }

    #[test]
    fn an_empty_session_is_never_shown_and_never_opened() {
        let home = Home::new();
        let folder = home.session("aaaaaaaa-0000-4000-8000-000000000001");
        // It has events, but no turn and no updates file.
        home.events(&folder, &[("phase_changed", -60, "")], 0);
        let mut grok = home.grok();
        assert!(grok.sessions(NOW_MS).is_empty());
        assert!(grok.problems().is_empty());
        // Its files were never opened: no tail was made for it.
        assert!(grok.sessions.values().all(|session| session.tail.is_none()));
        assert_eq!(grok.pending.len(), 1);
        // It stays empty for a while.
        assert!(grok.sessions(ms(4000)).is_empty());
    }

    #[test]
    fn a_line_is_read_without_its_other_text() {
        // Only the four fields count; the rest of the line is skipped while
        // parsing and never stored.
        let line = format!(
            r#"{{"type":"turn_started","ts":"2026-12-25T12:00:00.123Z",
                "message":"{MARKER}","cwd":"/{MARKER}"}}"#
        );
        let event = parse(line.as_bytes()).expect("a record");
        assert_eq!(event.kind, EventKind::TurnStarted);
        assert_eq!(event.at_ms, Some(NOW_MS + 123));
        assert_eq!(event.tool, Tool::default());
        assert!(!event.completed);

        // A tool line carries its tool and the outcome of a turn.
        let line = format!(
            r#"{{"type":"turn_ended","ts":"2026-12-25T11:59:00.000Z",
                "tool_name":"read_file","outcome":"completed","text":"{MARKER}"}}"#
        );
        let event = parse(line.as_bytes()).expect("a record");
        assert_eq!(event.kind, EventKind::TurnEnded);
        assert_eq!(event.at_ms, Some(NOW_MS - 60_000));
        assert_eq!(
            (event.tool.activity, event.tool.step),
            (Activity::Files, StepKind::ReadFile)
        );
        assert!(event.completed);

        // Missing fields give the defaults; unknown types are ignored.
        let event = parse(r#"{"type":"something_else"}"#.as_bytes()).expect("a record");
        assert_eq!(event.kind, EventKind::Other);
        assert_eq!(event.at_ms, None);

        // Not of the expected form: no record, or no string as the type.
        for broken in [
            "not json",
            "",
            "null",
            "5",
            r#"{"message": 1}"#,
            r#"{"type": 5}"#,
            r#"{"type": null}"#,
            r#"{"type": ["turn_started"]}"#,
        ] {
            assert!(parse(broken.as_bytes()).is_none(), "{broken}");
        }
    }

    #[test]
    fn parses_the_one_time_format() {
        assert_eq!(parse_time("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_time("2026-12-25T12:00:00.000Z"), Some(NOW_MS));
        assert_eq!(
            parse_time("2028-02-29T23:59:59.987Z"),
            Some(1_835_481_599_987)
        );
        for bad in [
            "",
            "2026-12-25T12:00:00Z",
            "2026-12-25T12:00:00.000+",
            "2026-02-29T12:00:00.000Z",
            "2026-13-01T12:00:00.000Z",
            "2026-00-01T12:00:00.000Z",
            "2026-12-00T12:00:00.000Z",
            "2026-12-25T24:00:00.000Z",
            "2026-12-25T12:60:00.000Z",
            "1969-12-31T12:00:00.000Z",
            "2026-12-25T12:00:0é.00Z",
            "+026-12-25T12:00:00.000Z",
        ] {
            assert_eq!(parse_time(bad), None, "{bad}");
        }
    }

    /// The time in milliseconds, `seconds` from the fixed now.
    fn ms(seconds: i64) -> u64 {
        NOW_MS.checked_add_signed(seconds * 1000).unwrap()
    }

    /// The log's own way of writing a time on the test day.
    fn stamp(seconds: i64) -> String {
        let of_day = 12 * 3600 + seconds;
        assert!((0..86400).contains(&of_day));
        let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
        format!("2026-12-25T{hour:02}:{minute:02}:{second:02}.000Z")
    }

    /// One line of `events.jsonl` of the type `kind`, at `seconds` from now,
    /// with `extra` fields.
    fn line(kind: &str, seconds: i64, extra: &str) -> String {
        format!(r#"{{"type":"{kind}","ts":"{}"{extra}}}"#, stamp(seconds))
    }

    fn kinds(steps: &[Step]) -> Vec<(StepKind, u32)> {
        steps.iter().map(|step| (step.kind, step.count)).collect()
    }

    #[test]
    fn the_events_say_what_the_session_does() {
        let mut progress = Progress::new(NOW_MS);
        // A turn starts: the user's message, then thinking.
        progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
        assert_eq!(progress.seen_ms, ms(-60));
        assert!(progress.has_message);
        assert_eq!(kinds(&progress.steps), [(StepKind::GotMessage, 1)]);

        // A phase change is a record, but no step.
        progress.add_line(line("phase_changed", -50, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60), "thinking began with the turn");
        assert_eq!(progress.seen_ms, ms(-50));
        assert_eq!(kinds(&progress.steps), [(StepKind::GotMessage, 1)]);

        // A tool runs: its activity and its step, since it started.
        let read = r#","tool_name":"read_file""#;
        progress.add_line(line("tool_started", -40, read).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Files);
        assert_eq!(progress.since_ms, ms(-40));
        assert_eq!(progress.seen_ms, ms(-40));
        assert_eq!(
            kinds(&progress.steps),
            [(StepKind::GotMessage, 1), (StepKind::ReadFile, 1)]
        );

        // It finishes: back to thinking, no new step.
        progress.add_line(line("tool_completed", -30, read).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
        assert_eq!(progress.seen_ms, ms(-30));
        assert_eq!(
            kinds(&progress.steps),
            [(StepKind::GotMessage, 1), (StepKind::ReadFile, 1)]
        );
    }

    #[test]
    fn several_tools_run_at_once() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
        let command = r#","tool_name":"run_terminal_command""#;
        let read = r#","tool_name":"read_file""#;
        let write = r#","tool_name":"write""#;
        progress.add_line(line("tool_started", -50, command).as_bytes(), NOW_MS);
        progress.add_line(line("tool_started", -40, read).as_bytes(), NOW_MS);
        // The newest tool that runs decides.
        assert_eq!(progress.activity, Activity::Files);
        assert_eq!(progress.since_ms, ms(-40));
        // One finishes: the other still runs.
        progress.add_line(line("tool_completed", -30, read).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Command);
        assert_eq!(progress.since_ms, ms(-50));
        // Two tools of the same name: one completion leaves one running.
        progress.add_line(line("tool_started", -20, write).as_bytes(), NOW_MS);
        progress.add_line(line("tool_started", -10, write).as_bytes(), NOW_MS);
        progress.add_line(line("tool_completed", -5, write).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Files, "one write still runs");
        // A completion of a tool that does not run changes nothing.
        progress.add_line(
            line("tool_completed", -1, r#","tool_name":"grep""#).as_bytes(),
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Files);
        // All finish: thinking again.
        progress.add_line(line("tool_completed", 0, write).as_bytes(), NOW_MS);
        progress.add_line(line("tool_completed", 0, command).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
    }

    #[test]
    fn a_permission_is_asked_and_resolved() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
        let command = r#","tool_name":"run_terminal_command""#;
        progress.add_line(line("tool_started", -50, command).as_bytes(), NOW_MS);
        // The user is asked: waiting, since the question.
        progress.add_line(line("permission_requested", -40, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Waiting);
        assert_eq!(progress.since_ms, ms(-40));
        assert_eq!(progress.seen_ms, ms(-40));
        // A phase change meanwhile does not change what is shown.
        progress.add_line(line("phase_changed", -35, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Waiting);
        assert_eq!(progress.since_ms, ms(-40));
        // Resolved: the tool goes on, since it started.
        progress.add_line(line("permission_resolved", -30, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Command);
        assert_eq!(progress.since_ms, ms(-50));
        assert_eq!(progress.seen_ms, ms(-30));
        // It finishes.
        progress.add_line(line("tool_completed", -20, command).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
    }

    #[test]
    fn the_end_of_a_turn_is_waiting() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
        let read = r#","tool_name":"read_file""#;
        progress.add_line(line("tool_started", -50, read).as_bytes(), NOW_MS);
        // The turn ends: nothing runs any more, waiting for the user.
        progress.add_line(
            line("turn_ended", -40, r#","outcome":"interrupted""#).as_bytes(),
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Waiting);
        assert_eq!(progress.since_ms, ms(-40));
        assert_eq!(progress.seen_ms, ms(-40));
        assert_eq!(
            kinds(&progress.steps),
            [(StepKind::GotMessage, 1), (StepKind::ReadFile, 1)]
        );
        // A turn that ended completed adds the Finished step.
        progress.add_line(
            line("turn_ended", -30, r#","outcome":"completed""#).as_bytes(),
            NOW_MS,
        );
        assert_eq!(
            kinds(&progress.steps),
            [
                (StepKind::GotMessage, 1),
                (StepKind::ReadFile, 1),
                (StepKind::Finished, 1)
            ]
        );
        // A new turn starts over: a tool of the last one does not run on.
        progress.add_line(line("tool_started", -20, read).as_bytes(), NOW_MS);
        progress.add_line(line("turn_started", -10, "").as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-10));
        progress.add_line(line("tool_completed", -5, read).as_bytes(), NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
    }

    #[test]
    fn unknown_and_damaged_records_are_skipped() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
        // A type that says nothing: ignored, not even a record.
        progress.add_line(line("some_new_type", -50, r#","x":1"#).as_bytes(), NOW_MS);
        assert_eq!(progress.seen_ms, ms(-60));
        // A damaged record: skipped.
        progress.add_line(b"not json", NOW_MS);
        assert_eq!(progress.seen_ms, ms(-60));
        // A record dated more than a minute ahead does not count.
        progress.add_line(line("phase_changed", 120, "").as_bytes(), NOW_MS);
        assert_eq!(progress.seen_ms, ms(-60));
        // One within a minute ahead counts.
        progress.add_line(line("phase_changed", 30, "").as_bytes(), NOW_MS);
        assert_eq!(progress.seen_ms, ms(30));
        // A record without a usable time does not count.
        progress.add_line(
            r#"{"type":"turn_ended","outcome":"completed"}"#.as_bytes(),
            NOW_MS,
        );
        assert_eq!(progress.seen_ms, ms(30));
        assert_eq!(kinds(&progress.steps), [(StepKind::GotMessage, 1)]);
        assert!(progress.saw_form);
    }

    #[test]
    fn nothing_of_the_expected_form_is_remembered() {
        let mut progress = Progress::new(NOW_MS);
        assert!(!progress.saw_line);
        progress.add_line(b"not json", NOW_MS);
        assert!(progress.saw_line, "a line was read");
        assert!(!progress.saw_form, "but none of the expected form");
        progress.add_line(line("phase_changed", 0, "").as_bytes(), NOW_MS);
        assert!(progress.saw_form);
    }

    #[test]
    fn every_tool_has_its_kind() {
        use Activity::*;
        use StepKind::*;
        let table = [
            ("run_terminal_command", Command, RanCommand),
            ("monitor", Command, RanCommand),
            ("get_command_or_subagent_output", Command, RanCommand),
            ("kill_command_or_subagent", Command, RanCommand),
            ("read_file", Files, ReadFile),
            ("search_replace", Files, ChangedFile),
            ("write", Files, ChangedFile),
            ("grep", Files, SearchedFiles),
            ("list_dir", Files, SearchedFiles),
            ("web_search", Online(OnlineKind::Search), SearchedWeb),
            ("web_fetch", Online(OnlineKind::Page), ReadPage),
            ("browser_use", Online(OnlineKind::Browser), UsedBrowser),
            ("my_browser_tool", Online(OnlineKind::Browser), UsedBrowser),
            ("browser__deep", Online(OnlineKind::Browser), UsedBrowser),
            ("use_tool", Online(OnlineKind::App), UsedApp),
            ("mcp__mail__send", Online(OnlineKind::App), UsedApp),
            ("spawn_subagent", Thinking, StartedHelper),
            ("ask_user_question", Waiting, AskedYou),
            ("exit_plan_mode", Waiting, AskedYou),
            ("weird_tool", Thinking, Other),
        ];
        for (name, activity, step) in table {
            let mut progress = Progress::new(NOW_MS);
            progress.add_line(line("turn_started", -60, "").as_bytes(), NOW_MS);
            let tool = line("tool_started", -50, &format!(r#","tool_name":"{name}""#));
            progress.add_line(tool.as_bytes(), NOW_MS);
            assert_eq!(progress.activity, activity, "{name}");
            // Since the tool started, unless the session was already doing
            // that: a Thinking tool leaves the thinking since alone.
            let since = if activity == Activity::Thinking {
                ms(-60)
            } else {
                ms(-50)
            };
            assert_eq!(progress.since_ms, since, "{name}");
            assert_eq!(
                kinds(&progress.steps),
                [(StepKind::GotMessage, 1), (step, 1)],
                "{name}"
            );
        }
    }
}
