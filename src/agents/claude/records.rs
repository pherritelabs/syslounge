//! Turns the lines of a log into what the session or helper is doing.
//!
//! This is the only place that looks into the lines of a log. Text is reduced to a kind,
//! a time or a hash while a record is being parsed, so nothing after that can
//! pass it on. The one exception is the folder a step was made in.

use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::model::{Activity, HelperKind, OnlineKind, Step, StepKind};

const MAX_STEPS: usize = 8;
/// Only a broken log has more tools running or more blocks in one record.
const MAX_RUNNING: usize = 64;
const MAX_BLOCKS: usize = 256;

/// Who wrote a log.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Writer {
    Session,
    /// It never waits for the user: when its turn is over, it reports back.
    Helper,
}

/// What a log says so far.
pub(super) struct Progress {
    pub(super) activity: Activity,
    pub(super) since_ms: u64,
    /// The time of the last record that had one.
    clock_ms: u64,
    pub(super) last_step_ms: Option<u64>,
    pub(super) steps: Vec<Step>,
    /// Tools that have not returned, oldest first.
    running: Vec<Running>,
    turn_is_over: bool,
    /// The last record named a command, which may start a turn.
    after_command: bool,
    writer: Writer,
    /// Whether `since_ms` is when something happened, not a stand-in.
    since_is_known: bool,
    messages: Readable,
    replies: Readable,
    has_known_type: bool,
    has_unknown_type: bool,
}

/// Whether the records of one type can be read.
#[derive(Default)]
struct Readable {
    some_were_read: bool,
    some_failed: bool,
}

impl Readable {
    fn none_can_be_read(&self) -> bool {
        self.some_failed && !self.some_were_read
    }
}

struct Running {
    /// Hash of the ID that its result will carry.
    call: u64,
    activity: Activity,
    at_ms: u64,
}

impl Progress {
    /// Nothing is known yet, except that the log last changed at `at_ms`.
    pub(super) fn new(at_ms: u64, writer: Writer) -> Self {
        Progress {
            activity: Activity::Thinking,
            since_ms: at_ms,
            clock_ms: at_ms,
            last_step_ms: None,
            steps: Vec::new(),
            running: Vec::new(),
            turn_is_over: false,
            after_command: false,
            writer,
            since_is_known: false,
            messages: Readable::default(),
            replies: Readable::default(),
            has_known_type: false,
            has_unknown_type: false,
        }
    }

    /// Whether the log has a format this version does not know: the messages or
    /// the replies in it cannot be read, or it has no record of a known type.
    pub(super) fn is_unrecognised(&self) -> bool {
        self.messages.none_can_be_read()
            || self.replies.none_can_be_read()
            || self.has_unknown_type && !self.has_known_type
    }

    pub(super) fn has_running_tool(&self) -> bool {
        !self.running.is_empty()
    }

    /// Notes that the log was read from its first line to its last. If nothing
    /// in it says what the session does, it still waits for its first message.
    pub(super) fn whole_log_was_read(&mut self) {
        if !self.since_is_known && !self.is_unrecognised() && self.writer == Writer::Session {
            self.activity = Activity::Waiting;
        }
    }

    pub(super) fn add(&mut self, record: Record, now_ms: u64) {
        self.has_known_type |= !matches!(record, Record::Unknown);
        match record {
            Record::Step(entry) => {
                match entry.source {
                    Source::User => self.messages.some_were_read = true,
                    Source::Assistant => self.replies.some_were_read = true,
                    Source::System => {}
                }
                self.follow(entry, now_ms);
            }
            Record::Ignored => {}
            Record::Unreadable(Source::Assistant) => self.replies.some_failed = true,
            Record::Unreadable(_) => self.messages.some_failed = true,
            Record::Unknown => self.has_unknown_type = true,
        }
        if self.is_unrecognised() {
            self.forget();
        }
    }

    /// Drops what was understood so far, because it may be wrong.
    fn forget(&mut self) {
        self.steps.clear();
        self.running.clear();
        self.turn_is_over = false;
        if self.activity != Activity::Thinking {
            self.activity = Activity::Thinking;
            self.since_ms = self.clock_ms;
        }
    }

