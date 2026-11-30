//! Linux clipboard watcher: `wl-paste --watch` plus `notify-send` offers.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{action_is_open, is_startup_event, new_debounce, notify_args, offer_for_line};
use crate::link::{Debounce, watch_url};
use crate::messages;

/// A pending notification that nobody answers is given up after this long.
const NOTIFY_WAIT_LIMIT: Duration = Duration::from_secs(300);

pub async fn run_watch(
    title_of: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> Result<(), String> {
    use crate::setup::in_path;
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};

    if !in_path("wl-paste") {
        return Err(messages::err_watch_missing(
            "wl-paste",
            messages::HINT_WL_PASTE,
        ));
    }
    if !in_path("notify-send") {
        return Err(messages::err_watch_missing(
            "notify-send",
            messages::HINT_NOTIFY_SEND,
        ));
    }
    let exe = std::env::current_exe().map_err(|e| format!("dosya hatası: {e}"))?;
    let mut cmd = tokio::process::Command::new("wl-paste");
    cmd.args(["--type", "text", "--watch"])
        .arg(&exe)
        .arg("watch-hook")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .kill_on_drop(true);
    // `run_watch` runs on a runtime worker, which lives as long as the watcher;
    // a SIGTERM/SIGKILL of the watcher then takes wl-paste (and its hooks) along.
    crate::child::die_with_parent(&mut cmd);
    let mut child = cmd
        .spawn()
        .map_err(|e| messages::err_setup_cmd("wl-paste", &e.to_string()))?;
    let stdout = child.stdout.take().ok_or("wl-paste çıktısı alınamadı")?;
    let mut lines = BufReader::new(stdout).lines();
    let debounce = Arc::new(Mutex::new(new_debounce()));
    let spawned = Instant::now();
    let mut first = true;
    eprintln!("{}", messages::INFO_WATCH_STARTED);
    loop {
        let line = lines
            .next_line()
            .await
            .map_err(|e| format!("dosya hatası: {e}"))?;
        let Some(line) = line else { break };
        let startup = is_startup_event(first, spawned.elapsed());
        first = false;
        if startup {
            continue;
        }
        let id = {
            let mut d = debounce.lock().unwrap_or_else(|e| e.into_inner());
            offer_for_line(&line, &mut d, Instant::now())
        };
        let Some(id) = id else { continue };
        let name = title_of(&id).unwrap_or_else(|| id.clone());
        tokio::spawn(offer(exe.clone(), id, name, Arc::clone(&debounce)));
    }
    let status = child.wait().await.map_err(|e| e.to_string())?;
    Err(messages::err_setup_cmd(
        "wl-paste",
        &format!("beklenmedik şekilde kapandı ({status})"),
    ))
}

/// Runs `cmd` and returns its stdout, or `None` when it fails to start, exits
/// without success or is still running after `limit`. On timeout (or when the
/// future is dropped, e.g. at shutdown) the child is killed, never leaked.
async fn stdout_within(mut cmd: tokio::process::Command, limit: Duration) -> Option<String> {
    use std::process::Stdio;
    let child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let out = tokio::time::timeout(limit, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn offer(exe: std::path::PathBuf, id: String, name: String, debounce: Arc<Mutex<Debounce>>) {
    use std::process::Stdio;
    let mut notify = tokio::process::Command::new("notify-send");
    notify.args(notify_args(&messages::watch_question(&name)));
    // `offer` is a `tokio::spawn` task: it runs on a runtime worker, not a
    // `spawn_blocking` thread, so the parent-death signal is safe here.
    crate::child::die_with_parent(&mut notify);
    let out = stdout_within(notify, NOTIFY_WAIT_LIMIT).await;
    let accepted = out.as_deref().is_some_and(action_is_open);
    debounce
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .finish(&id, accepted, Instant::now());
    if !accepted {
        return;
    }
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg(watch_url(&id))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.process_group(0);
    // Not kill_on_drop: the run outlives this watcher. Waiting here reaps it.
    if let Ok(mut child) = cmd.spawn() {
        let _ = child.wait().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stdout_within_returns_output_and_kills_on_timeout() {
        let mut ok = tokio::process::Command::new("sh");
        ok.args(["-c", "echo open"]);
        let got = stdout_within(ok, Duration::from_secs(5)).await;
        assert_eq!(got.as_deref(), Some("open\n"));
        let mut slow = tokio::process::Command::new("sh");
        slow.args(["-c", "sleep 30"]);
        let t = Instant::now();
        assert_eq!(stdout_within(slow, Duration::from_millis(100)).await, None);
        assert!(t.elapsed() < Duration::from_secs(5));
        let mut missing = tokio::process::Command::new("/nonexistent/cmd");
        missing.arg("x");
        assert_eq!(stdout_within(missing, Duration::from_secs(1)).await, None);
    }
}
