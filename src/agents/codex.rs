//! Reads what Codex sessions are doing, from the rollout files in its
//! sessions folder.
//!
//! Each session has one file,
//! `~/.codex/sessions/<year>/<month>/<day>/rollout-<time>-<id>.jsonl`, one
//! JSON object a line; a resumed session goes on in its old file. Year,
//! month and day are folders of their own, named by 4, 2 and 2 digits. The
//! files hold prompts, commands and file contents. Only the fields the task
//! lists are read, and each line is reduced to a kind, a time or a hash while
//! it is parsed, so no text of it reaches this code. The one user text is the
//! last folder name of the session's `cwd`, its project.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use super::Agent;
use super::tail::{LogTail, first_lines, open_plain};
use crate::model::{
    Activity, AgentKind, Helper, HelperKind, OnlineKind, Session, SessionKey, Step, StepKind,
};

/// How often the kept files and the newest day folders are looked at.
const SCAN_EVERY_MS: u64 = 5 * 1000;
/// How often everything is listed once more.
const FULL_SCAN_EVERY_MS: u64 = 5 * 60 * 1000;
/// The newest day folders that a light scan lists again.
const NEWEST_DAYS: usize = 3;
/// How much of the end of a rollout file decides what a session does.
const TAIL_BYTES: u64 = 512 * 1024;
/// The largest part read from the end when the tail holds no whole record:
/// the part doubles, up to this, until a record that counts is found.
const DEEP_TAIL_MAX: u64 = 8 * 1024 * 1024;
/// How much of the start of a rollout file is searched for its first line.
/// A `session_meta` line can be over 64 KB, and a line LogTail keeps can be
/// four megabytes.
const HEAD_BYTES: u64 = 4 * 1024 * 1024;

const MINUTE_MS: u64 = 60 * 1000;
/// A session leaves the view when its newest record is this old.
const SESSION_QUIET_MS: u64 = 30 * MINUTE_MS;
/// The same while a tool runs or the session waits for the user.
const TOOL_QUIET_MS: u64 = 120 * MINUTE_MS;
/// A helper leaves the view when its newest record is this old.
const HELPER_QUIET_MS: u64 = 10 * MINUTE_MS;
/// A record dated further ahead than this does not count.
const FUTURE_MS: u64 = MINUTE_MS;

/// The collector shows only some of these.
const MAX_LISTED: usize = 32;
/// Helpers over all sessions together. The collector shows only some of these.
const MAX_HELPERS_LISTED: usize = 32;
const MAX_STEPS: usize = 8;
/// Only a broken log has more tools running at once.
const MAX_RUNNING: usize = 64;

/// The problem reported when the sessions cannot be read.
const UNREADABLE: &str = "Codex's sessions could not be read.";

/// The sessions of Codex, from the rollout files in its sessions folder.
pub struct Codex {
    /// `~/.codex/sessions`, normally given by the caller; it holds a year
    /// folder, a month folder and a day folder for every day.
    sessions_dir: PathBuf,
    /// The folder that holds `.codex`.
    home: Option<PathBuf>,
    unreadable: bool,
    /// The last light and the last full scan.
    scanned_ms: Option<u64>,
    full_ms: Option<u64>,
    /// The rollout files that are kept, by the ID in their name.
    logs: BTreeMap<String, Log>,
    /// The parent of every helper session the kept files describe, by helper
    /// ID, shown or not. Its commands can still run.
    parents: HashMap<String, String>,
}

impl Codex {
    /// Reads sessions from `sessions_dir`, normally `~/.codex/sessions`.
    pub fn new(sessions_dir: PathBuf) -> Self {
        // The user's home is the folder that holds `.codex`.
        let home = sessions_dir
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Codex {
            sessions_dir,
            home,
            unreadable: false,
            scanned_ms: None,
            full_ms: None,
            logs: BTreeMap::new(),
            parents: HashMap::new(),
        }
    }

    /// Drops everything that was found.
    fn forget(&mut self) {
        self.scanned_ms = None;
        self.full_ms = None;
        self.logs.clear();
        self.parents.clear();
    }

    /// Lists every year, month and day folder and every file in them, and
    /// keeps the files that changed within the two hours. Folders of
    /// another name and links are not followed.
    fn full_scan(&mut self, now_ms: u64) {
        let Codex {
            sessions_dir,
            unreadable,
            logs,
            home,
            ..
        } = self;
        // The files that are kept, by session ID: a file that is gone or too
        // old loses its log below.
        let mut found: BTreeMap<String, (PathBuf, u64)> = BTreeMap::new();
        for year in folder_names(sessions_dir, 4, unreadable) {
            let year_folder = sessions_dir.join(&year);
            for month in folder_names(&year_folder, 2, unreadable) {
                let month_folder = year_folder.join(&month);
                for day in folder_names(&month_folder, 2, unreadable) {
                    let Some(entries) = list(&month_folder.join(&day)) else {
                        *unreadable = true;
                        continue;
                    };
                    keep_fresh(&entries, now_ms, &mut found);
                }
            }
        }
        logs.retain(|id, log| found.get(id).is_none_or(|(path, ..)| path == &log.path));
        for (id, (path, changed_ms)) in found {
            logs.entry(id).or_insert_with(|| Log::new(path, changed_ms));
        }
        for log in logs.values_mut() {
            if read(log, home.as_deref(), now_ms) {
                *unreadable = true;
            }
        }
    }

    /// Looks at the times of the kept files and lists the three newest day
    /// folders again, for files that appeared in them. A day folder that
    /// is new since the last scan is found too, just after midnight and at
    /// the turn of a month or of a year: the newest year and its newest
    /// month are listed again, and the month before while fewer than three
    /// days are found.
    fn light_scan(&mut self, now_ms: u64) {
        let Codex {
            sessions_dir,
            unreadable,
            logs,
            home,
            ..
        } = self;
        let mut gone: Vec<String> = Vec::new();
        for (id, log) in logs.iter_mut() {
            match plain_changed(&log.path) {
                Some(changed_ms) if now_ms.saturating_sub(changed_ms) <= TOOL_QUIET_MS => {
                    log.changed_ms = changed_ms;
                    if read(log, home.as_deref(), now_ms) {
                        *unreadable = true;
                    }
                }
                _ => gone.push(id.clone()),
            }
        }
        for id in gone {
            logs.remove(&id);
        }
        for day in newest_days(sessions_dir, unreadable) {
            let Some(entries) = list(&day) else {
                *unreadable = true;
                continue;
            };
            for entry in entries {
                let file_name = entry.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                let Some(id) = file_id(name) else {
                    continue;
                };
                if logs.contains_key(&id) {
                    continue;
                }
                let Some(changed_ms) = plain_changed(&entry.path()) else {
                    continue;
                };
                if now_ms.saturating_sub(changed_ms) > TOOL_QUIET_MS {
                    continue;
                }
                let mut log = Log::new(entry.path(), changed_ms);
                if read(&mut log, home.as_deref(), now_ms) {
                    *unreadable = true;
                }
                logs.insert(id, log);
            }
        }
    }

    /// What is shown at `now_ms`: the sessions with work, the newest ones,
    /// sorted by ID, and the helpers of the sessions shown, oldest first.
    /// The collector shows only some of them.
    fn shown(&mut self, now_ms: u64) -> Vec<Session> {
        let mut unrecognised = false;
        let mut candidates: Vec<(u64, String, Session)> = Vec::new();
        for log in self.logs.values() {
            let progress = &log.progress;
            if progress.saw_line && !progress.saw_form {
                // Nothing in the file has the expected form.
                unrecognised = true;
            }
            if progress.parent.is_some() || !progress.has_message {
                // A helper is shown with its parent; a session without a
                // user message has nothing to show.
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
            let id = log.id();
            candidates.push((
                progress.seen_ms,
                id.clone(),
                Session {
                    key: SessionKey {
                        agent: AgentKind::Codex,
                        id,
                    },
                    project: progress
                        .project
                        .clone()
                        .unwrap_or_else(|| "Project".to_string()),
                    activity: progress.activity,
                    since_ms: progress.since_ms,
                    seen_ms: progress.seen_ms,
                    steps: progress.steps.clone(),
                    helpers: Vec::new(),
                },
            ));
        }
        self.unreadable |= unrecognised;
        // The newest ones, then sorted by ID.
        candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        candidates.truncate(MAX_LISTED);
        candidates.sort_by(|a, b| a.1.cmp(&b.1));
        let mut sessions: Vec<Session> = candidates
            .into_iter()
            .map(|(_, _, session)| session)
            .collect();
        // The helpers of the sessions shown.
        let shown: HashSet<&str> = sessions
            .iter()
            .map(|session| session.key.id.as_str())
            .collect();
        let mut helpers: Vec<(u64, String, String, Helper)> = Vec::new();
        for log in self.logs.values() {
            let progress = &log.progress;
            let Some(parent) = progress.parent.as_deref() else {
                continue;
            };
            if !shown.contains(parent) {
                continue;
            }
            if now_ms.saturating_sub(progress.seen_ms) > HELPER_QUIET_MS {
                continue;
            }
            let id = log.id();
            helpers.push((
                progress.seen_ms,
                id.clone(),
                parent.to_string(),
                Helper {
                    id,
                    kind: HelperKind::General,
                    activity: progress.activity,
                    since_ms: progress.since_ms,
                    steps: progress.steps.clone(),
                },
            ));
        }
        // The newest stay. An ID begins with the time it was made, so they are
        // then listed oldest first.
        helpers.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        helpers.truncate(MAX_HELPERS_LISTED);
        helpers.sort_by(|a, b| a.1.cmp(&b.1));
        for (_, _, parent, helper) in helpers {
            if let Some(session) = sessions.iter_mut().find(|session| session.key.id == parent) {
                session.helpers.push(helper);
            }
        }
        sessions
    }

    /// Notes the parent of every helper session the kept files describe, by
    /// helper ID, shown or not: a helper that is not shown can still have
    /// commands running. Rebuilt when a scan really reads the files.
    fn note_parents(&mut self) {
        let mut parents = HashMap::new();
        for log in self.logs.values() {
            if let Some(parent) = log.progress.parent.as_deref() {
                parents.insert(log.id(), parent.to_string());
            }
        }
        self.parents = parents;
    }
}

/// One rollout file, as it is kept.
struct Log {
    path: PathBuf,
    /// The ID in the file name.
    name_id: String,
    tail: LogTail,
    /// The tail's restarts that `progress` belongs to.
    restarts: u32,
    /// When the file last changed, as at the listing.
    changed_ms: u64,
    /// Whether the head was searched for the session's meta.
    head_checked: bool,
    /// Whether the tail ever gave a whole line.
    tail_gave_line: bool,
    /// Whether the larger part from the end was read once.
    deep_read_done: bool,
    /// Whether that part held a record that counts.
    deep_read_found: bool,
    progress: Progress,
}

impl Log {
    fn new(path: PathBuf, changed_ms: u64) -> Self {
        let name_id = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(file_id)
            .unwrap_or_default();
        Log {
            tail: LogTail::open(path.clone(), TAIL_BYTES),
            path,
            name_id,
            restarts: 0,
            changed_ms,
            head_checked: false,
            tail_gave_line: false,
            deep_read_done: false,
            deep_read_found: false,
            progress: Progress::new(changed_ms),
        }
    }