    fn follow(&mut self, entry: Entry, now_ms: u64) {
        let at_ms = entry.at_ms.map_or(self.clock_ms, |at_ms| at_ms.min(now_ms));
        self.clock_ms = at_ms;
        let is_command = matches!(entry.event, Event::Command);
        let after_command = std::mem::replace(&mut self.after_command, is_command);
        if is_command || matches!(entry.event, Event::Added) && !after_command {
            return;
        }
        let is_step = !matches!(entry.event, Event::CommandOutput);
        if !is_step && self.has_running_tool() {
            return;
        }
        let turn_was_over = std::mem::take(&mut self.turn_is_over);
        match entry.event {
            Event::Started(calls) => {
                for call in calls {
                    self.add_step(call.tool.step, at_ms);
                    if self.running.len() == MAX_RUNNING {
                        self.running.remove(0);
                    }
                    self.running.push(Running {
                        call: call.id,
                        activity: call.tool.activity,
                        at_ms,
                    });
                }
            }
            Event::Returned(calls) => self.running.retain(|tool| !calls.contains(&tool.call)),
            Event::Output | Event::Command => {}
            Event::Added => self.running.clear(),
            Event::Message => {
                self.running.clear();
                self.add_step(StepKind::GotMessage, at_ms);
            }
            Event::Finished => {
                // Each block of the last reply says that the turn is over.
                if !turn_was_over {
                    self.add_step(StepKind::Finished, at_ms);
                }
                self.running.clear();
                self.turn_is_over = true;
            }
            Event::Stopped => {
                self.running.clear();
                self.turn_is_over = true;
            }
            Event::CommandOutput => self.turn_is_over = true,
        }
        let (activity, began_ms) = match self.running.last() {
            Some(tool) => (tool.activity, tool.at_ms),
            None if self.turn_is_over && self.writer == Writer::Session => {
                (Activity::Waiting, at_ms)
            }
            None => (Activity::Thinking, at_ms),
        };
        if activity != self.activity || !self.since_is_known {
            self.activity = activity;
            self.since_ms = began_ms;
            self.since_is_known = true;
        }
        if is_step {
            self.last_step_ms = self.last_step_ms.max(Some(at_ms));
        }
    }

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

/// One line of a log.
pub(super) enum Record {
    /// Part of what the session does.
    Step(Entry),
    /// Known, but says nothing about what the session does.
    Ignored,
    /// It should say what the session does, but cannot be read.
    Unreadable(Source),
    /// Of a type this version does not know, or not a record at all.
    Unknown,
}

#[derive(Clone, Copy)]
pub(super) enum Source {
    User,
    Assistant,
    System,
}

pub(super) struct Entry {
    source: Source,
    at_ms: Option<u64>,
    pub(super) cwd: Option<String>,
    event: Event,
}

enum Event {
    Started(Vec<Call>),
    Returned(Vec<u64>),
    /// Text or thoughts, with more to come.
    Output,
    Message,
    Finished,
    /// The turn ended early: the user interrupted it, or it failed.
    Stopped,
    /// The user gave a command. Some start a turn, others only print something.
    Command,
    /// A local command, or one typed with `!`, printed something. Unless a tool is running, it was
    /// given while the session waited.
    CommandOutput,
    /// Text that the program added. Right after a command it holds the
    /// command's instructions, and a turn starts.
    Added,
}

struct Call {
    id: u64,
    tool: Tool,
}

/// Reads JSON. Errors are dropped, because they can quote the text.
///
/// A text that was cut in the middle of an emoji holds half of it, which is
/// refused at first. It is then read with that half replaced.
pub(super) fn from_json<T: DeserializeOwned>(json: &[u8]) -> Option<T> {
    serde_json::from_slice(json)
        .ok()
        .or_else(|| serde_json::from_slice(&without_half_characters(json)?).ok())
}

/// The JSON with each `\u` escape that is only half a character replaced by the
/// sign for an unknown one. `None` if there are none.
fn without_half_characters(json: &[u8]) -> Option<Vec<u8>> {
    // The UTF-16 unit of the escape at `at`, if there is one.
    let unit = |at: usize| {
        let digits = json.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    };
    let mut repaired = None;
    let mut at = 0;
    while at < json.len() {
        at += match (json[at], unit(at)) {
            (b'\\', Some(0xD800..=0xDBFF)) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => 12,
            (b'\\', Some(0xD800..=0xDFFF)) => {
                let copy = repaired.get_or_insert_with(|| json.to_vec());
                copy[at + 2..at + 6].copy_from_slice(b"fffd");
                6
            }
            // Skips what is escaped, which may be another backslash.
            (b'\\', _) => 2,
            _ => 1,
        };
    }
    repaired
}

/// Reads one line.
pub(super) fn parse(line: &[u8], writer: Writer) -> Record {
    #[derive(Deserialize)]
    struct Kind {
        #[serde(rename = "type", deserialize_with = "record_kind")]
        kind: RecordKind,
    }

    let kind = from_json(line).map_or(RecordKind::Unknown, |kind: Kind| kind.kind);
    let source = match kind {
        RecordKind::Assistant => Source::Assistant,
        RecordKind::User => Source::User,
        RecordKind::System => return parse_system(line),
        RecordKind::Other => return Record::Ignored,
        RecordKind::Unknown => return Record::Unknown,
    };
    let Some(fields) = from_json::<Fields>(line) else {
        return Record::Unreadable(source);
    };
    if fields.is_summary || (fields.is_sidechain && writer == Writer::Session) {
        return Record::Ignored;
    }
    let failed = fields.is_error;
    let ends_turn = fields.message.ends_turn;
    let is_reply = matches!(source, Source::Assistant);
    let event = match (is_reply, fields.message.content) {
        _ if fields.is_meta => Event::Added,
        (true, _) if failed => Event::Stopped,
        (true, Content::Blocks(blocks)) if blocks.iter().any(Block::is_call) => {
            Event::Started(blocks.into_iter().filter_map(Block::into_call).collect())
        }
        (true, _) if ends_turn => Event::Finished,
        (true, _) => Event::Output,
        (false, Content::Text(text)) => text.event(),
        (false, Content::Blocks(blocks)) => user_event(&blocks),
    };
    Record::Step(Entry {
        source,
        at_ms: fields.at_ms,
        cwd: fields.cwd,
        event,
    })
}

/// Newer versions write a local command's output as a system record.
fn parse_system(line: &[u8]) -> Record {
    #[derive(Deserialize)]
    struct Fields {
        #[serde(default, rename = "timestamp", deserialize_with = "time")]
        at_ms: Option<u64>,
        #[serde(default, deserialize_with = "text")]
        content: Text,
    }

    match from_json::<Fields>(line) {
        Some(fields) if matches!(fields.content, Text::Command | Text::CommandOutput) => {
            Record::Step(Entry {
                source: Source::System,
                at_ms: fields.at_ms,
                cwd: None,
                event: fields.content.event(),
            })
        }
        _ => Record::Ignored,
    }
}

fn user_event(blocks: &[Block]) -> Event {
    let mut texts = blocks
        .iter()
        .filter(|block| block.kind == BlockKind::Text)
        .map(|block| block.text);
    if let Some(note) = texts.find(|text| *text != Text::Plain) {
        return note.event();
    }
    let results = blocks
        .iter()
        .filter(|block| block.kind == BlockKind::Result);
    let returned: Vec<u64> = results.map(|block| block.result_of).collect();
    if returned.is_empty() {
        Event::Message
    } else {
        Event::Returned(returned)
    }
}

/// The needed fields of a user or assistant record.
#[derive(Deserialize)]
struct Fields {
    #[serde(default, rename = "timestamp", deserialize_with = "time")]
    at_ms: Option<u64>,
    #[serde(default, deserialize_with = "folder")]
    cwd: Option<String>,
    /// Text that the program added, not the user.
    #[serde(default, rename = "isMeta")]
    is_meta: bool,
    /// Work of a helper, which older versions wrote into the session's log.
    #[serde(default, rename = "isSidechain")]
    is_sidechain: bool,
    #[serde(default, rename = "isCompactSummary")]
    is_summary: bool,
    #[serde(default, rename = "isApiErrorMessage")]
    is_error: bool,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default, rename = "stop_reason", deserialize_with = "ends_turn")]
    ends_turn: bool,
    content: Content,
}

