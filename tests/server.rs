//! The server, as a user runs it: the real program, on a port the system
//! picks, with a made-up page and a plain TcpStream as the browser.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::process::{Child, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::command;

/// The whole policy the answers carry.
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                   img-src 'self' data: blob:; font-src 'self'; connect-src 'self' blob:; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// A made-up page: an index, two files with types, one hidden and one with an
/// ending that is left out.
fn made_up_page() -> tempfile::TempDir {
    let page = tempfile::tempdir().unwrap();
    std::fs::write(page.path().join("index.html"), b"<h1>hi</h1>").unwrap();
    std::fs::write(page.path().join("app.js"), b"alert(1)").unwrap();
    std::fs::write(page.path().join("style.css"), b"body { color: red }").unwrap();
    std::fs::write(page.path().join(".hidden.html"), b"secret").unwrap();
    std::fs::write(page.path().join("notes.md"), b"# nope").unwrap();
    page
}

/// Sets home-related variables for both Linux and Windows so tests stay isolated.
fn with_home<'a>(
    cmd: &'a mut std::process::Command,
    home: &std::path::Path,
) -> &'a mut std::process::Command {
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("LOCALAPPDATA", home)
}

/// The server, running, with the port it listens on. It is ended in the Drop.
struct Running {
    child: Child,
    port: u16,
}

impl Running {
    /// Starts the server with a made-up page and an empty home, on a port the
    /// system picks, and waits for the line that says where it is.
    fn start(home: &tempfile::TempDir, page: &tempfile::TempDir) -> Running {
        let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
        with_home(
            cmd.arg("serve")
                .arg("--port")
                .arg("0")
                .arg("--page")
                .arg(page.path()),
            home.path(),
        );
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (said, heard) = mpsc::channel();
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = said.send(line);
        });
        let line = heard
            .recv_timeout(Duration::from_secs(5))
            .expect("the server did not start");
        // The line is "SysLounge is at http://127.0.0.1:PORT".
        let port: u16 = line
            .trim()
            .rsplit_once(':')
            .and_then(|(_, port)| port.parse().ok())
            .expect("the line has no port in it");
        Running { child, port }
    }

    fn connect(&self) -> TcpStream {
        TcpStream::connect(("127.0.0.1", self.port)).unwrap()
    }

    fn host(&self) -> String {
        format!("Host: 127.0.0.1:{}", self.port)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One request as a plain TcpStream sends it.
fn request(line: &str, headers: &[&str]) -> Vec<u8> {
    let mut out = format!("{line}\r\n").into_bytes();
    for header in headers {
        out.extend_from_slice(header.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"\r\n");
    out
}

/// Sends one request and reads the whole answer, until the server closes.
fn exchange(stream: &mut TcpStream, request: &[u8]) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream.write_all(request).unwrap();
    let mut answer = Vec::new();
    // The server closes after every answer but the feed.
    stream.read_to_end(&mut answer).unwrap();
    answer
}

/// Reads from a stream until the bytes of `end`, with a limit on every read.
fn until(stream: &mut TcpStream, end: &[u8]) -> Vec<u8> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(end) {
        match stream.read(&mut byte) {
            Ok(0) => panic!("the server closed"),
            Ok(_) => buf.push(byte[0]),
            Err(error) => panic!("{error}"),
        }
    }
    buf
}

/// The headers of the feed's answer, as text.
fn feed_headers(stream: &mut TcpStream) -> String {
    String::from_utf8(until(stream, b"\r\n\r\n")).unwrap()
}

/// One event of the feed, as text.
fn next_event(stream: &mut TcpStream) -> String {
    String::from_utf8(until(stream, b"\n\n")).unwrap()
}