    /// The session's ID: the one from `session_meta` when it could be read,
    /// else the one from the file name.
    fn id(&self) -> String {
        self.progress
            .meta_id
            .clone()
            .unwrap_or_else(|| self.name_id.clone())
    }
}

/// Reads what is new in a rollout file. Whether the file could not be read
/// is returned, without any of its text.
fn read(log: &mut Log, home: Option<&Path>, now_ms: u64) -> bool {
    let lines = match log.tail.new_lines() {
        Ok(lines) => lines,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // The file is gone; it is dropped at the next listing.
            return false;
        }
        Err(_) => return true,
    };
    if log.restarts != log.tail.restarts() {
        // The file was replaced: what was read before does not belong to it.
        log.restarts = log.tail.restarts();
        log.progress = Progress::new(log.changed_ms);
        log.head_checked = false;
        log.tail_gave_line = false;
        log.deep_read_done = false;
        log.deep_read_found = false;
    }
    if !log.head_checked && !log.tail.began_at_the_start() {
        // The session's meta is older than the tail. It is read first, so
        // that the newer lines below keep the newest time.
        log.head_checked = true;
        read_head(log, home, now_ms);
    }
    if !lines.is_empty() {
        log.tail_gave_line = true;
    }
    for line in &lines {
        log.progress.add_line(line, home, now_ms);
    }
    if lines.is_empty() && !log.tail.began_at_the_start() && !log.tail_gave_line {
        // The tail holds no whole record: its last line is longer than the
        // tail. Read a larger part from the end, once.
        if !log.deep_read_done {
            log.deep_read_done = true;
            if let Some(lines) = larger_tail(&log.path, now_ms) {
                log.deep_read_found = true;
                for line in &lines {
                    log.progress.add_line(line, home, now_ms);
                }
            }
        }
        if !log.deep_read_found {
            // Nothing of the file could be read, but it changed within the
            // quiet limit: the session is still shown, as Thinking, with
            // the file's time.
            log.progress.use_file_time(log.changed_ms);
        }
    }
    false
}

/// Reads the first line of a rollout file, for the session's meta. A line
/// that is too long or damaged is skipped: the ID from the file name and
/// "Project" then stand for it.
fn read_head(log: &mut Log, home: Option<&Path>, now_ms: u64) {
    let Ok(lines) = first_lines(&log.path, HEAD_BYTES) else {
        return;
    };
    // The meta is the first line.
    let Some(line) = lines.first() else {
        return;
    };
    log.progress.add_line(line, home, now_ms);
}

/// Reads a larger part from the end of a rollout file whose tail holds no
/// whole record, because its last line is longer than the tail. The part
/// doubles, up to 8 MB, until a record that counts is found; the whole
/// lines of that part are returned, oldest first. `None` when no part holds
/// a record that counts.
fn larger_tail(path: &Path, now_ms: u64) -> Option<Vec<Vec<u8>>> {
    let mut size = TAIL_BYTES * 2;
    loop {
        if let Ok(lines) = last_lines(path, size)
            && lines.iter().any(|line| counts(line, now_ms))
        {
            return Some(lines);
        }
        if size >= DEEP_TAIL_MAX {
            return None;
        }
        size *= 2;
    }
}

/// Whether a line is a record that counts: one of the expected form with a
/// usable time, as in `Progress::add_line`.
fn counts(line: &[u8], now_ms: u64) -> bool {
    parse(line, None).is_some_and(|record| {
        record
            .at_ms
            .is_some_and(|at| at <= now_ms.saturating_add(FUTURE_MS))
    })
}

