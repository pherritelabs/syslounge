//! Reads what OpenCode sessions are doing, from its SQLite database.
//!
//! The database also holds logins, in tables not read here. The queries name
//! only the session tables and the columns the task lists, and take the tool
//! name and status out of `data` with `json_extract`, so no other text is read
//! and nothing private reaches this code: it reduces what it reads to kinds,
//! times, counts and IDs. The one user text is the last folder name of a
//! session's folder, its project.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

use super::Agent;
use crate::model::{
    Activity, AgentKind, Helper, HelperKind, OnlineKind, Session, SessionKey, Step, StepKind,
};

const MINUTE_MS: u64 = 60 * 1000;
/// A session leaves the view when its newest record is this old.
const SESSION_QUIET_MS: u64 = 30 * MINUTE_MS;
/// The same while a tool runs or the session waits for the user.
const TOOL_QUIET_MS: u64 = 120 * MINUTE_MS;
/// A helper leaves the view when its newest record is this old.
const HELPER_QUIET_MS: u64 = 10 * MINUTE_MS;
/// A record dated further ahead than this is ignored, so that a wrong clock
/// cannot keep a session in the view forever.
const FUTURE_MS: u64 = MINUTE_MS;

/// The collector shows only some of these.
const MAX_LISTED: usize = 32;
/// Helpers over all sessions together. The collector shows only some of these.
const MAX_HELPERS_LISTED: usize = 32;
/// The newest messages of a session that decide its steps and its running tool.
const WINDOW: i64 = 40;
const MAX_STEPS: usize = 8;
/// Sessions are looked up in batches of this size.
const BATCH: usize = 500;
const BUSY_TIMEOUT: Duration = Duration::from_millis(50);

/// The problem reported when the database cannot be read.
const UNREADABLE: &str = "OpenCode's sessions could not be read.";

/// The sessions of OpenCode, from its database.
pub struct OpenCode {
    database: PathBuf,
    /// The user's home, reached through the folders of the database's path.
    home: Option<PathBuf>,
    /// The connection, kept between calls while it works.
    conn: Option<Connection>,
    /// The `data_version` of the last reading.
    version: Option<i64>,
    /// Whether a reading has been made on the current connection.
    scanned: bool,
    /// What the last reading showed.
    last: Vec<Session>,
    /// The time of the newest record of each shown helper, by helper ID.
    helper_seen: HashMap<String, u64>,
    /// The parent of every helper session the last reading looked at, by
    /// helper ID, shown or not. Its commands can still run.
    parents: HashMap<String, String>,
    unreadable: bool,
}