/// Waits for the program to end, with a limit; kills it when the limit is
/// over.
fn ended(mut child: Child) -> Output {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(5) {
            child.kill().unwrap();
            panic!("it did not end");
        }
        thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

/// A command for the server that ends by itself, with a made-up page.
fn ending(port: &str, page: &tempfile::TempDir, home: &tempfile::TempDir) -> Child {
    let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
    with_home(
        cmd.arg("serve")
            .arg("--port")
            .arg(port)
            .arg("--page")
            .arg(page.path()),
        home.path(),
    );
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
fn the_page_and_its_headers() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);

    let mut stream = running.connect();
    let answer = exchange(&mut stream, &request("GET / HTTP/1.1", &[&running.host()]));
    let text = String::from_utf8(answer).unwrap();
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    for header in [
        "Connection: close",
        "Cache-Control: no-store",
        "X-Content-Type-Options: nosniff",
        "Referrer-Policy: no-referrer",
        "Cross-Origin-Resource-Policy: same-origin",
        "Cross-Origin-Opener-Policy: same-origin",
        "X-Frame-Options: DENY",
        "Content-Type: text/html; charset=utf-8",
        "Content-Length: 11",
    ] {
        assert!(text.contains(header), "{header} missing in {text}");
    }
    assert!(
        text.contains(&format!("Content-Security-Policy: {CSP}")),
        "{text}"
    );
    assert!(!text.contains("Access-Control-Allow"), "{text}");
    assert!(text.ends_with("<h1>hi</h1>"), "{text}");

    // A file with its own type.
    let mut stream = running.connect();
    let text = String::from_utf8(exchange(
        &mut stream,
        &request("GET /app.js HTTP/1.1", &[&running.host()]),
    ))
    .unwrap();
    assert!(
        text.contains("Content-Type: text/javascript; charset=utf-8"),
        "{text}"
    );
    assert!(text.ends_with("alert(1)"), "{text}");

    // The hidden file and the other ending are not there.
    for path in ["/.hidden.html", "/notes.md", "/nope"] {
        let mut stream = running.connect();
        let text = String::from_utf8(exchange(
            &mut stream,
            &request(&format!("GET {path} HTTP/1.1"), &[&running.host()]),
        ))
        .unwrap();
        assert!(text.starts_with("HTTP/1.1 404"), "{path}: {text}");
        assert!(!text.contains(path), "{text}");
    }
}

#[test]
fn the_feed_gives_three_readings() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);

    let mut stream = running.connect();
    stream
        .write_all(&request("GET /feed HTTP/1.1", &[&running.host()]))
        .unwrap();
    let headers = feed_headers(&mut stream);
    assert!(
        headers.contains("Content-Type: text/event-stream"),
        "{headers}"
    );
    assert!(!headers.contains("Content-Length"), "{headers}");
    assert!(!headers.contains("Access-Control-Allow"), "{headers}");

    let start = Instant::now();
    for _ in 0..3 {
        let event = next_event(&mut stream);
        assert!(event.starts_with("data: {"), "{event}");
        let reading: serde_json::Value =
            serde_json::from_str(event.trim_start_matches("data: ").trim()).unwrap();
        assert_eq!(reading["version"], 1, "{reading}");
    }
    assert!(start.elapsed() < Duration::from_secs(8), "too slow");
}

#[test]
fn refused_requests_say_nothing_of_the_request() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);
    let host = running.host();

    let cases: Vec<(Vec<u8>, &str, Vec<&str>)> = vec![
        (
            request("GET / HTTP/1.1", &["Host: evil.example:8795"]),
            "403",
            vec!["evil.example"],
        ),
        (
            request("GET / HTTP/1.1", &[&host, "Origin: http://evil.example"]),
            "403",
            vec!["evil.example"],
        ),
        (
            request("GET / HTTP/1.1", &[&host, "Sec-Fetch-Site: cross-site"]),
            "403",
            vec!["cross-site"],
        ),
        (request("POST / HTTP/1.1", &[&host]), "405", vec!["POST"]),
        (
            request("GET /../Cargo.toml HTTP/1.1", &[&host]),
            "404",
            vec!["Cargo.toml"],
        ),
        (
            request("GET /%2e%2e/Cargo.toml HTTP/1.1", &[&host]),
            "404",
            vec!["Cargo.toml", "%2e"],
        ),
        (
            request("GET /.hidden HTTP/1.1", &[&host]),
            "404",
            vec![".hidden"],
        ),
    ];
    for (request, status, forbidden) in cases {
        let mut stream = running.connect();
        let text = String::from_utf8(exchange(&mut stream, &request)).unwrap();
        assert!(text.starts_with(&format!("HTTP/1.1 {status}")), "{text}");
        for word in forbidden {
            assert!(!text.contains(word), "{word} in {text}");
        }
    }
    // The 405 says which method is allowed.
    let mut stream = running.connect();
    let text =
        String::from_utf8(exchange(&mut stream, &request("POST / HTTP/1.1", &[&host]))).unwrap();
    assert!(text.contains("Allow: GET"), "{text}");
}

