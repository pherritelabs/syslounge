//! The web server: a page and a live feed of readings, on this PC only.
//!
//! The server knows nothing about programs, agents or hardware: it gets a
//! function that gives the next reading as JSON text.

use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::server::feed::Feed;
use crate::server::page::Page;
use crate::server::request::Decision;

pub mod feed;
pub mod page;
pub mod request;

/// The most connections at a time. One more gets 503 at once.
const PLACES: usize = 16;
/// The limits for sending a whole file, and for a refusal without a place. That
/// one holds up all others, so it hardly waits.
const FILE_LIMIT: Duration = Duration::from_secs(30);
const NO_PLACE_LIMIT: Duration = Duration::from_millis(50);

/// The pace of the readings: with pages on the feed, and without.
#[derive(Clone, Copy)]
pub struct Pace {
    /// A reading every second, as in `watch`, while at least one page is on
    /// the feed. Delays do not add up, missed ones are not made up for.
    pub active: Duration,
    /// Every five seconds with none.
    pub idle: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            active: Duration::from_secs(1),
            idle: Duration::from_secs(5),
        }
    }
}

/// Serves the page and the feed on `listener`. The readings are made on the
/// thread that calls this, because the collector cannot move between threads.
/// It does not return.
///
/// `also_at` are more names, each with its port, that a request may be for, such
/// as the one under which `tailscale serve` passes requests on.
pub fn serve(
    listener: TcpListener,
    also_at: &[String],
    page: Page,
    read: impl FnMut() -> String,
) -> io::Result<()> {
    serve_with(listener, also_at, page, read, Pace::default())
}

/// Serves only the page and `/hello` on `listener`, with no collector and no
/// feed (`/feed` answers 404). It does not return.
pub fn serve_static(listener: TcpListener, also_at: &[String], page: Page) -> io::Result<()> {
    let mut names = request::local_names(listener.local_addr()?.port());
    names.extend_from_slice(also_at);
    let shared = Arc::new(Shared {
        names,
        page,
        live: None,
    });
    let places = Arc::new(AtomicUsize::new(0));
    accept(listener, places, shared);
    Ok(())
}

fn serve_with(
    listener: TcpListener,
    also_at: &[String],
    page: Page,
    read: impl FnMut() -> String,
    pace: Pace,
) -> io::Result<()> {
    let mut names = request::local_names(listener.local_addr()?.port());
    names.extend_from_slice(also_at);
    let live = Arc::new(Live {
        feed: Feed::new(),
        gate: Gate::new(pace),
    });
    let shared = Arc::new(Shared {
        names,
        page,
        live: Some(live.clone()),
    });
    let places = Arc::new(AtomicUsize::new(0));
    // One thread takes connections; each connection gets its own thread.
    let accepting = shared.clone();
    thread::spawn(move || accept(listener, places, accepting));
    // The readings are made here, on the thread that called `serve`.
    readings(live, read);
    Ok(())
}

/// What the connections share.
struct Shared {
    /// What requests may be addressed to.
    names: Vec<String>,
    page: Page,
    live: Option<Arc<Live>>,
}

/// The feed and its pace, present only when serving live readings.
struct Live {
    feed: Feed,
    gate: Gate,
}

/// The pages on the feed, and when the next reading is due.
struct Gate {
    inner: Mutex<GateState>,
    /// Wakes the readings when the pages on the feed change.
    wakeup: Condvar,
    pace: Pace,
}

struct GateState {
    /// How many pages are on the feed now.
    pages: usize,
    /// When the last reading was due.
    last: Option<Instant>,
    /// When the next reading is due.
    deadline: Instant,
}

impl Gate {
    fn new(pace: Pace) -> Gate {
        Gate {
            inner: Mutex::new(GateState {
                pages: 0,
                last: None,
                deadline: Instant::now(),
            }),
            wakeup: Condvar::new(),
            pace,
        }
    }