/// The whole lines of the last `size` bytes of a file. The line that may be
/// cut at the start of the part, and the unfinished line at its end, are
/// not returned.
fn last_lines(path: &Path, size: u64) -> io::Result<Vec<Vec<u8>>> {
    let (mut file, opened) = open_plain(path)?;
    let len = opened.len();
    let whole = len <= size;
    // Begin one byte early, as the LogTail does: if that is a line end, no
    // line is cut.
    let start = if whole { 0 } else { len - size - 1 };
    file.seek(io::SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    file.take(len - start).read_to_end(&mut buf)?;
    let mut lines: Vec<Vec<u8>> = buf.split(|&byte| byte == b'\n').map(Vec::from).collect();
    // The last piece is the unfinished line, or nothing after the last end.
    lines.pop();
    if !whole && !lines.is_empty() {
        // The first piece may be cut.
        lines.remove(0);
    }
    Ok(lines)
}

/// The entries of a folder. `None` when it could not be read.
fn list(folder: &Path) -> Option<Vec<fs::DirEntry>> {
    match fs::read_dir(folder) {
        Ok(entries) => Some(entries.flatten().collect()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

/// Whether an entry is a folder itself, not a link to one.
fn is_folder(entry: &fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

/// The names of the folders of `folder` that are folders themselves, not
/// links, and named by `digits` digits and nothing else, sorted by name:
/// year, month and day folders. Folders of another name are not followed.
/// Names of the same length of digits sort by time.
fn folder_names(folder: &Path, digits: usize, unreadable: &mut bool) -> Vec<String> {
    let Some(entries) = list(folder) else {
        *unreadable = true;
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .iter()
        .filter(|entry| is_folder(entry))
        .filter_map(|entry| entry.file_name().to_str().map(String::from))
        .filter(|name| name.len() == digits && name.bytes().all(|byte| byte.is_ascii_digit()))
        .collect();
    names.sort();
    names
}

/// The paths of the three newest day folders over all years and months:
/// the newest year, its newest month, and the days in it; the month
/// before, while fewer than three days are found. A day folder that is
/// new since the last scan is among them, at the turn of a month or of
/// the year. Newest first.
fn newest_days(sessions_dir: &Path, unreadable: &mut bool) -> Vec<PathBuf> {
    let mut days: Vec<PathBuf> = Vec::new();
    for year in folder_names(sessions_dir, 4, unreadable).into_iter().rev() {
        let months = folder_names(&sessions_dir.join(&year), 2, unreadable);
        for month in months.into_iter().rev() {
            let month_folder = sessions_dir.join(&year).join(&month);
            let day_names = folder_names(&month_folder, 2, unreadable);
            for day in day_names.into_iter().rev() {
                days.push(month_folder.join(day));
                if days.len() >= NEWEST_DAYS {
                    return days;
                }
            }
        }
    }
    days
}

/// Adds the fresh rollout files of `entries` to `found`, by the session ID
/// in their name: the file must have changed within the quiet limit. A
/// name that is not `rollout-<time>-<id>.jsonl`, like an older log ending
/// in `.jsonl.zst`, gives no ID and is skipped. The same session in two
/// folders is kept once, with the newer file of the two.
fn keep_fresh(entries: &[fs::DirEntry], now_ms: u64, found: &mut BTreeMap<String, (PathBuf, u64)>) {
    for entry in entries {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(id) = file_id(name) else {
            continue;
        };
        let Some(changed_ms) = plain_changed(&entry.path()) else {
            continue;
        };
        if now_ms.saturating_sub(changed_ms) > TOOL_QUIET_MS {
            continue;
        }
        let path = entry.path();
        let better = match found.get(&id) {
            Some((_, known)) => *known >= changed_ms,
            None => false,
        };
        if !better {
            found.insert(id, (path, changed_ms));
        }
    }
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

/// What a session's records say so far.
struct Progress {
    activity: Activity,
    since_ms: u64,
    /// Whether `since_ms` is when something happened, not a stand-in.
    since_known: bool,
    /// The time of the newest record that counts.
    seen_ms: u64,
    steps: Vec<Step>,
    /// Tools that have started and not returned, oldest first.
    running: Vec<Running>,
    /// What the session does when no tool runs: after `task_started`,
    /// Thinking; after `task_complete` or `turn_aborted`, Waiting — until a
    /// tool, its output or an item shows the task runs on.
    idle: Activity,
    idle_since: u64,
    /// The session has had a user message: a `task_started`, a UserMessage,
    /// a `task_complete`, a `turn_aborted`, an `item_completed`, a tool call
    /// or a tool output was seen.
    has_message: bool,
    /// A line of the rollout file was read.
    saw_line: bool,
    /// A line of the expected form was read.
    saw_form: bool,
    /// The session ID from `session_meta`, when it could be read.
    meta_id: Option<String>,
    /// The project name from `session_meta`, when it could be read.
    project: Option<String>,
    /// The ID of the session that started this one, when it is a helper.
    parent: Option<String>,
}

/// A tool that has started and not returned.
struct Running {
    /// The hash of the call's `call_id`.
    call: u64,
    activity: Activity,
    at_ms: u64,
}

impl Progress {
    /// Nothing is known yet, except that the file last changed at `at_ms`.
    fn new(at_ms: u64) -> Self {
        Progress {
            activity: Activity::Thinking,
            since_ms: at_ms,
            since_known: false,
            seen_ms: at_ms,
            steps: Vec::new(),
            running: Vec::new(),
            idle: Activity::Thinking,
            idle_since: at_ms,
            has_message: false,
            saw_line: false,
            saw_form: false,
            meta_id: None,
            project: None,
            parent: None,
        }
    }

    /// Reads one line of a rollout file.
    fn add_line(&mut self, line: &[u8], home: Option<&Path>, now_ms: u64) {
        self.saw_line = true;
        let Some(record) = parse(line, home) else {
            // A damaged record is skipped.
            return;
        };
        self.saw_form = true;
        let Some(at_ms) = record
            .at_ms
            .filter(|at| *at <= now_ms.saturating_add(FUTURE_MS))
        else {
            // A record without a usable time, or dated too far ahead, does
            // not count.
            return;
        };
        self.follow(&record, at_ms);
        self.seen_ms = at_ms;
        self.settle();
    }

    fn follow(&mut self, record: &Record, at_ms: u64) {
        match &record.event {
            Event::Meta(meta) => {
                if meta.id.is_some() {
                    self.meta_id = meta.id.clone();
                }
                if meta.project.is_some() {
                    self.project = meta.project.clone();
                }
                if meta.parent.is_some() {
                    self.parent = meta.parent.clone();
                }
            }
            Event::TaskStarted => {
                // A new task clears what ran before it.
                self.running.clear();
                self.has_message = true;
                self.idle = Activity::Thinking;
                self.idle_since = at_ms;
            }
            Event::TaskComplete => {
                self.running.clear();
                self.has_message = true;
                self.idle = Activity::Waiting;
                self.idle_since = at_ms;
                self.add_step(StepKind::Finished, at_ms);
            }
            Event::TurnAborted => {
                self.running.clear();
                self.has_message = true;
                self.idle = Activity::Waiting;
                self.idle_since = at_ms;
            }
            Event::Item(item) => {
                // Any item of a task proves the user message, and the task
                // runs on.
                self.has_message = true;
                self.runs_on(at_ms);
                if let Some(step) = item.step {
                    self.add_step(step, at_ms);
                }
            }
            Event::Call(call) => {
                self.has_message = true;
                self.runs_on(at_ms);
                if self.running.len() == MAX_RUNNING {
                    self.running.remove(0);
                }
                self.running.push(Running {
                    call: call.call,
                    activity: call.activity,
                    at_ms,
                });
            }
            Event::Output(output) => {
                self.has_message = true;
                self.runs_on(at_ms);
                if let Some(at) = self
                    .running
                    .iter()
                    .position(|tool| tool.call == output.call)
                {
                    self.running.remove(at);
                }
            }
            Event::Other => {}
        }
    }

    /// A tool, its output or an item arrived: the task runs on, so a task
    /// that seemed to end is not Waiting any more.
    fn runs_on(&mut self, at_ms: u64) {
        if self.idle == Activity::Waiting {
            self.idle = Activity::Thinking;
            self.idle_since = at_ms;
        }
    }

    /// Nothing of the file could be read, but it changed within the quiet
    /// limit: the session is still shown, as Thinking, with the file's time
    /// as its newest record.
    fn use_file_time(&mut self, file_ms: u64) {
        self.activity = Activity::Thinking;
        self.since_ms = file_ms;
        self.since_known = true;
        self.seen_ms = file_ms;
        self.has_message = true;
    }

    /// What the session does now: the newest tool that runs, else what the
    /// last task left it doing.
    fn settle(&mut self) {
        let (activity, began_ms) = match self.running.last() {
            Some(tool) => (tool.activity, tool.at_ms),
            None => (self.idle, self.idle_since),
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

impl Agent for Codex {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
    }

    fn host_programs(&self) -> &'static [&'static str] {
        &["codex"]
    }

    fn shares_programs(&self) -> bool {
        true
    }

    fn sessions(&mut self, now_ms: u64) -> Vec<Session> {
        self.unreadable = false;
        match fs::symlink_metadata(&self.sessions_dir) {
            Err(_) => {
                // Codex is not installed.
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
            self.note_parents();
        } else if scan_due {
            self.light_scan(now_ms);
            self.scanned_ms = Some(now_ms);
            self.note_parents();
        }
        self.shown(now_ms)
    }

    fn parent_of(&self, id: &str) -> Option<&str> {
        self.parents.get(id).map(String::as_str)
    }

    fn problems(&self) -> Vec<String> {
        self.unreadable
            .then(|| UNREADABLE.to_string())
            .into_iter()
            .collect()
    }
}

/// What one line of a rollout file says. The line is reduced to this while
/// it is parsed, so that no text of it reaches the code around; the only
/// things kept are the session's ID, its project name and the ID of the
/// session that started it.
#[derive(Debug)]
struct Record {
    /// The time of the record, if the line has a usable one.
    at_ms: Option<u64>,
    event: Event,
}

/// What a record says.
#[derive(Debug)]
enum Event {
    /// `session_meta`: the session's ID, project and parent.
    Meta(Meta),
    /// `task_started`: a task begins.
    TaskStarted,
    /// `task_complete`: the task ended well.
    TaskComplete,
    /// `turn_aborted`: the task ended badly.
    TurnAborted,
    /// `item_completed`: an item of the session finished.
    Item(Item),
    /// A tool call that has not returned yet.
    Call(Call),
    /// The output of a tool call.
    Output(Output),
    /// Of a type that says nothing about the session, but is a record.
    Other,
}

/// What a `session_meta` line says.
#[derive(Debug)]
struct Meta {
    /// The session's ID, if the line has one of the expected form.
    id: Option<String>,
    /// The project name of the folder the session was started in.
    project: Option<String>,
    /// The ID of the session that started this one, if it is a helper.
    parent: Option<String>,
}

/// What an item that completed says: a step, if its type has one. Any item
/// proves that the session has had a user message.
#[derive(Deserialize, Debug, Default)]
struct Item {
    #[serde(default, rename = "type", deserialize_with = "item_step")]
    step: Option<StepKind>,
}

/// A tool call.
#[derive(Debug)]
struct Call {
    /// The hash of the call's `call_id`.
    call: u64,
    activity: Activity,
}

/// The output of a tool call.
#[derive(Debug)]
struct Output {
    /// The hash of the call's `call_id`.
    call: u64,
}

/// Reads one line. `None` if it is not of the expected form; a damaged
/// record is skipped where it is read.
fn parse(line: &[u8], home: Option<&Path>) -> Option<Record> {
    #[derive(Deserialize)]
    struct Line {
        // Without a string of its own, a line is not of the expected form.
        #[serde(rename = "type", deserialize_with = "kind")]
        kind: Kind,
        #[serde(default, rename = "timestamp", deserialize_with = "time")]
        at_ms: Option<u64>,
        #[serde(default)]
        payload: Payload,
    }

    let line: Line = serde_json::from_slice(line).ok()?;
    let event = match line.kind {
        Kind::SessionMeta => Event::Meta(Meta {
            id: line.payload.id,
            project: line.payload.cwd.as_deref().map(|cwd| project_of(cwd, home)),
            parent: line.payload.parent,
        }),
        Kind::EventMsg => match line.payload.kind {
            PayloadKind::TaskStarted => Event::TaskStarted,
            PayloadKind::TaskComplete => Event::TaskComplete,
            PayloadKind::TurnAborted => Event::TurnAborted,
            PayloadKind::ItemCompleted => Event::Item(line.payload.item),
            // A payload of another kind says nothing here.
            _ => Event::Other,
        },
        Kind::ResponseItem => match line.payload.kind {
            PayloadKind::FunctionCall | PayloadKind::CustomToolCall => Event::Call(Call {
                call: line.payload.call,
                activity: line.payload.tool.activity,
            }),
            PayloadKind::FunctionCallOutput | PayloadKind::CustomToolCallOutput => {
                Event::Output(Output {
                    call: line.payload.call,
                })
            }
            // A payload of another kind says nothing here.
            _ => Event::Other,
        },
        Kind::Other => Event::Other,
    };
    Some(Record {
        at_ms: line.at_ms,
        event,
    })
}

/// The `type` of a record.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    SessionMeta,
    EventMsg,
    ResponseItem,
    Other,
}

/// The `type` of a record. Anything but a string is an error, which makes the
/// line a damaged record.
fn kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Kind, D::Error> {
    let text = <&str>::deserialize(deserializer)?;
    Ok(match text {
        "session_meta" => Kind::SessionMeta,
        "event_msg" => Kind::EventMsg,
        "response_item" => Kind::ResponseItem,
        _ => Kind::Other,
    })
}

/// The `type` of a record's payload.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum PayloadKind {
    TaskStarted,
    TaskComplete,
    TurnAborted,
    ItemCompleted,
    FunctionCall,
    CustomToolCall,
    FunctionCallOutput,
    CustomToolCallOutput,
    #[default]
    Other,
}

/// The fields read from a record's payload, by its type. The rest of the
/// payload is skipped while parsing and never stored.
#[derive(Deserialize)]
struct Payload {
    #[serde(default, rename = "type", deserialize_with = "payload_kind")]
    kind: PayloadKind,
    #[serde(default, rename = "id", deserialize_with = "id")]
    id: Option<String>,
    #[serde(default, rename = "cwd", deserialize_with = "folder")]
    cwd: Option<String>,
    #[serde(default, rename = "parent_thread_id", deserialize_with = "id")]
    parent: Option<String>,
    #[serde(default, rename = "call_id", deserialize_with = "hash")]
    call: u64,
    #[serde(default, rename = "name", deserialize_with = "tool")]
    tool: Tool,
    #[serde(default)]
    item: Item,
}

impl Default for Payload {
    fn default() -> Self {
        Payload {
            kind: PayloadKind::Other,
            id: None,
            cwd: None,
            parent: None,
            call: 0,
            tool: Tool::default(),
            item: Item { step: None },
        }
    }
}

/// The `type` of a payload.
fn payload_kind<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PayloadKind, D::Error> {
    let text = <&str>::deserialize(deserializer)?;
    Ok(match text {
        "task_started" => PayloadKind::TaskStarted,
        "task_complete" => PayloadKind::TaskComplete,
        "turn_aborted" => PayloadKind::TurnAborted,
        "item_completed" => PayloadKind::ItemCompleted,
        "function_call" => PayloadKind::FunctionCall,
        "custom_tool_call" => PayloadKind::CustomToolCall,
        "function_call_output" => PayloadKind::FunctionCallOutput,
        "custom_tool_call_output" => PayloadKind::CustomToolCallOutput,
        _ => PayloadKind::Other,
    })
}

/// What a tool counts as. Its name is reduced to this while the line is
/// parsed and is never kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Tool {
    activity: Activity,
}

impl Default for Tool {
    fn default() -> Self {
        Tool {
            activity: Activity::Thinking,
        }
    }
}

impl Tool {
    fn named(name: &str) -> Self {
        let activity = match name {
            "exec" | "exec_command" | "shell" | "local_shell" | "write_stdin" | "wait" | "js" => {
                Activity::Command
            }
            "apply_patch" | "view_image" => Activity::Files,
            "web_search" => Activity::Online(OnlineKind::Search),
            "request_user_input" | "request_user_input_async" => Activity::Waiting,
            _ if name.contains("browser") => Activity::Online(OnlineKind::Browser),
            _ if name.starts_with("mcp__") => Activity::Online(OnlineKind::App),
            _ => Activity::Thinking,
        };
        Tool { activity }
    }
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
    id: Option<String> = session_id;
    folder: Option<String> = |path| Some(path.to_string());
    hash: u64 = hash_of;
    tool: Tool = Tool::named;
}

/// The `type` of an item. Anything but a string is an error, which makes the
/// line a damaged record.
fn item_step<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<StepKind>, D::Error> {
    let text = <&str>::deserialize(deserializer)?;
    Ok(item_kind(text))
}

/// What an item of the type named says: a step, if its type has one.
fn item_kind(name: &str) -> Option<StepKind> {
    match name {
        "UserMessage" => Some(StepKind::GotMessage),
        "CommandExecution" => Some(StepKind::RanCommand),
        "FileChange" => Some(StepKind::ChangedFile),
        "ImageView" => Some(StepKind::ReadFile),
        "WebSearch" => Some(StepKind::SearchedWeb),
        "McpToolCall" | "DynamicToolCall" => Some(StepKind::UsedApp),
        "SubAgentActivity" => Some(StepKind::StartedHelper),
        "Reasoning" | "AgentMessage" | "ContextCompaction" => None,
        _ => Some(StepKind::Other),
    }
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

/// The session's ID if the text is one of the expected form, in lower case.
fn session_id(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let is_uuid = bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    is_uuid.then(|| text.to_ascii_lowercase())
}

/// The session's ID in a rollout file's name, if the name ends with one.
/// The name is `rollout-<time>-<id>.jsonl`.
fn file_id(name: &str) -> Option<String> {
    let stem = name.strip_suffix(".jsonl")?;
    let (head, id) = stem.split_at(stem.len().checked_sub(36)?);
    // The ID stands at the end of the name, behind a dash.
    (!head.is_empty() && head.ends_with('-'))
        .then(|| session_id(id))
        .flatten()
}

/// The project name: the last folder name of `cwd`. A session started in
/// the folder that holds `.codex` is in the user's home.
fn project_of(cwd: &str, home: Option<&Path>) -> String {
    let path = Path::new(cwd);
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

/// A hash of text that must not be kept, like the IDs of tool calls.
fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-12-25T12:00:00Z. Times in these tests are seconds from here.
    const NOW_MS: u64 = 1_798_200_000_000;
    const MARKER: &str = "MARKER-7f3a";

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

    #[test]
    fn the_agent_is_named() {
        let codex = Codex::new(PathBuf::new());
        assert_eq!(codex.kind(), AgentKind::Codex);
        assert_eq!(codex.host_programs(), &["codex"]);
    }

    #[test]
    fn a_line_is_read_without_its_other_text() {
        // Only the fields the task lists are read; the rest of the line is
        // skipped while parsing and never stored.
        let line = format!(
            r#"{{"timestamp":"2026-12-25T12:00:00.123Z","type":"event_msg",
                "payload":{{"type":"task_started","message":"{MARKER}"}}}}"#
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert_eq!(record.at_ms, Some(NOW_MS + 123));
        assert!(matches!(record.event, Event::TaskStarted));

        // A `session_meta` line gives the session's ID, its project and the
        // session that started it.
        let line = format!(
            r#"{{"timestamp":"{}","type":"session_meta",
                "payload":{{"id":"aaaaaaaa-0000-4000-8000-000000000001",
                    "cwd":"/home/x/demo","parent_thread_id":
                    "bbbbbbbb-0000-4000-8000-000000000002",
                    "instructions":"{MARKER}"}}}}"#,
            stamp(-60)
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert_eq!(record.at_ms, Some(ms(-60)));
        assert!(
            matches!(&record.event, Event::Meta(meta)
                if meta.id.as_deref() == Some("aaaaaaaa-0000-4000-8000-000000000001")
                    && meta.project.as_deref() == Some("demo")
                    && meta.parent.as_deref() == Some("bbbbbbbb-0000-4000-8000-000000000002")),
            "{record:?}"
        );

        // A tool call carries its hashed ID and its activity.
        let line = format!(
            r#"{{"timestamp":"{}","type":"response_item",
                "payload":{{"type":"function_call","call_id":"call-{MARKER}",
                    "name":"exec","arguments":"{MARKER}"}}}}"#,
            stamp(-50)
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert!(
            matches!(&record.event, Event::Call(call)
                if call.call == hash_of(&format!("call-{MARKER}"))
                    && call.activity == Activity::Command),
            "{record:?}"
        );

        // Its output carries the same hashed ID.
        let line = format!(
            r#"{{"timestamp":"{}","type":"response_item",
                "payload":{{"type":"function_call_output",
                    "call_id":"call-{MARKER}","output":"{MARKER}"}}}}"#,
            stamp(-40)
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert!(
            matches!(&record.event, Event::Output(output)
                if output.call == hash_of(&format!("call-{MARKER}"))),
            "{record:?}"
        );

        // An item that completed gives a step, if its type has one.
        let line = format!(
            r#"{{"timestamp":"{}","type":"event_msg",
                "payload":{{"type":"item_completed",
                    "item":{{"type":"UserMessage","message":"{MARKER}"}}}}}}"#,
            stamp(-30)
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert!(
            matches!(&record.event, Event::Item(item)
                if item.step == Some(StepKind::GotMessage)),
            "{record:?}"
        );

        // A type that says nothing is still a record.
        let line = format!(
            r#"{{"timestamp":"{}","type":"some_new_kind","x":"{MARKER}"}}"#,
            stamp(-20)
        );
        let record = parse(line.as_bytes(), None).expect("a record");
        assert!(matches!(record.event, Event::Other));
        assert_eq!(record.at_ms, Some(ms(-20)));

        // The text of MARKER is nowhere in what was read.
        let texts = [
            parse(
                format!(
                    r#"{{"type":"event_msg","payload":{{"type":"task_started",
                    "text":"{MARKER}"}}}}"#
                )
                .as_bytes(),
                None,
            ),
            parse(
                format!(
                    r#"{{"type":"session_meta","payload":{{"id":"{MARKER}",
                    "cwd":"/home/{MARKER}/demo","parent_thread_id":"{MARKER}"}}}}"#
                )
                .as_bytes(),
                None,
            ),
            parse(
                format!(
                    r#"{{"type":"response_item","payload":{{"type":"function_call",
                    "call_id":"{MARKER}","name":"{MARKER}"}}}}"#
                )
                .as_bytes(),
                None,
            ),
            parse(
                format!(
                    r#"{{"type":"event_msg","payload":{{"type":"item_completed",
                    "item":{{"type":"{MARKER}"}}}}}}"#
                )
                .as_bytes(),
                None,
            ),
        ];
        for record in texts.into_iter().flatten() {
            assert!(!format!("{record:?}").contains(MARKER), "{record:?}");
        }

        // Not of the expected form: no record, or no string as the type.
        for broken in [
            "not json",
            "",
            "null",
            "5",
            r#"{"message": 1}"#,
            r#"{"type": 5}"#,
            r#"{"type": null}"#,
            r#"{"type": ["task_started"]}"#,
        ] {
            assert!(parse(broken.as_bytes(), None).is_none(), "{broken}");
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

    /// One line of a rollout file, of the type `kind`, at `seconds` from the
    /// fixed now, with the payload `payload`.
    fn line(kind: &str, seconds: i64, payload: Option<&str>) -> String {
        let payload =
            payload.map_or_else(String::new, |payload| format!(r#","payload":{payload}"#));
        format!(
            r#"{{"timestamp":"{}","type":"{kind}"{payload}}}"#,
            stamp(seconds)
        )
    }

    fn event(seconds: i64, payload: &str) -> String {
        line("event_msg", seconds, Some(payload))
    }

    fn response(seconds: i64, payload: &str) -> String {
        line("response_item", seconds, Some(payload))
    }

    fn task_started(seconds: i64) -> String {
        event(seconds, r#"{"type":"task_started"}"#)
    }

    fn call(seconds: i64, id: &str, name: &str) -> String {
        response(
            seconds,
            &format!(r#"{{"type":"function_call","call_id":"{id}","name":"{name}"}}"#),
        )
    }

    fn output(seconds: i64, id: &str) -> String {
        response(
            seconds,
            &format!(r#"{{"type":"function_call_output","call_id":"{id}"}}"#),
        )
    }

    fn item(seconds: i64, item_type: &str) -> String {
        event(
            seconds,
            &format!(r#"{{"type":"item_completed","item":{{"type":"{item_type}"}}}}"#),
        )
    }

    fn kinds(steps: &[Step]) -> Vec<(StepKind, u32)> {
        steps.iter().map(|step| (step.kind, step.count)).collect()
    }

    /// The home folder with a Codex sessions directory in it.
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
            self.dir.path().join(".codex/sessions")
        }

        fn codex(&self) -> Codex {
            Codex::new(self.sessions())
        }

        /// The day folder of `day`, made if it is not there: year, month
        /// and day are folders of their own in the real layout.
        fn day(&self, day: &str) -> PathBuf {
            day_folder(&self.sessions(), day)
        }

        /// The path of the rollout file of session `id` in the day folder
        /// `day`.
        fn log(&self, day: &str, id: &str) -> PathBuf {
            self.day(day)
                .join(format!("rollout-2026-12-25T12-00-00-{id}.jsonl"))
        }
    }

    /// Writes records to a rollout file, last changed at `seconds`.
    fn write(path: &Path, records: &[String], at: i64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut text = String::new();
        for record in records {
            text.push_str(record);
            text.push('\n');
        }
        fs::write(path, text).unwrap();
        touch(path, at);
    }

    /// Adds records to a rollout file, last changed at `seconds`.
    fn append(path: &Path, records: &[String], at: i64) {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        for record in records {
            writeln!(file, "{record}").unwrap();
        }
        touch(path, at);
    }

    fn touch(path: &Path, seconds: i64) {
        use std::time::Duration;
        let time = UNIX_EPOCH + Duration::from_millis(ms(seconds));
        let file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.key.id.as_str()).collect()
    }

    /// A `session_meta` line of session `id`, started in `cwd`.
    fn meta(id: &str, cwd: &str, seconds: i64) -> String {
        line(
            "session_meta",
            seconds,
            Some(&format!(
                r#"{{"id":"{id}","cwd":"{cwd}","parent_thread_id":null,"instructions":"x"}}"#
            )),
        )
    }

    /// A `session_meta` line of a helper session: it has a parent.
    fn meta_with_parent(id: &str, parent: &str, seconds: i64) -> String {
        line(
            "session_meta",
            seconds,
            Some(&format!(
                r#"{{"id":"{id}","cwd":"/home/x/demo","parent_thread_id":"{parent}"}}"#
            )),
        )
    }

    fn numbered(n: u32) -> String {
        format!("{n:08}-0000-4000-8000-000000000000")
    }

    #[test]
    fn a_helper_is_shown_with_its_parent() {
        let home = Home::new();
        let parent = "aaaaaaaa-0000-4000-8000-000000000001";
        let helper = "bbbbbbbb-0000-4000-8000-000000000002";
        write(
            &home.log("2026-12-25", parent),
            &[meta(parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        // A fresh helper of the parent, with work of its own.
        write(
            &home.log("2026-12-25", helper),
            &[
                meta_with_parent(helper, parent, -70),
                task_started(-50),
                item(-45, "CommandExecution"),
                call(-40, "h1", "exec"),
            ],
            -40,
        );
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [parent]);
        let helpers = &sessions[0].helpers;
        assert_eq!(helpers.len(), 1);
        assert_eq!(helpers[0].id, helper);
        assert_eq!(helpers[0].kind, HelperKind::General);
        assert_eq!(helpers[0].activity, Activity::Command);
        assert_eq!(helpers[0].since_ms, ms(-40));
        assert_eq!(kinds(&helpers[0].steps), [(StepKind::RanCommand, 1)]);
    }

    #[test]
    fn a_helper_of_a_hidden_parent_is_not_shown() {
        let home = Home::new();
        let parent = "aaaaaaaa-0000-4000-8000-000000000001";
        let helper = "bbbbbbbb-0000-4000-8000-000000000002";
        // The parent is quiet, so not shown.
        write(
            &home.log("2026-12-25", parent),
            &[meta(parent, "/home/x/demo", -3600), task_started(-3600)],
            -3600,
        );
        write(
            &home.log("2026-12-25", helper),
            &[meta_with_parent(helper, parent, -70), task_started(-60)],
            -60,
        );
        assert!(home.codex().sessions(NOW_MS).is_empty());
    }

    #[test]
    fn a_quiet_helper_is_not_shown() {
        let home = Home::new();
        let parent = "aaaaaaaa-0000-4000-8000-000000000001";
        let fresh = "bbbbbbbb-0000-4000-8000-000000000002";
        let quiet = "cccccccc-0000-4000-8000-000000000003";
        write(
            &home.log("2026-12-25", parent),
            &[meta(parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        // A helper one second inside the ten-minute limit stays.
        write(
            &home.log("2026-12-25", fresh),
            &[
                meta_with_parent(fresh, parent, -700),
                task_started(-600 + 1),
            ],
            -600 + 1,
        );
        // One second past it leaves.
        write(
            &home.log("2026-12-25", quiet),
            &[
                meta_with_parent(quiet, parent, -3600),
                task_started(-600 - 1),
            ],
            -600 - 1,
        );
        let sessions = home.codex().sessions(NOW_MS);
        let helpers = &sessions[0].helpers;
        assert_eq!(helpers.len(), 1);
        assert_eq!(helpers[0].id, fresh);
    }

    #[test]
    fn at_most_thirty_two_helpers() {
        let home = Home::new();
        let parent = numbered(1);
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        // Forty helpers; helper 41 is the newest, helper 2 the oldest.
        for n in 2..=41u32 {
            let helper = numbered(n);
            let at = n as i64 - 42;
            write(
                &home.log("2026-12-25", &helper),
                &[meta_with_parent(&helper, &parent, at - 1), task_started(at)],
                at,
            );
        }
        let sessions = home.codex().sessions(NOW_MS);
        let helpers: Vec<String> = sessions[0]
            .helpers
            .iter()
            .map(|helper| helper.id.clone())
            .collect();
        // The newest thirty-two stay, listed oldest first; the eight oldest
        // leave.
        let expected: Vec<String> = (10..=41u32).map(numbered).collect();
        assert_eq!(helpers, expected);
    }

    #[test]
    fn helpers_keep_their_order_whatever_they_do() {
        let home = Home::new();
        let parent = numbered(1);
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -100), task_started(-95)],
            -95,
        );
        // Three helpers of the parent. The first one did something last.
        for (n, at) in [(2u32, -30i64), (3, -60), (4, -90)] {
            let helper = numbered(n);
            write(
                &home.log("2026-12-25", &helper),
                &[meta_with_parent(&helper, &parent, at - 5), task_started(at)],
                at,
            );
        }
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [numbered(1).as_str()]);
        let helpers: Vec<String> = sessions[0].helpers.iter().map(|h| h.id.clone()).collect();
        assert_eq!(helpers, [numbered(2), numbered(3), numbered(4)]);
    }

    #[test]
    fn a_helper_names_its_parent() {
        let home = Home::new();
        let parent = numbered(1);
        let helper = numbered(2);
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        write(
            &home.log("2026-12-25", &helper),
            &[meta_with_parent(&helper, &parent, -70), task_started(-50)],
            -50,
        );
        let mut codex = home.codex();
        assert_eq!(ids(&codex.sessions(NOW_MS)), [parent.as_str()]);
        assert_eq!(codex.parent_of(&helper), Some(parent.as_str()));
    }

    #[test]
    fn a_quiet_helper_still_names_its_parent() {
        let home = Home::new();
        let parent = numbered(1);
        let helper = numbered(2);
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        // A helper whose newest record is over ten minutes old: not shown.
        write(
            &home.log("2026-12-25", &helper),
            &[
                meta_with_parent(&helper, &parent, -3600),
                task_started(-700),
            ],
            -700,
        );
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [parent.as_str()]);
        assert!(sessions[0].helpers.is_empty());
        // Its commands can still run, so it still names its parent.
        assert_eq!(codex.parent_of(&helper), Some(parent.as_str()));
    }

    #[test]
    fn a_helper_of_an_unlisted_session_names_its_parent() {
        let home = Home::new();
        let parent = numbered(1);
        let helper = numbered(2);
        // The parent is quiet, so it is not shown.
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -3600), task_started(-3600)],
            -3600,
        );
        // A fresh helper of the quiet parent.
        write(
            &home.log("2026-12-25", &helper),
            &[meta_with_parent(&helper, &parent, -70), task_started(-60)],
            -60,
        );
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        // Neither the quiet parent nor its helper is shown.
        assert!(sessions.is_empty());
        // The helper still names its parent.
        assert_eq!(codex.parent_of(&helper), Some(parent.as_str()));
    }

    #[test]
    fn a_main_session_has_no_parent() {
        let home = Home::new();
        let id = numbered(1);
        write(
            &home.log("2026-12-25", &id),
            &[meta(&id, "/home/x/demo", -60), task_started(-60)],
            -60,
        );
        let mut codex = home.codex();
        assert_eq!(ids(&codex.sessions(NOW_MS)), [id.as_str()]);
        assert_eq!(codex.parent_of(&id), None);
    }

    #[test]
    fn parents_stay_when_nothing_changed() {
        let home = Home::new();
        let parent = numbered(1);
        let helper = numbered(2);
        write(
            &home.log("2026-12-25", &parent),
            &[meta(&parent, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        write(
            &home.log("2026-12-25", &helper),
            &[meta_with_parent(&helper, &parent, -70), task_started(-60)],
            -60,
        );
        let mut codex = home.codex();
        assert_eq!(ids(&codex.sessions(NOW_MS)), [parent.as_str()]);
        assert_eq!(codex.parent_of(&helper), Some(parent.as_str()));
        // Within the scan interval nothing is read again; the parents stay.
        let sessions = codex.sessions(NOW_MS + 1000);
        assert_eq!(ids(&sessions), [parent.as_str()]);
        assert_eq!(codex.parent_of(&helper), Some(parent.as_str()));
    }

    #[test]
    fn quiet_sessions_leave() {
        // A quiet session leaves after 30 minutes, one second to each side.
        // The files are kept: it is the quiet rule that hides them.
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        let b = home.log("2026-12-25", &numbered(2));
        write(
            &a,
            &[
                meta(&numbered(1), "/home/x/demo", -1801),
                task_started(-1801),
            ],
            0,
        );
        write(
            &b,
            &[
                meta(&numbered(2), "/home/x/demo", -1799),
                task_started(-1799),
            ],
            0,
        );
        assert_eq!(ids(&home.codex().sessions(NOW_MS)), [numbered(2).as_str()]);
        // At the limit it still stays.
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        write(
            &a,
            &[
                meta(&numbered(1), "/home/x/demo", -1800),
                task_started(-1800),
            ],
            0,
        );
        // New work brings a quiet session back.
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        write(
            &a,
            &[
                meta(&numbered(1), "/home/x/demo", -1801),
                task_started(-1801),
            ],
            0,
        );
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        append(&a, &[task_started(5)], 5);
        assert_eq!(ids(&codex.sessions(ms(6))), [numbered(1).as_str()]);

        // A running tool keeps its session for 120 minutes.
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        let b = home.log("2026-12-25", &numbered(2));
        write(
            &a,
            &[
                meta(&numbered(1), "/home/x/demo", -7300),
                task_started(-7300),
                call(-7201, "c1", "exec"),
            ],
            0,
        );
        write(
            &b,
            &[
                meta(&numbered(2), "/home/x/demo", -7300),
                task_started(-7300),
                call(-7199, "c1", "exec"),
            ],
            0,
        );
        assert_eq!(ids(&home.codex().sessions(NOW_MS)), [numbered(2).as_str()]);

        // So does one that waits for the user.
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        let b = home.log("2026-12-25", &numbered(2));
        write(
            &a,
            &[
                meta(&numbered(1), "/home/x/demo", -7300),
                task_started(-7300),
                event(-7201, r#"{"type":"task_complete"}"#),
            ],
            0,
        );
        write(
            &b,
            &[
                meta(&numbered(2), "/home/x/demo", -7300),
                task_started(-7300),
                event(-7199, r#"{"type":"task_complete"}"#),
            ],
            0,
        );
        assert_eq!(ids(&home.codex().sessions(NOW_MS)), [numbered(2).as_str()]);
    }

    #[test]
    fn empty_sessions_are_not_shown() {
        let home = Home::new();
        // Only the meta: no user message yet.
        write(
            &home.log("2026-12-25", &numbered(1)),
            &[meta(&numbered(1), "/home/x/demo", -60)],
            -60,
        );
        // Records, but none that proves a user message.
        write(
            &home.log("2026-12-25", &numbered(2)),
            &[
                meta(&numbered(2), "/home/x/demo", -60),
                line("some_new_kind", -50, None),
            ],
            -50,
        );
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn a_file_with_only_its_session_meta_is_hidden() {
        // Round 2 lets more records prove a user message, but the meta
        // alone proves none: the session stays hidden.
        let home = Home::new();
        let id = numbered(1);
        write(
            &home.log("2026-12-25", &id),
            &[meta(&id, "/home/x/demo", -60)],
            -60,
        );
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn finished_task_whose_start_is_out_of_reach_is_waiting() {
        // The task began far beyond the tail, so its start cannot be read.
        // The newest record, a `task_complete`, proves the session had a
        // user message: it is shown, and it waits.
        let home = Home::new();
        let id = numbered(1);
        let mut records = vec![meta(&id, "/home/x/demo", -70), task_started(-60)];
        for _ in 0..11_000 {
            records.push(line("filler", -30, None));
        }
        records.push(event(-10, r#"{"type":"task_complete"}"#));
        write(&home.log("2026-12-25", &id), &records, -10);
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].activity, Activity::Waiting);
        assert_eq!(sessions[0].since_ms, ms(-10));
        assert_eq!(sessions[0].seen_ms, ms(-10));
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::Finished, 1)]);
    }

    #[test]
    fn tool_call_whose_task_start_is_out_of_reach_runs() {
        // As above, but the newest record is a tool call: the task runs, so
        // the tool is shown, not Waiting.
        let home = Home::new();
        let id = numbered(1);
        let mut records = vec![meta(&id, "/home/x/demo", -70), task_started(-60)];
        for _ in 0..11_000 {
            records.push(line("filler", -30, None));
        }
        records.push(call(-10, "c1", "exec"));
        write(&home.log("2026-12-25", &id), &records, -10);
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ms(-10));
        assert_eq!(sessions[0].seen_ms, ms(-10));
    }

    #[test]
    fn a_last_line_longer_than_the_tail_is_no_loss() {
        // The last line is longer than the tail, so the tail holds no whole
        // record. A larger part is read from the end until a record that
        // counts is found: the records before the long line are not lost,
        // and the long line itself is read.
        let home = Home::new();
        let id = numbered(1);
        let mut huge = format!(
            r#"{{"timestamp":"{}","type":"some_kind","text":""#,
            stamp(-30)
        );
        huge.push_str(&"x".repeat(1_500_000));
        huge.push_str(r#""}"#);
        write(
            &home.log("2026-12-25", &id),
            &[
                meta(&id, "/home/x/demo", -60),
                task_started(-50),
                item(-40, "CommandExecution"),
                huge,
            ],
            -30,
        );
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(-30));
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::RanCommand, 1)]);
    }

    /// A line of 9 MB: no part that is read from the end holds a whole
    /// record of it.
    fn huge_unreadable_line() -> String {
        let mut huge = String::from(r#"{"timestamp":"2026-12-25T11:59:50.000Z","type":"x","t":""#);
        huge.push_str(&"x".repeat(9 * 1024 * 1024));
        huge.push_str(r#""}"#);
        huge
    }

    #[test]
    fn a_deep_read_that_finds_no_record_is_thinking() {
        // The last line is longer than 8 MB, so no part that is read holds a
        // whole record. The file changed within the quiet limit: the session
        // is shown as Thinking with the file's time.
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        write(
            &log,
            &[
                meta(&id, "/home/x/demo", -60),
                task_started(-50),
                huge_unreadable_line(),
            ],
            -10,
        );
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(-10));
        // The file changes again, but nothing of it can be read: the
        // session is still shown, with the file's new time.
        touch(&log, -5);
        let sessions = codex.sessions(ms(5));
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(-5));
        // One second past the quiet limit of Thinking, it leaves.
        let home = Home::new();
        let id = numbered(2);
        write(
            &home.log("2026-12-25", &id),
            &[meta(&id, "/home/x/demo", -1801), huge_unreadable_line()],
            -1801,
        );
        assert!(home.codex().sessions(NOW_MS).is_empty());
    }

    #[test]
    fn more_than_eight_sessions_are_listed() {
        let home = Home::new();
        // Forty sessions; the newest is n40, the oldest n1. The adapter lists
        // the newest thirty-two of them; the collector shows only some.
        for n in 1..=40u32 {
            let id = numbered(n);
            let at = n as i64 - 41;
            write(
                &home.log("2026-12-25", &id),
                &[meta(&id, "/home/x/demo", at), task_started(at)],
                at,
            );
        }
        let sessions = home.codex().sessions(NOW_MS);
        // The newest thirty-two, n9 to n40, sorted by ID.
        let expected: Vec<String> = (9..=40u32).map(numbered).collect();
        assert_eq!(
            ids(&sessions),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn new_records_and_files_are_seen_within_five_seconds() {
        let home = Home::new();
        let a = home.log("2026-12-25", &numbered(1));
        write(
            &a,
            &[meta(&numbered(1), "/home/x/demo", 0), task_started(0)],
            0,
        );
        let mut codex = home.codex();
        assert_eq!(ids(&codex.sessions(NOW_MS)), [numbered(1).as_str()]);
        // A tool runs while we wait, and a new session file appears in the
        // day folder.
        append(&a, &[call(1, "c1", "exec")], 1);
        write(
            &home.log("2026-12-25", &numbered(2)),
            &[meta(&numbered(2), "/home/x/demo", 2), task_started(2)],
            2,
        );
        // Within the five seconds, nothing is looked at again.
        let sessions = codex.sessions(ms(4));
        assert_eq!(ids(&sessions), [numbered(1).as_str()]);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        // At five seconds, the new record and the new file are read.
        let sessions = codex.sessions(ms(5));
        assert_eq!(ids(&sessions), [numbered(1).as_str(), numbered(2).as_str()]);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].seen_ms, ms(1));
        assert_eq!(sessions[1].seen_ms, ms(2));
    }

    #[test]
    fn finds_logs_three_folders_deep() {
        // The real layout: year, month and day are folders of their own.
        // A session is found in 2026/01/31 and in 2025/12/01, months and
        // years apart.
        let home = Home::new();
        let a = "aaaaaaaa-0000-4000-8000-000000000001";
        let b = "bbbbbbbb-0000-4000-8000-000000000002";
        write(
            &home.log("2026-01-31", a),
            &[meta(a, "/home/x/demo", -70), task_started(-60)],
            -60,
        );
        write(
            &home.log("2025-12-01", b),
            &[meta(b, "/home/x/other", -50), task_started(-50)],
            -50,
        );
        let sessions = home.codex().sessions(NOW_MS);
        // Sorted by ID, so `a` comes first.
        assert_eq!(ids(&sessions), [a, b]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[1].project, "other");
    }

    #[test]
    fn finds_a_new_day_at_the_turn_of_the_year() {
        // On 31 December the newest day folder is 2026/12/31. Just after
        // midnight the new year brings 2027/01/01: the light scan must
        // find it within five seconds, without a full scan. The newest
        // year is then 2027, its newest month holds one day, so the month
        // before is listed too.
        let home = Home::new();
        let a = "aaaaaaaa-0000-4000-8000-000000000001";
        let b = "bbbbbbbb-0000-4000-8000-000000000002";
        write(
            &home.log("2026-12-31", a),
            &[meta(a, "/home/x/demo", -60), task_started(-60)],
            -60,
        );
        let mut codex = home.codex();
        assert_eq!(ids(&codex.sessions(NOW_MS)), [a]);
        // The turn of the year: a session in the new day folder.
        write(
            &home.log("2027-01-01", b),
            &[meta(b, "/home/x/demo", 1), task_started(1)],
            1,
        );
        // Within the five seconds, nothing is looked at again.
        assert_eq!(ids(&codex.sessions(ms(4))), [a]);
        // At five seconds the light scan finds the new day.
        let sessions = codex.sessions(ms(5));
        assert_eq!(ids(&sessions), [a, b]);
        // It was the light scan that found it: no full scan has run since
        // the first call.
        assert_eq!(codex.full_ms, Some(NOW_MS));
    }

    #[test]
    fn a_resumed_session_goes_on_in_its_old_file() {
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        write(
            &log,
            &[
                meta(&id, "/home/x/demo", -60),
                task_started(-60),
                item(-50, "CommandExecution"),
            ],
            -50,
        );
        let mut codex = home.codex();
        assert_eq!(codex.sessions(NOW_MS)[0].seen_ms, ms(-50));
        // The session resumes: a new task in the old file.
        append(
            &log,
            &[task_started(1), call(2, "c1", "shell"), output(3, "c1")],
            3,
        );
        let sessions = codex.sessions(ms(5));
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].seen_ms, ms(3));
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::RanCommand, 1)]);
    }

    #[test]
    fn old_files_are_not_opened() {
        let home = Home::new();
        let id = numbered(1);
        write(
            &home.log("2026-12-25", &id),
            &[meta(&id, "/home/x/demo", -7201), task_started(-7201)],
            -7201,
        );
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        // The file changed too long ago to be kept.
        assert!(codex.logs.is_empty());
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn nothing_private_leaves() {
        let home = Home::new();
        let id = numbered(1);
        // MARKER sits in the meta's instructions, in a parent folder of the
        // cwd, in an unknown record type, in a tool name, in a call ID, in an
        // item type, and in the text of a record.
        write(
            &home.log("2026-12-25", &id),
            &[
                line(
                    "session_meta",
                    -70,
                    Some(&format!(
                        r#"{{"id":"{id}","cwd":"/home/{MARKER}/demo","parent_thread_id":null,"instructions":"{MARKER}"}}"#
                    )),
                ),
                task_started(-60),
                line(
                    "event_msg",
                    -55,
                    Some(&format!(
                        r#"{{"type":"item_completed","item":{{"type":"{MARKER}"}},"text":"{MARKER}"}}"#
                    )),
                ),
                response(
                    -50,
                    &format!(
                        r#"{{"type":"function_call","call_id":"{MARKER}","name":"{MARKER}","arguments":"{MARKER}"}}"#
                    ),
                ),
                line(
                    &format!("some_{MARKER}"),
                    -45,
                    Some(&format!(r#"{{"x":"{MARKER}"}}"#)),
                ),
            ],
            0,
        );
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        let problems = codex.problems();
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "demo");
        let output = format!("{sessions:?}{problems:?}");
        assert!(!output.contains(MARKER), "{output}");
        assert!(output.contains("demo"));
    }

    #[test]
    fn a_missing_folder_is_no_problem() {
        let dir = tempfile::tempdir().unwrap();
        let mut codex = Codex::new(dir.path().join(".codex/sessions"));
        assert!(codex.sessions(NOW_MS).is_empty());
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn a_log_without_the_expected_form_is_a_problem() {
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        fs::write(&log, "garbage\nmore garbage\n").unwrap();
        touch(&log, 0);
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert_eq!(codex.problems(), [UNREADABLE]);
        // One good record among the garbage takes the problem away.
        write(&log, &[task_started(0), item(0, "CommandExecution")], 0);
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert!(home.codex().problems().is_empty());
    }

    #[test]
    fn damaged_and_half_written_records_are_skipped() {
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        // A good record, a damaged one, and a half-written line.
        fs::write(
            &log,
            format!(
                "{}\nnonsense\n{{\"timestamp\":\"{}\",\"type\":\"event_ms",
                task_started(-60),
                stamp(0)
            ),
        )
        .unwrap();
        touch(&log, 0);
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].seen_ms, ms(-60));
        assert!(codex.problems().is_empty());
        // The half-written line is finished; it counts then.
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(file, "g\",\"payload\":{{\"type\":\"task_complete\"}}}}").unwrap();
        touch(&log, 0);
        let sessions = codex.sessions(ms(5));
        assert_eq!(sessions[0].seen_ms, ms(0));
        assert_eq!(sessions[0].activity, Activity::Waiting);
        assert!(codex.problems().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_is_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        write(&log, &[meta(&id, "/home/x/demo", 0), task_started(0)], 0);
        fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&log).is_ok() {
            return; // The administrator can read everything.
        }
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert_eq!(codex.problems(), [UNREADABLE]);
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_cannot_be_read_are_a_problem() {
        use std::os::unix::fs::PermissionsExt;
        // The sessions directory in its place: a file.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".codex")).unwrap();
        let sessions = dir.path().join(".codex/sessions");
        fs::write(&sessions, "not a folder").unwrap();
        let mut codex = Codex::new(sessions);
        assert!(codex.sessions(NOW_MS).is_empty());
        assert_eq!(codex.problems(), [UNREADABLE]);
        // The next call finds the same.
        assert!(codex.sessions(NOW_MS).is_empty());
        assert_eq!(codex.problems(), [UNREADABLE]);

        // A directory that cannot be listed.
        let home = Home::new();
        let id = numbered(1);
        write(
            &home.log("2026-12-25", &id),
            &[meta(&id, "/home/x/demo", 0), task_started(0)],
            0,
        );
        fs::set_permissions(home.sessions(), fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(home.sessions()).is_ok() {
            return; // The administrator can read everything.
        }
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert_eq!(codex.problems(), [UNREADABLE]);
        // The folder can be removed afterwards.
        fs::set_permissions(home.sessions(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        let outside = home.dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        // A linked rollout file is not read.
        let real = outside.join(format!("rollout-2026-12-25T12-00-00-{}.jsonl", numbered(1)));
        write(
            &real,
            &[meta(&numbered(1), "/home/x/demo", 0), task_started(0)],
            0,
        );
        symlink(&real, home.log("2026-12-25", &numbered(1))).unwrap();
        // A linked day folder is not listed, whatever its name: the
        // session inside stays unseen.
        let inside = outside.join("30");
        fs::create_dir_all(&inside).unwrap();
        write(
            &inside.join(format!("rollout-2026-12-25T12-00-00-{}.jsonl", numbered(2))),
            &[meta(&numbered(2), "/home/x/demo", 0), task_started(0)],
            0,
        );
        fs::create_dir_all(home.sessions().join("2026").join("11")).unwrap();
        symlink(&inside, home.sessions().join("2026").join("11").join("30")).unwrap();
        let mut codex = home.codex();
        assert!(codex.sessions(NOW_MS).is_empty());
        assert!(codex.problems().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn other_folders_and_names_are_skipped() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        let id = numbered(1);
        let other = numbered(2);
        // A live session in the real layout is found.
        write(
            &home.log("2026-01-31", &id),
            &[meta(&id, "/home/x/demo", -60), task_started(-60)],
            -60,
        );
        // A folder whose name is not a number is not followed, and neither
        // is a link, whatever its name: the session of `other` inside them
        // stays unseen.
        let junk = home.sessions().join("junk");
        fs::create_dir_all(&junk).unwrap();
        write(
            &junk.join(format!("rollout-2026-01-31T12-00-00-{other}.jsonl")),
            &[meta(&other, "/home/x/demo", -60), task_started(-60)],
            -60,
        );
        symlink(&junk, home.sessions().join("1999")).unwrap();
        // A month or day folder whose name is not two digits is not
        // followed either.
        let thin = home.sessions().join("2026").join("1").join("31");
        fs::create_dir_all(&thin).unwrap();
        write(
            &thin.join(format!("rollout-2026-01-31T12-00-00-{other}.jsonl")),
            &[meta(&other, "/home/x/demo", -60), task_started(-60)],
            -60,
        );
        // Older logs end in `.jsonl.zst` or have other names: they are
        // skipped without a problem, though they are fresh.
        let day = home.day("2026-01-31");
        for name in [
            format!("rollout-2026-01-31T12-00-00-{other}.jsonl.zst"),
            format!("rollout-2026-01-31T12-00-00-{other}.jsonl.bak"),
            "notes.jsonl".to_string(),
        ] {
            let path = day.join(name);
            fs::write(&path, "old\n").unwrap();
            touch(&path, -60);
        }
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        // Only the one rollout file is kept; the others are skipped.
        assert_eq!(codex.logs.len(), 1);
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn nothing_is_written() {
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        write(
            &log,
            &[
                meta(&id, "/home/x/demo", 0),
                task_started(0),
                call(1, "c1", "exec"),
            ],
            1,
        );
        let before = snapshot(&home.sessions());
        let mut codex = home.codex();
        // Over scans and full scans.
        for at in [NOW_MS, ms(5), ms(5 * 60), ms(5 * 60 + 1)] {
            assert_eq!(ids(&codex.sessions(at)), [id.as_str()]);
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
    fn a_long_first_line_is_read() {
        let home = Home::new();
        let id = numbered(1);
        // The meta line is over 64 KB long.
        let mut payload = format!(
            r#"{{"id":"{id}","cwd":"/home/x/demo","parent_thread_id":null,"instructions":""#
        );
        payload.push_str(&"x".repeat(100 * 1024));
        payload.push_str(r#""}"#);
        write(
            &home.log("2026-12-25", &id),
            &[
                line("session_meta", -60, Some(&payload)),
                task_started(-50),
                item(-40, "CommandExecution"),
            ],
            -40,
        );
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].seen_ms, ms(-40));
    }

    #[test]
    fn a_file_too_long_for_its_tail_finds_its_meta_at_the_head() {
        let home = Home::new();
        let id = numbered(1);
        let log = home.log("2026-12-25", &id);
        // A file too long for its tail: the tail begins at the end, and the
        // meta is found at the head.
        let mut records = vec![
            meta(&id, "/home/x/demo", -200),
            task_started(-190),
            item(-180, "CommandExecution"),
        ];
        for _ in 0..15_000 {
            records.push(line("filler", -100, None));
        }
        records.push(task_started(-10));
        records.push(item(-5, "FileChange"));
        write(&log, &records, -5);
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(-5));
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::ChangedFile, 1)]);
    }

    #[test]
    fn a_first_line_that_cannot_be_read_falls_back() {
        let home = Home::new();
        let id = numbered(1);
        // The first line is damaged: the ID from the file name stands for
        // it, and the project is "Project".
        write(
            &home.log("2026-12-25", &id),
            &[
                r#"{"timestamp":"2026-12-25T11:59:00.000Z","type":"session_m"#.to_string(),
                task_started(-60),
                item(-50, "CommandExecution"),
            ],
            -50,
        );
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "Project");
        assert!(home.codex().problems().is_empty());

        // The first line is longer than any line LogTail keeps.
        let home = Home::new();
        let id = numbered(2);
        let mut first = String::from(
            r#"{"timestamp":"2026-12-25T11:59:00.000Z","type":"session_meta","payload":{"instructions":""#,
        );
        first.push_str(&"x".repeat(4 * 1024 * 1024 + 100));
        first.push_str(r#""}"#);
        write(
            &home.log("2026-12-25", &id),
            &[first, task_started(-60), item(-50, "CommandExecution")],
            -50,
        );
        let sessions = home.codex().sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id.as_str()]);
        assert_eq!(sessions[0].project, "Project");
        assert!(home.codex().problems().is_empty());
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn a_big_case_is_fast() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join(".codex/sessions");
        // Three thousand files in a hundred day folders, thirty to a day:
        // year, month and day folders of their own, as in the real layout.
        // The last three of the newest folder are live, with long logs;
        // the task that runs now began near the end, as it does in a live
        // session. The other 2,997 are old.
        let mut days: Vec<(u32, u32, u32)> = Vec::new();
        for (month, last) in [(9u32, 30u32), (10, 31), (11, 30)] {
            days.extend((1..=last).map(|day| (2026, month, day)));
        }
        days.extend((1..=9).map(|day| (2026, 12, day)));
        assert_eq!(days.len(), 100);
        for (index, (year, month, day)) in days.iter().enumerate() {
            let folder = sessions.join(format!("{year}/{month:02}/{day:02}"));
            fs::create_dir_all(&folder).unwrap();
            for n in 0..30 {
                let live = index == 99 && n < 3;
                let id = if live {
                    format!("f{n:07}-0000-4000-8000-000000000000")
                } else {
                    format!("{n:08}-0000-4000-8000-{year}{month:02}{day:02}0000")
                };
                let path = folder.join(format!(
                    "rollout-{year}-{month:02}-{day:02}T12-00-00-{id}.jsonl"
                ));
                if live {
                    let mut records = vec![
                        meta(&id, "/home/x/demo", -200),
                        task_started(-190),
                        item(-180, "CommandExecution"),
                    ];
                    for _ in 0..19_996 {
                        records.push(line("filler", -30, None));
                    }
                    records.push(task_started(-2));
                    records.push(item(-1, "CommandExecution"));
                    write(&path, &records, -1);
                } else {
                    fs::write(&path, "old\n").unwrap();
                    touch(&path, -7300);
                }
            }
        }
        let mut codex = Codex::new(sessions);
        // The first call does the work of finding the sessions.
        let started = Instant::now();
        let sessions = codex.sessions(NOW_MS);
        let first = started.elapsed();
        assert_eq!(sessions.len(), 3);
        assert!(first < Duration::from_millis(800), "first {first:?}");
        // Calls in between take well under five milliseconds, the one at
        // five seconds doing the light scan.
        let mut slowest = Duration::default();
        for at in [ms(1), ms(2), ms(3), ms(4), ms(5)] {
            let started = Instant::now();
            let sessions = codex.sessions(at);
            let elapsed = started.elapsed();
            assert_eq!(sessions.len(), 3);
            assert!(elapsed < Duration::from_millis(5), "at {at}: {elapsed:?}");
            slowest = slowest.max(elapsed);
        }
        // The full scan checks everything once more; it does the work of the
        // first call.
        let started = Instant::now();
        let sessions = codex.sessions(NOW_MS + 5 * 60 * 1000);
        let full = started.elapsed();
        assert_eq!(sessions.len(), 3);
        assert!(full < Duration::from_millis(800), "full {full:?}");
        eprintln!(
            "big case: first {first:?}, slowest between-call {slowest:?}, full scan {full:?}"
        );
    }

    /// The day folder of the date `day`, `YYYY-MM-DD`, under `sessions`:
    /// year, month and day are folders of their own, as in the real
    /// layout.
    fn day_folder(sessions: &Path, day: &str) -> PathBuf {
        let (year, rest) = day.split_once('-').expect("a year");
        let (month, day) = rest.split_once('-').expect("a month and a day");
        let folder = sessions.join(year).join(month).join(day);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_session_is_shown() {
        let home = Home::new();
        let id = "aaaaaaaa-0000-4000-8000-000000000001";
        let log = home.log("2026-12-25", id);
        write(
            &log,
            &[
                meta(id, "/home/x/demo", -70),
                task_started(-60),
                item(-50, "CommandExecution"),
                call(-40, "c1", "exec"),
            ],
            -40,
        );
        let mut codex = home.codex();
        let sessions = codex.sessions(NOW_MS);
        assert_eq!(ids(&sessions), [id]);
        assert_eq!(sessions[0].project, "demo");
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ms(-40));
        assert_eq!(sessions[0].seen_ms, ms(-40));
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::RanCommand, 1)]);
        assert!(sessions[0].helpers.is_empty());
        assert!(codex.problems().is_empty());
    }

    #[test]
    fn the_records_say_what_the_session_does() {
        let mut progress = Progress::new(ms(-90));
        // A task starts: the session has a user message, and thinks. The
        // start itself is no step.
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
        assert_eq!(progress.seen_ms, ms(-60));
        assert!(progress.has_message);
        assert!(progress.steps.is_empty());

        // An item that completed is a step, but no change of activity.
        progress.add_line(item(-50, "CommandExecution").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
        assert_eq!(progress.seen_ms, ms(-50));
        assert_eq!(kinds(&progress.steps), [(StepKind::RanCommand, 1)]);

        // A tool runs: its activity, since it started.
        progress.add_line(call(-40, "c1", "exec").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Command);
        assert_eq!(progress.since_ms, ms(-40));

        // It returns: back to thinking, since the task started.
        progress.add_line(output(-30, "c1").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
        assert_eq!(progress.seen_ms, ms(-30));

        // The task completes: waiting, and a Finished step.
        progress.add_line(
            event(-20, r#"{"type":"task_complete"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Waiting);
        assert_eq!(progress.since_ms, ms(-20));
        assert_eq!(
            kinds(&progress.steps),
            [(StepKind::RanCommand, 1), (StepKind::Finished, 1)]
        );

        // A new task starts over: waiting is left, and what ran before the
        // new task does not run on.
        progress.add_line(call(-15, "c2", "shell").as_bytes(), None, NOW_MS);
        progress.add_line(task_started(-10).as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-10));
        progress.add_line(output(-5, "c2").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);

        // A turn aborted waits, with no step.
        progress.add_line(
            event(-1, r#"{"type":"turn_aborted"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Waiting);
        assert_eq!(progress.since_ms, ms(-1));
        assert_eq!(
            kinds(&progress.steps),
            [(StepKind::RanCommand, 1), (StepKind::Finished, 1)]
        );
    }

    #[test]
    fn a_task_runs_on_when_records_arrive_after_it_ended() {
        // Round 2: a task runs if the newest of `task_started`, a tool
        // call, a tool output, an `item_completed`, `task_complete` and
        // `turn_aborted` is not one of the last two. An item, a call or an
        // output after the end shows the task runs on: Thinking, not
        // Waiting.
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        progress.add_line(
            event(-50, r#"{"type":"task_complete"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Waiting);
        progress.add_line(item(-40, "AgentMessage").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-40));
        assert_eq!(kinds(&progress.steps), [(StepKind::Finished, 1)]);
        progress.add_line(
            event(-30, r#"{"type":"turn_aborted"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Waiting);
        // An output of a tool that does not run still shows the task runs.
        progress.add_line(output(-20, "gone").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-20));
    }

    #[test]
    fn several_tools_run_at_once() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        progress.add_line(call(-50, "c1", "exec").as_bytes(), None, NOW_MS);
        progress.add_line(call(-40, "c2", "apply_patch").as_bytes(), None, NOW_MS);
        // The newest tool that runs decides.
        assert_eq!(progress.activity, Activity::Files);
        assert_eq!(progress.since_ms, ms(-40));
        // One returns: the other still runs.
        progress.add_line(output(-30, "c1").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Files);
        assert_eq!(progress.since_ms, ms(-40));
        // Two tools of the same name: one output leaves one running.
        progress.add_line(call(-20, "c3", "exec").as_bytes(), None, NOW_MS);
        progress.add_line(call(-10, "c4", "exec").as_bytes(), None, NOW_MS);
        progress.add_line(output(-5, "c3").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Command);
        // An output of a tool that does not run changes nothing.
        progress.add_line(output(-1, "gone").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Command);
        // All return: thinking again.
        progress.add_line(output(0, "c4").as_bytes(), None, NOW_MS);
        progress.add_line(output(0, "c2").as_bytes(), None, NOW_MS);
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
    }

    #[test]
    fn every_tool_has_its_kind() {
        use Activity::*;
        let table = [
            ("exec", Command),
            ("exec_command", Command),
            ("shell", Command),
            ("local_shell", Command),
            ("write_stdin", Command),
            ("wait", Command),
            ("js", Command),
            ("apply_patch", Files),
            ("view_image", Files),
            ("web_search", Online(OnlineKind::Search)),
            ("browser_x", Online(OnlineKind::Browser)),
            ("my_browser_tool", Online(OnlineKind::Browser)),
            ("request_user_input", Waiting),
            ("request_user_input_async", Waiting),
            ("mcp__mail__send", Online(OnlineKind::App)),
            // A browser tool of an app counts as a browser.
            ("mcp__browser__open", Online(OnlineKind::Browser)),
            ("weird_tool", Thinking),
        ];
        for (name, activity) in table {
            for kind in ["function_call", "custom_tool_call"] {
                let mut progress = Progress::new(NOW_MS);
                progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
                let line = response(
                    -50,
                    &format!(r#"{{"type":"{kind}","call_id":"c1","name":"{name}"}}"#),
                );
                progress.add_line(line.as_bytes(), None, NOW_MS);
                assert_eq!(progress.activity, activity, "{name} ({kind})");
                // Since the tool started, unless the session was already
                // doing that: a Thinking tool leaves the thinking since
                // alone.
                let since = if activity == Activity::Thinking {
                    ms(-60)
                } else {
                    ms(-50)
                };
                assert_eq!(progress.since_ms, since, "{name} ({kind})");
                // A tool call is no step; its item is.
                assert!(progress.steps.is_empty(), "{name} ({kind})");
            }
        }
    }

    #[test]
    fn a_custom_tool_and_its_output_match() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        progress.add_line(
            response(
                -50,
                r#"{"type":"custom_tool_call","call_id":"c1","name":"shell"}"#,
            )
            .as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Command);
        progress.add_line(
            response(-40, r#"{"type":"custom_tool_call_output","call_id":"c1"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.activity, Activity::Thinking);
        assert_eq!(progress.since_ms, ms(-60));
    }

    #[test]
    fn every_item_has_its_step() {
        use StepKind::*;
        let table = [
            ("UserMessage", Some(GotMessage)),
            ("CommandExecution", Some(RanCommand)),
            ("FileChange", Some(ChangedFile)),
            ("ImageView", Some(ReadFile)),
            ("WebSearch", Some(SearchedWeb)),
            ("McpToolCall", Some(UsedApp)),
            ("DynamicToolCall", Some(UsedApp)),
            ("SubAgentActivity", Some(StartedHelper)),
            ("Reasoning", None),
            ("AgentMessage", None),
            ("ContextCompaction", None),
            ("weird_item", Some(Other)),
        ];
        for (item_type, step) in table {
            let mut progress = Progress::new(NOW_MS);
            progress.add_line(item(-60, item_type).as_bytes(), None, NOW_MS);
            let steps: Vec<(StepKind, u32)> = step.map_or(Vec::new(), |step| vec![(step, 1)]);
            assert_eq!(kinds(&progress.steps), steps, "{item_type}");
            // Any item proves a user message, as does a task start.
            assert!(progress.has_message, "{item_type}");
            assert_eq!(progress.seen_ms, ms(-60), "{item_type}");
        }
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        assert!(progress.has_message);
        // An item without a type of its own is no step.
        progress.add_line(
            event(-50, r#"{"type":"item_completed","item":{}}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert!(progress.steps.is_empty());
    }

    #[test]
    fn steps_merge_and_stop_at_eight() {
        // The same kind in a row is one step, with the latest time.
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(item(-100, "ImageView").as_bytes(), None, NOW_MS);
        progress.add_line(item(-90, "ImageView").as_bytes(), None, NOW_MS);
        progress.add_line(item(-80, "FileChange").as_bytes(), None, NOW_MS);
        progress.add_line(item(-70, "ImageView").as_bytes(), None, NOW_MS);
        assert_eq!(
            kinds(&progress.steps),
            [
                (StepKind::ReadFile, 2),
                (StepKind::ChangedFile, 1),
                (StepKind::ReadFile, 1)
            ]
        );
        assert_eq!(progress.steps[0].at_ms, ms(-90));

        // Only the last eight steps are kept, oldest first.
        let mut progress = Progress::new(NOW_MS);
        let items = [
            "ImageView",
            "FileChange",
            "CommandExecution",
            "WebSearch",
            "McpToolCall",
            "SubAgentActivity",
            "UserMessage",
            "weird_item",
            "DynamicToolCall",
            "Reasoning",
        ];
        for (n, item_type) in items.iter().enumerate() {
            progress.add_line(
                item(-((items.len() - n) as i64), item_type).as_bytes(),
                None,
                NOW_MS,
            );
        }
        // The oldest is dropped when a ninth arrives; the last item, a
        // Reasoning, is no step.
        assert_eq!(
            kinds(&progress.steps),
            [
                (StepKind::ChangedFile, 1),
                (StepKind::RanCommand, 1),
                (StepKind::SearchedWeb, 1),
                (StepKind::UsedApp, 1),
                (StepKind::StartedHelper, 1),
                (StepKind::GotMessage, 1),
                (StepKind::Other, 1),
                (StepKind::UsedApp, 1),
            ]
        );
        assert_eq!(progress.steps.len(), 8);
        assert_eq!(progress.steps[0].at_ms, ms(-9));
        assert_eq!(progress.steps[7].at_ms, ms(-2));
    }

    #[test]
    fn unknown_and_damaged_records_are_skipped() {
        let mut progress = Progress::new(NOW_MS);
        progress.add_line(task_started(-60).as_bytes(), None, NOW_MS);
        // A type that says nothing: ignored, but its time counts.
        progress.add_line(
            line("some_new_kind", -50, Some(r#"{"x":"y"}"#)).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.seen_ms, ms(-50));
        // A damaged record: skipped.
        progress.add_line(b"not json", None, NOW_MS);
        assert_eq!(progress.seen_ms, ms(-50));
        // A record dated more than a minute ahead does not count.
        progress.add_line(
            event(120, r#"{"type":"task_complete"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.seen_ms, ms(-50));
        assert_eq!(progress.activity, Activity::Thinking);
        // One within a minute ahead counts.
        progress.add_line(
            event(30, r#"{"type":"turn_aborted"}"#).as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.seen_ms, ms(30));
        assert_eq!(progress.activity, Activity::Waiting);
        // A record without a usable time does not count.
        progress.add_line(
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#.as_bytes(),
            None,
            NOW_MS,
        );
        assert_eq!(progress.seen_ms, ms(30));
        assert!(progress.saw_form);
    }

    #[test]
    fn nothing_of_the_expected_form_is_remembered() {
        let mut progress = Progress::new(NOW_MS);
        assert!(!progress.saw_line);
        progress.add_line(b"not json", None, NOW_MS);
        assert!(progress.saw_line, "a line was read");
        assert!(!progress.saw_form, "but none of the expected form");
        progress.add_line(task_started(0).as_bytes(), None, NOW_MS);
        assert!(progress.saw_form);
    }

    #[test]
    fn a_file_name_gives_the_id() {
        let id = "aaaaaaaa-0000-4000-8000-000000000001";
        assert_eq!(
            file_id(&format!("rollout-2026-01-31T12-00-00-{id}.jsonl")),
            Some(id.to_string())
        );
        // The ID is written in lower case.
        assert_eq!(
            file_id(&format!(
                "rollout-2026-01-31T12-00-00-{}.jsonl",
                id.to_uppercase()
            )),
            Some(id.to_string())
        );
        for name in [
            "notes.jsonl",
            "rollout-2026-01-31T12-00-00-garbage.jsonl",
            "rollout-2026-01-31T12-00-00-.jsonl",
            // The ID is cut short.
            "rollout-2026-01-31T12-00-00-aaaaaaaa-0000-4000-8000-0000000000.jsonl",
            // The ID has a letter too many.
            "rollout-2026-01-31T12-00-00-aaaaaaaa-0000-4000-8000-0000000000000.jsonl",
            "",
        ] {
            assert_eq!(file_id(name), None, "{name}");
        }
    }
}
