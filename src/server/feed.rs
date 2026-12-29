//! The live feed: server-sent events of the readings.
//!
//! Only the newest reading is kept, as an `Arc<str>` behind a `Mutex` with a
//! `Condvar`. A page that is slower than the feed skips to the newest; nothing
//! piles up.

use std::io;
use std::net::TcpStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::server::request;

/// The limit for writing one reading out. Over that, or on any error, the page
/// is dropped.
const WRITE_LIMIT: Duration = Duration::from_secs(5);

/// The newest reading, kept once, with the count of the readings put out.
#[derive(Default)]
struct Newest {
    seq: u64,
    reading: Option<Arc<str>>,
}

/// The readings for the pages on the feed.
pub struct Feed {
    inner: Mutex<Newest>,
    /// Wakes the pages when a reading is kept.
    wakeup: Condvar,
}

impl Feed {
    pub fn new() -> Feed {
        Feed {
            inner: Mutex::new(Newest::default()),
            wakeup: Condvar::new(),
        }
    }

    /// Keeps the reading and wakes every page on the feed.
    pub fn publish(&self, reading: String) {
        let mut newest = lock(&self.inner);
        newest.seq += 1;
        newest.reading = Some(Arc::from(reading.as_str()));
        drop(newest);
        self.wakeup.notify_all();
    }

    /// Waits for the reading after `seen` and returns it with its count. A
    /// page starts at 0, so it gets the newest reading at once, if there is
    /// one, and then each new one. A page that is slower than the feed skips
    /// to the newest; nothing piles up.
    pub fn wait_for(&self, seen: u64) -> (u64, Arc<str>) {
        let mut newest = lock(&self.inner);
        loop {
            if let Some(reading) = newest.reading.as_ref()
                && newest.seq > seen
            {
                return (newest.seq, reading.clone());
            }
            newest = match self.wakeup.wait(newest) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
    }
}

impl Default for Feed {
    fn default() -> Feed {
        Feed::new()
    }
}

/// Locks, and goes on with what is in it when a thread panicked before.
fn lock(inner: &Mutex<Newest>) -> MutexGuard<'_, Newest> {
    match inner.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Serves the feed on one connection: the headers, then every reading as it
/// comes, each flushed at once. It ends when the page is dropped, be it by an
/// error, by the writing limit, or by the page going away.
pub fn serve(stream: &mut TcpStream, feed: &Feed) -> io::Result<()> {
    serve_within(stream, feed, WRITE_LIMIT)
}

fn serve_within(stream: &mut TcpStream, feed: &Feed, limit: Duration) -> io::Result<()> {
    let headers = request::answer(200, "OK", &[("Content-Type", "text/event-stream")], b"");
    request::send(stream, &headers, limit)?;
    let mut seen = 0;
    loop {
        let (seq, reading) = feed.wait_for(seen);
        let event = format!("data: {reading}\n\n");
        match request::send(stream, event.as_bytes(), limit) {
            Ok(()) => seen = seq,
            // Over the limit, or any error: the page is dropped.
            Err(_) => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Instant;

    /// A client and a server end of one connection.
    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    #[test]
    fn a_new_page_gets_the_newest_reading_at_once() {
        let feed = Feed::new();
        feed.publish("one".to_owned());
        feed.publish("two".to_owned());
        let (seq, reading) = feed.wait_for(0);
        assert_eq!(&*reading, "two");
        assert_eq!(seq, 2);
    }

    #[test]
    fn a_page_waits_for_each_new_reading() {
        let feed = Arc::new(Feed::new());
        let waiting = {
            let feed = feed.clone();
            thread::spawn(move || feed.wait_for(0))
        };
        feed.publish("one".to_owned());
        assert_eq!(&*waiting.join().unwrap().1, "one");
        let waiting = {
            let feed = feed.clone();
            thread::spawn(move || feed.wait_for(1))
        };
        feed.publish("two".to_owned());
        assert_eq!(&*waiting.join().unwrap().1, "two");
    }

    #[test]
    fn a_slow_page_skips_to_the_newest() {
        let feed = Feed::new();
        feed.publish("one".to_owned());
        // The page was slow: three more came while it read none.
        feed.publish("two".to_owned());
        feed.publish("three".to_owned());
        feed.publish("four".to_owned());
        let (seq, reading) = feed.wait_for(0);
        assert_eq!(&*reading, "four");
        assert_eq!(seq, 4);
    }

    #[test]
    fn only_the_newest_is_kept() {
        let feed = Feed::new();
        feed.publish("one".to_owned());
        feed.publish("two".to_owned());
        let newest = lock(&feed.inner);
        assert_eq!(newest.reading.as_deref(), Some("two"));
        assert_eq!(newest.seq, 2, "one place, whatever the count");
    }

    #[test]
    fn a_poisoned_feed_still_works() {
        let feed = Feed::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = feed.inner.lock().unwrap();
            panic!("a thread panics with the lock");
        }));
        assert!(result.is_err());
        // The feed goes on with what is in it.
        feed.publish("one".to_owned());
        assert_eq!(&*feed.wait_for(0).1, "one");
    }

    #[test]
    fn a_page_that_goes_away_is_dropped() {
        let (client, mut server) = pair();
        let feed = Feed::new();
        feed.publish("one".to_owned());
        drop(client);
        // Let the reset reach the server, so that a write fails for sure.
        thread::sleep(Duration::from_millis(100));
        assert!(serve_within(&mut server, &feed, Duration::from_secs(5)).is_ok());
    }

    #[cfg_attr(
        target_os = "windows",
        ignore = "Windows loopback TCP buffers 40+ MB dynamically without blocking"
    )]
    #[test]
    fn a_page_that_does_not_read_is_dropped_at_the_limit() {
        // The client stays but reads nothing.
        let (_client, mut server) = pair();
        let feed = Arc::new(Feed::new());
        let (done, ended) = mpsc::channel();
        let serving = feed.clone();
        thread::spawn(move || {
            let result = serve_within(&mut server, &serving, Duration::from_millis(500));
            done.send(result.is_ok()).unwrap();
        });
        // A reading far over any buffer, and the client reads nothing.
        feed.publish("x".repeat(40 * 1024 * 1024));
        let start = Instant::now();
        assert!(ended.recv_timeout(Duration::from_secs(5)).unwrap());
        assert!(start.elapsed() < Duration::from_secs(4), "the limit held");
    }
}
