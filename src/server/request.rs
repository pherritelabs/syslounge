//! Reading and judging a request. The judging is a pure function on bytes, so
//! that it is easy to test.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// The most a head may be, in bytes.
pub const MAX_HEAD: usize = 8 * 1024;

/// The whole head must arrive within this long, not each read on its own, so
/// that a client that sends one byte a second does not hold a thread.
const HEAD_LIMIT: Duration = Duration::from_secs(5);

/// What a judged request asks for.
#[derive(Debug, PartialEq)]
pub enum Decision {
    /// 400: not of the form, a header line without `:`, or over the head limit.
    Bad,
    /// 403: a foreign Host, Origin or Sec-Fetch-Site.
    Forbidden,
    /// 405: the method is not GET.
    Method,
    /// The live feed.
    Feed,
    /// The fixed greeting `syslounge <version>`.
    Hello,
    /// A path to look up in the page, as it is, never decoded.
    Path(String),
    /// 404: a path that cannot be in the page at all.
    NotFound,
}

const HTTP_1_0: &[u8] = b"HTTP/1.0";
const HTTP_1_1: &[u8] = b"HTTP/1.1";
const FEED: &[u8] = b"/feed";
const HELLO: &[u8] = b"/hello";

/// Judges a head that was read whole or that filled the head limit. The rules
/// are judged in order, and the first one that fails decides. `here` are the
/// names this server goes by, each with its port: anything else is another web
/// site, also on this PC.
pub fn judge(head: &[u8], here: &[String]) -> Decision {
    let mut lines = head.split(|byte| *byte == b'\n');
    let Some(request) = lines.next() else {
        return Decision::Bad;
    };
    // 1. The form: METHOD /path HTTP/1.0 or 1.1.
    let request = strip_cr(request);
    let words: Vec<&[u8]> = request.split(|byte| *byte == b' ').collect();
    if words.len() != 3
        || !words[1].starts_with(b"/")
        || (words[2] != HTTP_1_0 && words[2] != HTTP_1_1)
    {
        return Decision::Bad;
    }
    // Every header line up to the empty line must have a `:`.
    let mut hosts = 0;
    let mut host = None;
    let mut foreign = false;
    let mut ended = false;
    for line in lines {
        let line = strip_cr(line);
        if line.is_empty() {
            ended = true;
            break;
        }
        let Some((name, value)) = split_once(line, b':') else {
            return Decision::Bad;
        };
        let value = trim(value);
        if name.eq_ignore_ascii_case(b"host") {
            hosts += 1;
            host = Some(value);
        } else if is_foreign(name, value, here) {
            foreign = true;
        }
    }
    // A head that never ended filled the limit: it is over 8 KB.
    if !ended {
        return Decision::Bad;
    }
    // 2. The Host, exactly once, one of the two local names.
    if hosts != 1 || !host.is_some_and(|host| is_here(host, here)) {
        return Decision::Forbidden;
    }
    // 3. and 4. The Origin and the Sec-Fetch-Site, if there.
    if foreign {
        return Decision::Forbidden;
    }
    // 5. The method.
    if words[0] != b"GET" {
        return Decision::Method;
    }
    // 6. The path, without the `?` and what follows, as it is.
    let path = match words[1].iter().position(|byte| *byte == b'?') {
        Some(at) => &words[1][..at],
        None => words[1],
    };
    if path == FEED {
        return Decision::Feed;
    }
    if path == HELLO {
        return Decision::Hello;
    }
    match std::str::from_utf8(path) {
        Ok(path) => Decision::Path(path.to_owned()),
        Err(_) => Decision::NotFound,
    }
}

/// Splits at the first `at`, if there.
fn split_once(line: &[u8], at: u8) -> Option<(&[u8], &[u8])> {
    let at = line.iter().position(|byte| *byte == at)?;
    Some((&line[..at], &line[at + 1..]))
}

/// True for an Origin or a Sec-Fetch-Site that is not local.
fn is_foreign(name: &[u8], value: &[u8], here: &[String]) -> bool {
    if name.eq_ignore_ascii_case(b"origin") {
        !local_origin(value, here)
    } else if name.eq_ignore_ascii_case(b"sec-fetch-site") {
        !local_fetch(value)
    } else {
        false
    }
}

/// The names of a server that listens on this port of 127.0.0.1.
pub fn local_names(port: u16) -> Vec<String> {
    ["127.0.0.1", "localhost"]
        .map(|name| format!("{name}:{port}"))
        .to_vec()
}