    /// Locks, and goes on with what is in it when a thread panicked before.
    fn lock(&self) -> MutexGuard<'_, GateState> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// A place for one connection. It is given back however the connection ends,
/// also by a panic.
struct Place(Arc<AtomicUsize>);

impl Place {
    /// Takes a place, or None when all are taken.
    fn take(places: &Arc<AtomicUsize>) -> Option<Place> {
        if places.fetch_add(1, Ordering::Relaxed) < PLACES {
            Some(Place(places.clone()))
        } else {
            places.fetch_sub(1, Ordering::Relaxed);
            None
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A page on the feed. Its count is given back however the connection ends.
struct OnFeed<'a>(&'a Gate);

impl<'a> OnFeed<'a> {
    fn new(gate: &'a Gate) -> OnFeed<'a> {
        let mut state = gate.lock();
        state.pages += 1;
        if state.pages == 1 {
            // The first page: the next reading is made one interval after the
            // last one, or at once if that has passed.
            let now = Instant::now();
            state.deadline = transition(state.last, now, gate.pace.active);
        }
        drop(state);
        gate.wakeup.notify_all();
        OnFeed(gate)
    }
}

impl Drop for OnFeed<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.pages -= 1;
        if state.pages == 0 {
            // The last page is gone: the readings slow to their idle pace.
            let now = Instant::now();
            state.deadline = transition(state.last, now, self.0.pace.idle);
        }
        drop(state);
        self.0.wakeup.notify_all();
    }
}

/// When the next reading is due, when the pages on the feed change: one
/// interval after the last reading, or at once if that has passed.
fn transition(last: Option<Instant>, now: Instant, interval: Duration) -> Instant {
    match last {
        Some(last) => {
            let due = last + interval;
            if due > now { due } else { now }
        }
        // No reading yet: at once.
        None => now,
    }
}

/// When the next reading is due, after one was made: as in `watch`, delays do
/// not add up and missed ones are not made up for.
fn next_due(due: Instant, now: Instant, interval: Duration) -> Instant {
    let next = due + interval;
    if next > now { next } else { now + interval }
}

/// Takes connections until the end, each in its own thread. A failing accept
/// waits 100 ms and goes on.
fn accept(listener: TcpListener, places: Arc<AtomicUsize>, shared: Arc<Shared>) {
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                // A place, or 503 at once, without reading the request.
                let Some(place) = Place::take(&places) else {
                    let _ = request::send(&mut stream, &request::unavailable(), NO_PLACE_LIMIT);
                    continue;
                };
                let serving = shared.clone();
                // `thread::spawn` would panic if the system has no thread left,
                // and nobody would take connections any more.
                let _ = thread::Builder::new().spawn(move || {
                    let _place = place;
                    handle(stream, &serving);
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Judges one request and answers it.
fn handle(mut stream: TcpStream, shared: &Shared) {
    // The head, or the connection is dropped: too slow, closed, or an error.
    let Some(head) = request::read_head(&mut stream).ok().flatten() else {
        return;
    };
    let answer = match request::judge(&head, &shared.names) {
        Decision::Bad => request::bad_request(),
        Decision::Forbidden => request::forbidden(),
        Decision::Method => request::method_not_allowed(),
        Decision::Feed => {
            if let Some(live) = &shared.live {
                let _on_feed = OnFeed::new(&live.gate);
                let _ = feed::serve(&mut stream, &live.feed);
                return;
            }
            request::not_found()
        }
        Decision::Hello => {
            let body = format!("syslounge {}", env!("CARGO_PKG_VERSION"));
            let length = body.len().to_string();
            request::answer(
                200,
                "OK",
                &[
                    ("Content-Type", "text/plain; charset=utf-8"),
                    ("Content-Length", &length),
                ],
                body.as_bytes(),
            )
        }
        Decision::Path(path) => match shared.page.get(&path) {
            Some(file) => {
                let length = file.bytes().len().to_string();
                request::answer(
                    200,
                    "OK",
                    &[
                        ("Content-Type", file.content_type()),
                        ("Content-Length", &length),
                    ],
                    file.bytes(),
                )
            }
            None => request::not_found(),
        },
        Decision::NotFound => request::not_found(),
    };
    let _ = request::send(&mut stream, &answer, FILE_LIMIT);
}

/// Makes the readings and keeps the feed full. It does not return.
fn readings(live: Arc<Live>, mut read: impl FnMut() -> String) {
    loop {
        // Wait for the next reading to be due, or for the pages on the feed
        // to change. No busy waiting.
        let due = {
            let mut state = live.gate.lock();
            loop {
                let left = state.deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break state.deadline;
                }
                state = match live.gate.wakeup.wait_timeout(state, left) {
                    Ok((guard, _waited)) => guard,
                    Err(poisoned) => poisoned.into_inner().0,
                };
            }
        };
        // The reading is made here, on this thread, and kept for the pages.
        let reading = read();
        live.feed.publish(reading);
        let mut state = live.gate.lock();
        state.last = Some(due);
        let interval = if state.pages > 0 {
            live.gate.pace.active
        } else {
            live.gate.pace.idle
        };
        state.deadline = next_due(due, Instant::now(), interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A head as a browser would send it.
    fn head(path: &str, port: u16) -> Vec<u8> {
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes()
    }

    /// A page folder with an index. The files are read into memory, so the
    /// folder may go away after.
    fn page_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), b"<h1>hi</h1>").unwrap();
        std::fs::write(dir.path().join("app.js"), b"1").unwrap();
        dir
    }

    /// Reads until the end of the HTTP headers of the answer.
    fn until_head_end(stream: &mut TcpStream) {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        while !buf.ends_with(b"\r\n\r\n") {
            match stream.read(&mut byte) {
                Ok(0) => panic!("the server closed before the headers ended"),
                Ok(_) => buf.push(byte[0]),
                Err(error) => panic!("{error}"),
            }
        }
    }

    /// Reads from a stream until the end of one server-sent event.
    fn event(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        while !buf.ends_with(b"\n\n") {
            match stream.read(&mut byte) {
                Ok(0) => panic!("the feed closed"),
                Ok(_) => buf.push(byte[0]),
                Err(error) => panic!("{error}"),
            }
        }
        String::from_utf8(buf).unwrap()
    }

    /// Reads a whole answer, until the server closes.
    fn answer(stream: &mut TcpStream) -> String {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    /// Starts `serve_with` on a free port and returns the address and how
    /// many readings were made.
    fn serving(pace: Pace) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
        let dir = page_folder();
        let page = page::load(dir.path()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let made = Arc::new(AtomicUsize::new(0));
        let counting = made.clone();
        thread::spawn(move || {
            serve_with(
                listener,
                &[],
                page,
                move || format!("{{\"n\":{}}}", counting.fetch_add(1, Ordering::Relaxed)),
                pace,
            )
            .unwrap();
        });
        drop(dir);
        (address, made)
    }

    #[test]
    fn a_page_gets_readings_at_the_pace() {
        let (address, _made) = serving(Pace {
            active: Duration::from_millis(50),
            idle: Duration::from_millis(5_000),
        });
        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/feed", address.port()), FILE_LIMIT).unwrap();
        // The first event comes at once or within the pace; three in all.
        until_head_end(&mut stream);
        let start = Instant::now();
        let mut numbers = Vec::new();
        for _ in 0..3 {
            let event = event(&mut stream);
            assert!(event.starts_with("data: {"), "{event}");
            let reading: serde_json::Value =
                serde_json::from_str(event.trim_start_matches("data: ").trim()).unwrap();
            numbers.push(reading["n"].as_u64().unwrap());
        }
        assert!(start.elapsed() < Duration::from_secs(4), "too slow");
        assert!(
            numbers.windows(2).all(|pair| pair[1] > pair[0]),
            "{numbers:?}"
        );
    }

    #[test]
    fn the_pace_follows_the_pages() {
        let (address, made) = serving(Pace {
            active: Duration::from_millis(50),
            idle: Duration::from_millis(300),
        });
        // With no page: a reading every 300 ms, the first at once.
        thread::sleep(Duration::from_millis(700));
        let idle = made.load(Ordering::Relaxed);
        assert!((2..=4).contains(&idle), "{idle} readings while idle");
        // A page comes: a reading every 50 ms from then on.
        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/feed", address.port()), FILE_LIMIT).unwrap();
        until_head_end(&mut stream);
        let _first = event(&mut stream);
        thread::sleep(Duration::from_millis(300));
        let active = made.load(Ordering::Relaxed);
        assert!(
            active >= idle + 3,
            "only {idle} to {active} readings while a page is on"
        );
    }

    #[test]
    fn the_files_are_served_and_unknown_ones_are_not() {
        let (address, _made) = serving(Pace {
            active: Duration::from_millis(50),
            idle: Duration::from_millis(5_000),
        });
        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/", address.port()), FILE_LIMIT).unwrap();
        let said = answer(&mut stream);
        assert!(said.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(said.contains("Content-Type: text/html; charset=utf-8"));
        assert!(said.ends_with("<h1>hi</h1>"));

        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/nope.html", address.port()), FILE_LIMIT).unwrap();
        assert!(answer(&mut stream).starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn hello_returns_the_fixed_name_and_version() {
        let (address, _made) = serving(Pace {
            active: Duration::from_millis(50),
            idle: Duration::from_millis(5_000),
        });
        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/hello", address.port()), FILE_LIMIT).unwrap();
        let said = answer(&mut stream);
        let want = format!("syslounge {}", env!("CARGO_PKG_VERSION"));
        assert!(said.starts_with("HTTP/1.1 200 OK\r\n"), "{said}");
        assert!(
            said.contains("Content-Type: text/plain; charset=utf-8\r\n"),
            "{said}"
        );
        assert!(said.ends_with(&format!("\r\n\r\n{want}")), "{said}");
    }

    #[test]
    fn static_mode_serves_the_page_and_hello_and_refuses_feed() {
        let dir = page_folder();
        let page = page::load(dir.path()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            serve_static(listener, &[], page).unwrap();
        });
        drop(dir);

        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/", address.port()), FILE_LIMIT).unwrap();
        assert!(answer(&mut stream).ends_with("<h1>hi</h1>"));

        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/hello", address.port()), FILE_LIMIT).unwrap();
        assert!(answer(&mut stream).ends_with(&format!("syslounge {}", env!("CARGO_PKG_VERSION"))));

        let mut stream = TcpStream::connect(address).unwrap();
        request::send(&mut stream, &head("/feed", address.port()), FILE_LIMIT).unwrap();
        assert!(answer(&mut stream).starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn a_place_is_given_back_by_a_panic() {
        let places = Arc::new(AtomicUsize::new(0));
        let result = std::panic::catch_unwind(|| {
            let _place = Place::take(&places).unwrap();
            panic!("the connection fails");
        });
        assert!(result.is_err());
        assert_eq!(places.load(Ordering::Relaxed), 0, "the place is free again");
    }

    #[test]
    fn at_most_sixteen_places() {
        let places = Arc::new(AtomicUsize::new(0));
        let taken: Vec<Place> = (0..PLACES).map(|_| Place::take(&places).unwrap()).collect();
        assert!(Place::take(&places).is_none(), "one more gets 503");
        drop(taken);
        assert!(Place::take(&places).is_some(), "the places are free again");
    }

    #[test]
    fn the_first_page_sets_the_pace_and_the_last_one_slows_it() {
        let gate = Gate::new(Pace {
            active: Duration::from_millis(100),
            idle: Duration::from_millis(500),
        });
        {
            let mut state = gate.lock();
            state.last = Some(Instant::now());
        }
        let on_feed = OnFeed::new(&gate);
        {
            let state = gate.lock();
            assert_eq!(state.pages, 1);
            // Due one active interval after the last reading.
            let left = state.deadline.saturating_duration_since(Instant::now());
            assert!(left > Duration::from_millis(50) && left <= Duration::from_millis(100));
        }
        drop(on_feed);
        let state = gate.lock();
        assert_eq!(state.pages, 0);
        // Due one idle interval after the last reading.
        let left = state.deadline.saturating_duration_since(Instant::now());
        assert!(left > Duration::from_millis(300) && left <= Duration::from_millis(500));
    }

    #[test]
    fn a_page_that_comes_late_gets_the_reading_at_once() {
        let gate = Gate::new(Pace {
            active: Duration::from_millis(100),
            idle: Duration::from_millis(500),
        });
        {
            // The last reading was due long ago.
            let mut state = gate.lock();
            state.last = Some(Instant::now() - Duration::from_secs(5));
        }
        let on_feed = OnFeed::new(&gate);
        {
            let state = gate.lock();
            let left = state.deadline.saturating_duration_since(Instant::now());
            assert!(left.is_zero(), "at once, for {left:?}");
        }
        drop(on_feed);
    }

    #[test]
    fn delays_do_not_add_up_and_missed_ones_are_not_made_up_for() {
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let second = Duration::from_millis(1000);
        // The reading was due at 0 and is made at 300: the next is due at 1000.
        assert_eq!(next_due(ms(0), ms(300), second), ms(1000));
        // The reading was due at 1000 and is made at 1900: the next is due at
        // 2000, and the missed one is not made up for.
        assert_eq!(next_due(ms(1000), ms(1900), second), ms(2000));
        // When the due has passed, the next is a full interval after now.
        assert_eq!(next_due(ms(0), ms(1500), second), ms(2500));
    }

    #[test]
    fn a_transition_is_one_interval_after_the_last_or_at_once() {
        let start = Instant::now();
        let ms = |ms| start + Duration::from_millis(ms);
        let interval = Duration::from_millis(1000);
        // The last reading was due 300 ago: the next is due 700 from now.
        assert_eq!(transition(Some(ms(0)), ms(300), interval), ms(1000));
        // The last reading was due 1300 ago: at once.
        assert_eq!(transition(Some(ms(0)), ms(1300), interval), ms(1300));
        // No reading yet: at once.
        assert_eq!(transition(None, ms(500), interval), ms(500));
    }

    #[test]
    fn a_poisoned_gate_still_works() {
        let gate = Gate::new(Pace::default());
        let result = std::panic::catch_unwind(|| {
            let _guard = gate.inner.lock().unwrap();
            panic!("a thread panics with the lock");
        });
        assert!(result.is_err());
        // The gate goes on with what is in it.
        let on_feed = OnFeed::new(&gate);
        assert_eq!(gate.lock().pages, 1);
        drop(on_feed);
    }
}
