//! Reads what Hermes sessions are doing, from its SQLite database.
//!
//! The database holds prompts, commands and file contents. The query takes
//! out the names and IDs of tool calls; those names reach this code, but no
//! text leaves it: this file reduces them to kinds, times, counts and
//! hashes, and the one user text is the last folder name of a session's
//! `cwd`, its project. The arguments of tools and the text of messages
//! never reach this code.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params, params_from_iter};

use super::Agent;
use crate::model::{
    Activity, AgentKind, Helper, HelperKind, OnlineKind, Session, SessionKey, Step, StepKind,
};

const MINUTE_MS: u64 = 60 * 1000;
/// A session leaves the view when its newest message is this old.
const SESSION_QUIET_MS: u64 = 30 * MINUTE_MS;
/// The same while a tool is still running or the session waits for the user.
const TOOL_QUIET_MS: u64 = 120 * MINUTE_MS;
/// A helper leaves the view when its newest message is this old.
const HELPER_QUIET_MS: u64 = 10 * MINUTE_MS;
/// A message dated further ahead than this is ignored, so that a wrong clock
/// cannot keep a session in the view forever.
const FUTURE_MS: u64 = MINUTE_MS;

/// The collector shows only some of these.
const MAX_LISTED: usize = 32;
/// Helpers over all sessions together. The collector shows only some of these.
const MAX_HELPERS_LISTED: usize = 32;
/// The newest messages that decide which sessions have work.
const WINDOW: i64 = 2000;
/// The newest messages read of one session.
const MAX_MESSAGES: i64 = 64;
const MAX_STEPS: usize = 8;
/// Sessions are looked up in batches of this size.
const BATCH: usize = 500;
const BUSY_TIMEOUT: Duration = Duration::from_millis(50);

/// The problem reported when the database cannot be read.
const UNREADABLE: &str = "Hermes' sessions could not be read.";

/// The sessions of Hermes, from its database.
pub struct Hermes {
    database: PathBuf,
    /// The folder that contains the database's folder. A session started
    /// there is in the user's home.
    home: Option<PathBuf>,
    /// The connection, kept between calls while it works.
    conn: Option<Connection>,
    /// The greatest message id of the last reading.
    max_id: Option<i64>,
    /// Whether a reading has been made on the current connection.
    scanned: bool,
    /// What the last reading showed.
    last: Vec<Session>,
    /// The time of the newest message of each shown helper, by helper ID.
    helper_seen: HashMap<String, u64>,
    /// The parent of every helper session the last reading looked at, by
    /// helper ID, shown or not. Its commands can still run.
    parents: HashMap<String, String>,
    unreadable: bool,
}

impl Hermes {
    /// Reads sessions from `database`, normally `~/.hermes/state.db`.
    pub fn new(database: PathBuf) -> Self {
        let home = database
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        Hermes {
            database,
            home,
            conn: None,
            max_id: None,
            scanned: false,
            last: Vec::new(),
            helper_seen: HashMap::new(),
            parents: HashMap::new(),
            unreadable: false,
        }
    }

