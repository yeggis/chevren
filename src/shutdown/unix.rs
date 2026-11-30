use std::future::Future;

use tokio::signal::unix::{SignalKind, signal};

use super::EXIT_SIGINT;

/// Registers the handlers now (so a signal that arrives before the first
/// poll is not lost) and returns a future that resolves with the exit code
/// to use: 143 for SIGTERM, 130 for SIGINT, 129 for SIGHUP.
pub fn listen() -> std::io::Result<impl Future<Output = u8>> {
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let mut hup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => 143,
            _ = int.recv() => EXIT_SIGINT,
            _ = hup.recv() => 129,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn sigterm_resolves_with_143() {
        let stop = listen().unwrap();
        // The handler is installed, so the signal is delivered to it and the
        // test process survives.
        let st = std::process::Command::new("kill")
            .args(["-TERM", "--", &std::process::id().to_string()])
            .status()
            .unwrap();
        assert!(st.success());
        let code = tokio::time::timeout(std::time::Duration::from_secs(10), stop)
            .await
            .expect("signal not delivered");
        assert_eq!(code, 143);
    }
}
