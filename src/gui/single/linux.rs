//! Linux listener: `$XDG_RUNTIME_DIR/chevren/gui.sock` in a 0700 directory.
//! Without `XDG_RUNTIME_DIR` there is no single instance (no world-writable
//! fallback such as `/tmp`).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use super::{Forwarded, Listen, MAX_LINE, parse_line};

/// A peer gets this long in total to send its line (not per read).
const IO_TIMEOUT: Duration = Duration::from_millis(1500);

fn socket_path() -> Option<PathBuf> {
    let d = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(PathBuf::from(d).join("chevren").join("gui.sock"))
}

/// Creates `dir` (and parents) and makes sure it is private (0700).
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

pub fn try_forward(input: &str) -> bool {
    socket_path().is_some_and(|p| forward_to(&p, input))
}

fn forward_to(path: &Path, input: &str) -> bool {
    // Never send what the window would refuse anyway.
    if parse_line(input).is_none() {
        return false;
    }
    let Ok(mut s) = UnixStream::connect(path) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(IO_TIMEOUT));
    let _ = s.set_write_timeout(Some(IO_TIMEOUT));
    if s.write_all(format!("{input}\n").as_bytes()).is_err() {
        return false;
    }
    let mut ans = String::new();
    BufReader::new(&s).read_line(&mut ans).is_ok() && ans.trim_end() == "ok"
}

/// Connections served at the same time; more are dropped unanswered.
const MAX_CONNS: usize = 8;

pub struct Guard {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wake the blocking accept so the thread sees the flag. Connections
        // are served on their own threads, so the join is prompt.
        let _ = UnixStream::connect(&self.path);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn listen(tx: Sender<Forwarded>, wake: impl Fn() + Send + Sync + 'static) -> Listen {
    match socket_path() {
        Some(p) => listen_at(&p, tx, wake, IO_TIMEOUT),
        None => Listen::Unavailable,
    }
}

/// Holds an exclusive `flock` on `path` until dropped.
#[allow(dead_code)] // held only for its Drop (releases the lock)
struct FileLock(std::fs::File);

impl FileLock {
    fn acquire(path: &Path) -> Option<FileLock> {
        use std::os::fd::AsRawFd;
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .ok()?;
        // SAFETY: a valid open descriptor; flock has no memory effects.
        (unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } == 0).then_some(FileLock(f))
    }
}

fn listen_at(
    path: &Path,
    tx: Sender<Forwarded>,
    wake: impl Fn() + Send + Sync + 'static,
    deadline: Duration,
) -> Listen {
    let Some(dir) = path.parent() else {
        return Listen::Unavailable;
    };
    if private_dir(dir).is_err() {
        return Listen::Unavailable;
    }
    // Two windows starting together must not both judge the socket stale.
    let Some(_lock) = FileLock::acquire(&dir.join("gui.lock")) else {
        return Listen::Unavailable;
    };
    let listener = match UnixListener::bind(path) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            // A live window answers; a leftover file from a crash does not.
            if UnixStream::connect(path).is_ok() {
                return Listen::Busy;
            }
            if std::fs::remove_file(path).is_err() {
                return Listen::Unavailable;
            }
            match UnixListener::bind(path) {
                Ok(l) => l,
                Err(_) => return Listen::Unavailable,
            }
        }
        Err(_) => return Listen::Unavailable,
    };
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let wake = Arc::new(wake);
    let live = Arc::new(AtomicUsize::new(0));
    let spawned = std::thread::Builder::new()
        .name("chevren-single".into())
        .spawn(move || {
            for conn in listener.incoming() {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                let Ok(conn) = conn else { continue };
                if live.fetch_add(1, Ordering::AcqRel) >= MAX_CONNS {
                    live.fetch_sub(1, Ordering::AcqRel);
                    continue;
                }
                let (tx, wake, live) = (tx.clone(), wake.clone(), live.clone());
                let handled = std::thread::Builder::new()
                    .name("chevren-single-conn".into())
                    .spawn(move || {
                        if let Some(req) = serve(conn, deadline)
                            && tx.send(req).is_ok()
                        {
                            wake();
                        }
                        live.fetch_sub(1, Ordering::AcqRel);
                    });
                if handled.is_err() {
                    // The closure (and its counter decrement) never ran.
                    return;
                }
            }
        });
    match spawned {
        Ok(thread) => Listen::Active(Guard {
            path: path.to_path_buf(),
            stop,
            thread: Some(thread),
        }),
        Err(_) => {
            let _ = std::fs::remove_file(path);
            Listen::Unavailable
        }
    }
}

/// Reads one line, answers "ok"/"no". Returns the request when it was valid.
fn serve(mut conn: UnixStream, deadline: Duration) -> Option<Forwarded> {
    let end = Instant::now() + deadline;
    let _ = conn.set_write_timeout(Some(deadline));
    let req = read_line(&mut conn, end).and_then(|l| parse_line(&l));
    let _ = conn.write_all(if req.is_some() { b"ok\n" } else { b"no\n" });
    req
}