enum Content {
    Text(Text),
    Blocks(Vec<Block>),
}

/// What a text is, by the fixed words that the program puts at its start.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Text {
    #[default]
    Plain,
    /// The note that the user interrupted the turn.
    Interruption,
    Command,
    CommandOutput,
}

impl Text {
    fn event(self) -> Event {
        match self {
            Text::Plain => Event::Message,
            Text::Interruption => Event::Stopped,
            Text::Command => Event::Command,
            Text::CommandOutput => Event::CommandOutput,
        }
    }
}

#[derive(Deserialize)]
struct Block {
    #[serde(rename = "type", deserialize_with = "block_kind")]
    kind: BlockKind,
    #[serde(default, rename = "id", deserialize_with = "hash")]
    call: u64,
    #[serde(default, rename = "tool_use_id", deserialize_with = "hash")]
    result_of: u64,
    #[serde(default, rename = "name", deserialize_with = "tool")]
    tool: Tool,
    #[serde(default, deserialize_with = "text")]
    text: Text,
}

impl Block {
    fn is_call(&self) -> bool {
        self.kind == BlockKind::Call
    }

    fn into_call(self) -> Option<Call> {
        self.is_call().then_some(Call {
            id: self.call,
            tool: self.tool,
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BlockKind {
    Call,
    Result,
    Text,
    #[default]
    Other,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RecordKind {
    User,
    Assistant,
    System,
    /// Known to say nothing about what the session does.
    Other,
    #[default]
    Unknown,
}

/// What a tool counts as.
#[derive(Clone, Copy)]
struct Tool {
    activity: Activity,
    step: StepKind,
}

impl Default for Tool {
    fn default() -> Self {
        Tool {
            activity: Activity::Thinking,
            step: StepKind::Other,
        }
    }
}

impl Tool {
    fn named(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        let (activity, step) = match name {
            "Read" => (Activity::Files, StepKind::ReadFile),
            "Edit" | "Write" | "NotebookEdit" => (Activity::Files, StepKind::ChangedFile),
            "Glob" | "Grep" => (Activity::Files, StepKind::SearchedFiles),
            "Bash" | "Monitor" => (Activity::Command, StepKind::RanCommand),
            "WebSearch" => (Activity::Online(OnlineKind::Search), StepKind::SearchedWeb),
            "WebFetch" => (Activity::Online(OnlineKind::Page), StepKind::ReadPage),
            _ if lower.contains("browser") || lower.contains("chrome") => {
                (Activity::Online(OnlineKind::Browser), StepKind::UsedBrowser)
            }
            // The Claude app's own controls, not something online.
            _ if name.starts_with("mcp__ccd_") || name.starts_with("mcp__visualize") => {
                return Tool::default();
            }
            _ if name.starts_with("mcp__") => {
                (Activity::Online(OnlineKind::App), StepKind::UsedApp)
            }
            "AskUserQuestion" | "ExitPlanMode" => (Activity::Waiting, StepKind::AskedYou),
            "Agent" | "Task" => (Activity::Thinking, StepKind::StartedHelper),
            _ => return Tool::default(),
        };
        Tool { activity, step }
    }
}

impl<'de> Deserialize<'de> for Content {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ContentVisitor;

        impl<'de> Visitor<'de> for ContentVisitor {
            type Value = Content;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("text or a list of blocks")
            }

            fn visit_str<E>(self, value: &str) -> Result<Content, E> {
                Ok(Content::Text(text_of(value)))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Content, A::Error> {
                let mut blocks = Vec::new();
                while blocks.len() < MAX_BLOCKS {
                    match seq.next_element()? {
                        Some(block) => blocks.push(block),
                        None => return Ok(Content::Blocks(blocks)),
                    }
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Content::Blocks(blocks))
            }
        }

        deserializer.deserialize_any(ContentVisitor)
    }
}

/// Reduces a string to a value while it is parsed, so that the string itself is
/// never kept. Anything but a string gives the default.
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

/// Defines functions for `deserialize_with` that reduce a string.
macro_rules! reduce {
    ($($vis:vis $name:ident: $type:ty = $reduce:expr;)*) => {$(
        $vis fn $name<'de, D: Deserializer<'de>>(deserializer: D) -> Result<$type, D::Error> {
            deserializer.deserialize_any(Reduce($reduce))
        }
    )*};
}

reduce! {
    time: Option<u64> = parse_time;
    folder: Option<String> = |path| Some(path.to_string());
    hash: u64 = hash_of;
    tool: Tool = Tool::named;
    text: Text = text_of;
    ends_turn: bool = |reason| matches!(reason, "end_turn" | "stop_sequence" | "refusal");
    pub(super) helper_kind: Option<HelperKind> = |name| match name {
        "general-purpose" => Some(HelperKind::General),
        "Explore" => Some(HelperKind::Explore),
        "Plan" => Some(HelperKind::Plan),
        _ => None,
    };
    block_kind: BlockKind = |name| match name {
        "tool_use" => BlockKind::Call,
        "tool_result" => BlockKind::Result,
        "text" => BlockKind::Text,
        _ => BlockKind::Other,
    };
    record_kind: RecordKind = |name| match name {
        "user" => RecordKind::User,
        "assistant" => RecordKind::Assistant,
        "system" => RecordKind::System,
        _ if OTHER_RECORDS.contains(&name) => RecordKind::Other,
        _ => RecordKind::Unknown,
    };
}

/// Record types that say nothing about what a session does. A new session may
/// hold only these.
const OTHER_RECORDS: [&str; 33] = [
    "agent-name",
    "agent-setting",
    "ai-title",
    "api-request",
    "api-request-blob",
    "api-request-route",
    "api-request-shape",
    "artifact-autoreact-ledger",
    "artifact-comment-monitor",
    "atis-latch",
    "attachment",
    "bridge-session",
    "call-started",
    "cost-state",
    "custom-title",
    "data-flow-incomplete",
    "data-flow-records",
    "denial-counts",
    "derived-from",
    "file-history-delta",
    "file-history-snapshot",
    "frame-link",
    "last-prompt",
    "mode",
    "permission-mode",
    "pr-link",
    "progress",
    "queue-operation",
    "relocated",
    "summary",
    "tag",
    "tools-used",
    "worktree-state",
];

fn text_of(text: &str) -> Text {
    let starts_with = |prefixes: &[&str]| prefixes.iter().any(|prefix| text.starts_with(prefix));
    if starts_with(&["[Request interrupted by user"]) {
        Text::Interruption
    } else if starts_with(&["<command-name>", "<command-message>", "<bash-input>"]) {
        Text::Command
    } else if starts_with(&[
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<bash-stdout>",
        "<bash-stderr>",
    ]) {
        Text::CommandOutput
    } else {
        Text::Plain
    }
}

pub(super) fn hash_of(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Milliseconds since 1970 for a time like `2026-12-25T12:00:00.000Z`, the only
/// form these logs use.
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

/// Hand-written records for the tests here and of the adapter.
#[cfg(test)]
pub(super) mod testing {
    use super::*;
    use serde_json::{Value, json};

    /// 2026-12-25T12:00:00Z. Times in these tests are seconds from here.
    pub const NOW: u64 = 1_798_200_000_000;
    pub const MARKER: &str = "MARKER-7f3a";

    pub fn ms(seconds: i64) -> u64 {
        NOW.checked_add_signed(seconds * 1000).unwrap()
    }

    /// The log's own way of writing a time on the test day.
    pub fn stamp(seconds: i64) -> String {
        let of_day = 12 * 3600 + seconds;
        assert!((0..86400).contains(&of_day));
        let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
        format!("2026-12-25T{hour:02}:{minute:02}:{second:02}.000Z")
    }

    pub fn tool(id: &str, name: &str, at: i64) -> Value {
        json!({"type": "assistant", "timestamp": stamp(at), "message": {"stop_reason": "tool_use",
            "content": [{"type": "tool_use", "id": id, "name": name, "input": {"x": MARKER}}]}})
    }

    pub fn result(id: &str, at: i64) -> Value {
        json!({"type": "user", "timestamp": stamp(at), "message":
            {"content": [{"type": "tool_result", "tool_use_id": id, "content": MARKER}]}})
    }

    pub fn text(stop_reason: &str, at: i64) -> Value {
        json!({"type": "assistant", "timestamp": stamp(at), "message": {"stop_reason": stop_reason,
            "content": [{"type": "text", "text": MARKER}]}})
    }

    pub fn message(text: &str, at: i64) -> Value {
        json!({"type": "user", "timestamp": stamp(at), "message": {"content": text}})
    }

    /// What the program writes for a local command: its name or its output.
    pub fn local_command(text: &str, at: i64) -> Value {
        json!({"type": "system", "subtype": "local_command", "timestamp": stamp(at),
            "content": text})
    }

    pub fn with(mut record: Value, field: &str, value: Value) -> Value {
        record[field] = value;
        record
    }

    pub fn kinds(steps: &[Step]) -> Vec<(StepKind, u32)> {
        steps.iter().map(|step| (step.kind, step.count)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{
        MARKER, NOW, kinds, local_command, message, ms, result, text, tool, with,
    };
    use super::*;
    use serde_json::{Value, json};

    /// What a log with `records` says, read just now.
    fn read(records: &[Value], writer: Writer) -> Progress {
        let mut progress = Progress::new(NOW, writer);
        for record in records {
            progress.add(parse(record.to_string().as_bytes(), writer), NOW);
        }
        progress
    }

    fn session_of(records: &[Value]) -> Progress {
        read(records, Writer::Session)
    }

    #[test]
    fn running_tool_sets_activity() {
        use Activity::*;
        use StepKind::*;
        for (name, activity, step) in [
            ("Read", Files, ReadFile),
            ("Edit", Files, ChangedFile),
            ("Write", Files, ChangedFile),
            ("NotebookEdit", Files, ChangedFile),
            ("Glob", Files, SearchedFiles),
            ("Grep", Files, SearchedFiles),
            ("Bash", Command, RanCommand),
            ("Monitor", Command, RanCommand),
            ("WebSearch", Online(OnlineKind::Search), SearchedWeb),
            ("WebFetch", Online(OnlineKind::Page), ReadPage),
            (
                "mcp__x_browser__open",
                Online(OnlineKind::Browser),
                UsedBrowser,
            ),
            (
                "mcp__My_Browser__open",
                Online(OnlineKind::Browser),
                UsedBrowser,
            ),
            (
                "mcp__in-chrome__open",
                Online(OnlineKind::Browser),
                UsedBrowser,
            ),
            ("mcp__mail__send", Online(OnlineKind::App), UsedApp),
            ("mcp__ccd_view__open", Thinking, Other),
            ("mcp__visualize__show", Thinking, Other),
            ("AskUserQuestion", Waiting, AskedYou),
            ("ExitPlanMode", Waiting, AskedYou),
            ("Agent", Thinking, StartedHelper),
            ("Task", Thinking, StartedHelper),
            ("Reader", Thinking, Other),
            ("Skill", Thinking, Other),
        ] {
            let session = session_of(&[message("x", -9), tool("1", name, -5)]);
            assert_eq!(session.activity, activity, "{name}");
            assert_eq!(
                kinds(&session.steps),
                [(GotMessage, 1), (step, 1)],
                "{name}"
            );
            assert_eq!(session.steps[1].at_ms, ms(-5), "{name}");
            let since = if activity == Thinking { -9 } else { -5 };
            assert_eq!(session.since_ms, ms(since), "{name}");
        }
    }

    #[test]
    fn result_returns_to_thinking() {
        let session = session_of(&[tool("1", "Bash", -9), result("1", -4)]);
        assert_eq!(session.activity, Activity::Thinking);
        assert_eq!(session.since_ms, ms(-4));
    }

    #[test]
    fn the_newest_running_tool_decides() {
        let mut records = vec![
            tool("1", "Read", -9),
            tool("2", "WebFetch", -8),
            tool("3", "Bash", -7),
        ];
        let mut check = |record: Option<Value>, activity, since| {
            records.extend(record);
            let session = session_of(&records);
            assert_eq!((session.activity, session.since_ms), (activity, ms(since)));
        };
        check(None, Activity::Command, -7);
        check(Some(result("2", -6)), Activity::Command, -7);
        check(Some(result("3", -5)), Activity::Files, -9);
        check(Some(result("1", -4)), Activity::Thinking, -4);
    }

    #[test]
    fn end_of_turn_is_waiting() {
        // Every block of a reply is a record with the same stop reason.
        let session = session_of(&[message("x", -9), text("end_turn", -5), text("end_turn", -4)]);
        assert_eq!(session.activity, Activity::Waiting);
        assert_eq!(session.since_ms, ms(-5));
        assert_eq!(
            kinds(&session.steps),
            [(StepKind::GotMessage, 1), (StepKind::Finished, 1)]
        );
    }

    #[test]
    fn a_tool_without_a_result_ends_with_the_turn() {
        for end in [
            text("end_turn", -5),
            message("[Request interrupted by user]", -5),
        ] {
            let session = session_of(&[tool("1", "Bash", -9), end, tool("2", "Read", -4)]);
            assert_eq!(session.activity, Activity::Files);
            let records = [
                tool("1", "Bash", -9),
                message("x", -5),
                tool("2", "Read", -4),
                result("2", -3),
            ];
            assert_eq!(session_of(&records).activity, Activity::Thinking);
        }
        let session = session_of(&[tool("1", "Bash", -9), text("end_turn", -5)]);
        assert_eq!(session.activity, Activity::Waiting);
    }

    #[test]
    fn work_after_the_end_of_a_turn_is_shown() {
        let session = session_of(&[text("end_turn", -9), tool("1", "Bash", -5)]);
        assert_eq!(session.activity, Activity::Command);
        let session = session_of(&[text("end_turn", -9), message("x", -5)]);
        assert_eq!(session.activity, Activity::Thinking);
        assert_eq!(session.since_ms, ms(-5));
    }

    #[test]
    fn a_failed_turn_is_waiting() {
        let failed = with(text("stop_sequence", -5), "isApiErrorMessage", json!(true));
        let session = session_of(&[message("x", -9), failed]);
        assert_eq!(session.activity, Activity::Waiting);
        assert_eq!(kinds(&session.steps), [(StepKind::GotMessage, 1)]);
    }

    #[test]
    fn interrupted_is_waiting() {
        let block = json!({"content": [{"type": "text",
            "text": "[Request interrupted by user for tool use]"}]});
        for interruption in [
            message("[Request interrupted by user]", -5),
            with(message("", -5), "message", block),
        ] {
            let session = session_of(&[tool("1", "Bash", -9), interruption]);
            assert_eq!(session.activity, Activity::Waiting);
            assert_eq!(session.since_ms, ms(-5));
            assert_eq!(kinds(&session.steps), [(StepKind::RanCommand, 1)]);
        }
    }

    #[test]
    fn local_command_output_is_waiting() {
        for tag in [
            "<local-command-stdout>",
            "<local-command-stderr>",
            "<bash-stdout>",
            "<bash-stderr>",
        ] {
            for output in [message, local_command] {
                let output = output(&format!("{tag}x"), -5);
                let command = message("<command-name>x", -6);
                let turn = [message("x", -9), text("end_turn", -8)];
                let session = session_of(&[&turn[..], &[command.clone(), output.clone()]].concat());
                assert_eq!(session.activity, Activity::Waiting);
                assert_eq!(session.since_ms, ms(-8), "it was waiting all along");
                assert_eq!(
                    kinds(&session.steps),
                    [(StepKind::GotMessage, 1), (StepKind::Finished, 1)]
                );
                // Without a turn before.
                let session = session_of(&[command, output]);
                assert_eq!(session.activity, Activity::Waiting);
                assert_eq!(session.since_ms, ms(-5));
                assert!(session.steps.is_empty());
            }
        }
    }

    #[test]
    fn local_command_output_changes_nothing_while_a_tool_runs() {
        for output in [message, local_command] {
            let mut records = vec![
                tool("1", "Bash", -9),
                message("<command-name>x", -6),
                output("<local-command-stdout>x", -5),
            ];
            let session = session_of(&records);
            assert_eq!(session.activity, Activity::Command);
            assert_eq!(session.since_ms, ms(-9));
            assert_eq!(kinds(&session.steps), [(StepKind::RanCommand, 1)]);
            records.push(result("1", -4));
            assert_eq!(session_of(&records).activity, Activity::Thinking);
        }
    }

    #[test]
    fn a_cut_emoji_does_not_cost_the_record() {
        let block = json!({"content": [
            {"type": "tool_result", "tool_use_id": "1"},
            {"type": "text", "text": MARKER},
        ]});
        let returned = with(result("1", -5), "message", block);
        let named = tool("2", MARKER, -5);
        for cut in ["\\ud83d", "\\uDE00", "\\ud83d\\n", "\\ud83d\\ud83d\\ude00"] {
            let state_after = |record: &Value| {
                let mut progress = session_of(&[tool("1", "Bash", -9)]);
                let line = record.to_string().replace(MARKER, cut);
                progress.add(parse(line.as_bytes(), Writer::Session), NOW);
                progress
            };
            assert_eq!(state_after(&returned).activity, Activity::Thinking, "{cut}");
            let steps = [(StepKind::RanCommand, 1), (StepKind::GotMessage, 1)];
            let messaged = state_after(&message(MARKER, -5));
            assert_eq!(kinds(&messaged.steps), steps, "{cut}");
            let steps = [(StepKind::RanCommand, 1), (StepKind::Other, 1)];
            assert_eq!(kinds(&state_after(&named).steps), steps, "{cut}");
        }
    }

    #[test]
    fn only_half_characters_are_replaced() {
        let repaired = |json: &str| {
            let repaired = without_half_characters(json.as_bytes())?;
            Some(String::from_utf8(repaired).unwrap())
        };
        // A whole character, and a backslash followed by plain text.
        for whole in [r"\ud83d\ude00", r"\\ud83d", r"\u00e9\n", r"\ud83", "\\", ""] {
            assert_eq!(repaired(whole), None, "{whole}");
        }
        assert_eq!(repaired(r"\\\ud83dx").unwrap(), r"\\\ufffdx");
        assert_eq!(
            repaired(r"\ud83d\ud83d\ude00\ude00").unwrap(),
            r"\ufffd\ud83d\ude00\ufffd"
        );
    }

    #[test]
    fn a_command_changes_nothing_until_a_turn_starts() {
        for tag in ["<command-name>", "<command-message>", "<bash-input>"] {
            let mut records = vec![text("end_turn", -9), message(&format!("{tag}x"), -6)];
            let session = session_of(&records);
            assert_eq!(session.activity, Activity::Waiting, "{tag}");
            assert_eq!(kinds(&session.steps), [(StepKind::Finished, 1)], "{tag}");
            // The command's instructions, which only follow if it starts a turn.
            records.push(with(message("x", -5), "isMeta", json!(true)));
            let session = session_of(&records);
            assert_eq!(session.activity, Activity::Thinking, "{tag}");
            assert_eq!(session.since_ms, ms(-5), "{tag}");
            // A tool that never returned does not outlive the new turn.
            records.insert(0, tool("0", "Read", -10));
            records.remove(1);
            assert_eq!(session_of(&records).activity, Activity::Thinking, "{tag}");
            records.push(tool("1", "Bash", -4));
            assert_eq!(session_of(&records).activity, Activity::Command, "{tag}");
        }
    }

    #[test]
    fn a_command_tag_counts_only_at_the_start() {
        for tag in ["<command-name>", "<local-command-stdout>"] {
            let session = session_of(&[text("end_turn", -9), message(&format!("x{tag}"), -5)]);
            assert_eq!(session.activity, Activity::Thinking);
        }
    }

    #[test]
    fn repeated_steps_are_counted() {
        let session = session_of(&[
            tool("1", "Read", -9),
            result("1", -8),
            tool("2", "Read", -7),
            result("2", -6),
            tool("3", "Bash", -5),
            tool("4", "Read", -4),
        ]);
        assert_eq!(
            kinds(&session.steps),
            [
                (StepKind::ReadFile, 2),
                (StepKind::RanCommand, 1),
                (StepKind::ReadFile, 1)
            ]
        );
        assert_eq!(session.steps[0].at_ms, ms(-7));
    }

    #[test]
    fn the_last_eight_steps_are_kept() {
        let records: Vec<Value> = (0..12)
            .map(|i| tool(&i.to_string(), ["Read", "Bash"][i % 2], i as i64 - 20))
            .collect();
        let session = session_of(&records);
        assert_eq!(session.steps.len(), 8);
        assert_eq!(session.steps[0].at_ms, ms(-16));
        assert_eq!(session.steps[7].at_ms, ms(-9));
    }

    #[test]
    fn hidden_records_are_not_messages() {
        for flag in ["isMeta", "isSidechain", "isCompactSummary"] {
            let hidden = with(message("x", -5), flag, json!(true));
            let session = session_of(&[text("end_turn", -9), hidden]);
            assert_eq!(session.activity, Activity::Waiting, "{flag}");
            assert_eq!(kinds(&session.steps), [(StepKind::Finished, 1)], "{flag}");
        }
    }

    #[test]
    fn an_unreadable_time_falls_back_to_the_last_known_one() {
        for bad in [json!("yesterday"), json!(5), json!(null), json!({"a": [1]})] {
            let session = session_of(&[
                tool("1", "Read", -9),
                with(tool("2", "Bash", -5), "timestamp", bad),
            ]);
            assert_eq!(session.activity, Activity::Command);
            assert_eq!(session.since_ms, ms(-9));
        }
        // Nothing known yet: when the log last changed.
        let session = session_of(&[with(tool("1", "Bash", 0), "timestamp", json!(null))]);
        assert_eq!(session.since_ms, NOW);
    }

    #[test]
    fn a_time_in_the_future_becomes_now() {
        let session = session_of(&[tool("1", "Bash", 3600)]);
        assert_eq!(session.since_ms, NOW);
    }

    #[test]
    fn parses_the_one_time_format() {
        assert_eq!(parse_time("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_time("2026-12-25T12:00:00.000Z"), Some(NOW));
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

    #[test]
    fn many_running_tools_take_bounded_memory() {
        let records: Vec<Value> = (0..200).map(|i| tool(&i.to_string(), "Bash", -5)).collect();
        assert_eq!(session_of(&records).running.len(), MAX_RUNNING);

        let block = json!({"type": "tool_use", "id": "1", "name": "Bash"});
        let content = json!({"content": vec![block; 1000]});
        let session = session_of(&[with(tool("1", "Bash", -5), "message", content)]);
        assert_eq!(session.steps[0].count as usize, MAX_BLOCKS);
    }
}
