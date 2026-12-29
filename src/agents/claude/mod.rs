//! Reads Claude Code's session logs.
//!
//! This part finds the logs, follows them, and chooses what to show. The logs
//! hold prompts, commands and file contents; `records` reduces them to kinds
//! and times. The only text used here is the folder a session was started in,
//! whose last part is the project name.
//!
//! Known limit: a command that waits for the user's permission looks like a
//! running command, because the log does not tell them apart.
//!
//! A tool that is still running keeps its session here for two hours without a
//! log entry. The log cannot say whether the agent has ended meanwhile. The
//! collector knows the programs, so it is the one to drop a silent session that
//! owns none. It also chooses among the others if there are too many to show.

mod records;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use self::records::{Progress, Record, Writer, from_json, hash_of, helper_kind, parse};
use super::Agent;
use super::tail::{LogTail, first_lines, open_plain};
use crate::model::{AgentKind, Helper, HelperKind, Session, SessionKey};

const MINUTE_MS: u64 = 60 * 1000;

/// How often to look for new logs. Known ones are read every time.
const SCAN_EVERY_MS: u64 = 5 * 1000;
/// A session is hidden when its log has not changed for this long.
const SESSION_QUIET_MS: u64 = 30 * MINUTE_MS;
/// The same while a tool is still running. Older logs are not opened.
const TOOL_QUIET_MS: u64 = 120 * MINUTE_MS;
/// A session is hidden this long after its last real step, even if its log
/// has changed since.
const SESSION_DONE_MS: u64 = 120 * MINUTE_MS;
/// A helper that is silent for this long has crashed or was abandoned.
const HELPER_QUIET_MS: u64 = 10 * MINUTE_MS;

/// How often to list the helper folders of all sessions, of which there can be
/// thousands. Those of sessions in use are listed at every look.
const SCAN_OLD_EVERY_MS: u64 = 5 * MINUTE_MS;

/// The most session logs that are read, the newest ones. That is four times as
/// many as are shown, because up to two hours of sessions that were killed can
/// be among them, and only the collector can tell. It bounds the first reading
/// to 16 MB, at 512 KB for each log.
const MAX_LOGS: usize = 32;
/// The same limit for the logs of helpers, over all sessions together. Here the
/// oldest ones come first, so that those shown stay.
const MAX_HELPER_LOGS: usize = 32;
const TAIL_BYTES: u64 = 512 * 1024;
/// How much of a log's start is searched for the start folder.
const HEAD_BYTES: u64 = 64 * 1024;
const MAX_META_BYTES: u64 = 1024 * 1024;

/// The sessions of Claude Code, from the logs in one folder.
pub struct Claude {
    projects_dir: PathBuf,
    /// Log folder names that stand for the user's home.
    home: Vec<String>,
    scanned_ms: Option<u64>,
    /// When the helper folders of old sessions were last listed too.
    scanned_old_ms: Option<u64>,
    /// Folders that the last scan could not read.
    unreadable_folders: usize,
    /// Logs that may be shown, by session ID.
    sessions: BTreeMap<String, SessionLog>,
    helpers: BTreeMap<PathBuf, HelperLog>,
}

impl Claude {
    /// Reads logs from `projects_dir`, normally `~/.claude/projects`.
    pub fn new(projects_dir: PathBuf) -> Self {
        // The home folder may be reached through a link, and the logs may use
        // either name for it.
        let real = fs::canonicalize(&projects_dir).ok();
        let home = [Some(&projects_dir), real.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|dir| dir.parent()?.parent()?.to_str())
            .map(encode)
            .collect();
        Claude {
            projects_dir,
            home,
            scanned_ms: None,
            scanned_old_ms: None,
            unreadable_folders: 0,
            sessions: BTreeMap::new(),
            helpers: BTreeMap::new(),
        }
    }

    /// Looks for new logs and forgets those too old to be shown.
    fn scan(&mut self, now_ms: u64) {
        self.unreadable_folders = 0;
        let mut logs: BTreeMap<String, (u64, PathBuf)> = BTreeMap::new();
        let mut helper_folders = Vec::new();
        for folder in self.list(&self.projects_dir.clone()) {
            if !is_folder(&folder) {
                continue;
            }
            for entry in self.list(&folder.path()) {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if let Some(id) = name.strip_suffix(".jsonl").and_then(session_id) {
                    let Some(changed_ms) = plain_file_changed_ms(&entry.path()) else {
                        continue;
                    };
                    // A session that moved has a log in both folders.
                    let known = logs.entry(id).or_default();
                    if (known.0, &known.1) < (changed_ms, &entry.path()) {
                        *known = (changed_ms, entry.path());
                    }
                } else if let Some(id) = session_id(name)
                    && is_folder(&entry)
                {
                    helper_folders.push((id, entry.path().join("subagents")));
                }
            }
        }

        let is_due = |last: u64| now_ms.abs_diff(last) >= SCAN_OLD_EVERY_MS;
        let with_old = self.scanned_old_ms.is_none_or(is_due);
        if with_old {
            self.scanned_old_ms = Some(now_ms);
        } else {
            let has_helper = |id: &str| self.helpers.values().any(|helper| helper.session == id);
            helper_folders.retain(|(id, _)| {
                let log = logs.get(id);
                let is_in_use = log.is_some_and(|log| now_ms.saturating_sub(log.0) < TOOL_QUIET_MS);
                is_in_use || has_helper(id)
            });
        }
        let mut helpers = Vec::new();
        for (id, folder) in helper_folders {
            self.scan_helpers(&id, &folder, now_ms, &mut helpers);
        }

        let with_helpers: HashSet<&str> = helpers.iter().map(|h| h.session.as_str()).collect();
        logs.retain(|id, (changed_ms, _)| {
            now_ms.saturating_sub(*changed_ms) < TOOL_QUIET_MS || with_helpers.contains(id.as_str())
        });
        self.sessions
            .retain(|id, known| logs.get(id).is_some_and(|log| log.1 == known.log.path));
        for (id, (changed_ms, path)) in logs {
            self.sessions
                .entry(id)
                .or_insert_with(|| SessionLog::new(path, changed_ms, &self.home));
        }

        let found: HashSet<&Path> = helpers.iter().map(|h| h.log.path.as_path()).collect();
        self.helpers
            .retain(|path, _| found.contains(path.as_path()));
        for helper in helpers {
            self.helpers
                .entry(helper.log.path.clone())
                .or_insert(helper);
        }
    }