/// True for one of these names, in any case.
fn is_here(value: &[u8], here: &[String]) -> bool {
    here.iter()
        .any(|name| value.eq_ignore_ascii_case(name.as_bytes()))
}

/// True for `http://` and one of the two local names.
fn local_origin(value: &[u8], here: &[String]) -> bool {
    const SCHEME: &[u8] = b"http://";
    value.len() > SCHEME.len()
        && value[..SCHEME.len()].eq_ignore_ascii_case(SCHEME)
        && is_here(&value[SCHEME.len()..], here)
}

/// True for `same-origin` or `none`.
fn local_fetch(value: &[u8]) -> bool {
    value.eq_ignore_ascii_case(b"same-origin") || value.eq_ignore_ascii_case(b"none")
}

/// Cuts a trailing carriage return off a line.
fn strip_cr(line: &[u8]) -> &[u8] {
    match line.last() {
        Some(b'\r') => &line[..line.len() - 1],
        _ => line,
    }
}

/// Cuts the spaces and tabs off both ends of a header value.
fn trim(value: &[u8]) -> &[u8] {
    let start = value
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(value.len());
    let end = value
        .iter()
        .rposition(|byte| !byte.is_ascii_whitespace())
        .map_or(start, |end| end + 1);
    &value[start..end]
}

/// Reads the head of a request: at most [`MAX_HEAD`] bytes, and the whole head
/// within [`HEAD_LIMIT`]. None when the client gives up first, be it because it
/// closed or because it is too slow; then the connection is simply dropped.
/// Some bytes when the head ended or filled the limit; judging says which.
/// A body is never read.
pub fn read_head(stream: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    read_head_within(stream, HEAD_LIMIT)
}

