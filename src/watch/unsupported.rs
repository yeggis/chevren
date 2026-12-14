//! Non-Linux stub: the clipboard watcher is not supported here.

use crate::messages;

pub async fn run_watch(
    _title_of: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
) -> Result<(), String> {
    Err(messages::mx().err_watch_unsupported.to_string())
}