    /// Adds the helpers in `folder` whose logs are not silent.
    fn scan_helpers(
        &mut self,
        session: &str,
        folder: &Path,
        now_ms: u64,
        found: &mut Vec<HelperLog>,
    ) {
        if !fs::symlink_metadata(folder).is_ok_and(|entry| entry.is_dir()) {
            return;
        }
        for entry in self.list(folder) {
            let name = entry.file_name();
            let id = name
                .to_str()
                .and_then(|name| name.strip_prefix("agent-")?.strip_suffix(".jsonl"));
            // Half of the files there have other names. Those are not examined.
            let Some(id) = id else { continue };
            let Some(changed_ms) = plain_file_changed_ms(&entry.path()) else {
                continue;
            };
            if now_ms.saturating_sub(changed_ms) < HELPER_QUIET_MS {
                let created = entry.metadata().and_then(|file| file.created());
                found.push(HelperLog {
                    session: session.to_string(),
                    id: helper_id(id),
                    created_ms: created.map_or(changed_ms, since_epoch_ms),
                    meta: MetaFile::new(entry.path().with_extension("meta.json")),
                    log: Log::new(entry.path(), changed_ms, Writer::Helper),
                    running: false,
                });
            }
        }
    }

    /// The entries of a folder. One that is missing has none.
    fn list(&mut self, folder: &Path) -> Vec<fs::DirEntry> {
        match fs::read_dir(folder) {
            Ok(entries) => entries.flatten().collect(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => {
                self.unreadable_folders += 1;
                Vec::new()
            }
        }
    }
}

impl Agent for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn host_programs(&self) -> &'static [&'static str] {
        &["claude"]
    }

    fn sessions(&mut self, now_ms: u64) -> Vec<Session> {
        let scan_is_due = |last: u64| now_ms.abs_diff(last) >= SCAN_EVERY_MS;
        if self.scanned_ms.is_none_or(scan_is_due) {
            self.scanned_ms = Some(now_ms);
            self.scan(now_ms);
        }
        let root = &self.projects_dir;

        for helper in self.helpers.values_mut() {
            helper.running = helper.log.check(root)
                && now_ms.saturating_sub(helper.log.changed_ms) < HELPER_QUIET_MS
                && !helper.meta.read(root).finished;
        }
        let with_helpers: HashSet<&str> = self
            .helpers
            .values()
            .filter(|helper| helper.running)
            .map(|helper| helper.session.as_str())
            .collect();

        // Those with a helper at work come first, then those that changed last.
        let mut in_use = Vec::new();
        for (id, session) in &mut self.sessions {
            let has_helper = with_helpers.contains(id.as_str());
            if session.log.check(root) {
                let quiet_ms = now_ms.saturating_sub(session.log.changed_ms);
                if has_helper || quiet_ms < TOOL_QUIET_MS {
                    in_use.push((!has_helper, quiet_ms, id.clone()));
                }
            }
        }
        in_use.sort();
        in_use.truncate(MAX_LOGS);

        let mut listed = BTreeSet::new();
        for (no_helper, quiet_ms, id) in in_use {
            let Some(session) = self.sessions.get_mut(&id) else {
                continue;
            };
            session.read(now_ms);
            let progress = &session.log.progress;
            let is_quiet = quiet_ms >= SESSION_QUIET_MS && !progress.has_running_tool();
            let is_done = progress
                .last_step_ms
                .is_some_and(|last| now_ms.saturating_sub(last) >= SESSION_DONE_MS);
            if !no_helper || !is_quiet && !is_done {
                listed.insert(id);
            }
        }

        let running = self.helpers.values_mut();
        let mut running: Vec<&mut HelperLog> = running
            .filter(|helper| helper.running && listed.contains(&helper.session))
            .collect();
        running.sort_by(|a, b| (a.created_ms, &a.log.path).cmp(&(b.created_ms, &b.log.path)));
        running.truncate(MAX_HELPER_LOGS);
        let mut helpers: BTreeMap<&str, Vec<Helper>> = BTreeMap::new();
        for helper in running {
            helper.log.read(now_ms, |_| {});
            let of_session = helpers.entry(&helper.session).or_default();
            of_session.push(helper.to_helper());
        }

        listed
            .iter()
            .filter_map(|id| {
                let helpers = helpers.remove(id.as_str()).unwrap_or_default();
                Some(self.sessions.get(id)?.to_session(id, helpers))
            })
            .collect()
    }

    fn problems(&self) -> Vec<String> {
        let logs = || {
            let sessions = self.sessions.values().map(|session| &session.log);
            sessions.chain(self.helpers.values().map(|helper| &helper.log))
        };
        let count = |count: usize, one: &str, many: &str| match count {
            0 => None,
            1 => Some(format!("1 {one}")),
            _ => Some(format!("{count} {many}")),
        };
        [
            count(
                logs().filter(|log| log.progress.is_unrecognised()).count(),
                "Claude log has a format this version does not recognise.",
                "Claude logs have a format this version does not recognise.",
            ),
            count(
                logs().filter(|log| log.unreadable).count(),
                "Claude log could not be read.",
                "Claude logs could not be read.",
            ),
            count(
                self.unreadable_folders,
                "Claude log folder could not be read.",
                "Claude log folders could not be read.",
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// The log of one session or helper.
struct Log {
    path: PathBuf,
    tail: LogTail,
    /// The tail's restarts that `progress` belongs to.
    restarts: u32,
    progress: Progress,
    writer: Writer,
    changed_ms: u64,
    unreadable: bool,
}

impl Log {
    fn new(path: PathBuf, changed_ms: u64, writer: Writer) -> Self {
        Log {
            tail: LogTail::open(path.clone(), TAIL_BYTES),
            path,
            restarts: 0,
            progress: Progress::new(changed_ms, writer),
            writer,
            changed_ms,
            unreadable: false,
        }
    }

    /// Notes when the log last changed. False if it is gone, or no longer a
    /// plain file inside `root`.
    fn check(&mut self, root: &Path) -> bool {
        let changed_ms = is_reached_without_links(root, &self.path)
            .then(|| plain_file_changed_ms(&self.path))
            .flatten();
        if let Some(changed_ms) = changed_ms {
            self.changed_ms = changed_ms;
        }
        changed_ms.is_some()
    }

    /// Reads what is new. `see_folder` gets the folder of each step.
    fn read(&mut self, now_ms: u64, mut see_folder: impl FnMut(&str)) {
        let lines = self.tail.new_lines();
        self.unreadable = lines.is_err();
        let Ok(lines) = lines else { return };
        if self.restarts != self.tail.restarts() {
            self.restarts = self.tail.restarts();
            self.progress = Progress::new(self.changed_ms, self.writer);
        }
        for line in lines {
            let record = parse(&line, self.writer);
            if let Record::Step(entry) = &record
                && let Some(cwd) = &entry.cwd
            {
                see_folder(cwd);
            }
            self.progress.add(record, now_ms);
        }
        if self.tail.began_at_the_start() {
            self.progress.whole_log_was_read();
        }
    }
}

struct SessionLog {
    log: Log,
    /// Name of the folder that holds the log: the start folder, encoded.
    folder: String,
    project: Option<String>,
    start_was_read: bool,
}

impl SessionLog {
    fn new(path: PathBuf, changed_ms: u64, home: &[String]) -> Self {
        let folder = path.parent().and_then(Path::file_name);
        let folder = folder.map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        SessionLog {
            log: Log::new(path, changed_ms, Writer::Session),
            // The home folder's real name is usually the user's.
            project: home.contains(&folder).then(|| "Home".to_string()),
            folder,
            start_was_read: false,
        }
    }

    fn read(&mut self, now_ms: u64) {
        let (folder, project) = (&self.folder, &mut self.project);
        let mut see_folder = |cwd: &str| {
            if project.is_none() {
                *project = project_name(cwd, folder);
            }
        };
        self.log.read(now_ms, &mut see_folder);
        // A session that moved away may name its start folder only at the start.
        if !self.start_was_read {
            self.start_was_read = true;
            if self.project.is_none() {
                self.read_start();
            }
        }
    }

    fn read_start(&mut self) {
        for line in first_lines(&self.log.path, HEAD_BYTES).unwrap_or_default() {
            if let Record::Step(entry) = parse(&line, Writer::Session)
                && let Some(project) = entry.cwd.and_then(|cwd| project_name(&cwd, &self.folder))
            {
                self.project = Some(project);
                return;
            }
        }
    }

    fn to_session(&self, id: &str, helpers: Vec<Helper>) -> Session {
        let progress = &self.log.progress;
        Session {
            key: SessionKey {
                agent: AgentKind::Claude,
                id: id.to_string(),
            },
            project: self
                .project
                .clone()
                .unwrap_or_else(|| "Project".to_string()),
            activity: progress.activity,
            since_ms: progress.since_ms,
            seen_ms: self.log.changed_ms,
            steps: progress.steps.clone(),
            helpers,
        }
    }
}

struct HelperLog {
    /// ID of the session that started it.
    session: String,
    id: String,
    created_ms: u64,
    meta: MetaFile,
    log: Log,
    running: bool,
}

impl HelperLog {
    fn to_helper(&self) -> Helper {
        let progress = &self.log.progress;
        Helper {
            id: self.id.clone(),
            kind: self.meta.last.kind,
            activity: progress.activity,
            since_ms: progress.since_ms,
            steps: progress.steps.clone(),
        }
    }
}

/// The file beside a helper's log that says what it is.
struct MetaFile {
    path: PathBuf,
    /// Its size and time of change when it was last read.
    stamp: Option<(u64, Option<SystemTime>)>,
    last: Meta,
}

#[derive(Clone, Copy)]
struct Meta {
    kind: HelperKind,
    finished: bool,
}

impl MetaFile {
    fn new(path: PathBuf) -> Self {
        MetaFile {
            path,
            stamp: None,
            last: Meta::UNKNOWN,
        }
    }

    /// What the file says now. It is opened only if it changed.
    fn read(&mut self, root: &Path) -> Meta {
        let stamp = is_reached_without_links(root, &self.path)
            .then(|| fs::symlink_metadata(&self.path).ok())
            .flatten()
            .map(|file| (file.len(), file.modified().ok()));
        if stamp != self.stamp {
            self.stamp = stamp;
            self.last = stamp
                .and_then(|_| Meta::parse(&self.path))
                .unwrap_or(Meta::UNKNOWN);
        }
        self.last
    }
}

impl Meta {
    /// A missing or half-written file: running, of no known kind.
    const UNKNOWN: Meta = Meta {
        kind: HelperKind::Other,
        finished: false,
    };

    fn parse(path: &Path) -> Option<Meta> {
        #[derive(Deserialize)]
        struct Fields {
            #[serde(default, rename = "agentType", deserialize_with = "helper_kind")]
            kind: Option<HelperKind>,
            #[serde(default)]
            finished: bool,
        }

        let (file, _) = open_plain(path).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_META_BYTES).read_to_end(&mut bytes).ok()?;
        let fields: Fields = from_json(&bytes)?;
        Some(Meta {
            kind: fields.kind.unwrap_or(HelperKind::Other),
            finished: fields.finished,
        })
    }
}

/// The name in lower case, if it is a full UUID and nothing else.
fn session_id(name: &str) -> Option<String> {
    let is_uuid = name.len() == 36
        && name.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        });
    is_uuid.then(|| name.to_ascii_lowercase())
}

