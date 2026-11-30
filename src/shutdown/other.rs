use std::future::Future;

use super::EXIT_SIGINT;

/// Ctrl-C resolves the future with the SIGINT exit code.
pub fn listen() -> std::io::Result<impl Future<Output = u8>> {
    Ok(async {
        let _ = tokio::signal::ctrl_c().await;
        EXIT_SIGINT
    })
}