#[test]
fn it_listens_on_the_loopback_only() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);

    // 127.0.0.2 does not connect.
    assert!(TcpStream::connect(("127.0.0.2", running.port)).is_err());
    // And if there is one, the address of another network interface.
    if let Some(address) = leaving_address() {
        assert!(TcpStream::connect((address, running.port)).is_err());
    }
    // 127.0.0.1 does.
    assert!(TcpStream::connect(("127.0.0.1", running.port)).is_ok());
}

/// The address the PC would leave by: the address of another network
/// interface, if there is one.
fn leaving_address() -> Option<std::net::IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // A connect of a UDP socket sends nothing: it only picks the way out.
    socket.connect("8.8.8.8:80").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback()).then_some(address)
}

#[test]
fn silent_connections_do_not_stop_the_feed_and_places_free_again() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);
    let host = running.host();

    // A page already on the feed.
    let mut feed = running.connect();
    feed.write_all(&request("GET /feed HTTP/1.1", &[&host]))
        .unwrap();
    let headers = feed_headers(&mut feed);
    assert!(headers.contains("text/event-stream"), "{headers}");
    let _first = next_event(&mut feed);

    // 16 connections that send nothing.
    let silent: Vec<TcpStream> = (0..16).map(|_| running.connect()).collect();

    // The page on the feed still gets its readings.
    let _second = next_event(&mut feed);

    // Places are free again afterwards.
    drop(silent);
    let start = Instant::now();
    loop {
        let mut stream = running.connect();
        let answer = exchange(&mut stream, &request("GET / HTTP/1.1", &[&host]));
        if String::from_utf8(answer)
            .unwrap()
            .starts_with("HTTP/1.1 200")
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "the places did not free"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_port_that_is_taken() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    // A port taken for ourselves.
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();

    let output = ended(ending(&port.to_string(), &page, &home));
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(
        err.contains(&format!(
            "Port {port} is in use. Choose another one with --port."
        )),
        "{err}"
    );
    // It never picks another by itself.
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(!out.contains("SysLounge is at"), "{out}");
}

#[test]
fn the_folder_without_a_page() {
    let home = tempfile::tempdir().unwrap();
    let empty = tempfile::tempdir().unwrap();

    let output = ended(ending("0", &empty, &home));
    assert_eq!(output.status.code(), Some(1));
    let err = String::from_utf8(output.stderr).unwrap();
    assert!(err.contains("There is no page in that folder."), "{err}");
    // Never the path in a message.
    assert!(!err.contains(empty.path().to_str().unwrap()), "{err}");
    let out = String::from_utf8(output.stdout).unwrap();
    assert!(!out.contains("SysLounge is at"), "{out}");
}

/// Creates a fake `xdg-open` script that records its argument count and arguments
/// to a file, one per line, so tests can verify how the browser is launched.
#[cfg(unix)]
fn fake_xdg_open() -> (tempfile::TempDir, std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;

    let bin = tempfile::tempdir().unwrap();
    let log = bin.path().join("opened.txt");
    let script = bin.path().join("xdg-open");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$#\" > '{0}'\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{0}'; done\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (bin, log)
}

