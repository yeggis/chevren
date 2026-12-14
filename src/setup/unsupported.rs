//! Non-Linux stub: `setup` is not supported here.

pub fn run_setup(_watch: bool, _remove: bool) -> Result<(), String> {
    Err(crate::messages::mx().err_setup_unsupported.to_string())
}
