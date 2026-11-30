//! Parent-death signals are a Linux feature; elsewhere children are only
//! cleaned up by `kill_on_drop` and the signal handlers.

use tokio::process::Command;

pub fn die_with_parent(_cmd: &mut Command) {}
