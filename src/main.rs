//! The commands of SysLounge.

mod autostart;

use std::env;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use syslounge::collector::{Collector, Config, State};
use syslounge::host::runs_as_root;
use syslounge::model::Snapshot;
use syslounge::server::page::{self, Page};

/// Shows what your PC and AI coding agents are up to, in a live 3D room.
#[derive(Parser)]
#[command(version)]
struct Arguments {
    /// Also read the agents' logs in this home folder, such as that of a sandbox
    #[arg(long, value_name = "FOLDER", global = true)]
    home: Vec<PathBuf>,
    /// The port to listen on, 8795 unless given
    #[arg(long, default_value_t = 8795)]
    port: u16,
    /// The folder with the built page
    #[arg(long)]
    page: Option<PathBuf>,
    /// Also accept requests for this name, such as that of `tailscale serve`
    #[arg(long, value_name = "NAME:PORT")]
    also_at: Vec<String>,
    /// Do not open the page in a browser
    #[arg(long)]
    no_open: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Print one reading as JSON
    Snapshot,
    /// Print one reading a second, each as a line of JSON
    Watch,
    /// Say what can be read on this PC, and what cannot
    Doctor,
    /// Serve the page and a live feed of readings to a browser on this PC
    Serve {
        /// The port to listen on, 8795 unless given
        #[arg(long, default_value_t = 8795)]
        port: u16,
        /// The folder with the built page
        #[arg(long)]
        page: Option<PathBuf>,
        /// Also accept requests for this name, such as that of `tailscale serve`
        #[arg(long, value_name = "NAME:PORT")]
        also_at: Vec<String>,
        /// Do not open the page in a browser
        #[arg(long)]
        no_open: bool,
    },
    /// Serve the demo page with made-up data and no collector
    Demo {
        /// The port to listen on, 8797 unless given
        #[arg(long, default_value_t = 8797)]
        port: u16,
        /// The folder with the built demo page
        #[arg(long)]
        page: Option<PathBuf>,
        /// Also accept requests for this name, such as that of `tailscale serve`
        #[arg(long, value_name = "NAME:PORT")]
        also_at: Vec<String>,
        /// Do not open the page in a browser
        #[arg(long)]
        no_open: bool,
    },
    /// Manage starting SysLounge at login with systemd
    Autostart {
        #[command(subcommand)]
        action: AutostartAction,
    },
}

#[derive(Subcommand)]
enum AutostartAction {
    /// Write the systemd user unit and print the commands to enable it
    On,
    /// Remove the systemd user unit and print the commands to disable it
    Off,
    /// Show whether the systemd user unit is installed
    Status,
}

/// What user 0 is told. Everybody else is told nothing.
const ROOT_WARNING: &str = "Run as root, SysLounge matches load only to sessions that root \
                            started, and leaves out NVIDIA's cards. If your agents run as you, \
                            run it as you too.";

const SECOND: Duration = Duration::from_secs(1);
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_PROBE_BYTES: usize = 4096;

fn main() -> ExitCode {
    let arguments = Arguments::parse();
    let mut out = io::stdout().lock();

    // Commands that read nothing of this PC do not construct a collector.
    match arguments.command {
        Some(Command::Demo {
            port,
            page,
            also_at,
            no_open,
        }) => return serve_demo(port, page.as_deref(), &also_at, !no_open, &mut out),
        Some(Command::Autostart { action }) => {
            let mapped = match action {
                AutostartAction::On => autostart::Action::On,
                AutostartAction::Off => autostart::Action::Off,
                AutostartAction::Status => autostart::Action::Status,
            };
            return match autostart::run(mapped, &mut out) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let _ = writeln!(io::stderr(), "{error}");
                    ExitCode::FAILURE
                }
            };
        }
        _ => {}
    }

    if let Some(warning) = warning(runs_as_root()) {
        let _ = writeln!(io::stderr(), "{warning}");
    }

    match arguments.command {
        None => serve_live(
            arguments.port,
            arguments.page.as_deref(),
            &arguments.also_at,
            !arguments.no_open,
            true,
            arguments.home,
            &mut out,
        ),
        Some(Command::Serve {
            port,
            page,
            also_at,
            no_open: _,
        }) => serve_live(
            port,
            page.as_deref(),
            &also_at,
            false,
            false,
            arguments.home,
            &mut out,
        ),
        Some(Command::Snapshot) => {
            let mut collector = new_collector(arguments.home);
            finish_io(snapshot(&mut collector, &mut out))
        }
        Some(Command::Watch) => {
            let mut collector = new_collector(arguments.home);
            finish_io(watch(&mut collector, &mut out))
        }
        Some(Command::Doctor) => {
            let mut collector = new_collector(arguments.home);
            finish_io(doctor(&mut collector, &mut out))
        }
        Some(Command::Demo { .. } | Command::Autostart { .. }) => {
            unreachable!("handled above")
        }
    }
}

fn new_collector(more_homes: Vec<PathBuf>) -> Collector {
    Collector::new(Config {
        more_homes,
        ..config()
    })
}

