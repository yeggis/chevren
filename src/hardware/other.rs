//! Hardware probes on systems without a dedicated module (macOS, the BSDs):
//! only `nvidia-smi` can name a GPU, and the system memory is unknown. That is
//! the same "no local-model recommendation" outcome as an unrecognised card.

use super::Gpu;

pub(super) fn configure_command(_cmd: &mut tokio::process::Command) {}

pub(super) fn ram_mb() -> Option<u64> {
    None
}

pub(super) fn fallback_gpu() -> Option<Gpu> {
    None
}