/// The ID itself if it is plain hex. Otherwise a hash, because it may hold a
/// name that the user chose.
fn helper_id(id: &str) -> String {
    if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        id.to_string()
    } else {
        format!("{:016x}", hash_of(id))
    }
}

/// How Claude Code writes a character in the name of a log folder, and how
/// often: it replaces each UTF-16 unit of what is no plain letter or digit.
fn encode_char(c: char) -> (char, usize) {
    match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => (c, 1),
        _ => ('-', c.len_utf16()),
    }
}

/// The name that Claude Code gives to the log folder of a start folder.
fn encode(path: &str) -> String {
    path.chars()
        .map(encode_char)
        .flat_map(|(c, times)| std::iter::repeat_n(c, times))
        .collect()
}

/// The name of the start folder, if `cwd` is in the folder whose logs are in
/// `folder`. Claude Code cuts folder names over 200 characters, so those are
/// never found.
fn project_name(cwd: &str, folder: &str) -> Option<String> {
    if !cwd.starts_with('/') {
        return None;
    }
    let start = Path::new(&cwd[..start_len(cwd.chars(), folder)?]);
    let name = start.file_name()?.to_str()?;
    // The whole path in one name would show more than the project.
    let is_whole_path = encode(name).trim_start_matches('-') == folder.trim_start_matches('-');
    (!is_whole_path).then(|| name.to_string())
}