/// The places in this home folder, as the system tells where it is.
#[cfg(target_os = "linux")]
fn config() -> Config {
    Config::default()
}

/// The places in this home folder on Windows.
///
/// Claude Code and Codex keep their folders in the same spots of the home as
/// they do on Linux. The other agents keep theirs in the local folder of
/// programs, and where that is not so, `syslounge doctor` says so.
#[cfg(target_os = "windows")]
fn config() -> Config {
    use std::path::Path;

    let home = env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    let local = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    let relative = |folder: &Path, path: &str| folder.join(path.replace('/', "\\"));
    Config {
        claude_projects: relative(&home, ".claude/projects"),
        codex_sessions: relative(&home, ".codex/sessions"),
        opencode_database: relative(&local, "opencode/opencode.db"),
        hermes_database: relative(&home, ".hermes/state.db"),
        grok_sessions: relative(&home, ".grok/sessions"),
        antigravity: relative(&home, ".gemini/antigravity"),
        more_homes: Vec::new(),
    }
}

fn finish_io(done: io::Result<()>) -> ExitCode {
    match done {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read the output has seen enough.
        Err(error) if error.kind() == ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(_) => {
            let _ = writeln!(io::stderr(), "The output could not be written.");
            ExitCode::FAILURE
        }
    }
}

fn warning(is_root: bool) -> Option<&'static str> {
    is_root.then_some(ROOT_WARNING)
}

/// Loads and rates need an earlier reading to compare with. The second reading
/// has the connections again, and the third has the cards.
fn snapshot(collector: &mut Collector, out: &mut impl Write) -> io::Result<()> {
    for _ in 0..2 {
        collector.sample();
        thread::sleep(SECOND / 2);
    }
    print(&collector.sample(), &mut Vec::new(), out)
}

fn watch(collector: &mut Collector, out: &mut impl Write) -> io::Result<()> {
    let mut line = Vec::new();
    let mut due = Instant::now();
    loop {
        print(&collector.sample(), &mut line, out)?;
        due = next_due(due, Instant::now());
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}

/// A second after the last reading was due, so that delays do not add up. If
/// that has passed, readings were missed: they are not made up for.
fn next_due(due: Instant, now: Instant) -> Instant {
    let next = due + SECOND;
    if next > now { next } else { now + SECOND }
}

fn resolve_page(folder: Option<&Path>, demo: bool) -> Result<Page, String> {
    if let Some(folder) = folder {
        return page::load(folder).map_err(|error| error.to_string());
    }
    let built_in = if demo {
        page::built_in_demo()
    } else {
        page::built_in_live()
    };
    built_in.ok_or_else(|| {
        if demo {
            "This build has no built-in demo page; build the page or pass --page <folder>."
                .to_string()
        } else {
            "This build has no built-in page; build the page or pass --page <folder>.".to_string()
        }
    })
}

enum BindOutcome {
    Bound(TcpListener),
    AlreadyRunning,
    Failed(ExitCode),
}

fn bind_or_reuse(port: u16, reuse_running: bool, open: bool, out: &mut impl Write) -> BindOutcome {
    // On 127.0.0.1 only, and never on another port by itself.
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => BindOutcome::Bound(listener),
        Err(error) if error.kind() == ErrorKind::AddrInUse => {
            if reuse_running && port != 0 && is_syslounge(port) {
                let url = format!("http://127.0.0.1:{port}");
                let _ = writeln!(out, "SysLounge is at {url}");
                let _ = out.flush();
                if open {
                    open_browser(&url);
                }
                return BindOutcome::AlreadyRunning;
            }
            let _ = writeln!(
                io::stderr(),
                "Port {port} is in use. Choose another one with --port."
            );
            BindOutcome::Failed(ExitCode::FAILURE)
        }
        Err(_) => {
            let _ = writeln!(io::stderr(), "The server could not listen.");
            BindOutcome::Failed(ExitCode::FAILURE)
        }
    }
}