    /// Opens the database for reading and keeps the connection. Nothing is
    /// written, whatever the queries say.
    fn open(&mut self) -> rusqlite::Result<()> {
        let conn = Connection::open_with_flags(&self.database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.execute_batch("PRAGMA query_only=ON")?;
        self.conn = Some(conn);
        self.max_id = None;
        self.scanned = false;
        Ok(())
    }

    /// Drops what the last reading showed and the connection.
    fn forget(&mut self) {
        self.conn = None;
        self.max_id = None;
        self.scanned = false;
        self.last.clear();
        self.helper_seen.clear();
        self.parents.clear();
    }

    /// What the database says at `now_ms`.
    fn read(&mut self, now_ms: u64) -> rusqlite::Result<Vec<Session>> {
        let Some(conn) = self.conn.as_mut() else {
            // The connection is opened before this is called.
            return Ok(Vec::new());
        };
        let max_id: Option<i64> =
            conn.query_row("SELECT max(id) FROM messages", [], |row| row.get(0))?;
        if self.scanned && self.max_id == max_id {
            // Nothing changed: only look again at what is shown.
            let (last, helper_seen) = (&self.last, &self.helper_seen);
            let (kept, seen) = refresh(conn, last, helper_seen, now_ms)?;
            self.last = kept;
            self.helper_seen = seen;
            return Ok(self.last.clone());
        }
        self.max_id = max_id;
        self.scanned = true;

        // The sessions with a message among the newest ones, newest first.
        let candidates = candidates_of(conn, now_ms)?;
        let ids: Vec<&str> = candidates.iter().map(|(id, ..)| id.as_str()).collect();
        let rows = session_rows(conn, &ids)?;

        // The sessions with work, in the order of their newest messages.
        let mut mains: Vec<Main> = Vec::new();
        let mut helpers: Vec<HelperSession> = Vec::new();
        // The parent of every helper looked at, noted here before the helpers
        // are narrowed down for showing: what a helper started can still run
        // when it is not shown, or over.
        let mut parents: HashMap<String, String> = HashMap::new();
        for (id, at_ms) in candidates {
            let Some(row) = rows.get(id.as_str()) else {
                continue;
            };
            let is_helper = row.source == "subagent";
            if is_helper && let Some(parent) = &row.parent {
                parents.insert(id.clone(), parent.clone());
            }
            if row.ended {
                continue;
            }
            if is_helper {
                helpers.push(HelperSession {
                    id,
                    parent: row.parent.clone(),
                    at_ms,
                });
                continue;
            }
            if mains.len() == MAX_LISTED {
                // No room left; older sessions cannot take a place.
                continue;
            }
            let messages = messages_of(conn, &id, now_ms)?;
            let Some(progress) = progress_of(&messages) else {
                continue;
            };
            let quiet = if progress.activity == Activity::Thinking {
                SESSION_QUIET_MS
            } else {
                TOOL_QUIET_MS
            };
            if now_ms.saturating_sub(progress.seen_ms) > quiet {
                continue;
            }
            mains.push(Main {
                id,
                cwd: row.cwd.clone(),
                progress,
            });
        }

        // The helpers of the sessions shown. The newest are kept; they are
        // listed oldest first, below.
        let shown: HashSet<&str> = mains.iter().map(|main| main.id.as_str()).collect();
        let mut helper_out: Vec<(String, Helper)> = Vec::new();
        let mut helper_seen = HashMap::new();
        for helper in helpers {
            if helper_out.len() == MAX_HELPERS_LISTED {
                break;
            }
            let Some(parent) = helper.parent else {
                continue;
            };
            if !shown.contains(parent.as_str()) {
                continue;
            }
            if now_ms.saturating_sub(helper.at_ms) > HELPER_QUIET_MS {
                continue;
            }
            let messages = messages_of(conn, &helper.id, now_ms)?;
            let Some(progress) = progress_of(&messages) else {
                continue;
            };
            helper_seen.insert(helper.id.clone(), progress.seen_ms);
            helper_out.push((
                parent,
                Helper {
                    id: helper.id,
                    kind: HelperKind::General,
                    activity: progress.activity,
                    since_ms: progress.since_ms,
                    steps: progress.steps,
                },
            ));
        }
        self.parents = parents;
        self.helper_seen = helper_seen;
        // An ID begins with the time it was made, so these are oldest first.
        helper_out.sort_by(|a, b| a.1.id.cmp(&b.1.id));

        let mut sessions: Vec<Session> = mains
            .iter()
            .map(|main| Session {
                key: SessionKey {
                    agent: AgentKind::Hermes,
                    id: main.id.clone(),
                },
                project: project_of(main.cwd.as_deref(), self.home.as_deref()),
                activity: main.progress.activity,
                since_ms: main.progress.since_ms,
                seen_ms: main.progress.seen_ms,
                steps: main.progress.steps.clone(),
                helpers: Vec::new(),
            })
            .collect();
        for (parent, helper) in helper_out {
            if let Some(session) = sessions.iter_mut().find(|session| session.key.id == parent) {
                session.helpers.push(helper);
            }
        }
        sessions.sort_by(|a, b| a.key.id.cmp(&b.key.id));
        Ok(sessions)
    }
}

/// What the first bytes of the database file say.
enum Header {
    /// The file is too short to have a header, or nothing can read it.
    Unreadable,
    /// Marked as WAL, with no `-wal` or `-shm` beside it: Hermes closed
    /// cleanly and is not running. Opening the database would create those
    /// files, and no file may be created.
    IdleWal,
    /// Open the database as usual.
    AsUsual,
}

/// Reads the first 20 bytes of the database file without SQLite, so that
/// nothing is created. Bytes 18 and 19 are 2 for a WAL database.
fn header(database: &Path) -> Header {
    let Ok(mut file) = File::open(database) else {
        return Header::Unreadable;
    };
    let mut header = [0; 20];
    if file.read_exact(&mut header).is_err() {
        return Header::Unreadable;
    }
    if header[18] == 2 && header[19] == 2 {
        let wal = beside(database, "-wal");
        let shm = beside(database, "-shm");
        if !wal.exists() || !shm.exists() {
            return Header::IdleWal;
        }
    }
    Header::AsUsual
}

/// The path of a file SQLite keeps beside the database, like `state.db-wal`.
fn beside(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

impl Agent for Hermes {
    fn kind(&self) -> AgentKind {
        AgentKind::Hermes
    }

    fn host_programs(&self) -> &'static [&'static str] {
        &["hermes"]
    }

    fn shares_programs(&self) -> bool {
        true
    }

    fn sessions(&mut self, now_ms: u64) -> Vec<Session> {
        self.unreadable = false;
        if self.conn.is_none() {
            if !self.database.exists() {
                // Hermes is not installed.
                self.forget();
                return Vec::new();
            }
            match header(&self.database) {
                Header::Unreadable => {
                    // The file is too short to have a header.
                    self.forget();
                    self.unreadable = true;
                    return Vec::new();
                }
                Header::IdleWal => {
                    // Hermes closed cleanly and is not running; look again
                    // on the next call.
                    self.forget();
                    return Vec::new();
                }
                Header::AsUsual => {}
            }
            if self.open().is_err() {
                self.forget();
                self.unreadable = true;
                return Vec::new();
            }
        }
        match self.read(now_ms) {
            Ok(sessions) => {
                self.last = sessions;
                self.last.clone()
            }
            Err(_) => {
                // A query failed: keep what is known, and start over from a
                // new connection on the next call.
                self.conn = None;
                self.max_id = None;
                self.scanned = false;
                self.unreadable = true;
                self.last.clone()
            }
        }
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

/// Nothing changed in the database: look again only at what is shown.
fn refresh(
    conn: &Connection,
    last: &[Session],
    helper_seen: &HashMap<String, u64>,
    now_ms: u64,
) -> rusqlite::Result<(Vec<Session>, HashMap<String, u64>)> {
    let mut ended: HashSet<String> = HashSet::new();
    let ids: Vec<&str> = last
        .iter()
        .map(|session| session.key.id.as_str())
        .chain(helper_seen.keys().map(String::as_str))
        .collect();
    if !ids.is_empty() {
        let sql = format!(
            "SELECT id FROM sessions WHERE id IN ({}) AND ended_at IS NOT NULL",
            marks(ids.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let found = stmt.query_map(params_from_iter(&ids), |row| row.get::<_, String>(0))?;
        for row in found {
            ended.insert(row?);
        }
    }
    let quiet_of = |session: &Session| {
        if session.activity == Activity::Thinking {
            SESSION_QUIET_MS
        } else {
            TOOL_QUIET_MS
        }
    };
    let mut kept = Vec::new();
    let mut seen = HashMap::new();
    for session in last {
        if ended.contains(session.key.id.as_str())
            || now_ms.saturating_sub(session.seen_ms) > quiet_of(session)
        {
            continue;
        }
        let mut session = session.clone();
        session.helpers.retain(|helper| {
            let Some(seen_ms) = helper_seen.get(helper.id.as_str()) else {
                return false;
            };
            let fresh = now_ms.saturating_sub(*seen_ms) <= HELPER_QUIET_MS;
            let running = !ended.contains(helper.id.as_str());
            if fresh && running {
                seen.insert(helper.id.clone(), *seen_ms);
            }
            fresh && running
        });
        kept.push(session);
    }
    Ok((kept, seen))
}

/// The sessions with a message among the newest ones, newest first, with the
/// time of their newest message that counts. A session is left out when none
/// of its newest messages counts, or when it is too old to be shown even with
/// a tool still running.
fn candidates_of(conn: &Connection, now_ms: u64) -> rusqlite::Result<Vec<(String, u64)>> {
    let mut stmt =
        conn.prepare("SELECT session_id, timestamp FROM messages ORDER BY id DESC LIMIT ?1")?;
    let rows = stmt.query_map([WINDOW], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
    })?;
    let mut candidates: Vec<(String, u64)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for row in rows {
        let (session_id, timestamp) = row?;
        if seen.contains(session_id.as_str()) {
            continue;
        }
        let Some(at_ms) = to_ms(timestamp, now_ms) else {
            // A message that does not count; an older one of the session
            // may still.
            continue;
        };
        if now_ms.saturating_sub(at_ms) > TOOL_QUIET_MS {
            continue;
        }
        seen.insert(session_id.clone());
        candidates.push((session_id, at_ms));
    }
    Ok(candidates)
}

/// What the sessions table says of the candidates.
struct SessionRow {
    source: String,
    parent: Option<String>,
    ended: bool,
    cwd: Option<String>,
}

fn session_rows(conn: &Connection, ids: &[&str]) -> rusqlite::Result<HashMap<String, SessionRow>> {
    let mut rows = HashMap::new();
    for chunk in ids.chunks(BATCH) {
        let sql = format!(
            "SELECT id, source, ended_at, cwd, parent_session_id \
             FROM sessions WHERE id IN ({})",
            marks(chunk.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let found = stmt.query_map(params_from_iter(chunk), |row| {
            Ok((
                row.get::<_, String>(0)?,
                SessionRow {
                    source: row.get(1)?,
                    ended: row.get::<_, Option<f64>>(2)?.is_some(),
                    cwd: row.get(3)?,
                    parent: row.get(4)?,
                },
            ))
        })?;
        for row in found {
            let (id, row) = row?;
            rows.insert(id, row);
        }
    }
    Ok(rows)
}

/// `marks(count)` as in `IN (?,?,?)`.
fn marks(count: usize) -> String {
    std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(",")
}

/// The query that reads the newest messages of one session without its text:
/// the names and IDs of tool calls are taken out by SQLite itself, guarded so
/// that broken `tool_calls` give none.
const MESSAGES_SQL: &str = "SELECT role, timestamp, finish_reason, tool_call_id,
               CASE WHEN tool_calls IS NOT NULL
                         AND json_valid(tool_calls)
                         AND json_type(tool_calls) = 'array'
                    THEN (SELECT json_group_array(json_array(
                                 json_extract(j.value, '$.id'),
                                 json_extract(j.value, '$.call_id'),
                                 json_extract(j.value, '$.function.name')))
                           FROM json_each(tool_calls) j
                           WHERE json_type(j.value) = 'object')
               END
        FROM messages
        WHERE session_id = ?1
        ORDER BY id DESC
        LIMIT ?2";

/// The newest messages of one session, oldest first, without their text.
/// Messages dated more than a minute ahead are left out.
fn messages_of(conn: &Connection, session_id: &str, now_ms: u64) -> rusqlite::Result<Vec<Msg>> {
    let mut stmt = conn.prepare(MESSAGES_SQL)?;
    let rows = stmt.query_map(params![session_id, MAX_MESSAGES], |row| {
        Ok(Row {
            role: row.get(0)?,
            at: row.get(1)?,
            stop: row.get::<_, Option<String>>(2)?.as_deref() == Some("stop"),
            tool_call_id: row.get(3)?,
            calls: row.get(4)?,
        })
    })?;
    let mut messages = Vec::new();
    for row in rows {
        let Row {
            role,
            at,
            stop,
            tool_call_id,
            calls,
        } = row?;
        let Some(at_ms) = to_ms(at, now_ms) else {
            continue;
        };
        let Some(role) = role_of(&role) else {
            continue;
        };
        messages.push(Msg {
            at_ms,
            role,
            stop,
            result_of: tool_call_id.as_deref().map(hash_of),
            calls: calls_of(calls.as_deref()),
        });
    }
    messages.reverse();
    Ok(messages)
}

/// One row of the messages query, before it is read.
struct Row {
    role: String,
    at: f64,
    stop: bool,
    tool_call_id: Option<String>,
    calls: Option<String>,
}

fn role_of(role: &str) -> Option<Role> {
    match role {
        "user" => Some(Role::User),
        "assistant" => Some(Role::Assistant),
        "tool" => Some(Role::Tool),
        _ => None,
    }
}

/// The calls of an assistant message, from the names and IDs that the query
/// took out of `tool_calls`. Broken JSON gives no calls.
fn calls_of(json: Option<&str>) -> Vec<Call> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json.unwrap_or("null")) else {
        return Vec::new();
    };
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut calls = Vec::new();
    for entry in entries.iter() {
        let Some(entry) = entry.as_array() else {
            continue;
        };
        let mut ids = Vec::new();
        for slot in entry.iter().take(2) {
            if !slot.is_null() {
                let text = slot
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| slot.to_string());
                ids.push(hash_of(&text));
            }
        }
        let name = entry
            .get(2)
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let (activity, step) = tool_of(name);
        calls.push(Call {
            ids,
            activity,
            step,
        });
    }
    calls
}

/// What a tool counts as.
fn tool_of(name: &str) -> (Activity, StepKind) {
    match name {
        "terminal" | "process" | "execute_code" => (Activity::Command, StepKind::RanCommand),
        "read_file" | "vision_analyze" | "skill_view" => (Activity::Files, StepKind::ReadFile),
        "write_file" | "patch" | "skill_manage" => (Activity::Files, StepKind::ChangedFile),
        "search_files" | "session_search" => (Activity::Files, StepKind::SearchedFiles),
        "web_search" => (Activity::Online(OnlineKind::Search), StepKind::SearchedWeb),
        "web_extract" => (Activity::Online(OnlineKind::Page), StepKind::ReadPage),
        _ if name.starts_with("browser_") => {
            (Activity::Online(OnlineKind::Browser), StepKind::UsedBrowser)
        }
        _ if name.starts_with("mcp__") => (Activity::Online(OnlineKind::App), StepKind::UsedApp),
        "delegate_task" => (Activity::Thinking, StepKind::StartedHelper),
        "clarify" => (Activity::Waiting, StepKind::AskedYou),
        _ => (Activity::Thinking, StepKind::Other),
    }
}

/// The time in milliseconds from the database's seconds since 1970. Times
/// that are not real, or dated more than a minute ahead, are `None`.
fn to_ms(seconds: f64, now_ms: u64) -> Option<u64> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let at_ms = (seconds * 1000.0).round() as u64;
    (at_ms <= now_ms.saturating_add(FUTURE_MS)).then_some(at_ms)
}

/// The project name: the last folder name of `cwd`. A session started in the
/// folder that contains the database's folder is in the user's home.
fn project_of(cwd: Option<&str>, home: Option<&Path>) -> String {
    let Some(cwd) = cwd.filter(|cwd| !cwd.is_empty()) else {
        return "Project".to_string();
    };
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

/// A session with work, and what is needed to show it.
struct Main {
    id: String,
    cwd: Option<String>,
    progress: Progress,
}

/// A helper session, until it is known whether its parent is shown.
struct HelperSession {
    id: String,
    parent: Option<String>,
    /// The time of its newest message that counts.
    at_ms: u64,
}

/// One message of a session, without its text.
struct Msg {
    at_ms: u64,
    role: Role,
    /// An assistant message with `finish_reason` `stop` ended its turn.
    stop: bool,
    /// The hashed `tool_call_id` of a tool message.
    result_of: Option<u64>,
    /// The calls of an assistant message, in order.
    calls: Vec<Call>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
    Tool,
}

struct Call {
    /// The hashes of the call's `id` and `call_id`.
    ids: Vec<u64>,
    activity: Activity,
    step: StepKind,
}

/// What a session is doing, from its newest messages.
struct Progress {
    activity: Activity,
    since_ms: u64,
    seen_ms: u64,
    steps: Vec<Step>,
}

/// What the newest messages say the session is doing. `None` if no message
/// counts, so the session has nothing to show.
fn progress_of(messages: &[Msg]) -> Option<Progress> {
    let newest = messages.last()?;
    let results: HashSet<u64> = messages.iter().filter_map(|msg| msg.result_of).collect();
    let (activity, since_ms) = match newest.role {
        Role::User => (Activity::Thinking, newest.at_ms),
        Role::Tool => match messages
            .iter()
            .rev()
            .find(|msg| msg.role == Role::Assistant)
            .and_then(|msg| {
                // The newest message is later than that one.
                last_running(&msg.calls, &results, true).map(|call| (call.activity, msg.at_ms))
            }) {
            Some((activity, at_ms)) => (activity, at_ms),
            None => (Activity::Thinking, newest.at_ms),
        },
        Role::Assistant => {
            // No message is later than the newest one.
            match last_running(&newest.calls, &results, false) {
                Some(call) => (call.activity, newest.at_ms),
                None if newest.calls.is_empty() => (Activity::Waiting, newest.at_ms),
                None => (Activity::Thinking, newest.at_ms),
            }
        }
    };
    Some(Progress {
        activity,
        since_ms,
        seen_ms: newest.at_ms,
        steps: steps_of(messages),
    })
}

/// The last tool of `calls` that has no result yet. A call with neither
/// `id` nor `call_id` can never match a result: once `later` messages of
/// the session exist, it counts as finished, and while they do not, as
/// running.
fn last_running<'a>(calls: &'a [Call], results: &HashSet<u64>, later: bool) -> Option<&'a Call> {
    calls.iter().rev().find(|call| {
        if call.ids.is_empty() {
            return !later;
        }
        call.ids.iter().all(|id| !results.contains(id))
    })
}

/// The last steps, oldest first. The same kind several times in a row is one
/// step with a count and the latest time.
fn steps_of(messages: &[Msg]) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for msg in messages {
        match msg.role {
            Role::User => add_step(&mut steps, StepKind::GotMessage, msg.at_ms),
            Role::Assistant => {
                for call in &msg.calls {
                    add_step(&mut steps, call.step, msg.at_ms);
                }
                if msg.stop {
                    add_step(&mut steps, StepKind::Finished, msg.at_ms);
                }
            }
            Role::Tool => {}
        }
    }
    steps
}