/// The length in bytes of the start of `path` whose log folder is `folder`, if
/// it ends where a folder's name ends. Reads no more than that and the next
/// character, because a log can hold a path of any length.
fn start_len(mut path: impl Iterator<Item = char>, folder: &str) -> Option<usize> {
    let mut rest = folder.chars();
    let mut len = 0;
    while !rest.as_str().is_empty() {
        let c = path.next()?;
        let (encoded, times) = encode_char(c);
        if !(0..times).all(|_| rest.next() == Some(encoded)) {
            return None;
        }
        len += c.len_utf8();
    }
    matches!(path.next(), None | Some('/')).then_some(len)
}

fn since_epoch_ms(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

/// When a file last changed. `None` if it is missing, a link or no plain file.
fn plain_file_changed_ms(path: &Path) -> Option<u64> {
    let file = fs::symlink_metadata(path).ok()?;
    let modified = file.is_file().then(|| file.modified().ok())??;
    Some(since_epoch_ms(modified))
}

/// Whether an entry is a folder itself, not a link to one.
fn is_folder(entry: &fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|kind| kind.is_dir())
}

/// Whether every folder between `root` and `path` is a folder and not a link.
fn is_reached_without_links(root: &Path, path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .take_while(|folder| *folder != root)
        .all(|folder| fs::symlink_metadata(folder).is_ok_and(|entry| entry.is_dir()))
}

#[cfg(test)]
mod tests {
    use super::records::testing::*;
    use super::*;
    use crate::model::{Activity, OnlineKind, StepKind};
    use serde_json::{Value, json};
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::slice::from_ref;
    use std::time::Duration;

    const MINUTE: i64 = 60;
    const A: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";
    /// A home folder with Claude logs. Its project is `<home>/work/robot`.
    struct Home {
        dir: tempfile::TempDir,
    }

    impl Home {
        fn new() -> Self {
            let home = Home {
                dir: tempfile::tempdir().unwrap(),
            };
            fs::create_dir_all(home.projects()).unwrap();
            home
        }

        fn projects(&self) -> PathBuf {
            self.dir.path().join(".claude/projects")
        }

        fn claude(&self) -> Claude {
            Claude::new(self.projects())
        }

        fn start(&self) -> PathBuf {
            self.dir.path().join("work/robot")
        }

        /// The folder with the logs of sessions started in `start`.
        fn logs_of(&self, start: &Path) -> PathBuf {
            self.projects().join(encode(start.to_str().unwrap()))
        }

        fn log(&self, id: &str) -> PathBuf {
            self.logs_of(&self.start()).join(format!("{id}.jsonl"))
        }

        fn helper(&self, id: &str, name: &str) -> PathBuf {
            let session = self.log(id).with_extension("");
            session.join("subagents").join(format!("{name}.jsonl"))
        }
    }

