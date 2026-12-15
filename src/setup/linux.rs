//! Linux `setup`: `.desktop` handler via xdg-mime, watcher via systemctl.

use super::*;
use crate::messages;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest a helper (`xdg-mime`, `systemctl`, ...) may take.
const RUN_LIMIT: Duration = Duration::from_secs(20);

fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    run_within(cmd, args, RUN_LIMIT)
}

/// Runs a helper with its input closed and its output captured; a helper
/// still running after `limit` is killed and counts as a failure.
fn run_within(cmd: &str, args: &[&str], limit: Duration) -> Result<(), String> {
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| messages::err_setup_cmd(cmd, &e.to_string()))?;
    // Read stderr on its own thread so a chatty helper cannot fill the pipe
    // and stall while we wait. A helper script may leave a grandchild that
    // keeps the pipe open, so the reader is never joined: its answer is
    // awaited for a moment only, and the thread is left to end on its own.
    let mut pipe = child.stderr.take();
    let (etx, erx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(p) = pipe.as_mut() {
            let _ = std::io::Read::read_to_string(p, &mut buf);
        }
        let _ = etx.send(buf);
    });
    let deadline = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(messages::err_setup_cmd(cmd, messages::err_timed_out()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(messages::err_setup_cmd(cmd, &e.to_string())),
        }
    };
    let err = erx
        .recv_timeout(Duration::from_millis(500))
        .unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(messages::err_setup_cmd(cmd, err.trim()))
    }
}

fn io(e: std::io::Error) -> String {
    messages::err_io(&e)
}

fn setup_url(remove: bool) -> Result<(), String> {
    let dir = desktop_dir().ok_or(messages::mx().err_setup_no_home)?;
    if remove {
        let had = remove_file(&dir, DESKTOP_FILE).map_err(io)?;
        if in_path("update-desktop-database") {
            let _ = run("update-desktop-database", &[&dir.to_string_lossy()]);
        }
        let msg = if had {
            messages::mx().info_setup_url_removed
        } else {
            messages::mx().info_setup_url_not_found
        };
        println!("{msg}");
        return Ok(());
    }
    if !in_path("xdg-mime") {
        return Err(messages::err_setup_cmd(
            "xdg-mime",
            messages::err_not_found(),
        ));
    }
    let exe = std::env::current_exe().map_err(io)?;
    let p = write_file(&dir, DESKTOP_FILE, &desktop_entry(&exe)?).map_err(io)?;
    println!("{}: {}", messages::mx().info_setup_wrote, p.display());
    if in_path("update-desktop-database") {
        run("update-desktop-database", &[&dir.to_string_lossy()])?;
        println!("{}", messages::mx().info_setup_db_updated);
    }
    run(
        "xdg-mime",
        &["default", DESKTOP_FILE, "x-scheme-handler/chevren"],
    )?;
    println!("{}", messages::mx().info_setup_mime_set);
    println!("{}", messages::mx().info_setup_url_done);
    Ok(())
}

fn setup_watch(remove: bool) -> Result<(), String> {
    let dir = service_dir().ok_or(messages::mx().err_setup_no_home)?;
    if !in_path("systemctl") {
        return Err(messages::err_setup_cmd(
            "systemctl",
            messages::err_not_found(),
        ));
    }
    if remove {
        let _ = run("systemctl", &["--user", "disable", "--now", SERVICE_FILE]);
        let had = remove_file(&dir, SERVICE_FILE).map_err(io)?;
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        println!(
            "{}",
            if had {
                messages::mx().info_setup_watch_removed
            } else {
                messages::mx().info_setup_watch_not_found
            }
        );
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(io)?;
    let p = write_file(&dir, SERVICE_FILE, &service_unit(&exe)?).map_err(io)?;
    println!("{}: {}", messages::mx().info_setup_wrote, p.display());
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", SERVICE_FILE])?;
    println!("{}", messages::mx().info_setup_watch_done);
    Ok(())
}

pub fn run_setup(watch: bool, remove: bool) -> Result<(), String> {
    if watch {
        setup_watch(remove)
    } else {
        setup_url(remove)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    /// A named pipe nobody writes to: a reader blocks on it until the test
    /// lets go, so no real sleep and no wall-clock threshold is needed.
    fn blocking_pipe(dir: &Path) -> PathBuf {
        let p = dir.join("block");
        assert!(Command::new("mkfifo").arg(&p).status().unwrap().success());
        p
    }

    /// Whether a reader is still waiting on `pipe`; opening it for writing
    /// without blocking fails (ENXIO) when none is. Dropping the writer then
    /// lets that reader end.
    fn reader_waiting(pipe: &Path) -> bool {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(pipe)
            .is_ok()
    }

    #[test]
    fn a_helper_that_hangs_is_killed_at_the_limit() {
        let t = tempfile::tempdir().unwrap();
        let pipe = blocking_pipe(t.path());
        // `cat` blocks opening the pipe; a zero limit is over at its first check.
        let r = run_within("cat", &[&pipe.to_string_lossy()], Duration::ZERO);
        assert!(r.is_err());
    }

    #[test]
    fn a_grandchild_holding_the_pipe_does_not_void_the_limit() {
        // The script's background `cat` inherits stderr and outlives the
        // script; neither the timeout path nor the normal one may wait for it
        // (they would never return: it blocks until the test lets it go).
        let t = tempfile::tempdir().unwrap();
        let pipe = blocking_pipe(t.path());
        let script = r#"cat "$1" & wait"#;
        let arg = pipe.to_string_lossy().into_owned();
        let r = run_within("sh", &["-c", script, "sh", &arg], Duration::ZERO);
        assert!(r.is_err());
        let r = run_within("sh", &["-c", r#"cat "$1" &"#, "sh", &arg], RUN_LIMIT);
        assert!(r.is_ok());
        // Both grandchildren were left alone, still waiting; let them end.
        assert!(reader_waiting(&pipe));
    }

    #[test]
    fn a_helper_that_succeeds_or_fails_reports_it() {
        assert!(run_within("true", &[], RUN_LIMIT).is_ok());
        assert!(run_within("false", &[], RUN_LIMIT).is_err());
        assert!(run_within("chevren-no-such-helper", &[], RUN_LIMIT).is_err());
    }
}