/// One `\n`-terminated UTF-8 line of at most `MAX_LINE` bytes that arrives
/// before `end`; anything else (too long, half line, bad UTF-8, too slow) is
/// `None`. The deadline covers the whole line, not each read.
fn read_line(conn: &mut UnixStream, end: Instant) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        let left = end.checked_duration_since(Instant::now())?;
        conn.set_read_timeout(Some(left.max(Duration::from_millis(1))))
            .ok()?;
        let n = conn.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            // Bytes after the first newline are ignored.
            buf.truncate(pos);
            break;
        }
        if buf.len() > MAX_LINE {
            return None;
        }
    }
    if buf.len() > MAX_LINE {
        return None;
    }
    String::from_utf8(buf).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const URL: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";

    fn active(l: Listen) -> Guard {
        match l {
            Listen::Active(g) => g,
            _ => panic!("not active"),
        }
    }

    #[test]
    fn slow_peer_is_cut_at_deadline() {
        let (_t, p) = setup();
        let (tx, rx) = mpsc::channel();
        let g = active(listen_at(&p, tx, || {}, Duration::from_millis(300)));
        // A peer that sends one byte and then waits must not hold the
        // listener: it is cut at the deadline (no sleeping, it just blocks).
        let mut slow = UnixStream::connect(&p).unwrap();
        slow.set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        slow.write_all(b"h").unwrap();
        // Meanwhile a good forward still goes through.
        assert!(forward_to(&p, URL));
        assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap().url, URL);
        // The cut shows as end-of-stream (or a reset), never as our own timeout.
        let mut buf = [0u8; 8];
        match std::io::Read::read(&mut slow, &mut buf) {
            // The listener may say "no" before it hangs up.
            Ok(n) => assert!(
                buf[..n].is_empty() || buf[..n] == *b"no\n",
                "{:?}",
                &buf[..n]
            ),
            Err(e) => assert!(
                !matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ),
                "peer was never cut: {e}"
            ),
        }
        drop(g);
    }

    fn setup() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("chevren").join("gui.sock");
        (t, p)
    }

    fn raw(path: &Path, bytes: &[u8]) -> String {
        let mut s = UnixStream::connect(path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s.write_all(bytes).unwrap();
        let _ = s.shutdown(std::net::Shutdown::Write);
        let mut ans = String::new();
        let _ = BufReader::new(&s).read_line(&mut ans);
        ans
    }

    #[test]
    fn forward_reaches_the_listener_and_dir_is_private() {
        let (_t, p) = setup();
        let (tx, rx) = mpsc::channel();
        let _g = active(listen_at(&p, tx, || {}, IO_TIMEOUT));
        let mode = std::fs::metadata(p.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        assert!(forward_to(&p, "chevren://open?v=dQw4w9WgXcQ&t=7"));
        let r = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(r.url, URL);
        assert_eq!(r.start_secs, 7);
    }

    #[test]
    fn bad_lines_get_no_and_never_reach_the_window() {
        let (_t, p) = setup();
        let (tx, rx) = mpsc::channel();
        let _g = active(listen_at(&p, tx, || {}, IO_TIMEOUT));
        let long = format!("{URL}&{}\n", "a".repeat(3000));
        for bytes in [
            b"https://example.com/\n".to_vec(),
            b"../../etc/passwd\n".to_vec(),
            format!("{URL}\0\n").into_bytes(),
            URL.as_bytes().to_vec(), // half line: no newline
            long.into_bytes(),
            vec![0xff, 0xfe, b'\n'],
            Vec::new(),
        ] {
            let ans = raw(&p, &bytes);
            assert_ne!(ans.trim_end(), "ok", "{bytes:?}");
        }
        // A good one after all that still works: the listener survived.
        assert_eq!(raw(&p, format!("{URL}\n").as_bytes()).trim_end(), "ok");
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap().url, URL);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn nothing_listening_means_no_forward() {
        let (_t, p) = setup();
        assert!(!forward_to(&p, URL));
        // A leftover socket file from a crash does not count either.
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        drop(UnixListener::bind(&p).unwrap());
        assert!(!forward_to(&p, URL));
    }

    #[test]
    fn stale_socket_is_replaced_and_second_listener_is_refused() {
        let (_t, p) = setup();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        drop(UnixListener::bind(&p).unwrap());
        let (tx, _rx) = mpsc::channel();
        let g = active(listen_at(&p, tx.clone(), || {}, IO_TIMEOUT));
        assert!(matches!(listen_at(&p, tx, || {}, IO_TIMEOUT), Listen::Busy));
        drop(g);
        assert!(!p.exists(), "guard removes the socket");
    }

    #[test]
    fn invalid_input_is_not_even_sent() {
        let (_t, p) = setup();
        assert!(!forward_to(&p, "https://example.com/"));
    }
}