    /// Adds records to a log, last changed at `at`.
    fn write(path: &Path, records: &[Value], at: i64) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for record in records {
            writeln!(file, "{record}").unwrap();
        }
        touch(path, at);
    }

    fn touch(path: &Path, at: i64) {
        let time = UNIX_EPOCH + Duration::from_millis(ms(at));
        let file = OpenOptions::new().append(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.key.id.as_str()).collect()
    }

    #[test]
    fn seen_is_the_last_change_to_the_log() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Bash", -90)], -60);
        assert_eq!(home.claude().sessions(NOW)[0].seen_ms, ms(-60));
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn project_is_the_folder_name() {
        let home = Home::new();
        let work = home.dir.path().join("work");
        let project = |start: &Path, cwds: &[&Path]| {
            let records: Vec<Value> = cwds
                .iter()
                .map(|cwd| with(message("x", -5), "cwd", json!(cwd)))
                .collect();
            let logs = home.logs_of(start);
            write(&logs.join(format!("{A}.jsonl")), &records, 0);
            let project = home.claude().sessions(NOW).remove(0).project;
            fs::remove_dir_all(logs).unwrap();
            project
        };
        let robot = work.join("my robot.v2");
        assert_eq!(project(&robot, &[&robot]), "my robot.v2");
        // The session moved into a folder below, or away and back.
        assert_eq!(project(&robot, &[&robot.join("src/deep")]), "my robot.v2");
        assert_eq!(project(&robot, &[&work, &robot]), "my robot.v2");
        let emoji = work.join("é🤖");
        assert_eq!(project(&emoji, &[&emoji]), "é🤖");
        // The user's home.
        assert_eq!(project(home.dir.path(), &[home.dir.path()]), "Home");
        assert_eq!(project(home.dir.path(), &[&work]), "Home");
        // Nothing matches.
        assert_eq!(project(&robot, &[&work.join("other")]), "Project");
        assert_eq!(project(&robot, &[]), "Project");
    }

    #[test]
    fn an_odd_folder_gives_no_project_name() {
        let folder = "-home-x-work-robot";
        assert_eq!(project_name("/home/x/work/robot", folder).unwrap(), "robot");
        for cwd in [
            "-home-x-work-robot",
            "/home-x-work-robot",
            "/home-x-work-robot/src",
            "home/x/work/robot",
            ".home/x/work/robot",
            "/home/x/work/robots",
            "",
        ] {
            assert_eq!(project_name(cwd, folder), None, "{cwd}");
        }
        // Right under the root, the name alone is the whole folder name.
        assert_eq!(project_name("/robot", "-robot"), None);
        assert_eq!(project_name("/.robot", "--robot"), None);
        assert_eq!(project_name("/", "-"), None);
    }

    #[test]
    fn no_more_of_a_path_is_read_than_the_folder_name_is_long() {
        let path = "/x".repeat(2048);
        let mut read = 0;
        let found = start_len(path.chars().inspect(|_| read += 1), "-x-x-x");
        assert_eq!(found, Some(6));
        assert!(read <= 7, "{read} characters were read");
    }

    #[test]
    fn folder_names_are_encoded_like_claude_code_does() {
        assert_eq!(encode("/home/x_y/a.b-C 9"), "-home-x-y-a-b-C-9");
        // One for each UTF-16 unit.
        assert_eq!(encode("é🤖"), "---");
    }

    #[cfg(unix)]
    #[test]
    fn home_is_recognised_behind_a_link() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        let link = home.dir.path().join("link");
        let real = home.dir.path().join("real");
        fs::create_dir_all(real.join(".claude/projects")).unwrap();
        symlink(&real, &link).unwrap();
        for start in [&link, &real] {
            let logs = real
                .join(".claude/projects")
                .join(encode(start.to_str().unwrap()));
            let record = with(message("x", -5), "cwd", json!(start));
            write(&logs.join(format!("{A}.jsonl")), &[record], 0);
            let mut claude = Claude::new(link.join(".claude/projects"));
            assert_eq!(claude.sessions(NOW)[0].project, "Home");
            fs::remove_dir_all(logs).unwrap();
        }
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn project_is_found_at_the_start_of_a_long_log() {
        let home = Home::new();
        let log = home.log(A);
        write(
            &log,
            &[with(message("x", -9), "cwd", json!(home.start()))],
            0,
        );
        let filler = with(message("x", -8), "pad", json!("x".repeat(1000)));
        write(&log, &vec![filler; 600], 0);
        assert!(fs::metadata(&log).unwrap().len() > TAIL_BYTES);
        assert_eq!(home.claude().sessions(NOW)[0].project, "robot");
    }

    #[test]
    fn helper_appears_and_finishes() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Agent", -60)], -60);
        let mut claude = home.claude();
        assert!(claude.sessions(NOW)[0].helpers.is_empty());

        let log = home.helper(A, "agent-a1b2");
        let records = [message("x", 1), tool("1", "Bash", 2)]
            .map(|record| with(record, "isSidechain", json!(true)));
        write(&log, &records, 2);
        let meta = log.with_extension("meta.json");
        fs::write(&meta, r#"{"agentType":"Explore"}"#).unwrap();
        let session = claude.sessions(ms(5)).remove(0);
        assert_eq!(session.activity, Activity::Thinking);
        let helper = &session.helpers[0];
        assert_eq!(
            (helper.id.as_str(), helper.kind),
            ("a1b2", HelperKind::Explore)
        );
        assert_eq!(
            (helper.activity, helper.since_ms),
            (Activity::Command, ms(2))
        );
        assert_eq!(
            kinds(&helper.steps),
            [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)]
        );

        // Seen at once, without waiting for the next look for new logs.
        fs::write(&meta, r#"{"agentType":"Explore","finished":true}"#).unwrap();
        assert!(claude.sessions(ms(6))[0].helpers.is_empty());
    }

    #[test]
    fn a_silent_helper_is_no_longer_running() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Agent", -60)], 0);
        write(&home.helper(A, "agent-a1"), &[message("x", 0)], 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(ms(10 * MINUTE - 1))[0].helpers.len(), 1);
        assert!(claude.sessions(ms(10 * MINUTE))[0].helpers.is_empty());
    }

    #[test]
    fn a_helper_never_waits_for_the_user() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Agent", -60)], 0);
        let records = [message("x", -9), text("end_turn", -5)];
        write(&home.helper(A, "agent-a1"), &records, 0);
        let helper = home.claude().sessions(NOW)[0].helpers.remove(0);
        assert_eq!(helper.activity, Activity::Thinking);
        assert_eq!(helper.since_ms, ms(-9));
    }

    #[test]
    fn helper_kinds_come_from_the_meta_file() {
        let kind = |meta: Option<&str>| {
            let home = Home::new();
            write(&home.log(A), &[tool("1", "Agent", -60)], 0);
            let log = home.helper(A, "agent-a1");
            write(&log, &[message("x", 0)], 0);
            if let Some(meta) = meta {
                fs::write(log.with_extension("meta.json"), meta).unwrap();
            }
            home.claude().sessions(NOW)[0].helpers[0].kind
        };
        assert_eq!(
            kind(Some(r#"{"agentType":"general-purpose"}"#)),
            HelperKind::General
        );
        assert_eq!(kind(Some(r#"{"agentType":"Plan"}"#)), HelperKind::Plan);
        assert_eq!(kind(Some(r#"{"agentType":5}"#)), HelperKind::Other);
        assert_eq!(kind(Some("{half")), HelperKind::Other);
        assert_eq!(kind(None), HelperKind::Other);
    }

    #[test]
    fn custom_helper_type_becomes_other() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Agent", -60)], 0);
        let log = home.helper(A, "agent-a1");
        write(&log, &[message("x", 0)], 0);
        let meta = json!({"agentType": MARKER, "description": MARKER});
        fs::write(log.with_extension("meta.json"), meta.to_string()).unwrap();
        let sessions = home.claude().sessions(NOW);
        assert_eq!(sessions[0].helpers[0].kind, HelperKind::Other);
        assert!(!format!("{sessions:?}").contains(MARKER));
    }

    #[test]
    fn a_helper_id_is_hex_or_a_hash() {
        assert_eq!(helper_id("00ffA9"), "00ffA9");
        for name in [MARKER, "", "é", "xyz"] {
            let id = helper_id(name);
            assert_eq!(id.len(), 16);
            assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
        assert_ne!(helper_id("x-one"), helper_id("x-two"));
    }

    #[test]
    fn a_session_file_must_be_named_by_a_uuid() {
        let home = Home::new();
        for name in ["notes", "aaaaaaaa-0000-4000-8000-00000000000g", ""] {
            write(&home.log(name), &[message("x", 0)], 0);
        }
        assert!(home.claude().sessions(NOW).is_empty());
        // Commands carry the ID in lower case.
        write(&home.log(&A.to_uppercase()), &[message("x", 0)], 0);
        assert_eq!(ids(&home.claude().sessions(NOW)), [A]);
    }

    #[test]
    fn the_same_session_in_two_folders_is_shown_once() {
        for (here, elsewhere) in [(-20, -5), (-5, -20)] {
            let home = Home::new();
            let moved = home.logs_of(Path::new("/elsewhere"));
            let tool_at = |at| tool("1", if at == -5 { "Bash" } else { "Read" }, at);
            write(&home.log(A), &[tool_at(here)], here);
            let log = moved.join(format!("{A}.jsonl"));
            write(&log, &[tool_at(elsewhere)], elsewhere);
            let sessions = home.claude().sessions(NOW);
            assert_eq!(ids(&sessions), [A]);
            assert_eq!(sessions[0].activity, Activity::Command);
        }
    }

    #[test]
    fn a_quiet_session_is_hidden_after_thirty_minutes() {
        let home = Home::new();
        write(&home.log(A), &[message("x", 0)], 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(ms(30 * MINUTE - 1)).len(), 1);
        assert!(claude.sessions(ms(30 * MINUTE)).is_empty());
        // New work brings it back.
        write(&home.log(A), &[message("x", 31 * MINUTE)], 31 * MINUTE);
        assert_eq!(claude.sessions(ms(32 * MINUTE)).len(), 1);
    }

    #[test]
    fn a_running_tool_keeps_its_session_shown_for_two_hours() {
        let home = Home::new();
        write(&home.log(A), &[tool("1", "Bash", 0)], 0);
        let idle = [tool("1", "Bash", -9), result("1", -5), text("end_turn", 0)];
        write(&home.log(B), &idle, 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW).len(), 2);
        assert_eq!(ids(&claude.sessions(ms(45 * MINUTE))), [A]);
        // Also when it is first seen by then.
        assert_eq!(ids(&home.claude().sessions(ms(45 * MINUTE))), [A]);
        assert_eq!(ids(&claude.sessions(ms(120 * MINUTE - 1))), [A]);
        assert!(claude.sessions(ms(120 * MINUTE)).is_empty());
        assert!(home.claude().sessions(ms(121 * MINUTE)).is_empty());
    }

    #[test]
    fn a_local_command_is_not_a_step() {
        let home = Home::new();
        let records = [
            text("end_turn", -120 * MINUTE),
            message("<command-name>x", -1),
            message("<local-command-stdout>x", 0),
        ];
        write(&home.log(A), &records, 0);
        assert!(home.claude().sessions(NOW).is_empty());
    }

    #[test]
    fn a_log_without_messages_is_waiting() {
        let mode = json!({"type": "mode", "mode": MARKER});
        let cleared = [
            message("<command-name>x", -6),
            local_command("<local-command-stdout>x", -5),
        ];
        let command = message("<command-name>x", -6);
        let added = with(message("x", -7), "isMeta", json!(true));
        for records in [
            from_ref(&mode),
            &cleared,
            from_ref(&command),
            from_ref(&added),
            &[added.clone(), command.clone()],
        ] {
            let home = Home::new();
            write(&home.log(A), records, -5);
            let mut claude = home.claude();
            let session = claude.sessions(NOW).remove(0);
            assert_eq!(session.activity, Activity::Waiting);
            assert_eq!(session.since_ms, ms(-5));
            assert!(claude.problems().is_empty());
            write(&home.log(A), &[message("x", 0)], 0);
            assert_eq!(claude.sessions(NOW)[0].activity, Activity::Thinking);
        }
        // What follows may be of a format this version does not know.
        let home = Home::new();
        write(&home.log(A), from_ref(&mode), -5);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW)[0].activity, Activity::Waiting);
        write(&home.log(A), &[json!({"type": "assistant"})], 0);
        assert_eq!(claude.sessions(NOW)[0].activity, Activity::Thinking);
        assert_eq!(claude.problems().len(), 1);
        // The messages may be in the part of a long log that is not read.
        let home = Home::new();
        let filler = with(mode, "pad", json!("x".repeat(1000)));
        write(&home.log(A), &vec![filler; 600], 0);
        assert_eq!(home.claude().sessions(NOW)[0].activity, Activity::Thinking);
    }

    #[test]
    fn a_touched_log_without_steps_for_two_hours_is_hidden() {
        let home = Home::new();
        let hours = 2 * 60 * MINUTE;
        let records = [
            text("end_turn", -hours),
            json!({"type": "custom-title", "customTitle": MARKER}),
            with(message("x", 0), "isMeta", json!(true)),
        ];
        write(&home.log(A), &records, 0);
        assert!(home.claude().sessions(NOW).is_empty());
        assert_eq!(home.claude().sessions(ms(-1)).len(), 1);
    }

    #[test]
    fn a_running_helper_keeps_its_session_shown() {
        let home = Home::new();
        let long_ago = -3 * 60 * MINUTE;
        let records = [tool("1", "Agent", long_ago)];
        write(&home.log(A), &records, long_ago);
        write(&home.log(B), &records, long_ago);
        write(&home.helper(A, "agent-a1"), &[message("x", 0)], 0);
        let sessions = home.claude().sessions(NOW);
        assert_eq!(ids(&sessions), [A]);
        assert_eq!(sessions[0].steps.len(), 1);
    }

    #[test]
    fn of_very_many_logs_only_the_newest_are_read() {
        let home = Home::new();
        let id = |n: usize| format!("{n:08}-0000-4000-8000-000000000000");
        for n in 0..MAX_LOGS + 3 {
            let at = -(n as i64) - 1;
            write(&home.log(&id(n)), &[message("x", at)], at);
        }
        // The oldest log of all, but its helper is at work.
        let last = id(MAX_LOGS + 2);
        write(&home.helper(&last, "agent-a1"), &[message("x", 0)], 0);
        let mut claude = home.claude();
        let mut expected: Vec<String> = (0..MAX_LOGS - 1).map(id).collect();
        expected.push(last);
        assert_eq!(ids(&claude.sessions(NOW)), expected);
        let opened = |session: &&SessionLog| session.log.tail.restarts() > 0;
        assert_eq!(claude.sessions.values().filter(opened).count(), MAX_LOGS);
    }

    #[test]
    fn of_very_many_helpers_only_some_are_read() {
        let home = Home::new();
        write(&home.log(A), &[message("x", 0)], 0);
        for n in 0..MAX_HELPER_LOGS + 3 {
            let log = home.helper(A, &format!("agent-{n}"));
            write(&log, &[message("x", 0)], 0);
        }
        let sessions = home.claude().sessions(NOW);
        assert_eq!(sessions[0].helpers.len(), MAX_HELPER_LOGS);
    }

    #[test]
    fn helper_folders_of_old_sessions_are_listed_now_and_then() {
        let home = Home::new();
        let long_ago = -3 * 60 * MINUTE;
        write(&home.log(A), &[tool("1", "Agent", long_ago)], long_ago);
        write(&home.log(B), &[message("x", 0)], 0);
        let mut claude = home.claude();
        assert_eq!(ids(&claude.sessions(NOW)), [B]);
        // A helper of a session in use is found at the next look.
        write(&home.helper(B, "agent-b1"), &[message("x", 5)], 5);
        write(&home.helper(A, "agent-a1"), &[message("x", 5)], 5);
        let sessions = claude.sessions(ms(5));
        assert_eq!(ids(&sessions), [B]);
        assert_eq!(sessions[0].helpers.len(), 1);
        // That of an old one takes longer, and then stays.
        touch(&home.helper(A, "agent-a1"), 5 * MINUTE);
        assert_eq!(ids(&claude.sessions(ms(5 * MINUTE))), [A, B]);
        assert_eq!(ids(&claude.sessions(ms(5 * MINUTE + 5))), [A, B]);
        // So does the folder of a session that is used again.
        fs::remove_file(home.helper(A, "agent-a1")).unwrap();
        assert_eq!(ids(&claude.sessions(ms(5 * MINUTE + 10))), [B]);
        touch(&home.log(A), 5 * MINUTE + 15);
        write(
            &home.helper(A, "agent-a2"),
            &[message("x", 0)],
            5 * MINUTE + 15,
        );
        assert_eq!(ids(&claude.sessions(ms(5 * MINUTE + 15))), [A, B]);
    }

    #[cfg(unix)]
    #[test]
    fn a_log_that_cannot_be_read_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let log = home.log(A);
        write(&log, &[message("x", 0)], 0);
        fs::set_permissions(&log, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&log).is_ok() {
            return; // The administrator can read everything.
        }
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW)[0].activity, Activity::Thinking);
        assert_eq!(claude.problems(), ["1 Claude log could not be read."]);
    }

    #[test]
    fn looks_for_new_logs_every_five_seconds_and_reads_known_ones_each_time() {
        let home = Home::new();
        write(&home.log(A), &[message("x", 0)], 0);
        let mut claude = home.claude();
        claude.sessions(NOW);
        write(&home.log(B), &[message("x", 1)], 1);
        write(&home.log(A), &[tool("1", "Bash", 1)], 1);
        let sessions = claude.sessions(ms(4));
        assert_eq!(ids(&sessions), [A]);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(ids(&claude.sessions(ms(5))), [A, B]);
    }

    #[test]
    fn logs_that_are_too_old_are_not_opened() {
        let home = Home::new();
        write(&home.log(A), &[message("x", 0)], -121 * MINUTE);
        // Known because of its helper, which has finished.
        write(&home.log(B), &[message("x", 0)], -121 * MINUTE);
        let helper = home.helper(B, "agent-a1");
        write(&helper, &[message("x", 0)], 0);
        fs::write(helper.with_extension("meta.json"), r#"{"finished":true}"#).unwrap();
        let mut claude = home.claude();
        assert!(claude.sessions(NOW).is_empty());
        let opened = |log: &Log| log.tail.restarts() > 0;
        assert!(!claude.sessions.values().any(|session| opened(&session.log)));
        assert!(!claude.helpers.values().any(|helper| opened(&helper.log)));
    }

    #[test]
    fn a_replaced_log_starts_over() {
        let home = Home::new();
        let log = home.log(A);
        write(&log, &[message("x", -9), tool("1", "Bash", -8)], -8);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW)[0].activity, Activity::Command);
        fs::remove_file(&log).unwrap();
        write(&log, &[tool("2", "Read", 1)], 1);
        let session = claude.sessions(ms(1)).remove(0);
        assert_eq!(session.activity, Activity::Files);
        assert_eq!(kinds(&session.steps), [(StepKind::ReadFile, 1)]);
    }

    #[test]
    fn unknown_record_types_are_ignored() {
        let home = Home::new();
        let records = [
            tool("1", "Bash", -9),
            json!({"type": "new-kind", "message": MARKER, "timestamp": stamp(-5)}),
            json!({"type": "assistant", "new": MARKER}),
        ];
        write(&home.log(A), &records, 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW)[0].activity, Activity::Command);
        assert!(claude.problems().is_empty());
    }

    #[test]
    fn a_new_session_without_messages_is_not_a_problem() {
        let home = Home::new();
        let records = [
            json!({"type": "mode", "mode": MARKER}),
            json!({"type": "system", "subtype": MARKER}),
            json!({"type": "new-kind", "x": MARKER}),
        ];
        write(&home.log(A), &records, 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW).len(), 1);
        assert!(claude.problems().is_empty());
    }

    #[test]
    fn unrecognised_log_keeps_the_session_and_reports_a_problem() {
        let home = Home::new();
        write(
            &home.log(A),
            &[json!({"type": "session"}), json!({"type": "turn"})],
            -5,
        );
        let mut claude = home.claude();
        let session = claude.sessions(NOW).remove(0);
        assert_eq!(session.activity, Activity::Thinking);
        assert_eq!(session.since_ms, ms(-5));
        assert!(session.steps.is_empty());
        assert_eq!(
            claude.problems(),
            ["1 Claude log has a format this version does not recognise."]
        );
        write(
            &home.log(B),
            &[json!([1, {"a": 2}]), json!({"type": "user"})],
            0,
        );
        claude.sessions(ms(5));
        assert_eq!(
            claude.problems(),
            ["2 Claude logs have a format this version does not recognise."]
        );
        // Readable again.
        write(&home.log(A), &[message("x", 6)], 6);
        write(&home.log(B), &[message("x", 6)], 6);
        claude.sessions(ms(6));
        assert!(claude.problems().is_empty());
    }

    #[test]
    fn replies_that_cannot_be_read_are_a_problem_even_if_messages_can() {
        let home = Home::new();
        let unreadable = json!({"type": "assistant", "text": MARKER, "timestamp": stamp(-5)});
        write(&home.log(A), &[message("x", -9), unreadable.clone()], 0);
        let mut claude = home.claude();
        let session = claude.sessions(NOW).remove(0);
        assert_eq!(session.activity, Activity::Thinking);
        assert!(session.steps.is_empty());
        assert_eq!(claude.problems().len(), 1);
        // One broken record among good ones is not.
        write(&home.log(A), &[tool("1", "Bash", 1), unreadable], 1);
        let session = claude.sessions(ms(1)).remove(0);
        assert_eq!(session.activity, Activity::Command);
        assert!(claude.problems().is_empty());
    }

    #[test]
    fn no_log_folder_is_not_a_problem() {
        let mut claude = Claude::new(PathBuf::from("/nonexistent/.claude/projects"));
        assert!(claude.sessions(NOW).is_empty());
        assert!(claude.problems().is_empty());
        // A file in its place is.
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut claude = Claude::new(file.path().to_path_buf());
        assert!(claude.sessions(NOW).is_empty());
        assert_eq!(
            claude.problems(),
            ["1 Claude log folder could not be read."]
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        let outside = home.dir.path().join("outside");
        let log = outside.join(format!("{A}.jsonl"));
        write(&log, &[message("x", 0)], 0);
        let helper = outside.join("agent-a1.jsonl");
        write(&helper, &[message("x", 0)], 0);

        // A linked project folder, session log, helper folder and helper log.
        symlink(&outside, home.projects().join("linked")).unwrap();
        let logs = home.logs_of(&home.start());
        fs::create_dir_all(&logs).unwrap();
        symlink(&log, home.log(A)).unwrap();
        let mut claude = home.claude();
        assert!(claude.sessions(NOW).is_empty());
        assert!(claude.sessions.is_empty(), "not even looked at");

        write(&home.log(B), &[message("x", 0)], 0);
        let session = home.log(B).with_extension("");
        fs::create_dir(&session).unwrap();
        symlink(&outside, session.join("subagents")).unwrap();
        let mut claude = home.claude();
        assert!(claude.sessions(NOW)[0].helpers.is_empty());
        assert!(claude.helpers.is_empty(), "not even looked at");
        fs::remove_file(session.join("subagents")).unwrap();
        fs::create_dir(session.join("subagents")).unwrap();
        symlink(&helper, home.helper(B, "agent-a1")).unwrap();
        assert!(home.claude().sessions(NOW)[0].helpers.is_empty());

        // A linked meta file is not read.
        fs::remove_file(home.helper(B, "agent-a1")).unwrap();
        write(&home.helper(B, "agent-a1"), &[message("x", 0)], 0);
        let meta = outside.join("meta");
        fs::write(&meta, r#"{"agentType":"Plan"}"#).unwrap();
        symlink(
            &meta,
            home.helper(B, "agent-a1").with_extension("meta.json"),
        )
        .unwrap();
        let sessions = home.claude().sessions(NOW);
        assert_eq!(sessions[0].helpers[0].kind, HelperKind::Other);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_becomes_a_link_is_not_followed() {
        use std::os::unix::fs::symlink;
        let home = Home::new();
        write(&home.log(A), &[message("x", 0)], 0);
        let mut claude = home.claude();
        assert_eq!(claude.sessions(NOW).len(), 1);
        let logs = home.logs_of(&home.start());
        let outside = home.dir.path().join("outside");
        fs::rename(&logs, &outside).unwrap();
        symlink(&outside, &logs).unwrap();
        assert!(claude.sessions(ms(1)).is_empty());
    }

    #[test]
    fn hostile_content_never_panics() {
        let home = Home::new();
        let nested = |open: &str, close: &str| {
            format!("{}{}", open.repeat(200_000), close.repeat(200_000)).into_bytes()
        };
        let within = |value: &[u8]| {
            let mut line = br#"{"type":"user","message":{"content":"#.to_vec();
            line.extend(value);
            line.extend(b"}}");
            line
        };
        let mut lines = vec![
            b"\xff\xfe\x00{".to_vec(),
            b"{\"type\":\"user\",\"message\":{\"content\":\"\xff\"}}".to_vec(),
            nested("[", "]"),
            nested("{\"a\":", "}"),
            within(&nested("[", "]")),
            within(b"5"),
            within(br#"[{"type":["tool_result"],"tool_use_id":{"a":1}}]"#),
            within(br#"[null, 5]"#),
            b"null".to_vec(),
            br#"["user"]"#.to_vec(),
            br#"{"type":"user","type":"user"}"#.to_vec(),
            br#"{"type":"assistant","timestamp":"\ud800","message":{"content":[]}}"#.to_vec(),
        ];
        // Text that is not valid UTF-8 in a field that is not needed.
        let bash = tool("1", "Bash", -5).to_string().replace(MARKER, "\u{1}");
        let raw: Vec<u8> = bash.replace("\\u0001", "\u{1}").into_bytes();
        lines.push(
            raw.iter()
                .map(|b| if *b == 1 { 0xff } else { *b })
                .collect(),
        );
        let log = home.log(A);
        write(&log, &[], 0);
        let mut file = OpenOptions::new().append(true).open(&log).unwrap();
        let mut claude = home.claude();
        let mut last = None;
        for line in lines {
            file.write_all(&line).unwrap();
            file.write_all(b"\n").unwrap();
            touch(&log, 0);
            last = claude.sessions(NOW).pop();
        }
        assert_eq!(last.unwrap().activity, Activity::Command);
    }

    /// Copies the fixtures to `to`, as if written just now.
    fn copy_fixtures(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_fixtures(&entry.path(), &target);
            } else {
                fs::write(&target, fs::read(entry.path()).unwrap()).unwrap();
                touch(&target, 0);
            }
        }
    }

    #[test]
    fn no_marker_text_survives() {
        let home = Home::new();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/projects");
        copy_fixtures(&fixtures, &home.projects());
        let mut claude = home.claude();
        let mut sessions = claude.sessions(NOW);
        sessions.sort_by(|a, b| a.key.cmp(&b.key));
        let problems = claude.problems();

        // Everything was read, so the check below means something.
        assert_eq!(sessions.len(), 5);
        let helpers: usize = sessions.iter().map(|s| s.helpers.len()).sum();
        assert_eq!(helpers, 3);
        let projects: Vec<&str> = sessions.iter().map(|s| s.project.as_str()).collect();
        assert_eq!(projects, ["robot", "robot", "Project", "Project", "robot"]);
        assert_eq!(sessions[0].activity, Activity::Online(OnlineKind::App));
        assert_eq!(sessions[1].activity, Activity::Waiting);
        assert_eq!(sessions[3].activity, Activity::Command);
        assert_eq!(sessions[4].activity, Activity::Waiting);
        assert!(sessions[4].steps.is_empty());
        assert_eq!(
            problems,
            ["2 Claude logs have a format this version does not recognise."]
        );

        let json = serde_json::to_string(&sessions).unwrap();
        for output in [json, format!("{sessions:?}"), problems.join("\n")] {
            assert!(!output.contains(MARKER));
            assert!(!output.to_lowercase().contains("marker"));
        }
    }
}