/// Serves the live page and feed on this PC, until the end. The readings are
/// made on this thread, because the collector cannot move between threads.
fn serve_live(
    port: u16,
    folder: Option<&Path>,
    also_at: &[String],
    open: bool,
    reuse_running: bool,
    more_homes: Vec<PathBuf>,
    out: &mut impl Write,
) -> ExitCode {
    let page = match resolve_page(folder, false) {
        Ok(page) => page,
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match bind_or_reuse(port, reuse_running, open, out) {
        BindOutcome::Bound(listener) => listener,
        BindOutcome::AlreadyRunning => return ExitCode::SUCCESS,
        BindOutcome::Failed(code) => return code,
    };
    let port = listener.local_addr().map_or(port, |address| address.port());
    let url = format!("http://127.0.0.1:{port}");
    let _ = writeln!(out, "SysLounge is at {url}");
    for name in also_at {
        let _ = writeln!(out, "Requests for {name} are accepted too.");
    }
    let _ = out.flush();
    if open {
        open_browser(&url);
    }
    let mut collector = new_collector(more_homes);
    // This returns only if it could not begin.
    let _ = syslounge::server::serve(listener, also_at, page, || reading(&mut collector));
    ExitCode::FAILURE
}

/// Serves the demo page with no collector and no `/feed`.
fn serve_demo(
    port: u16,
    folder: Option<&Path>,
    also_at: &[String],
    open: bool,
    out: &mut impl Write,
) -> ExitCode {
    let page = match resolve_page(folder, true) {
        Ok(page) => page,
        Err(error) => {
            let _ = writeln!(io::stderr(), "{error}");
            return ExitCode::FAILURE;
        }
    };
    let listener = match bind_or_reuse(port, true, open, out) {
        BindOutcome::Bound(listener) => listener,
        BindOutcome::AlreadyRunning => return ExitCode::SUCCESS,
        BindOutcome::Failed(code) => return code,
    };
    let port = listener.local_addr().map_or(port, |address| address.port());
    let url = format!("http://127.0.0.1:{port}");
    let _ = writeln!(out, "SysLounge is at {url}");
    for name in also_at {
        let _ = writeln!(out, "Requests for {name} are accepted too.");
    }
    let _ = out.flush();
    if open {
        open_browser(&url);
    }
    let _ = syslounge::server::serve_static(listener, also_at, page);
    ExitCode::FAILURE
}

/// Checks whether a SysLounge server is already listening on `port` by
/// asking for `/hello`.
fn is_syslounge(port: u16) -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, PROBE_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(PROBE_TIMEOUT));
    let _ = stream.set_write_timeout(Some(PROBE_TIMEOUT));
    let request = format!("GET /hello HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut response = Vec::new();
    let mut chunk = [0u8; 512];
    while response.len() < MAX_PROBE_BYTES {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let take = n.min(MAX_PROBE_BYTES - response.len());
                response.extend_from_slice(&chunk[..take]);
            }
            Err(_) => break,
        }
    }
    is_hello_response(&response)
}

fn is_hello_response(response: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(response) else {
        return false;
    };
    if !text.starts_with("HTTP/1.1 200 ") && !text.starts_with("HTTP/1.0 200 ") {
        return false;
    }
    let Some((_, body)) = text.split_once("\r\n\r\n") else {
        return false;
    };
    let Some(version) = body.strip_prefix("syslounge ") else {
        return false;
    };
    !version.is_empty() && version.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(target_os = "linux")]
fn has_graphical_session() -> bool {
    env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        || env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Starts the browser of the user's choice, never through a shell. Does
/// nothing when there is no graphical session.
#[cfg(target_os = "linux")]
fn open_browser(url: &str) {
    if !has_graphical_session() {
        return;
    }
    let started = ProcessCommand::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Somebody has to wait for it, or it stays in the list of programs.
    if let Ok(mut child) = started {
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
}

/// Windows has no graphical-session variable to ask; the explorer starts the
/// browser of the user's choice.
#[cfg(target_os = "windows")]
fn open_browser(url: &str) {
    let started = ProcessCommand::new("explorer")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    // Somebody has to wait for it, or it stays in the list of programs.
    if let Ok(mut child) = started {
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
}

/// One reading as JSON text, one line.
fn reading(collector: &mut Collector) -> String {
    // A reading that will not write is an empty line: the feed goes on.
    serde_json::to_string(&collector.sample()).unwrap_or_default()
}

/// Writes a reading as one line, at once. `line` is only room to build it in.
fn print(snapshot: &Snapshot, line: &mut Vec<u8>, out: &mut impl Write) -> io::Result<()> {
    line.clear();
    serde_json::to_writer(&mut *line, snapshot)?;
    line.push(b'\n');
    out.write_all(line)?;
    out.flush()
}

fn doctor(collector: &mut Collector, out: &mut impl Write) -> io::Result<()> {
    collector.sample();
    for source in collector.sources() {
        let state = match source.state {
            State::Found => "found",
            State::Partly => "partly working",
            State::Missing => "missing",
        };
        writeln!(out, "{}: {state}. {}", source.name, source.detail)?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_root_is_warned_with_one_line() {
        assert_eq!(warning(false), None);
        let said = warning(true).unwrap();
        assert!(said.contains("root") && !said.contains('\n'));
    }

    #[test]
    fn delays_do_not_add_up() {
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        assert_eq!(next_due(ms(0), ms(30)), ms(1000));
        assert_eq!(next_due(ms(1000), ms(1900)), ms(2000));
    }

    #[test]
    fn missed_readings_are_not_made_up_for() {
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let due = next_due(ms(2000), ms(9_999));
        assert_eq!(due, ms(10_999));
        assert_eq!(next_due(due, ms(11_020)), ms(11_999));
    }

    #[test]
    fn hello_response_parser_accepts_only_valid_greeting() {
        assert!(is_hello_response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nsyslounge 0.1.0"
        ));
        assert!(!is_hello_response(
            b"HTTP/1.1 404 Not Found\r\n\r\nsyslounge 0.1.0"
        ));
        assert!(!is_hello_response(b"HTTP/1.1 200 OK\r\n\r\nother-app 1.0"));
        assert!(!is_hello_response(b"HTTP/1.1 200 OK\r\n\r\nsyslounge "));
    }
}