fn add_step(steps: &mut Vec<Step>, kind: StepKind, at_ms: u64) {
    if let Some(last) = steps.last_mut()
        && last.kind == kind
    {
        last.count = last.count.saturating_add(1);
        last.at_ms = at_ms;
        return;
    }
    if steps.len() == MAX_STEPS {
        steps.remove(0);
    }
    steps.push(Step {
        kind,
        count: 1,
        at_ms,
    });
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
    use rusqlite::params;

    /// 2026-12-25T12:00:00Z, in the database's seconds and our milliseconds.
    const NOW_SEC: f64 = 1_798_200_000.0;
    const NOW_MS: u64 = 1_798_200_000_000;
    const MARKER: &str = "MARKER-7f3a";

    /// The time in milliseconds, `seconds` from the fixed now.
    fn ms(seconds: f64) -> u64 {
        (NOW_MS as f64 + seconds * 1000.0).round() as u64
    }

    /// A Hermes database in a temporary folder.
    struct Db {
        dir: tempfile::TempDir,
        conn: Connection,
    }

    impl Db {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let conn = Connection::open(dir.path().join("state.db")).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL,
                   parent_session_id TEXT, started_at REAL NOT NULL, ended_at REAL, cwd TEXT);
                 CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT,
                   tool_call_id TEXT, tool_calls TEXT, tool_name TEXT,
                   timestamp REAL NOT NULL, finish_reason TEXT);
                 CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
            )
            .unwrap();
            Db { dir, conn }
        }

        fn path(&self) -> PathBuf {
            self.dir.path().join("state.db")
        }

        fn hermes(&self) -> Hermes {
            Hermes::new(self.path())
        }

        /// A session of the command line, started in a project folder.
        fn session(&self, id: &str) {
            self.session_with(id, "cli", None, None, Some("/home/x/work/robot"));
        }

        fn session_with(
            &self,
            id: &str,
            source: &str,
            parent: Option<&str>,
            ended: Option<f64>,
            cwd: Option<&str>,
        ) {
            self.conn
                .execute(
                    "INSERT INTO sessions (id, source, parent_session_id, started_at, ended_at, cwd)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, source, parent, NOW_SEC, ended, cwd],
                )
                .unwrap();
        }

        /// A message of `session_id`, at `seconds` from the fixed now.
        fn message(&self, session_id: &str, role: &str, seconds: f64) {
            self.message_with(session_id, role, seconds, None, None, None, None);
        }

        #[allow(clippy::too_many_arguments)]
        fn message_with(
            &self,
            session_id: &str,
            role: &str,
            seconds: f64,
            content: Option<&str>,
            tool_call_id: Option<&str>,
            tool_calls: Option<&str>,
            finish_reason: Option<&str>,
        ) {
            self.conn
                .execute(
                    "INSERT INTO messages
                       (session_id, role, content, tool_call_id, tool_calls, tool_name, timestamp, finish_reason)
                     VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
                    params![
                        session_id,
                        role,
                        content,
                        tool_call_id,
                        tool_calls,
                        NOW_SEC + seconds,
                        finish_reason
                    ],
                )
                .unwrap();
        }
    }

    /// The `tool_calls` of an assistant message with these calls.
    fn tool_calls(calls: &[(&str, &str)]) -> String {
        let entries: Vec<String> = calls
            .iter()
            .map(|(id, name)| {
                format!(
                    r#"{{"id":"{id}","call_id":"call-{id}","type":"function","function":{{"name":"{name}","arguments":"{MARKER}"}}}}"#
                )
            })
            .collect();
        format!("[{}]", entries.join(","))
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.key.id.as_str()).collect()
    }

    fn kinds(steps: &[Step]) -> Vec<(StepKind, u32)> {
        steps.iter().map(|step| (step.kind, step.count)).collect()
    }

    #[test]
    fn running_tool_is_the_activity() {
        let db = Db::new();
        db.session("s1");
        db.message_with(
            "s1",
            "assistant",
            -60.0,
            None,
            None,
            Some(&tool_calls(&[("1", "terminal")])),
            Some("tool_calls"),
        );
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ms(-60.0));
        assert_eq!(sessions[0].seen_ms, ms(-60.0));
        assert_eq!(kinds(&sessions[0].steps), [(StepKind::RanCommand, 1)]);
    }

    #[test]
    fn finished_tool_means_thinking() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", -70.0);
        db.message_with(
            "s1",
            "assistant",
            -60.0,
            None,
            None,
            Some(&tool_calls(&[("1", "terminal")])),
            Some("tool_calls"),
        );
        db.message_with("s1", "tool", -50.0, None, Some("1"), None, None);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ms(-50.0));
        assert_eq!(sessions[0].seen_ms, ms(-50.0));
    }

    #[test]
    fn one_of_two_tools_still_runs() {
        let db = Db::new();
        db.session("s1");
        db.message_with(
            "s1",
            "assistant",
            -60.0,
            None,
            None,
            Some(&tool_calls(&[("1", "terminal"), ("2", "read_file")])),
            Some("tool_calls"),
        );
        // The result of the first call has arrived; the second still runs.
        db.message_with("s1", "tool", -50.0, None, Some("1"), None, None);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Files);
        assert_eq!(sessions[0].since_ms, ms(-60.0));
    }

    #[test]
    fn stop_means_waiting() {
        let db = Db::new();
        db.session("s1");
        db.session("s2");
        db.session("s3");
        db.message_with("s1", "assistant", -60.0, None, None, None, Some("stop"));
        db.message_with("s2", "assistant", -60.0, None, None, None, Some("length"));
        db.message_with("s3", "assistant", -60.0, None, None, None, None);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1", "s2", "s3"]);
        for session in &sessions {
            assert_eq!(session.activity, Activity::Waiting);
            assert_eq!(session.since_ms, ms(-60.0));
        }
    }

    #[test]
    fn user_message_means_thinking() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", -60.0);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ms(-60.0));
        assert_eq!(sessions[0].seen_ms, ms(-60.0));
    }

    #[test]
    fn every_tool_has_its_kind() {
        use Activity::*;
        use StepKind::*;
        let table = [
            ("terminal", Command, RanCommand),
            ("process", Command, RanCommand),
            ("execute_code", Command, RanCommand),
            ("read_file", Files, ReadFile),
            ("vision_analyze", Files, ReadFile),
            ("skill_view", Files, ReadFile),
            ("write_file", Files, ChangedFile),
            ("patch", Files, ChangedFile),
            ("skill_manage", Files, ChangedFile),
            ("search_files", Files, SearchedFiles),
            ("session_search", Files, SearchedFiles),
            ("web_search", Online(OnlineKind::Search), SearchedWeb),
            ("web_extract", Online(OnlineKind::Page), ReadPage),
            ("browser_x", Online(OnlineKind::Browser), UsedBrowser),
            ("mcp__x__y", Online(OnlineKind::App), UsedApp),
            ("delegate_task", Thinking, StartedHelper),
            ("clarify", Waiting, AskedYou),
            ("weird_tool", Thinking, Other),
        ];
        for (name, activity, step) in table {
            let db = Db::new();
            db.session("s1");
            db.message("s1", "user", -60.0);
            db.message_with(
                "s1",
                "assistant",
                -50.0,
                None,
                None,
                Some(&tool_calls(&[("1", name)])),
                Some("tool_calls"),
            );
            let sessions = db.hermes().sessions(NOW_MS);
            assert_eq!(sessions[0].activity, activity, "{name}");
            assert_eq!(
                kinds(&sessions[0].steps),
                [(StepKind::GotMessage, 1), (step, 1)],
                "{name}"
            );
        }
    }

    #[test]
    fn quiet_sessions_leave() {
        // A quiet session leaves after 30 minutes, one second to each side.
        let db = Db::new();
        db.session("s1");
        db.session("s2");
        db.message("s1", "user", -30.0 * 60.0 + 1.0);
        db.message("s2", "user", -30.0 * 60.0 - 1.0);
        assert_eq!(ids(&db.hermes().sessions(NOW_MS)), ["s1"]);
        // At the limit it still stays.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", -30.0 * 60.0);
        assert_eq!(ids(&db.hermes().sessions(NOW_MS)), ["s1"]);

        // A running tool keeps its session for 120 minutes.
        let db = Db::new();
        db.session("s1");
        db.session("s2");
        let calls = tool_calls(&[("1", "terminal")]);
        db.message_with(
            "s1",
            "assistant",
            -120.0 * 60.0 + 1.0,
            None,
            None,
            Some(&calls),
            Some("tool_calls"),
        );
        db.message_with(
            "s2",
            "assistant",
            -120.0 * 60.0 - 1.0,
            None,
            None,
            Some(&calls),
            Some("tool_calls"),
        );
        assert_eq!(ids(&db.hermes().sessions(NOW_MS)), ["s1"]);

        // So does one that waits for the user.
        let db = Db::new();
        db.session("s1");
        db.session("s2");
        db.message_with(
            "s1",
            "assistant",
            -120.0 * 60.0 + 1.0,
            None,
            None,
            None,
            Some("stop"),
        );
        db.message_with(
            "s2",
            "assistant",
            -120.0 * 60.0 - 1.0,
            None,
            None,
            None,
            Some("stop"),
        );
        assert_eq!(ids(&db.hermes().sessions(NOW_MS)), ["s1"]);
    }

    #[test]
    fn ended_and_empty_sessions_are_not_shown() {
        let db = Db::new();
        db.session("s1");
        db.session_with("s2", "cli", None, Some(NOW_SEC - 60.0), None);
        db.message("s2", "user", -60.0);
        db.session("s3");
        db.message("s1", "user", -60.0);
        assert_eq!(ids(&db.hermes().sessions(NOW_MS)), ["s1"]);
    }

    #[test]
    fn more_than_eight_sessions_are_listed() {
        let db = Db::new();
        // Forty sessions; the newest is m40, the oldest m1. The adapter lists
        // the newest thirty-two of them; the collector shows only some.
        for n in 1..=40 {
            let id = format!("m{n}");
            db.session(&id);
            db.message(&id, "user", -((41 - n) as f64));
        }
        let sessions = db.hermes().sessions(NOW_MS);
        // The newest thirty-two, m9 to m40, sorted by ID.
        let mut expected: Vec<String> = (9..=40).map(|n| format!("m{n}")).collect();
        expected.sort();
        assert_eq!(
            ids(&sessions),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn helpers_keep_their_order_whatever_they_do() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        // Three helpers of p1. The first one did something last.
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -30.0);
        db.session_with("h2", "subagent", Some("p1"), None, None);
        db.message("h2", "user", -60.0);
        db.session_with("h3", "subagent", Some("p1"), None, None);
        db.message("h3", "user", -90.0);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        let helpers: Vec<&str> = sessions[0].helpers.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(helpers, ["h1", "h2", "h3"]);
    }

    #[test]
    fn a_helper_names_its_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -60.0);
        let mut hermes = db.hermes();
        assert_eq!(ids(&hermes.sessions(NOW_MS)), ["p1"]);
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_helper_stays_when_nothing_changed() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -60.0);
        let mut hermes = db.hermes();
        for _ in 0..3 {
            assert_eq!(hermes.sessions(NOW_MS)[0].helpers.len(), 1);
        }
    }

    #[test]
    fn a_helper_that_is_over_still_names_its_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        db.session_with("h1", "subagent", Some("p1"), Some(NOW_SEC), None);
        db.message("h1", "user", -60.0);
        let mut hermes = db.hermes();
        assert!(hermes.sessions(NOW_MS)[0].helpers.is_empty());
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_quiet_helper_still_names_its_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        // A helper whose newest message is over ten minutes old: not shown.
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -3600.0);
        let mut hermes = db.hermes();
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        assert!(sessions[0].helpers.is_empty());
        // Its commands can still run, so it still names its parent.
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_helper_of_an_unlisted_session_names_its_parent() {
        let db = Db::new();
        // The parent is quiet, so it is not shown.
        db.session("p1");
        db.message("p1", "user", -3600.0);
        // A fresh helper of the quiet parent.
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -60.0);
        let mut hermes = db.hermes();
        let sessions = hermes.sessions(NOW_MS);
        // Neither the quiet parent nor its helper is shown.
        assert!(sessions.is_empty());
        // The helper still names its parent.
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_main_session_has_no_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -60.0);
        let mut hermes = db.hermes();
        assert_eq!(ids(&hermes.sessions(NOW_MS)), ["p1"]);
        assert_eq!(hermes.parent_of("p1"), None);
    }

    #[test]
    fn parents_stay_when_nothing_changed() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", -70.0);
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -60.0);
        let mut hermes = db.hermes();
        assert_eq!(ids(&hermes.sessions(NOW_MS)), ["p1"]);
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
        // Nothing changed in the database: the parents are kept.
        let sessions = hermes.sessions(NOW_MS + 1000);
        assert_eq!(ids(&sessions), ["p1"]);
        assert_eq!(hermes.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_continued_session_is_no_helper() {
        let db = Db::new();
        // An older session, quiet so it is not shown.
        db.session_with("old", "cli", None, None, Some("/home/x/work/robot"));
        db.message("old", "user", -3600.0);
        // A session that continues `old`: it has a parent but is not a
        // subagent, so it is no helper.
        db.session_with("s1", "cli", Some("old"), None, Some("/home/x/work/robot"));
        db.message("s1", "user", -60.0);
        let mut hermes = db.hermes();
        let sessions = hermes.sessions(NOW_MS);
        // s1 is shown as a session of its own, with no helpers.
        assert_eq!(ids(&sessions), ["s1"]);
        assert!(sessions[0].helpers.is_empty());
        // And it is no helper: it names no parent.
        assert_eq!(hermes.parent_of("s1"), None);
    }

    #[test]
    fn helpers_belong_to_their_parent() {
        let db = Db::new();
        db.session("p1");
        // Quiet, so not shown: its helper below has nowhere to go.
        db.session("p2");
        db.message("p1", "user", -70.0);
        db.message("p2", "user", -3600.0);
        // A fresh helper of p1, with work of its own.
        db.session_with("h1", "subagent", Some("p1"), None, None);
        db.message("h1", "user", -70.0);
        db.message_with(
            "h1",
            "assistant",
            -60.0,
            None,
            None,
            Some(&tool_calls(&[("1", "terminal")])),
            Some("tool_calls"),
        );
        // A fresh helper whose parent is not shown.
        db.session_with("h2", "subagent", Some("p2"), None, None);
        db.message("h2", "user", -60.0);
        // A helper of p1 that is too quiet.
        db.session_with("h3", "subagent", Some("p1"), None, None);
        db.message("h3", "user", -3600.0);
        // A helper without a parent.
        db.session_with("h4", "subagent", None, None, None);
        db.message("h4", "user", -60.0);
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        let helpers = &sessions[0].helpers;
        assert_eq!(helpers.len(), 1);
        assert_eq!(helpers[0].id, "h1");
        assert_eq!(helpers[0].kind, HelperKind::General);
        assert_eq!(helpers[0].activity, Activity::Command);
        assert_eq!(helpers[0].since_ms, ms(-60.0));
        assert_eq!(
            kinds(&helpers[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)]
        );
    }

    #[test]
    fn steps_merge_and_stop_at_eight() {
        // The same kind in a row is one step, with the latest time.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", -100.0);
        db.message_with(
            "s1",
            "assistant",
            -90.0,
            None,
            None,
            Some(&tool_calls(&[("1", "read_file")])),
            Some("tool_calls"),
        );
        db.message_with(
            "s1",
            "assistant",
            -85.0,
            None,
            None,
            Some(&tool_calls(&[("2", "read_file")])),
            Some("tool_calls"),
        );
        db.message_with(
            "s1",
            "assistant",
            -80.0,
            None,
            None,
            Some(&tool_calls(&[("3", "terminal")])),
            Some("tool_calls"),
        );
        db.message_with("s1", "assistant", -60.0, None, None, None, Some("stop"));
        let sessions = db.hermes().sessions(NOW_MS);
        assert_eq!(
            kinds(&sessions[0].steps),
            [
                (StepKind::GotMessage, 1),
                (StepKind::ReadFile, 2),
                (StepKind::RanCommand, 1),
                (StepKind::Finished, 1),
            ]
        );
        assert_eq!(sessions[0].steps[1].at_ms, ms(-85.0));

        // Only the last eight steps are kept, oldest first.
        let db = Db::new();
        db.session("s1");
        let names = [
            "read_file",
            "write_file",
            "search_files",
            "web_search",
            "web_extract",
            "browser_x",
            "mcp__x",
            "terminal",
            "delegate_task",
            "clarify",
        ];
        for (n, name) in names.iter().enumerate() {
            db.message_with(
                "s1",
                "assistant",
                -((names.len() - n) as f64),
                None,
                None,
                Some(&tool_calls(&[(&format!("call{n}"), name)])),
                Some("tool_calls"),
            );
        }
        let sessions = db.hermes().sessions(NOW_MS);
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
        assert_eq!(sessions[0].steps[0].at_ms, ms(-8.0));
        assert_eq!(sessions[0].steps[7].at_ms, ms(-1.0));
    }

    #[test]
    fn nothing_private_leaves() {
        let db = Db::new();
        // MARKER sits in the content, in the tool arguments, in the name of an
        // unknown tool, in the finish reason, in a tool call ID, and in a
        // parent folder of the cwd.
        db.session_with("s1", "cli", None, None, Some("/home/MARKER-7f3a/work"));
        db.message_with("s1", "user", -70.0, Some(MARKER), None, None, None);
        db.message_with(
            "s1",
            "assistant",
            -60.0,
            Some(MARKER),
            None,
            Some(&tool_calls(&[(MARKER, MARKER)])),
            Some(MARKER),
        );
        db.message_with("s1", "tool", -50.0, Some(MARKER), Some(MARKER), None, None);
        let mut hermes = db.hermes();
        let sessions = hermes.sessions(NOW_MS);
        let problems = hermes.problems();
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].project, "work");
        let output = format!("{sessions:?}{problems:?}");
        assert!(!output.contains(MARKER), "{output}");
        assert!(output.contains("work"));
    }

    #[test]
    fn missing_file_is_no_problem() {
        let dir = tempfile::tempdir().unwrap();
        let mut hermes = Hermes::new(dir.path().join("state.db"));
        assert!(hermes.sessions(NOW_MS).is_empty());
        assert!(hermes.problems().is_empty());
    }

    #[test]
    fn damaged_file_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        std::fs::write(&path, b"this is not a database").unwrap();
        let mut hermes = Hermes::new(path);
        assert!(hermes.sessions(NOW_MS).is_empty());
        assert_eq!(hermes.problems(), [UNREADABLE]);
        // The next call tries again, and finds the same.
        assert!(hermes.sessions(NOW_MS).is_empty());
        assert_eq!(hermes.problems(), [UNREADABLE]);
    }

    #[test]
    fn missing_column_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        let conn = Connection::open(&path).unwrap();
        // The messages table lacks the tool_call_id column.
        conn.execute_batch(
            "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL,
               parent_session_id TEXT, started_at REAL NOT NULL, ended_at REAL, cwd TEXT);
             CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT,
               tool_calls TEXT, tool_name TEXT, timestamp REAL NOT NULL, finish_reason TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, source, started_at) VALUES ('s1', 'cli', ?1)",
            params![NOW_SEC],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages (session_id, role, timestamp) VALUES ('s1', 'user', ?1)",
            params![NOW_SEC - 60.0],
        )
        .unwrap();
        drop(conn);
        let mut hermes = Hermes::new(path);
        assert!(hermes.sessions(NOW_MS).is_empty());
        assert_eq!(hermes.problems(), [UNREADABLE]);
    }

    #[test]
    fn broken_tool_calls_do_no_harm() {
        // A call with no name of its own is an unknown tool; a list without
        // objects gives no calls at all.
        let cases = [
            ("not json", Activity::Waiting, Vec::new()),
            (
                r#"{"function": {"name": "terminal"}}"#,
                Activity::Waiting,
                Vec::new(),
            ),
            ("", Activity::Waiting, Vec::new()),
            ("[1, 2]", Activity::Waiting, Vec::new()),
            (
                r#"[{"id": "1"}]"#,
                Activity::Thinking,
                vec![(StepKind::Other, 1)],
            ),
            (
                r#"[{"id": "1", "function": 5}]"#,
                Activity::Thinking,
                vec![(StepKind::Other, 1)],
            ),
        ];
        for (broken, activity, steps) in cases {
            let db = Db::new();
            db.session("s1");
            db.message_with(
                "s1",
                "assistant",
                -60.0,
                None,
                None,
                Some(broken),
                Some("tool_calls"),
            );
            let mut hermes = db.hermes();
            let sessions = hermes.sessions(NOW_MS);
            assert_eq!(ids(&sessions), ["s1"], "{broken}");
            assert_eq!(sessions[0].activity, activity, "{broken}");
            assert_eq!(kinds(&sessions[0].steps), steps, "{broken}");
            assert!(hermes.problems().is_empty(), "{broken}");
        }
    }

    #[test]
    fn a_call_without_an_id_finishes_when_a_later_message_exists() {
        let db = Db::new();
        db.session("s1");
        // A call with neither `id` nor `call_id` can never match a result.
        let nameless =
            r#"[{"type": "function", "function": {"name": "terminal", "arguments": "x"}}]"#;
        db.message_with(
            "s1",
            "assistant",
            -60.0,
            None,
            None,
            Some(nameless),
            Some("tool_calls"),
        );
        let mut hermes = db.hermes();
        // While it is the newest message, the call is still running.
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ms(-60.0));
        // A later message makes the call count as finished.
        db.message_with("s1", "tool", -50.0, None, Some("other"), None, None);
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ms(-50.0));
    }

    #[test]
    fn a_closed_database_is_left_alone() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", -60.0);
        // Closing the last writer checkpoints the WAL and removes its files.
        drop(db.conn);
        let dir = db.dir.path().to_path_buf();
        let path = dir.join("state.db");
        assert!(!dir.join("state.db-wal").exists());
        assert!(!dir.join("state.db-shm").exists());
        let before = std::fs::read(&path).unwrap();
        let mut hermes = Hermes::new(path.clone());
        for _ in 0..3 {
            // Hermes is not running, so nothing is shown.
            assert!(hermes.sessions(NOW_MS).is_empty());
        }
        assert!(hermes.problems().is_empty());
        // No file is created, and the database is not changed.
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["state.db"]);
    }

    #[test]
    fn a_reopened_database_is_seen() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", -60.0);
        drop(db.conn);
        let path = db.dir.path().join("state.db");
        let mut hermes = Hermes::new(path.clone());
        assert!(hermes.sessions(NOW_MS).is_empty());
        assert!(hermes.problems().is_empty());
        // A new writer opens the same database and adds a message.
        let writer = Connection::open(&path).unwrap();
        writer
            .execute(
                "INSERT INTO messages (session_id, role, content, timestamp)
                 VALUES ('s1', 'user', ?1, ?2)",
                params![MARKER, NOW_SEC - 30.0],
            )
            .unwrap();
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].seen_ms, ms(-30.0));
        drop(writer);
    }

    #[test]
    fn sees_new_messages_from_another_connection() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", -60.0);

        let mut hermes = db.hermes();
        assert_eq!(ids(&hermes.sessions(NOW_MS)), ["s1"]);

        // Hermes writes while we read: another connection adds a message and
        // stays open.
        let writer = Connection::open(db.path()).unwrap();
        writer
            .execute(
                "INSERT INTO messages (session_id, role, content, timestamp)
                 VALUES ('s1', 'user', ?1, ?2)",
                params![MARKER, NOW_SEC - 30.0],
            )
            .unwrap();
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].seen_ms, ms(-30.0));

        // And one more, with a tool call.
        writer
            .execute(
                "INSERT INTO messages (session_id, role, tool_calls, finish_reason, timestamp)
                 VALUES ('s1', 'assistant', ?1, 'tool_calls', ?2)",
                params![tool_calls(&[("1", "terminal")]), NOW_SEC - 10.0],
            )
            .unwrap();
        let sessions = hermes.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].seen_ms, ms(-10.0));
        drop(writer);
    }

    #[test]
    fn nothing_is_written() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", -60.0);
        drop(db.conn);
        let dir = db.dir.path().to_path_buf();
        let path = dir.join("state.db");
        let before = std::fs::read(&path).unwrap();
        let mut hermes = Hermes::new(path.clone());
        for _ in 0..3 {
            assert_eq!(ids(&hermes.sessions(NOW_MS)), ["s1"]);
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["state.db"]);
    }

    #[test]
    fn a_big_database_is_fast() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE sessions (id TEXT PRIMARY KEY, source TEXT NOT NULL,
                   parent_session_id TEXT, started_at REAL NOT NULL, ended_at REAL, cwd TEXT);
                 CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT,
                   tool_call_id TEXT, tool_calls TEXT, tool_name TEXT,
                   timestamp REAL NOT NULL, finish_reason TEXT);
                 CREATE INDEX idx_messages_session_id ON messages(session_id, id);",
            )
            .unwrap();
            conn.execute_batch("BEGIN").unwrap();
            let mut session = conn
                .prepare("INSERT INTO sessions (id, source, started_at) VALUES (?1, 'cli', ?2)")
                .unwrap();
            for n in 0..33_000 {
                session
                    .execute(params![format!("s{n:05}"), NOW_SEC])
                    .unwrap();
            }
            // Forty of them are busy; the rest hold no messages.
            let mut message = conn
                .prepare(
                    "INSERT INTO messages (session_id, role, timestamp) VALUES (?1, 'user', ?2)",
                )
                .unwrap();
            for n in 0..40_000 {
                message
                    .execute(params![
                        format!("s{:05}", n % 40),
                        NOW_SEC - (n % 100) as f64
                    ])
                    .unwrap();
            }
            conn.execute_batch("COMMIT").unwrap();
        }
        let mut hermes = Hermes::new(path);
        // The first reading does the work of finding the sessions.
        assert!(!hermes.sessions(NOW_MS).is_empty());
        // An unchanged call only checks the database and works out ages.
        let started = std::time::Instant::now();
        let sessions = hermes.sessions(NOW_MS);
        let elapsed = started.elapsed();
        assert!(!sessions.is_empty());
        assert!(elapsed < Duration::from_millis(20), "{elapsed:?}");
    }
}
