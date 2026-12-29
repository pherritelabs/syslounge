//! Identify Qwen 4 without copying arbitrary model or file names into readings.
use crate::host::{ProcId, ProcTable};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::{Duration, Instant};

pub(crate) const BASALT_PORT: u16 = 18088;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Basalt,
    Llama,
    Ollama,
}

fn backend(table: &ProcTable, id: ProcId) -> Option<Backend> {
    let p = table.get(&id.pid)?;
    let parent = table.get(&p.ppid).map(|p| p.name.as_str());
    match p.name.as_str() {
        "basalt" if matches!(parent, Some("python" | "python3")) => Some(Backend::Basalt),
        "ollama" => Some(Backend::Ollama),
        "llama-server" if parent == Some("ollama") => Some(Backend::Ollama),
        "llama-server" => Some(Backend::Llama),
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Probe {
    last: [Option<(ProcId, Duration, bool)>; 3],
}

impl Probe {
    pub(crate) fn qwen(
        &mut self,
        programs: &HashSet<ProcId>,
        table: &ProcTable,
        now: Duration,
    ) -> HashSet<ProcId> {
        let mut found = HashSet::new();
        for kind in [Backend::Basalt, Backend::Llama, Backend::Ollama] {
            let mut workers = programs
                .iter()
                .copied()
                .filter(|&id| backend(table, id) == Some(kind));
            let cache = &mut self.last[kind as usize];
            let Some(worker) = workers.next().filter(|_| workers.next().is_none()) else {
                *cache = None;
                continue;
            };
            if !matches!(*cache, Some((id, at, _)) if id == worker && now.saturating_sub(at) < Duration::from_secs(10))
            {
                *cache = Some((worker, now, query(kind).unwrap_or(false)));
            }
            if matches!(*cache, Some((_, _, true))) {
                found.insert(worker);
            }
        }
        found
    }
}

// Fixed loopback address, no redirects, credentials or user data. Bound both
// time and bytes even when another service occupies the port.
fn query(kind: Backend) -> Option<bool> {
    let (port, path) = match kind {
        Backend::Basalt => (BASALT_PORT, "/v1/models"),
        Backend::Llama => (8080, "/v1/models"),
        Backend::Ollama => (11434, "/api/ps"),
    };
    request(kind, port, path, Duration::from_millis(50))
}

fn request(kind: Backend, port: u16, path: &str, limit: Duration) -> Option<bool> {
    let start = Instant::now();
    let mut socket = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), limit).ok()?;
    socket.set_write_timeout(Some(limit)).ok()?;
    socket
        .write_all(
            format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .ok()?;
    let mut buf = [0; 65536];
    let mut n = 0;
    while n < buf.len() {
        socket
            .set_read_timeout(Some(limit.checked_sub(start.elapsed())?))
            .ok()?;
        let count = socket.read(&mut buf[n..]).ok()?;
        if count == 0 {
            let (head, body) = std::str::from_utf8(&buf[..n])
                .ok()?
                .split_once("\r\n\r\n")?;
            return (head.split_whitespace().nth(1)? == "200").then(|| loaded(kind, body));
        }
        n += count;
    }
    None
}

fn loaded(kind: Backend, body: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let key = if kind == Backend::Ollama {
        "models"
    } else {
        "data"
    };
    let Some(models) = json[key].as_array() else {
        return false;
    };
    let mut active = models.iter().filter(|m| match kind {
        Backend::Ollama => true,
        Backend::Llama if m.get("status").is_none() => true,
        _ => m["status"]["value"] == "loaded",
    });
    let Some(model) = active.next() else {
        return false;
    };
    if active.next().is_some() || (kind == Backend::Basalt && model["owned_by"] != "basalt") {
        return false;
    }
    let name = match kind {
        Backend::Ollama => model["model"].as_str().or_else(|| model["name"].as_str()),
        _ => model["id"].as_str(),
    };
    name.is_some_and(|name| {
        let id = name
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        id == "qwen4" || id.starts_with("qwen4-") || id.starts_with("qwen4:") || id == "qwen4.gguf"
    })
}

#[test]
fn only_a_single_loaded_qwen_counts() {
    let row = r#"{"owned_by":"basalt","id":"qwen4-35b-a3b-nvfp4","status":{"value":"loaded"}}"#;
    let body = format!(r#"{{"data":[{row}]}}"#);
    assert!(loaded(Backend::Basalt, &body));
    assert!(!loaded(
        Backend::Basalt,
        &body.replace("loaded", "unloaded")
    ));
    assert!(!loaded(Backend::Basalt, &body.replace("qwen4", "qwen40")));
    assert!(!loaded(
        Backend::Basalt,
        &format!(r#"{{"data":[{row},{row}]}}"#)
    ));
    assert!(!loaded(Backend::Basalt, "invalid"));
}

#[test]
fn llama_and_ollama_report_only_running_qwen() {
    use Backend::*;
    assert!(loaded(
        Llama,
        r#"{"data":[{"id":"org/Qwen4-35B-Q4.gguf"}]}"#
    ));
    assert!(loaded(
        Llama,
        r#"{"data":[{"id":"qwen4-35b-uncensored","status":{"value":"loaded"}},{"id":"other","status":{"value":"unloaded"}}]}"#
    ));
    assert!(!loaded(
        Llama,
        r#"{"data":[{"id":"qwen4","status":{"value":"unloaded"}}]}"#
    ));
    assert!(loaded(Ollama, r#"{"models":[{"model":"qwen4:35b"}]}"#));
    assert!(!loaded(
        Ollama,
        r#"{"models":[{"name":"qwen4:35b"},{"name":"other"}]}"#
    ));
    assert!(!loaded(Ollama, r#"{"models":[]}"#));
    assert!(!loaded(Llama, r#"{"data":[{"id":"qwen40"}]}"#));
}

#[test]
fn local_http_responses_are_checked() {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    for (kind, path, body, code, expected) in [
        (
            Backend::Llama,
            "/v1/models",
            r#"{"data":[{"id":"qwen4-35b-uncensored"}]}"#,
            200,
            Some(true),
        ),
        (
            Backend::Ollama,
            "/api/ps",
            r#"{"models":[{"name":"qwen4:35b"}]}"#,
            200,
            Some(true),
        ),
        (
            Backend::Ollama,
            "/api/ps",
            r#"{"models":[]}"#,
            200,
            Some(false),
        ),
        (
            Backend::Llama,
            "/v1/models",
            r#"{"data":[{"id":"qwen4"}]}"#,
            401,
            None,
        ),
    ] {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&socket).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET {path} HTTP/1.0")
            );
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(socket, "HTTP/1.0 {code} Test\r\n\r\n{body}").unwrap();
        });
        assert_eq!(request(kind, port, path, Duration::from_secs(2)), expected);
        server.join().unwrap();
    }
}