fn read_head_within(stream: &mut TcpStream, limit: Duration) -> io::Result<Option<Vec<u8>>> {
    let deadline = Instant::now() + limit;
    let mut head = Vec::new();
    let mut piece = [0u8; 1024];
    loop {
        if let Some(end) = head_end(&head) {
            // The head ended; an empty line past the limit means it is over.
            return Ok(Some(head[..end.min(MAX_HEAD)].to_vec()));
        }
        if head.len() >= MAX_HEAD {
            return Ok(Some(head));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut piece) {
            Ok(0) => return Ok(None),
            Ok(n) => head.extend_from_slice(&piece[..n]),
            // The limit was reached.
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Where the empty line that ends the head finishes, if it is there, in
/// either ending.
fn head_end(head: &[u8]) -> Option<usize> {
    let mut end = None;
    for (pattern, width) in [(&b"\r\n\r\n"[..], 4), (&b"\n\n"[..], 2)] {
        if let Some(at) = head.windows(width).position(|window| window == pattern) {
            end = Some(end.map_or(at + width, |end: usize| end.min(at + width)));
        }
    }
    end
}

/// The headers every answer carries.
const COMMON: [(&str, &str); 8] = [
    ("Connection", "close"),
    ("Cache-Control", "no-store"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("X-Frame-Options", "DENY"),
    ("Content-Security-Policy", CSP),
];

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                   img-src 'self' data: blob:; font-src 'self'; connect-src 'self' blob:; \
                   base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Builds one answer: the status line, the common headers, the extra ones,
/// and the body.
pub fn answer(status: u16, reason: &str, extra: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!("HTTP/1.1 {status} {reason}\r\n").into_bytes();
    for (name, value) in COMMON.iter().chain(extra.iter()) {
        out.extend_from_slice(format!("{name}: {value}\r\n").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    out
}

/// Builds a fixed error answer with its short text and its Content-Length.
/// The text never repeats anything of the request.
fn refuse(status: u16, reason: &str, text: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let body = format!("{text}\n");
    let length = body.len().to_string();
    let mut all: Vec<(&str, &str)> = extra.to_vec();
    all.push(("Content-Length", &length));
    answer(status, reason, &all, body.as_bytes())
}

/// 400.
pub fn bad_request() -> Vec<u8> {
    refuse(400, "Bad Request", "Bad request.", &[])
}

/// 403.
pub fn forbidden() -> Vec<u8> {
    refuse(403, "Forbidden", "Forbidden.", &[])
}

/// 404.
pub fn not_found() -> Vec<u8> {
    refuse(404, "Not Found", "Not found.", &[])
}

/// 405, with `Allow: GET`.
pub fn method_not_allowed() -> Vec<u8> {
    refuse(
        405,
        "Method Not Allowed",
        "Method not allowed.",
        &[("Allow", "GET")],
    )
}

/// 503, for a connection that gets no place.
pub fn unavailable() -> Vec<u8> {
    refuse(503, "Service Unavailable", "Service unavailable.", &[])
}

/// Writes bytes out, all of them within `limit`. A client that takes them too
/// slowly, or not at all, must not hold its place.
pub fn send(stream: &mut TcpStream, mut bytes: &[u8], limit: Duration) -> io::Result<()> {
    let deadline = Instant::now() + limit;
    while !bytes.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        stream.set_write_timeout(Some(left))?;
        match stream.write(bytes) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(sent) => bytes = &bytes[sent..],
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::time::Instant;

    /// A whole head: one request line, the header lines, and the empty line.
    fn head(request_line: &str, headers: &[&str]) -> Vec<u8> {
        let mut out = format!("{request_line}\r\n").into_bytes();
        for header in headers {
            out.extend_from_slice(header.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(b"\r\n");
        out
    }

    fn get(path: &str, headers: &[&str]) -> Decision {
        judge(
            &head(&format!("GET {path} HTTP/1.1"), headers),
            &local_names(8795),
        )
    }

    #[test]
    fn a_plain_get_is_allowed() {
        assert_eq!(
            get("/", &["Host: 127.0.0.1:8795"]),
            Decision::Path("/".to_owned())
        );
        assert_eq!(
            get("/app.js", &["Host: localhost:8795"]),
            Decision::Path("/app.js".to_owned())
        );
        assert_eq!(get("/feed", &["Host: 127.0.0.1:8795"]), Decision::Feed);
        assert_eq!(get("/hello", &["Host: 127.0.0.1:8795"]), Decision::Hello);
        assert_eq!(
            get("/hello?v=1", &["Host: 127.0.0.1:8795"]),
            Decision::Hello
        );
        assert_eq!(
            get("/hello", &["Host: evil.example:8795"]),
            Decision::Forbidden
        );
        assert_eq!(get("/", &[]), Decision::Forbidden, "no Host at all");
    }

    #[test]
    fn the_form_is_judged_first() {
        // Not of the form.
        for line in [
            "GET / HTTP/2",
            "GET / http/1.1",
            "GET HTTP/1.1",
            "GET / HTTP/1.1 extra",
            "GET feed HTTP/1.1",
            "GET  / HTTP/1.1",
            "",
        ] {
            assert_eq!(
                judge(&head(line, &["Host: 127.0.0.1:8795"]), &local_names(8795)),
                Decision::Bad,
                "{line}"
            );
        }
        // A header line without a colon.
        assert_eq!(
            judge(
                &head("GET / HTTP/1.1", &["Host 127.0.0.1"]),
                &local_names(8795)
            ),
            Decision::Bad
        );
        // Bytes after the empty line are never judged: no body is read.
        let mut head = head("GET / HTTP/1.1", &["Host: 127.0.0.1:8795"]);
        head.extend_from_slice(b"POST /evil HTTP/1.1\r\n");
        assert_eq!(
            judge(&head, &local_names(8795)),
            Decision::Path("/".to_owned())
        );
    }

    #[test]
    fn over_the_head_limit_is_bad() {
        // A head that filled 8 KB without its empty line.
        let mut over = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8795\r\nPad: ".to_vec();
        over.extend(std::iter::repeat_n(b'x', MAX_HEAD - over.len()));
        assert_eq!(over.len(), MAX_HEAD);
        assert_eq!(judge(&over, &local_names(8795)), Decision::Bad);
    }

    #[test]
    fn the_host_must_be_there_once_and_be_local() {
        for host in [
            "Host: 127.0.0.1:8795",
            "host: localhost:8795",
            "HOST: LoCaLhOsT:8795",
        ] {
            assert_eq!(get("/", &[host]), Decision::Path("/".to_owned()), "{host}");
        }
        let bad = [
            vec!["Host: 127.0.0.1:8795", "Host: localhost:8795"],
            vec!["Host: evil.example:8795"],
            vec!["Host: 127.0.0.1"],
            vec!["Host: localhost"],
            vec!["Host: 127.0.0.1:8795.evil.example"],
            vec!["Host: user:pass@127.0.0.1:8795"],
            vec!["Host: 127.0.0.1:"],
            vec!["Host: 127.0.0.1:99999"],
            vec!["X-Host: 127.0.0.1:8795"],
        ];
        for headers in bad {
            assert_eq!(get("/", &headers), Decision::Forbidden, "{headers:?}");
        }
        // Spaces around the value are allowed, as HTTP does.
        assert_eq!(
            get("/", &["Host:  127.0.0.1:8795  "]),
            Decision::Path("/".to_owned())
        );
    }

    #[test]
    fn one_more_name_lets_in_that_name_only() {
        let mut here = local_names(8795);
        here.push("my-pc.tail.example:8795".to_string());
        let ask = |lines: &[&str]| judge(&head("GET /feed HTTP/1.1", lines), &here);
        assert_eq!(ask(&["Host: my-pc.tail.example:8795"]), Decision::Feed);
        assert_eq!(ask(&["Host: 127.0.0.1:8795"]), Decision::Feed);
        for lines in [
            &["Host: my-pc.tail.example"][..],
            &["Host: my-pc.tail.example:80"],
            &["Host: other.tail.example:8795"],
            &["Host: my-pc.tail.example:8795.evil.example"],
            &[
                "Host: my-pc.tail.example:8795",
                "Origin: http://evil.example",
            ],
        ] {
            assert_eq!(ask(lines), Decision::Forbidden, "{lines:?}");
        }
    }

    #[test]
    fn another_port_is_another_site() {
        for host in ["Host: 127.0.0.1:3000", "Host: localhost:87950"] {
            assert_eq!(get("/feed", &[host]), Decision::Forbidden, "{host}");
        }
        let here = "Host: 127.0.0.1:8795";
        let origin = "Origin: http://localhost:3000";
        assert_eq!(get("/feed", &[here, origin]), Decision::Forbidden);
    }

    #[cfg_attr(
        target_os = "windows",
        ignore = "Windows loopback TCP buffers 40+ MB dynamically without blocking"
    )]
    #[test]
    fn a_client_that_reads_too_slowly_is_dropped() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        for reads in [false, true] {
            let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (mut server, _) = listener.accept().unwrap();
            let slow = std::thread::spawn(move || {
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(600) {
                    if reads {
                        let _ = client.read(&mut [0; 4096]);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            let start = Instant::now();
            let bytes = vec![0; 32 * 1024 * 1024];
            assert!(send(&mut server, &bytes, Duration::from_millis(200)).is_err());
            assert!(start.elapsed() < Duration::from_millis(500), "{reads}");
            slow.join().unwrap();
        }
    }

    #[test]
    fn a_foreign_origin_is_refused() {
        for origin in [
            "Origin: http://127.0.0.1:8795",
            "Origin: http://localhost:8795",
        ] {
            assert_eq!(
                get("/", &["Host: 127.0.0.1:8795", origin]),
                Decision::Path("/".to_owned()),
                "{origin}"
            );
        }
        for origin in [
            "Origin: http://evil.example",
            "Origin: https://127.0.0.1:8795",
            "Origin: null",
            "Origin: 127.0.0.1:8795",
            "Origin: http://127.0.0.1",
        ] {
            assert_eq!(
                get("/", &["Host: 127.0.0.1:8795", origin]),
                Decision::Forbidden,
                "{origin}"
            );
        }
    }

    #[test]
    fn a_foreign_sec_fetch_site_is_refused() {
        for site in ["Sec-Fetch-Site: same-origin", "Sec-Fetch-Site: none"] {
            assert_eq!(
                get("/", &["Host: 127.0.0.1:8795", site]),
                Decision::Path("/".to_owned()),
                "{site}"
            );
        }
        for site in ["Sec-Fetch-Site: cross-site", "Sec-Fetch-Site: same-site"] {
            assert_eq!(
                get("/", &["Host: 127.0.0.1:8795", site]),
                Decision::Forbidden,
                "{site}"
            );
        }
    }

    #[test]
    fn the_rules_are_judged_in_order() {
        // The form before the Host.
        assert_eq!(
            judge(
                &head("GET / HTTP/9", &["Host: evil.example"]),
                &local_names(8795)
            ),
            Decision::Bad
        );
        // The Host before the method.
        assert_eq!(
            judge(
                &head("POST / HTTP/1.1", &["Host: evil.example"]),
                &local_names(8795)
            ),
            Decision::Forbidden
        );
        // The Host before the Origin.
        assert_eq!(
            judge(
                &head(
                    "GET / HTTP/1.1",
                    &["Host: evil.example", "Origin: http://evil.example"]
                ),
                &local_names(8795)
            ),
            Decision::Forbidden
        );
    }

    #[test]
    fn only_get_is_allowed() {
        for method in ["POST", "PUT", "DELETE", "HEAD"] {
            assert_eq!(
                judge(
                    &head(&format!("{method} / HTTP/1.1"), &["Host: 127.0.0.1:8795"]),
                    &local_names(8795)
                ),
                Decision::Method,
                "{method}"
            );
        }
    }

    #[test]
    fn the_query_is_cut_and_the_path_is_never_decoded() {
        let cases = [
            ("/app.js?v=1", "/app.js"),
            ("/?q=1", "/"),
            ("/%2e%2e/Cargo.toml", "/%2e%2e/Cargo.toml"),
            ("/../Cargo.toml", "/../Cargo.toml"),
            ("/.hidden", "/.hidden"),
            ("/feed?x=1", "/feed"),
        ];
        for (path, want) in cases {
            let decision = get(path, &["Host: 127.0.0.1:8795"]);
            if want == "/feed" {
                assert_eq!(decision, Decision::Feed, "{path}");
            } else {
                assert_eq!(decision, Decision::Path(want.to_owned()), "{path}");
            }
        }
    }

    #[test]
    fn every_answer_carries_the_same_headers() {
        for answer in [
            bad_request(),
            forbidden(),
            not_found(),
            method_not_allowed(),
            unavailable(),
        ] {
            let text = String::from_utf8(answer).unwrap();
            for (name, value) in COMMON {
                assert!(
                    text.contains(&format!("{name}: {value}")),
                    "{name} in {text}"
                );
            }
            assert!(text.contains("Content-Length:"), "{text}");
            assert!(!text.contains("Access-Control-Allow"), "{text}");
        }
        assert!(
            String::from_utf8(method_not_allowed())
                .unwrap()
                .contains("Allow: GET")
        );
    }

    #[test]
    fn the_error_texts_are_short_and_fixed() {
        let text = String::from_utf8(forbidden()).unwrap();
        assert_eq!(text.lines().last(), Some("Forbidden."));
        // Nothing of the request is repeated: the text never changes.
        assert!(!text.contains("GET") && !text.contains("secret"));
        let allowed = String::from_utf8(method_not_allowed()).unwrap();
        assert!(!allowed.contains("POST"));
    }

    /// A client and a server end of one connection.
    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    #[test]
    fn a_head_is_read_whole_and_a_body_is_not() {
        let (mut client, mut server) = pair();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8795\r\n\r\nBODY-NEVER-READ")
            .unwrap();
        let head = read_head(&mut server).unwrap().unwrap();
        assert_eq!(
            judge(&head, &local_names(8795)),
            Decision::Path("/".to_owned())
        );
        // The head stops at the empty line; the body is never part of it.
        assert!(head.ends_with(b"\r\n\r\n"));
        assert!(!head.windows(15).any(|w| w == b"BODY-NEVER-READ"));
    }

    #[test]
    fn a_head_over_the_limit_is_handed_to_judging() {
        let (mut client, mut server) = pair();
        client.write_all(&vec![b'x'; MAX_HEAD + 10]).unwrap();
        let head = read_head(&mut server).unwrap().unwrap();
        assert_eq!(head.len(), MAX_HEAD);
        assert_eq!(judge(&head, &local_names(8795)), Decision::Bad);
    }

    #[test]
    #[cfg_attr(
        target_os = "windows",
        ignore = "Wine is too slow at its sockets for the deadline of this test"
    )]
    fn a_client_that_is_too_slow_lets_go() {
        let (mut client, mut server) = pair();
        // One byte every 200 ms, each read quick, yet the whole head must not
        // take over the limit.
        for _ in 0..6 {
            client.write_all(b"x").unwrap();
            std::thread::sleep(Duration::from_millis(200));
        }
        let start = Instant::now();
        assert!(
            read_head_within(&mut server, Duration::from_millis(400))
                .unwrap()
                .is_none()
        );
        assert!(start.elapsed() < Duration::from_millis(900));
    }

    #[test]
    fn a_client_that_closes_gives_no_head() {
        let (client, mut server) = pair();
        drop(client);
        assert_eq!(read_head(&mut server).unwrap(), None);
    }
}
