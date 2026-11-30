use std::io;

use tokio::process::Command;

pub fn die_with_parent(cmd: &mut Command) {
    // SAFETY: getpid is async-signal-safe and has no preconditions.
    let parent = unsafe { libc::getpid() };
    // SAFETY: the closure runs between fork and exec and only calls
    // async-signal-safe functions (prctl, getppid) and builds an io::Error
    // without allocating.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0 {
                return Err(io::Error::last_os_error());
            }
            // The parent may have died before prctl took effect; then the signal
            // never comes. getppid() no longer names the parent: give up.
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    /// The kernel signals the child when the *thread* that spawned it exits (the
    /// same trigger as the parent process dying, without killing the test run).
    #[tokio::test]
    async fn child_gets_sigterm_when_spawning_thread_exits() {
        let handle = tokio::runtime::Handle::current();
        let mut child = std::thread::spawn(move || {
            let _enter = handle.enter();
            let mut cmd = Command::new("sleep");
            cmd.arg("60").kill_on_drop(true);
            die_with_parent(&mut cmd);
            cmd.spawn().expect("spawn")
        })
        .join()
        .unwrap();
        let status = tokio::time::timeout(std::time::Duration::from_secs(10), child.wait())
            .await
            .expect("child outlived its spawning thread")
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGTERM));
    }
}