impl OpenCode {
    /// Reads sessions from `database`, normally
    /// `~/.local/share/opencode/opencode.db`.
    pub fn new(database: PathBuf) -> Self {
        // The database sits in the agent's folder under the share folders of
        // the user's home.
        let home = database
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        OpenCode {
            database,
            home,
            conn: None,
            version: None,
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
        self.version = None;
        self.scanned = false;
        Ok(())
    }

    /// Drops what the last reading showed and the connection.
    fn forget(&mut self) {
        self.conn = None;
        self.version = None;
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
        let version: i64 = conn.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        if self.scanned && self.version == Some(version) {
            // Nothing changed: only work out the ages again.
            let (last, helper_seen) = (&self.last, &self.helper_seen);
            let (kept, seen) = refresh(last, helper_seen, now_ms);
            self.last = kept;
            self.helper_seen = seen;
            return Ok(self.last.clone());
        }
        self.version = Some(version);
        self.scanned = true;

        // The sessions that changed recently and are not archived, newest
        // first. A session with a parent is a helper of that session.
        let candidates = candidates_of(conn, now_ms)?;
        let ids: Vec<&str> = candidates.iter().map(|(id, ..)| id.as_str()).collect();
        let messages = newest_messages(conn, &ids, now_ms)?;
        let parts = newest_parts(conn, &ids, now_ms)?;

        // The sessions with work, in the order of their newest records.
        let mut mains: Vec<Main> = Vec::new();
        let mut helpers: Vec<HelperSession> = Vec::new();
        // The parent of every helper looked at, noted here before the helpers
        // are narrowed down for showing: a helper that is not shown, quiet or
        // without a message yet, can still have commands running.
        let mut parents: HashMap<String, String> = HashMap::new();
        for (id, parent, row) in candidates {
            if let Some(parent) = parent.as_deref() {
                parents.insert(id.clone(), parent.to_string());
            }
            let Some(at_ms) = newest_record(&id, &messages, &parts, &row, now_ms) else {
                // No record of its own counts; nothing to show.
                continue;
            };
            if now_ms.saturating_sub(at_ms) > TOOL_QUIET_MS {
                continue;
            }
            if !messages.has_user(&id) {
                continue;
            }
            if parent.is_some() {
                helpers.push(HelperSession {
                    id,
                    parent,
                    at_ms,
                    row,
                });
                continue;
            }
            if mains.len() == MAX_LISTED {
                // No room left; older sessions cannot take a place, but a
                // helper of an older session may still belong to a shown one.
                continue;
            }
            let Some(progress) = progress_of(conn, &id, &row, &messages, &parts, now_ms)? else {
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
            mains.push(Main { id, row, progress });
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
            let Some(progress) =
                progress_of(conn, &helper.id, &helper.row, &messages, &parts, now_ms)?
            else {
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
        // An ID is smaller the later it was made, so these are oldest first.
        helper_out.sort_by(|a, b| b.1.id.cmp(&a.1.id));

        let mut sessions: Vec<Session> = mains
            .iter()
            .map(|main| Session {
                key: SessionKey {
                    agent: AgentKind::OpenCode,
                    id: main.id.clone(),
                },
                project: project_of(main.row.directory.as_deref(), self.home.as_deref()),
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
    /// Marked as WAL, with no `-wal` or `-shm` beside it: OpenCode closed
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

/// The path of a file SQLite keeps beside the database, like `opencode.db-wal`.
fn beside(database: &Path, suffix: &str) -> PathBuf {
    let mut name = database.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

impl Agent for OpenCode {
    fn kind(&self) -> AgentKind {
        AgentKind::OpenCode
    }

    fn host_programs(&self) -> &'static [&'static str] {
        &["opencode", "opencode.exe", "opencode-cli", "ai.opencode"]
    }

    fn shares_programs(&self) -> bool {
        true
    }

    fn sessions(&mut self, now_ms: u64) -> Vec<Session> {
        self.unreadable = false;
        if self.conn.is_none() {
            if !self.database.exists() {
                // OpenCode is not installed.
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
                    // OpenCode closed cleanly and is not running; look again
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
                self.version = None;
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

/// Nothing changed in the database: work out the ages again.
fn refresh(
    last: &[Session],
    helper_seen: &HashMap<String, u64>,
    now_ms: u64,
) -> (Vec<Session>, HashMap<String, u64>) {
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
        if now_ms.saturating_sub(session.seen_ms) > quiet_of(session) {
            continue;
        }
        let mut session = session.clone();
        session.helpers.retain(|helper| {
            let Some(seen_ms) = helper_seen.get(helper.id.as_str()) else {
                return false;
            };
            let fresh = now_ms.saturating_sub(*seen_ms) <= HELPER_QUIET_MS;
            if fresh {
                seen.insert(helper.id.clone(), *seen_ms);
            }
            fresh
        });
        kept.push(session);
    }
    (kept, seen)
}

/// One row of the sessions table, as far as it is read.
struct SessionRow {
    directory: Option<String>,
    time_busy: Option<i64>,
    time_idle: Option<i64>,
}

/// The sessions whose `time_updated` is within the longest quiet time and that
/// are not archived, newest first, with the parent of a helper.
fn candidates_of(
    conn: &Connection,
    now_ms: u64,
) -> rusqlite::Result<Vec<(String, Option<String>, SessionRow)>> {
    let oldest = now_ms.saturating_sub(TOOL_QUIET_MS) as i64;
    let newest = now_ms.saturating_add(FUTURE_MS) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, parent_id, directory, time_busy, time_idle
         FROM session_v2
         WHERE time_updated >= ?1 AND time_updated <= ?2 AND time_archived IS NULL
         ORDER BY time_updated DESC",
    )?;
    let rows = stmt.query_map(params![oldest, newest], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            SessionRow {
                directory: row.get(2)?,
                time_busy: row.get(3)?,
                time_idle: row.get(4)?,
            },
        ))
    })?;
    let mut candidates = Vec::new();
    for row in rows {
        candidates.push(row?);
    }
    Ok(candidates)
}

/// The newest message and whether a user message exists, per session. Records
/// dated more than a minute ahead, or before the epoch, do not count.
struct NewestMessages {
    by_session: HashMap<String, u64>,
    with_user: HashSet<String>,
}

impl NewestMessages {
    fn has_user(&self, id: &str) -> bool {
        self.with_user.contains(id)
    }

    fn newest(&self, id: &str) -> Option<u64> {
        self.by_session.get(id).copied()
    }
}

fn newest_messages(
    conn: &Connection,
    ids: &[&str],
    now_ms: u64,
) -> rusqlite::Result<NewestMessages> {
    let future = now_ms.saturating_add(FUTURE_MS) as i64;
    let mut by_session = HashMap::new();
    let mut with_user = HashSet::new();
    for chunk in ids.chunks(BATCH) {
        let bound = chunk.len() + 1;
        let sql = format!(
            "SELECT session_id,
                    max(CASE WHEN time_created >= 0 AND time_created <= ?{bound}
                             THEN time_created END),
                    max(CASE WHEN type = 'user' AND time_created >= 0
                                  AND time_created <= ?{bound} THEN 1 END)
             FROM session_message
             WHERE session_id IN ({})
             GROUP BY session_id",
            marks(chunk.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut args: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 1);
        for id in chunk {
            args.push(id);
        }
        args.push(&future);
        let rows = stmt.query_map(args.as_slice(), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })?;
        for row in rows {
            let (session_id, newest, user) = row?;
            if user == Some(1) {
                with_user.insert(session_id.clone());
            }
            if let Some(newest) = newest {
                by_session.insert(session_id, newest as u64);
            }
        }
    }
    Ok(NewestMessages {
        by_session,
        with_user,
    })
}

/// The newest `time_updated` of a part or an answer, per session. Records dated more than a
/// minute ahead, or before the epoch, do not count.
fn newest_parts(
    conn: &Connection,
    ids: &[&str],
    now_ms: u64,
) -> rusqlite::Result<HashMap<String, u64>> {
    let future = now_ms.saturating_add(FUTURE_MS) as i64;
    let mut by_session = HashMap::new();
    for chunk in ids.chunks(BATCH) {
        let bound = chunk.len() + 1;
        let sql = format!(
            "SELECT session_id,
                    max(CASE WHEN time_updated >= 0 AND time_updated <= ?{bound}
                             THEN time_updated END)
             FROM (SELECT session_id, time_updated FROM session_part
                   WHERE session_id IN ({marks})
                   UNION ALL
                   SELECT session_id, time_updated FROM session_message
                   WHERE session_id IN ({marks}) AND type = 'assistant')
             GROUP BY session_id",
            marks = marks(chunk.len())
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut args: Vec<&dyn rusqlite::ToSql> = Vec::with_capacity(chunk.len() + 1);
        for id in chunk {
            args.push(id);
        }
        args.push(&future);
        let rows = stmt.query_map(args.as_slice(), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?))
        })?;
        for row in rows {
            let (session_id, newest) = row?;
            if let Some(newest) = newest {
                by_session.insert(session_id, newest as u64);
            }
        }
    }
    Ok(by_session)
}

/// `marks(count)` as in `?1,?2,?3`, so that a further parameter number is
/// never taken by the list.
fn marks(count: usize) -> String {
    (1..=count)
        .map(|n| format!("?{n}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// The newest record of a session: the latest of its newest message's
/// `time_created`, its newest part's `time_updated`, `time_busy` and
/// `time_idle`. Records that do not count are left out.
fn newest_record(
    id: &str,
    messages: &NewestMessages,
    parts: &HashMap<String, u64>,
    row: &SessionRow,
    now_ms: u64,
) -> Option<u64> {
    [
        messages.newest(id),
        parts.get(id).copied(),
        stamp(row.time_busy, now_ms),
        stamp(row.time_idle, now_ms),
    ]
    .into_iter()
    .flatten()
    .max()
}

/// A time from the database in milliseconds. Times that are not real, or dated
/// more than a minute ahead, are `None`.
fn stamp(time: Option<i64>, now_ms: u64) -> Option<u64> {
    let time = time.filter(|time| *time >= 0)?;
    let at_ms = time as u64;
    (at_ms <= now_ms.saturating_add(FUTURE_MS)).then_some(at_ms)
}

/// A session with work, and what is needed to show it.
struct Main {
    id: String,
    row: SessionRow,
    progress: Progress,
}

/// A helper session, until it is known whether its parent is shown.
struct HelperSession {
    id: String,
    parent: Option<String>,
    /// The time of its newest record that counts.
    at_ms: u64,
    row: SessionRow,
}

/// What a session is doing.
struct Progress {
    activity: Activity,
    since_ms: u64,
    seen_ms: u64,
    steps: Vec<Step>,
}

/// What the newest messages and parts say the session is doing. `None` if no
/// record of its own counts.
fn progress_of(
    conn: &Connection,
    id: &str,
    row: &SessionRow,
    messages: &NewestMessages,
    parts: &HashMap<String, u64>,
    now_ms: u64,
) -> rusqlite::Result<Option<Progress>> {
    let newest_message = messages.newest(id);
    let newest_part = parts.get(id).copied();
    let seen = [
        newest_message,
        newest_part,
        stamp(row.time_busy, now_ms),
        stamp(row.time_idle, now_ms),
    ]
    .into_iter()
    .flatten()
    .max();
    let Some(seen_ms) = seen else {
        return Ok(None);
    };
    let (activity, since_ms) = if busy(row) {
        match running_tool(conn, id, now_ms)? {
            Some((tool, at_ms)) => (tool.activity, at_ms),
            None => {
                // Thinking, since the newest finished part or message.
                let since = [newest_message, newest_part]
                    .into_iter()
                    .flatten()
                    .max()
                    .unwrap_or(seen_ms);
                (Activity::Thinking, since)
            }
        }
    } else {
        // Waiting for the user, since it went idle.
        (
            Activity::Waiting,
            stamp(row.time_idle, now_ms).unwrap_or(seen_ms),
        )
    };
    Ok(Some(Progress {
        activity,
        since_ms,
        seen_ms,
        steps: steps_of(conn, id, now_ms)?,
    }))
}

/// Busy means `time_busy` is set and later than `time_idle`, or `time_idle`
/// is not set.
fn busy(row: &SessionRow) -> bool {
    match (row.time_busy, row.time_idle) {
        (Some(busy), Some(idle)) => busy > idle,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// The first tool of the newest assistant message that has not finished, with
/// the time it started. A tool has not finished when its status is neither
/// `completed` nor `error`.
fn running_tool(conn: &Connection, id: &str, now_ms: u64) -> rusqlite::Result<Option<(Tool, u64)>> {
    let Some(message_id) = newest_assistant_of(conn, id, now_ms)? else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(TOOL_PARTS_SQL)?;
    let rows = stmt.query_map(params![id, message_id], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<i64>>(2)?,
        ))
    })?;
    for row in rows {
        let (name, status, at) = row?;
        let finished = status.as_deref() == Some("completed") || status.as_deref() == Some("error");
        if !finished {
            // A tool whose start is damaged cannot say when it began.
            let Some(at_ms) = at.filter(|at| *at >= 0) else {
                continue;
            };
            return Ok(Some((tool_of(name.as_deref().unwrap_or("")), at_ms as u64)));
        }
    }
    Ok(None)
}

/// The ID of the newest assistant message of a session, without its text.
fn newest_assistant_of(
    conn: &Connection,
    id: &str,
    now_ms: u64,
) -> rusqlite::Result<Option<String>> {
    let future = now_ms.saturating_add(FUTURE_MS) as i64;
    let newest = conn
        .query_row(
            "SELECT id FROM session_message
             WHERE session_id = ?1 AND type = 'assistant' AND time_created >= 0
               AND time_created <= ?2
             ORDER BY seq DESC LIMIT 1",
            params![id, future],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    Ok(newest)
}

/// The newest messages of one session without their text, oldest first, and
/// the tool parts of them, as the last steps.
fn steps_of(conn: &Connection, id: &str, now_ms: u64) -> rusqlite::Result<Vec<Step>> {
    let future = now_ms.saturating_add(FUTURE_MS) as i64;
    let mut stmt = conn.prepare(MESSAGES_SQL)?;
    let rows = stmt.query_map(params![id, future, WINDOW], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut window: Vec<(String, MsgKind, u64)> = Vec::new();
    for row in rows {
        let (message_id, kind, at_ms) = row?;
        window.push((
            message_id,
            MsgKind::of(kind.as_deref().unwrap_or("")),
            at_ms as u64,
        ));
    }
    window.reverse();
    let mut tools: HashMap<String, Vec<(i64, Tool, Option<i64>)>> = HashMap::new();
    let mut stmt = conn.prepare(TOOL_PARTS_OF_WINDOW_SQL)?;
    let rows = stmt.query_map(params![id, future, WINDOW], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<i64>>(3)?,
        ))
    })?;
    for row in rows {
        let (message_id, ordinal, name, at) = row?;
        tools.entry(message_id).or_default().push((
            ordinal,
            tool_of(name.as_deref().unwrap_or("")),
            at,
        ));
    }
    let mut steps: Vec<Step> = Vec::new();
    for (message_id, kind, at_ms) in window {
        if let Some(step) = kind.step() {
            add_step(&mut steps, step, at_ms);
        }
        if let Some(parts) = tools.get_mut(&message_id) {
            parts.sort_by_key(|(ordinal, _, _)| *ordinal);
            for (_, tool, at) in parts.iter() {
                // A part whose start is damaged takes the time of its message.
                let at_ms = at.filter(|at| *at >= 0).map_or(at_ms, |at| at as u64);
                add_step(&mut steps, tool.step, at_ms);
            }
        }
    }
    Ok(steps)
}

/// The newest messages of one session, without their text: only the ID, the
/// type and the time are read.
const MESSAGES_SQL: &str = "SELECT id, type, time_created
         FROM session_message
         WHERE session_id = ?1 AND time_created >= 0 AND time_created <= ?2
         ORDER BY seq DESC
         LIMIT ?3";

/// The tool calls of the newest messages of one session, without their text:
/// only the name and the time are read, and a broken `data` gives no name.
///
/// They are in a table of their own or inside the message, depending on
/// OpenCode's version. If they are in both, the table counts.
const TOOL_PARTS_OF_WINDOW_SQL: &str = "WITH newest AS (
             SELECT id, data FROM session_message
             WHERE session_id = ?1 AND time_created >= 0 AND time_created <= ?2
             ORDER BY seq DESC LIMIT ?3)
         SELECT message_id, ordinal,
                CAST(CASE WHEN json_valid(data) THEN json_extract(data, '$.name') END AS TEXT),
                time_created
         FROM session_part
         WHERE session_id = ?1 AND type = 'tool' AND message_id IN (SELECT id FROM newest)
         UNION ALL
         SELECT newest.id, item.key,
                CAST(json_extract(item.value, '$.name') AS TEXT),
                CASE WHEN json_type(item.value, '$.time.created') = 'integer'
                     THEN json_extract(item.value, '$.time.created') END
         FROM newest, json_each(CASE WHEN json_valid(newest.data) THEN newest.data END,
                                '$.content') item
         WHERE item.type = 'object' AND json_extract(item.value, '$.type') = 'tool'
           AND NOT EXISTS (SELECT 1 FROM session_part part
                           WHERE part.session_id = ?1 AND part.message_id = newest.id
                             AND part.type = 'tool')";

/// The tool calls of one message, from the same two places and without their
/// text: only the name, the status and the time are read, and a broken `data`
/// gives none of them.
const TOOL_PARTS_SQL: &str = "SELECT
                CAST(CASE WHEN json_valid(data) THEN json_extract(data, '$.name') END AS TEXT),
                CAST(CASE WHEN json_valid(data)
                          THEN json_extract(data, '$.state.status') END AS TEXT),
                time_created, ordinal
         FROM session_part
         WHERE session_id = ?1 AND message_id = ?2 AND type = 'tool'
         UNION ALL
         SELECT CAST(json_extract(item.value, '$.name') AS TEXT),
                CAST(json_extract(item.value, '$.state.status') AS TEXT),
                CASE WHEN json_type(item.value, '$.time.created') = 'integer'
                     THEN json_extract(item.value, '$.time.created') END,
                item.key
         FROM session_message message,
              json_each(CASE WHEN json_valid(message.data) THEN message.data END,
                        '$.content') item
         WHERE message.id = ?2 AND item.type = 'object'
           AND json_extract(item.value, '$.type') = 'tool'
           AND NOT EXISTS (SELECT 1 FROM session_part part
                           WHERE part.session_id = ?1 AND part.message_id = ?2
                             AND part.type = 'tool')
         ORDER BY 4";

/// What a message counts as in the steps.
#[derive(Clone, Copy)]
enum MsgKind {
    User,
    Idle,
    Other,
}

impl MsgKind {
    fn of(type_: &str) -> MsgKind {
        match type_ {
            "user" => MsgKind::User,
            "idle" => MsgKind::Idle,
            _ => MsgKind::Other,
        }
    }

    fn step(self) -> Option<StepKind> {
        match self {
            MsgKind::User => Some(StepKind::GotMessage),
            MsgKind::Idle => Some(StepKind::Finished),
            MsgKind::Other => None,
        }
    }
}

/// What a tool counts as.
struct Tool {
    activity: Activity,
    step: StepKind,
}

fn tool_of(name: &str) -> Tool {
    let (activity, step) = match name {
        "shell" | "execute" => (Activity::Command, StepKind::RanCommand),
        "read" | "skill" => (Activity::Files, StepKind::ReadFile),
        "edit" | "write" | "patch" => (Activity::Files, StepKind::ChangedFile),
        "grep" | "glob" | "list" => (Activity::Files, StepKind::SearchedFiles),
        "websearch" => (Activity::Online(OnlineKind::Search), StepKind::SearchedWeb),
        "webfetch" => (Activity::Online(OnlineKind::Page), StepKind::ReadPage),
        _ if name.contains("browser") => {
            (Activity::Online(OnlineKind::Browser), StepKind::UsedBrowser)
        }
        "task" | "subagent" => (Activity::Thinking, StepKind::StartedHelper),
        "question" => (Activity::Waiting, StepKind::AskedYou),
        _ if name.contains('_') => (Activity::Online(OnlineKind::App), StepKind::UsedApp),
        _ => (Activity::Thinking, StepKind::Other),
    };
    Tool { activity, step }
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

/// The project name: the last folder name of the session's folder. A session
/// started in the user's home is `Home`.
fn project_of(directory: Option<&str>, home: Option<&Path>) -> String {
    let Some(directory) = directory.filter(|dir| !dir.is_empty()) else {
        return "Project".to_string();
    };
    let path = Path::new(directory);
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

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    /// 2026-12-25T12:00:00Z, in our milliseconds.
    const NOW_MS: u64 = 1_798_200_000_000;
    const MARKER: &str = "MARKER-7f3a";

    /// A time in milliseconds, `seconds` before the fixed now.
    fn ago(seconds: i64) -> i64 {
        (NOW_MS as i64) - seconds * 1000
    }

    const SCHEMA: &str = "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT,
                directory TEXT, time_created INTEGER, time_updated INTEGER,
                time_busy INTEGER, time_idle INTEGER, time_archived INTEGER);
             CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT,
                seq INTEGER, time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE UNIQUE INDEX session_message_session_seq_idx
                ON session_message(session_id, seq);
             CREATE TABLE session_part (message_id TEXT, session_id TEXT, ordinal INTEGER,
                type TEXT, call_id TEXT, time_created INTEGER, time_updated INTEGER, data TEXT);
             CREATE INDEX session_part_session_message_idx
                ON session_part(session_id, message_id, ordinal);";

    /// The database in the real layout, under a folder that stands for the
    /// user's home.
    fn db_path(dir: &Path) -> PathBuf {
        dir.join(".local/share/opencode/opencode.db")
    }

    /// An OpenCode database in a temporary folder.
    struct Db {
        dir: tempfile::TempDir,
        conn: Connection,
    }

    impl Db {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = db_path(dir.path());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            Db { dir, conn }
        }

        fn path(&self) -> PathBuf {
            db_path(self.dir.path())
        }

        fn opencode(&self) -> OpenCode {
            OpenCode::new(self.path())
        }

        /// A session in a project folder, changed a minute ago.
        fn session(&self, id: &str) {
            self.session_at(
                id,
                None,
                Some("/home/x/work/robot"),
                ago(60),
                ago(60),
                None,
                None,
                None,
            );
        }

        #[allow(clippy::too_many_arguments)]
        fn session_at(
            &self,
            id: &str,
            parent: Option<&str>,
            directory: Option<&str>,
            created: i64,
            updated: i64,
            busy: Option<i64>,
            idle: Option<i64>,
            archived: Option<i64>,
        ) {
            self.conn
                .execute(
                    "INSERT INTO session_v2
                       (id, parent_id, directory, time_created, time_updated,
                        time_busy, time_idle, time_archived)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        id, parent, directory, created, updated, busy, idle, archived
                    ],
                )
                .unwrap();
        }

        /// A message of `session_id` with the next sequence number.
        fn message(&self, session_id: &str, type_: &str, at: i64) {
            self.message_with(session_id, type_, at, None);
        }

        fn message_with(&self, session_id: &str, type_: &str, at: i64, data: Option<&str>) {
            let seq: i64 = self
                .conn
                .query_row(
                    "SELECT count(*) FROM session_message WHERE session_id = ?1",
                    params![session_id],
                    |row| row.get(0),
                )
                .unwrap();
            self.conn
                .execute(
                    "INSERT INTO session_message (id, session_id, type, seq, time_created, data)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        format!("{session_id}-m{seq}"),
                        session_id,
                        type_,
                        seq,
                        at,
                        data
                    ],
                )
                .unwrap();
        }

        /// A part of a message, at `at` and not changed since.
        fn part(
            &self,
            session_id: &str,
            message_id: &str,
            ordinal: i64,
            type_: &str,
            at: i64,
            data: Option<&str>,
        ) {
            self.conn
                .execute(
                    "INSERT INTO session_part
                       (message_id, session_id, ordinal, type, call_id,
                        time_created, time_updated, data)
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?5, ?6)",
                    params![message_id, session_id, ordinal, type_, at, data],
                )
                .unwrap();
        }

        /// A tool part with this name and status, plus text that must not
        /// leave the adapter.
        fn tool_part(
            &self,
            session_id: &str,
            message_id: &str,
            ordinal: i64,
            name: &str,
            status: &str,
            at: i64,
        ) {
            let data = format!(
                r#"{{"name":"{name}","state":{{"status":"{status}"}},"input":{{"command":"{MARKER}"}},"MARKER":"{MARKER}"}}"#
            );
            self.part(session_id, message_id, ordinal, "tool", at, Some(&data));
        }
    }

    /// A session that thinks: busy, with a user message and nothing else.
    fn thinking_session(db: &Db, id: &str, at: i64) {
        db.session_at(
            id,
            None,
            Some("/home/x/work/robot"),
            at,
            at,
            Some(at),
            None,
            None,
        );
        db.message(id, "user", at);
    }

    /// A session that waits for the user: busy no longer, with a user message.
    fn waiting_session(db: &Db, id: &str, at: i64) {
        db.session_at(
            id,
            None,
            Some("/home/x/work/robot"),
            at,
            at,
            Some(at),
            Some(at),
            None,
        );
        db.message(id, "user", at);
    }

    /// A session with a tool that runs.
    fn running_session(db: &Db, id: &str, at: i64, tool: &str) {
        db.session_at(
            id,
            None,
            Some("/home/x/work/robot"),
            at,
            at,
            Some(at),
            None,
            None,
        );
        db.message(id, "user", at);
        db.message(id, "assistant", at);
        db.tool_part(id, &format!("{id}-m1"), 0, tool, "running", at);
    }

    fn ids(sessions: &[Session]) -> Vec<&str> {
        sessions.iter().map(|s| s.key.id.as_str()).collect()
    }

    fn kinds(steps: &[Step]) -> Vec<(StepKind, u32)> {
        steps.iter().map(|step| (step.kind, step.count)).collect()
    }

    #[test]
    fn tools_inside_a_message_count_like_parts() {
        let db = Db::new();
        thinking_session(&db, "s1", ago(70));
        let tool = |name: &str, status: &str, at: i64| {
            format!(
                r#"{{"type":"tool","id":"{MARKER}","name":"{name}","time":{{"created":{at}}},
                    "state":{{"status":"{status}","input":{{"command":"{MARKER}"}}}}}}"#
            )
        };
        let text = format!(r#"{{"type":"text","text":"{MARKER}"}}"#);
        let done = tool("edit", "completed", ago(60));
        let runs = tool("shell", "running", ago(50));
        let data = format!(r#"{{"content":[{text},{done},{runs}]}}"#);
        db.message_with("s1", "assistant", ago(65), Some(&data));
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ago(50) as u64);
        let steps = [
            (StepKind::GotMessage, 1),
            (StepKind::ChangedFile, 1),
            (StepKind::RanCommand, 1),
        ];
        assert_eq!(kinds(&sessions[0].steps), steps);
        assert!(!format!("{sessions:?}").contains(MARKER));

        // The tool ends, which changes the same message.
        let data = data.replace("running", "completed");
        let end = "UPDATE session_message SET data = ?1, time_updated = ?2 WHERE id = 's1-m1'";
        db.conn.execute(end, params![data, ago(10)]).unwrap();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ago(10) as u64);
        assert_eq!(sessions[0].seen_ms, ago(10) as u64);
        assert_eq!(kinds(&sessions[0].steps), steps);
    }

    #[test]
    fn a_tool_in_both_places_counts_once() {
        let db = Db::new();
        thinking_session(&db, "s1", ago(70));
        let data = r#"{"content":[{"type":"tool","name":"shell","state":{"status":"running"}}]}"#;
        db.message_with("s1", "assistant", ago(65), Some(data));
        db.tool_part("s1", "s1-m1", 0, "shell", "running", ago(60));
        let sessions = db.opencode().sessions(NOW_MS);
        let steps = [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)];
        assert_eq!(kinds(&sessions[0].steps), steps);
    }

    #[test]
    fn a_helper_stays_when_nothing_changed() {
        let db = Db::new();
        thinking_session(&db, "p1", ago(70));
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(60),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h1", "user", ago(60));
        let mut opencode = db.opencode();
        for _ in 0..3 {
            assert_eq!(opencode.sessions(NOW_MS)[0].helpers.len(), 1);
        }
    }

    #[test]
    fn a_running_tool_is_the_activity() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "assistant", ago(60));
        db.tool_part("s1", "s1-m1", 0, "shell", "running", ago(60));
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1 WHERE id = 's1'",
                params![ago(60)],
            )
            .unwrap();
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ago(60) as u64);
        assert_eq!(sessions[0].seen_ms, ago(60) as u64);
        assert_eq!(
            kinds(&sessions[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)]
        );
    }

    #[test]
    fn every_tool_has_its_kind() {
        use Activity::*;
        use StepKind::*;
        let table = [
            ("shell", Command, RanCommand),
            ("execute", Command, RanCommand),
            ("read", Files, ReadFile),
            ("skill", Files, ReadFile),
            ("edit", Files, ChangedFile),
            ("write", Files, ChangedFile),
            ("patch", Files, ChangedFile),
            ("grep", Files, SearchedFiles),
            ("glob", Files, SearchedFiles),
            ("list", Files, SearchedFiles),
            ("websearch", Online(OnlineKind::Search), SearchedWeb),
            ("webfetch", Online(OnlineKind::Page), ReadPage),
            ("browser_navigate", Online(OnlineKind::Browser), UsedBrowser),
            ("openbrowser", Online(OnlineKind::Browser), UsedBrowser),
            ("task", Thinking, StartedHelper),
            ("subagent", Thinking, StartedHelper),
            ("question", Waiting, AskedYou),
            ("github_issue", Online(OnlineKind::App), UsedApp),
            ("weirdtool", Thinking, Other),
        ];
        for (name, activity, step) in table {
            let db = Db::new();
            running_session(&db, "s1", ago(60), name);
            let sessions = db.opencode().sessions(NOW_MS);
            assert_eq!(sessions[0].activity, activity, "{name}");
            assert_eq!(
                kinds(&sessions[0].steps),
                [(StepKind::GotMessage, 1), (step, 1)],
                "{name}"
            );
        }
    }

    #[test]
    fn busy_and_waiting() {
        // Busy, with no tool running: Thinking, since the newest finished
        // part or message.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "assistant", ago(60));
        db.part("s1", "s1-m1", 0, "text", ago(60), None);
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1, time_idle = ?2 WHERE id = 's1'",
                params![ago(50), ago(70)],
            )
            .unwrap();
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ago(60) as u64);
        assert_eq!(sessions[0].seen_ms, ago(50) as u64);

        // No longer busy: Waiting, since it went idle.
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1, time_idle = ?2 WHERE id = 's1'",
                params![ago(70), ago(50)],
            )
            .unwrap();
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Waiting);
        assert_eq!(sessions[0].since_ms, ago(50) as u64);
    }

    #[test]
    fn quiet_limits_one_second_to_each_side() {
        // A session that thinks leaves after 30 minutes.
        let db = Db::new();
        thinking_session(&db, "s1", ago(30 * 60 - 1));
        thinking_session(&db, "s2", ago(30 * 60 + 1));
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s1"]);
        // At the limit it still stays.
        let db = Db::new();
        thinking_session(&db, "s1", ago(30 * 60));
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s1"]);

        // One that waits for the user stays for 120 minutes.
        let db = Db::new();
        waiting_session(&db, "s1", ago(120 * 60 - 1));
        waiting_session(&db, "s2", ago(120 * 60 + 1));
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s1"]);
        let db = Db::new();
        waiting_session(&db, "s1", ago(120 * 60));
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s1"]);

        // So does one with a tool running.
        let db = Db::new();
        running_session(&db, "s1", ago(120 * 60 - 1), "shell");
        running_session(&db, "s2", ago(120 * 60 + 1), "shell");
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s1"]);
    }

    #[test]
    fn ended_and_empty_sessions_are_not_shown() {
        let db = Db::new();
        // Archived.
        db.session_at(
            "s1",
            None,
            None,
            ago(60),
            ago(60),
            None,
            None,
            Some(ago(50)),
        );
        db.message("s1", "user", ago(60));
        // No user message.
        db.session("s2");
        db.message("s2", "assistant", ago(60));
        // Empty.
        db.session("s3");
        // Shown.
        db.session("s4");
        db.message("s4", "user", ago(60));
        assert_eq!(ids(&db.opencode().sessions(NOW_MS)), ["s4"]);
    }

    #[test]
    fn more_than_eight_sessions_are_listed() {
        let db = Db::new();
        // Forty sessions; the newest is m40, the oldest m1. The adapter lists
        // the newest thirty-two of them; the collector shows only some.
        for n in 1..=40 {
            let id = format!("m{n}");
            let at = ago(41 - n);
            db.session_at(&id, None, None, at, at, Some(at), Some(at), None);
            db.message(&id, "user", at);
        }
        let sessions = db.opencode().sessions(NOW_MS);
        // The newest thirty-two, m9 to m40, sorted by ID.
        let mut expected: Vec<String> = (9..=40).map(|n| format!("m{n}")).collect();
        expected.sort();
        assert_eq!(
            ids(&sessions),
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn helpers_belong_to_their_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        // Quiet, so not shown: its helper below has nowhere to go.
        thinking_session(&db, "p2", ago(3600));
        // A fresh helper of p1, with work of its own.
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(70),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h1", "user", ago(70));
        db.message("h1", "assistant", ago(60));
        db.tool_part("h1", "h1-m1", 0, "shell", "running", ago(60));
        // A fresh helper whose parent is not shown.
        db.session_at(
            "h2",
            Some("p2"),
            None,
            ago(70),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h2", "user", ago(60));
        // A helper of p1 that is too quiet.
        db.session_at(
            "h3",
            Some("p1"),
            None,
            ago(3600),
            ago(3600),
            Some(ago(3600)),
            None,
            None,
        );
        db.message("h3", "user", ago(3600));
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        let helpers = &sessions[0].helpers;
        assert_eq!(helpers.len(), 1);
        assert_eq!(helpers[0].id, "h1");
        assert_eq!(helpers[0].kind, HelperKind::General);
        assert_eq!(helpers[0].activity, Activity::Command);
        assert_eq!(helpers[0].since_ms, ago(60) as u64);
        assert_eq!(
            kinds(&helpers[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)]
        );
    }

    #[test]
    fn at_most_thirty_two_helpers() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        // Forty helpers; h40 is the newest, h1 the oldest.
        for n in 1..=40 {
            let id = format!("h{n}");
            let at = ago(80 - n);
            db.session_at(&id, Some("p1"), None, at, at, Some(at), None, None);
            db.message(&id, "user", at);
        }
        let sessions = db.opencode().sessions(NOW_MS);
        let helpers: Vec<&str> = sessions[0].helpers.iter().map(|h| h.id.as_str()).collect();
        // The newest thirty-two stay; the eight oldest leave.
        let mut expected: Vec<String> = (9..=40).map(|n| format!("h{n}")).collect();
        expected.sort_by(|a, b| b.cmp(a));
        assert_eq!(
            helpers,
            expected.iter().map(String::as_str).collect::<Vec<_>>()
        );
    }

    #[test]
    fn helpers_keep_their_order_whatever_they_do() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        // Three helpers of p1. The first one did something last.
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(30),
            ago(30),
            Some(ago(30)),
            None,
            None,
        );
        db.message("h1", "user", ago(30));
        db.session_at(
            "h2",
            Some("p1"),
            None,
            ago(60),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h2", "user", ago(60));
        db.session_at(
            "h3",
            Some("p1"),
            None,
            ago(90),
            ago(90),
            Some(ago(90)),
            None,
            None,
        );
        db.message("h3", "user", ago(90));
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        let helpers: Vec<&str> = sessions[0].helpers.iter().map(|h| h.id.as_str()).collect();
        // An ID is smaller the later it was made.
        assert_eq!(helpers, ["h3", "h2", "h1"]);
    }

    #[test]
    fn a_helper_names_its_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(70),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h1", "user", ago(60));
        let mut opencode = db.opencode();
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["p1"]);
        assert_eq!(opencode.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_quiet_helper_still_names_its_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        // A helper whose newest record is over ten minutes old: not shown.
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(700),
            ago(700),
            Some(ago(700)),
            None,
            None,
        );
        db.message("h1", "user", ago(700));
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["p1"]);
        assert!(sessions[0].helpers.is_empty());
        // Its commands can still run, so it still names its parent.
        assert_eq!(opencode.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_helper_of_an_unlisted_session_names_its_parent() {
        let db = Db::new();
        // The parent thinks but has been quiet over thirty minutes, so it is
        // not shown.
        thinking_session(&db, "p1", ago(3600));
        // A fresh helper of the quiet parent.
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(70),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h1", "user", ago(60));
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        // Neither the quiet parent nor its helper is shown.
        assert!(sessions.is_empty());
        // The helper still names its parent.
        assert_eq!(opencode.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn a_main_session_has_no_parent() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(60));
        let mut opencode = db.opencode();
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["p1"]);
        assert_eq!(opencode.parent_of("p1"), None);
    }

    #[test]
    fn parents_stay_when_nothing_changed() {
        let db = Db::new();
        db.session("p1");
        db.message("p1", "user", ago(70));
        db.session_at(
            "h1",
            Some("p1"),
            None,
            ago(70),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message("h1", "user", ago(60));
        let mut opencode = db.opencode();
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["p1"]);
        assert_eq!(opencode.parent_of("h1"), Some("p1"));
        // Nothing changed in the database: the parents are kept.
        let sessions = opencode.sessions(NOW_MS + 1000);
        assert_eq!(ids(&sessions), ["p1"]);
        assert_eq!(opencode.parent_of("h1"), Some("p1"));
    }

    #[test]
    fn steps_merge_and_stop_at_eight() {
        // The same kind in a row is one step, with the latest time.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(100));
        db.message("s1", "assistant", ago(90));
        db.tool_part("s1", "s1-m1", 0, "read", "completed", ago(90));
        db.message("s1", "assistant", ago(85));
        db.tool_part("s1", "s1-m2", 0, "read", "completed", ago(85));
        db.message("s1", "assistant", ago(80));
        db.tool_part("s1", "s1-m3", 0, "shell", "completed", ago(80));
        db.message("s1", "idle", ago(60));
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Waiting);
        assert_eq!(
            kinds(&sessions[0].steps),
            [
                (StepKind::GotMessage, 1),
                (StepKind::ReadFile, 2),
                (StepKind::RanCommand, 1),
                (StepKind::Finished, 1),
            ]
        );
        assert_eq!(sessions[0].steps[1].at_ms, ago(85) as u64);

        // Only the last eight steps are kept, oldest first.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(20));
        let names = [
            "read",
            "edit",
            "grep",
            "websearch",
            "webfetch",
            "browser_x",
            "github_x",
            "shell",
            "task",
            "question",
        ];
        for (n, name) in names.iter().enumerate() {
            let at = ago(10 - n as i64);
            db.message("s1", "assistant", at);
            // The user message took sequence 0, so the nth assistant
            // message is `s1-m{n + 1}`.
            db.tool_part("s1", &format!("s1-m{}", n + 1), 0, name, "completed", at);
        }
        let sessions = db.opencode().sessions(NOW_MS);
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
        assert_eq!(sessions[0].steps[0].at_ms, ago(8) as u64);
        assert_eq!(sessions[0].steps[7].at_ms, ago(1) as u64);
    }

    #[test]
    fn steps_only_read_the_newest_forty_messages() {
        let db = Db::new();
        db.session("s1");
        // Forty-four old messages, then four new ones.
        for n in 0..44 {
            db.message("s1", "user", ago(200 - n));
        }
        for n in 0..4 {
            let at = ago(4 - n);
            db.message("s1", "assistant", at);
            db.tool_part(
                "s1",
                &format!("s1-m{}", 44 + n),
                0,
                "shell",
                "completed",
                at,
            );
        }
        let sessions = db.opencode().sessions(NOW_MS);
        // The window holds the last forty messages: thirty-six old user
        // messages and the four new ones.
        assert_eq!(
            kinds(&sessions[0].steps),
            [(StepKind::GotMessage, 36), (StepKind::RanCommand, 4)]
        );
    }

    #[test]
    fn nothing_private_leaves() {
        let db = Db::new();
        // MARKER sits in the folder of the session, in the data of messages,
        // in the data of a tool part, in a tool name, in a message ID and in
        // a parent folder of the session's folder.
        db.session_at(
            "s1",
            None,
            Some(&format!("/home/{MARKER}/work")),
            ago(60),
            ago(60),
            Some(ago(60)),
            None,
            None,
        );
        db.message_with("s1", "user", ago(70), Some(MARKER));
        db.message_with("s1", "assistant", ago(60), Some(MARKER));
        db.tool_part("s1", "s1-m1", 0, MARKER, "running", ago(60));
        // A message whose ID and data are both MARKER.
        db.conn
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created, data)
                 VALUES (?1, 's1', 'user', 2, ?2, ?3)",
                params![MARKER, ago(50), MARKER],
            )
            .unwrap();
        // A tool part whose call ID is MARKER.
        db.conn
            .execute(
                "INSERT INTO session_part
                   (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('s1-m1', 's1', 1, 'tool', ?1, ?2, ?2, ?3)",
                params![MARKER, ago(55), MARKER],
            )
            .unwrap();
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        let problems = opencode.problems();
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].project, "work");
        let output = format!("{sessions:?}{problems:?}");
        assert!(!output.contains(MARKER), "{output}");
        assert!(output.contains("work"));
    }

    #[test]
    fn the_project_is_the_last_folder_name() {
        // The folder of the database's home stands for the user's home.
        let db = Db::new();
        let home = db.dir.path().to_str().unwrap().to_string();
        db.session_at("s1", None, Some(&home), ago(60), ago(60), None, None, None);
        db.message("s1", "user", ago(60));
        db.session_at("s2", None, Some("/"), ago(60), ago(60), None, None, None);
        db.message("s2", "user", ago(60));
        db.session_at("s3", None, None, ago(60), ago(60), None, None, None);
        db.message("s3", "user", ago(60));
        db.session_at("s4", None, Some(""), ago(60), ago(60), None, None, None);
        db.message("s4", "user", ago(60));
        let sessions = db.opencode().sessions(NOW_MS);
        let projects: Vec<(&str, String)> = sessions
            .iter()
            .map(|s| (s.key.id.as_str(), s.project.clone()))
            .collect();
        assert_eq!(
            projects,
            [
                ("s1", "Home".to_string()),
                ("s2", "Project".to_string()),
                ("s3", "Project".to_string()),
                ("s4", "Project".to_string()),
            ]
        );
    }

    #[test]
    fn missing_file_is_no_problem() {
        let dir = tempfile::tempdir().unwrap();
        let mut opencode = OpenCode::new(dir.path().join("opencode.db"));
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert!(opencode.problems().is_empty());
    }

    #[test]
    fn damaged_file_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        std::fs::write(&path, b"this is not a database").unwrap();
        let mut opencode = OpenCode::new(path);
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert_eq!(opencode.problems(), [UNREADABLE]);
        // The next call tries again, and finds the same.
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert_eq!(opencode.problems(), [UNREADABLE]);
    }

    #[test]
    fn a_short_file_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        std::fs::write(&path, b"short").unwrap();
        let mut opencode = OpenCode::new(path);
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert_eq!(opencode.problems(), [UNREADABLE]);
    }

    #[test]
    fn missing_column_is_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let conn = Connection::open(&path).unwrap();
        // The session_message table lacks the time_created column.
        conn.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT,
                time_created INTEGER, time_updated INTEGER, time_busy INTEGER,
                time_idle INTEGER, time_archived INTEGER);
             CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT,
                type TEXT, seq INTEGER, data TEXT);
             CREATE TABLE session_part (message_id TEXT, session_id TEXT, ordinal INTEGER,
                type TEXT, call_id TEXT, time_created INTEGER, time_updated INTEGER,
                data TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 (id, time_created, time_updated) VALUES ('s1', ?1, ?1)",
            params![ago(60)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message (id, session_id, type, seq) VALUES ('m1', 's1', 'user', 0)",
            [],
        )
        .unwrap();
        drop(conn);
        let mut opencode = OpenCode::new(path);
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert_eq!(opencode.problems(), [UNREADABLE]);
    }

    #[test]
    fn damaged_records_are_skipped() {
        // A tool part with broken data counts as no tool at all; a message
        // with a type this version does not know counts as nothing.
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "assistant", ago(60));
        db.part("s1", "s1-m1", 0, "tool", ago(60), Some("not json"));
        db.part("s1", "s1-m1", 1, "tool", ago(59), Some(r#"{"name": 5}"#));
        db.part("s1", "s1-m1", 2, "text", ago(58), Some(MARKER));
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1 WHERE id = 's1'",
                params![ago(50)],
            )
            .unwrap();
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        // The broken part gives no name: an unknown tool; the number gives
        // the name "5", also unknown. Both count as Thinking.
        assert_eq!(
            kinds(&sessions[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::Other, 2)]
        );
        assert!(opencode.problems().is_empty());
    }

    #[test]
    fn kind_and_host_programs() {
        let opencode = OpenCode::new(PathBuf::from("opencode.db"));
        assert_eq!(opencode.kind(), AgentKind::OpenCode);
        assert_eq!(
            opencode.host_programs(),
            ["opencode", "opencode.exe", "opencode-cli", "ai.opencode"]
        );
        assert!(opencode.problems().is_empty());
    }

    #[test]
    fn a_closed_database_is_left_alone() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", ago(60));
        // Closing the last writer checkpoints the WAL and removes its files.
        drop(db.conn);
        let dir = db.dir.path().to_path_buf();
        let path = db_path(&dir);
        assert!(!dir.join(".local/share/opencode/opencode.db-wal").exists());
        assert!(!dir.join(".local/share/opencode/opencode.db-shm").exists());
        let before = std::fs::read(&path).unwrap();
        let mut opencode = OpenCode::new(path.clone());
        for _ in 0..3 {
            // OpenCode is not running, so nothing is shown.
            assert!(opencode.sessions(NOW_MS).is_empty());
        }
        assert!(opencode.problems().is_empty());
        // No file is created, and the database is not changed.
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, [".local"]);
    }

    #[test]
    fn a_reopened_database_is_seen() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", ago(60));
        drop(db.conn);
        let path = db_path(db.dir.path());
        let mut opencode = OpenCode::new(path.clone());
        assert!(opencode.sessions(NOW_MS).is_empty());
        assert!(opencode.problems().is_empty());
        // A new writer opens the same database and adds a message.
        let writer = Connection::open(&path).unwrap();
        writer
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created)
                 VALUES ('s1-m1', 's1', 'user', 1, ?1)",
                params![ago(30)],
            )
            .unwrap();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        assert_eq!(sessions[0].seen_ms, ago(30) as u64);
        drop(writer);
    }

    #[test]
    fn sees_new_records_from_another_connection() {
        let db = Db::new();
        db.conn.execute_batch("PRAGMA journal_mode=WAL").unwrap();
        db.session("s1");
        db.message("s1", "user", ago(60));

        let mut opencode = db.opencode();
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["s1"]);

        // OpenCode writes while we read: another connection adds a message
        // and stays open.
        let writer = Connection::open(db_path(db.dir.path())).unwrap();
        writer
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created)
                 VALUES ('s1-m1', 's1', 'assistant', 1, ?1)",
                params![ago(30)],
            )
            .unwrap();
        writer
            .execute(
                "INSERT INTO session_part
                   (message_id, session_id, ordinal, type, call_id, time_created, time_updated, data)
                 VALUES ('s1-m1', 's1', 0, 'tool', NULL, ?1, ?1, ?2)",
                params![
                    ago(30),
                    r#"{"name":"shell","state":{"status":"running"}}"#
                ],
            )
            .unwrap();
        writer
            .execute(
                "UPDATE session_v2 SET time_busy = ?1 WHERE id = 's1'",
                params![ago(30)],
            )
            .unwrap();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Command);
        assert_eq!(sessions[0].since_ms, ago(30) as u64);
        assert_eq!(sessions[0].seen_ms, ago(30) as u64);

        // And one more, with the tool finished.
        writer
            .execute(
                "UPDATE session_part SET data = ?1 WHERE message_id = 's1-m1'",
                params![r#"{"name":"shell","state":{"status":"completed"}}"#],
            )
            .unwrap();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Thinking);
        drop(writer);
    }

    #[test]
    fn an_unchanged_database_only_works_out_ages() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(60));
        let mut opencode = db.opencode();
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["s1"]);
        // Nothing was committed: the session stays, only its age is worked
        // out again.
        assert_eq!(ids(&opencode.sessions(NOW_MS)), ["s1"]);
        // Once it is too quiet, it leaves without a new reading.
        assert!(opencode.sessions(NOW_MS + 121 * 60 * 1000).is_empty());
    }

    #[test]
    fn nothing_is_written() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(60));
        drop(db.conn);
        let dir = db.dir.path().to_path_buf();
        let path = db_path(&dir);
        let before = std::fs::read(&path).unwrap();
        let mut opencode = OpenCode::new(path.clone());
        for _ in 0..3 {
            assert_eq!(ids(&opencode.sessions(NOW_MS)), ["s1"]);
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, [".local"]);
    }

    #[test]
    fn a_big_database_is_fast() {
        let dir = tempfile::tempdir().unwrap();
        let path = db_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(SCHEMA).unwrap();
            conn.execute_batch("BEGIN").unwrap();
            {
                // Five thousand sessions, all changed recently and waiting
                // for the user.
                let mut session = conn
                    .prepare(
                        "INSERT INTO session_v2
                           (id, directory, time_created, time_updated, time_busy, time_idle)
                         VALUES (?1, '/home/x/work/robot', ?2, ?2, ?2, ?2)",
                    )
                    .unwrap();
                for n in 0..5_000 {
                    session
                        .execute(params![format!("s{n:05}"), ago(n % 100)])
                        .unwrap();
                }
                // A user message and an assistant message for each, and six
                // tool parts of the assistant one: thirty thousand parts.
                let mut message = conn
                    .prepare(
                        "INSERT INTO session_message (id, session_id, type, seq, time_created)
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                    )
                    .unwrap();
                let mut part = conn
                    .prepare(
                        "INSERT INTO session_part
                           (message_id, session_id, ordinal, type, call_id,
                            time_created, time_updated, data)
                         VALUES (?1, ?1, ?2, 'tool', NULL, ?3, ?3, ?4)",
                    )
                    .unwrap();
                for n in 0..5_000 {
                    let id = format!("s{n:05}");
                    let at = ago(n % 100);
                    message
                        .execute(params![format!("{id}-m0"), &id, "user", 0, at])
                        .unwrap();
                    message
                        .execute(params![format!("{id}-m1"), &id, "assistant", 1, at])
                        .unwrap();
                    for ordinal in 0..6 {
                        part.execute(params![
                            format!("{id}-m1"),
                            ordinal,
                            at,
                            r#"{"name":"shell","state":{"status":"completed"}}"#
                        ])
                        .unwrap();
                    }
                }
            }
            conn.execute_batch("COMMIT").unwrap();
        }
        let mut opencode = OpenCode::new(path);
        // The first reading does the work of finding the sessions.
        let started = std::time::Instant::now();
        let sessions = opencode.sessions(NOW_MS);
        let first = started.elapsed();
        assert_eq!(sessions.len(), 32);
        assert!(first < Duration::from_millis(300), "{first:?}");
        // An unchanged call only checks the database and works out ages.
        let started = std::time::Instant::now();
        let sessions = opencode.sessions(NOW_MS);
        let elapsed = started.elapsed();
        assert!(!sessions.is_empty());
        assert!(elapsed < Duration::from_millis(5), "{elapsed:?}");
        eprintln!("big case: first {first:?}, unchanged {elapsed:?}");
    }

    #[test]
    fn half_written_rows_are_skipped() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "assistant", ago(60));
        // A message that is half-written: no type, no time.
        db.conn
            .execute(
                "INSERT INTO session_message (id, session_id, type, seq, time_created, data)
                 VALUES ('s1-m2', 's1', NULL, 2, NULL, NULL)",
                [],
            )
            .unwrap();
        // A tool part that is half-written: no time.
        db.conn
            .execute(
                "INSERT INTO session_part
                   (message_id, session_id, ordinal, type, call_id,
                    time_created, time_updated, data)
                 VALUES ('s1-m1', 's1', 0, 'tool', NULL, NULL, NULL, ?1)",
                params![r#"{"name":"shell","state":{"status":"running"}}"#],
            )
            .unwrap();
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1 WHERE id = 's1'",
                params![ago(50)],
            )
            .unwrap();
        let mut opencode = db.opencode();
        let sessions = opencode.sessions(NOW_MS);
        assert_eq!(ids(&sessions), ["s1"]);
        // The running tool has no start that counts, so the session cannot
        // say it runs: it thinks, since its newest message.
        assert_eq!(sessions[0].activity, Activity::Thinking);
        assert_eq!(sessions[0].since_ms, ago(60) as u64);
        // The part still counts as a step, at the time of its message.
        assert_eq!(
            kinds(&sessions[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::RanCommand, 1)]
        );
        assert!(opencode.problems().is_empty());
    }

    #[test]
    fn only_user_and_idle_messages_make_steps() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "system", ago(65));
        db.message("s1", "synthetic", ago(60));
        db.message("s1", "idle", ago(55));
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Waiting);
        assert_eq!(
            kinds(&sessions[0].steps),
            [(StepKind::GotMessage, 1), (StepKind::Finished, 1)]
        );
    }

    #[test]
    fn the_first_running_tool_of_the_newest_message_counts() {
        let db = Db::new();
        db.session("s1");
        db.message("s1", "user", ago(70));
        db.message("s1", "assistant", ago(60));
        db.tool_part("s1", "s1-m1", 0, "shell", "completed", ago(60));
        db.tool_part("s1", "s1-m1", 1, "read", "running", ago(59));
        db.tool_part("s1", "s1-m1", 2, "edit", "pending", ago(58));
        db.conn
            .execute(
                "UPDATE session_v2 SET time_busy = ?1 WHERE id = 's1'",
                params![ago(50)],
            )
            .unwrap();
        let sessions = db.opencode().sessions(NOW_MS);
        assert_eq!(sessions[0].activity, Activity::Files);
        assert_eq!(sessions[0].since_ms, ago(59) as u64);
    }
}