#[cfg(unix)]
fn wait_for_file(path: &std::path::Path) -> String {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if let Ok(content) = std::fs::read_to_string(path)
            && !content.is_empty()
        {
            return content;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("file was not written: {}", path.display());
}

#[test]
fn hello_endpoint_answers_version_and_follows_host_rules() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let running = Running::start(&home, &page);

    let mut stream = running.connect();
    let text = String::from_utf8(exchange(
        &mut stream,
        &request("GET /hello HTTP/1.1", &[&running.host()]),
    ))
    .unwrap();
    let want = format!("syslounge {}", env!("CARGO_PKG_VERSION"));
    assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
    assert!(text.ends_with(&format!("\r\n\r\n{want}")), "{text}");

    // Foreign host is refused on /hello too.
    let mut stream = running.connect();
    let text = String::from_utf8(exchange(
        &mut stream,
        &request("GET /hello HTTP/1.1", &["Host: evil.example:8795"]),
    ))
    .unwrap();
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
}

#[cfg(unix)]
#[test]
fn default_command_opens_browser_with_only_address_and_respects_no_open_and_headless() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let (bin, log) = fake_xdg_open();

    // Graphical session: opens browser with address as its only argument.
    let mut child = command(env!("CARGO_BIN_EXE_syslounge"))
        .arg("--port")
        .arg("0")
        .arg("--page")
        .arg(page.path())
        .env("HOME", home.path())
        .env("PATH", bin.path())
        .env("DISPLAY", ":99")
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    let port: u16 = line
        .trim()
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .expect("port in output");
    let running = Running { child, port };

    let opened = wait_for_file(&log);
    let url = format!("http://127.0.0.1:{port}");
    assert_eq!(opened, format!("1\n{url}\n"), "expected 1 arg with url");

    // Second invocation on the same port sees /hello, only opens browser, and exits 0.
    std::fs::remove_file(&log).unwrap();
    let second = ended(
        command(env!("CARGO_BIN_EXE_syslounge"))
            .arg("--port")
            .arg(port.to_string())
            .arg("--page")
            .arg(page.path())
            .env("HOME", home.path())
            .env("PATH", bin.path())
            .env("DISPLAY", ":99")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert!(second.status.success(), "{second:?}");
    let opened_again = wait_for_file(&log);
    assert_eq!(opened_again, format!("1\n{url}\n"));

    // With --no-open on the already-running port, it does not open browser and exits 0.
    std::fs::remove_file(&log).unwrap();
    let no_open = ended(
        command(env!("CARGO_BIN_EXE_syslounge"))
            .arg("--port")
            .arg(port.to_string())
            .arg("--no-open")
            .arg("--page")
            .arg(page.path())
            .env("HOME", home.path())
            .env("PATH", bin.path())
            .env("DISPLAY", ":99")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert!(no_open.status.success());
    thread::sleep(Duration::from_millis(100));
    assert!(!log.exists(), "--no-open must not invoke xdg-open");

    // Without DISPLAY or WAYLAND_DISPLAY, it prints the address only and does not open browser.
    let headless = ended(
        command(env!("CARGO_BIN_EXE_syslounge"))
            .arg("--port")
            .arg(port.to_string())
            .arg("--page")
            .arg(page.path())
            .env("HOME", home.path())
            .env("PATH", bin.path())
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert!(headless.status.success());
    let out = String::from_utf8(headless.stdout).unwrap();
    assert!(out.contains(&url), "{out}");
    thread::sleep(Duration::from_millis(100));
    assert!(!log.exists(), "headless must not invoke xdg-open");

    drop(running);

    // If the port is taken by something else, it says so and how to choose another.
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let other_port = other.local_addr().unwrap().port();
    let taken = ended(
        command(env!("CARGO_BIN_EXE_syslounge"))
            .arg("--port")
            .arg(other_port.to_string())
            .arg("--no-open")
            .arg("--page")
            .arg(page.path())
            .env("HOME", home.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert_eq!(taken.status.code(), Some(1));
    let err = String::from_utf8(taken.stderr).unwrap();
    assert!(
        err.contains(&format!(
            "Port {other_port} is in use. Choose another one with --port."
        )),
        "{err}"
    );
}

#[test]
fn demo_serves_page_without_feed() {
    let home = tempfile::tempdir().unwrap();
    let page = made_up_page();
    let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
    with_home(
        cmd.arg("demo")
            .arg("--port")
            .arg("0")
            .arg("--no-open")
            .arg("--page")
            .arg(page.path()),
        home.path(),
    );
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    let port: u16 = line
        .trim()
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse().ok())
        .expect("port in output");
    let running = Running { child, port };

    let mut stream = running.connect();
    let root = String::from_utf8(exchange(
        &mut stream,
        &request("GET / HTTP/1.1", &[&running.host()]),
    ))
    .unwrap();
    assert!(root.ends_with("<h1>hi</h1>"), "{root}");

    let mut stream = running.connect();
    let feed = String::from_utf8(exchange(
        &mut stream,
        &request("GET /feed HTTP/1.1", &[&running.host()]),
    ))
    .unwrap();
    assert!(feed.starts_with("HTTP/1.1 404"), "{feed}");
}

#[test]
fn page_flag_wins_over_built_in_and_missing_built_in_explains_in_one_sentence() {
    let home = tempfile::tempdir().unwrap();
    let custom = made_up_page();

    // --page always wins over the built-in page.
    let running = Running::start(&home, &custom);
    let mut stream = running.connect();
    let body = String::from_utf8(exchange(
        &mut stream,
        &request("GET / HTTP/1.1", &[&running.host()]),
    ))
    .unwrap();
    assert!(body.ends_with("<h1>hi</h1>"), "{body}");
    drop(running);

    // Without --page: succeeds if built-in page exists, otherwise fails with one sentence mentioning --page.
    let has_live = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("web/dist/index.html")
        .is_file();
    if !has_live {
        let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
        with_home(cmd.arg("serve").arg("--port").arg("0"), home.path());
        let output = ended(
            cmd.stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        assert_eq!(output.status.code(), Some(1));
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(err.contains("--page"), "{err}");
    } else {
        let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
        with_home(
            cmd.arg("serve").arg("--port").arg("0").arg("--no-open"),
            home.path(),
        );
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        let port: u16 = line
            .trim()
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse().ok())
            .expect("port in output");
        let running = Running { child, port };
        let mut stream = running.connect();
        let body = String::from_utf8(exchange(
            &mut stream,
            &request("GET / HTTP/1.1", &[&running.host()]),
        ))
        .unwrap();
        assert!(body.starts_with("HTTP/1.1 200 OK\r\n"), "{body}");
    }
}

#[test]
fn built_in_demo_works_when_dist_demo_exists_and_release_binary_has_no_build_path() {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let has_demo = std::path::Path::new(manifest_dir)
        .join("web/dist-demo/index.html")
        .is_file();
    if has_demo {
        let home = tempfile::tempdir().unwrap();
        let mut cmd = command(env!("CARGO_BIN_EXE_syslounge"));
        with_home(
            cmd.arg("demo").arg("--port").arg("0").arg("--no-open"),
            home.path(),
        );
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        let port: u16 = line
            .trim()
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse().ok())
            .expect("port in output");
        let running = Running { child, port };

        let mut stream = running.connect();
        let root = String::from_utf8(exchange(
            &mut stream,
            &request("GET / HTTP/1.1", &[&running.host()]),
        ))
        .unwrap();
        assert!(root.starts_with("HTTP/1.1 200 OK\r\n"), "{root}");

        let mut stream = running.connect();
        let feed = String::from_utf8(exchange(
            &mut stream,
            &request("GET /feed HTTP/1.1", &[&running.host()]),
        ))
        .unwrap();
        assert!(feed.starts_with("HTTP/1.1 404"), "{feed}");
    }

    #[cfg(not(debug_assertions))]
    {
        let bin = std::fs::read(env!("CARGO_BIN_EXE_syslounge")).unwrap();
        let needle = manifest_dir.as_bytes();
        assert!(
            !bin.windows(needle.len()).any(|w| w == needle),
            "build machine path found in release binary"
        );
    }
}
