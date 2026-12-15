//! Windows hardware probes. Non-NVIDIA cards are "unknown" on Windows (no COM/DXGI
//! dependency by decision); RAM comes from `GlobalMemoryStatusEx`.

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::Gpu;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) fn configure_command(cmd: &mut tokio::process::Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub(super) fn ram_mb() -> Option<u64> {
    // SAFETY: `status` is a plain C struct, zeroed then given its documented length.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `status` is valid for writes and has `dwLength` set.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status.ullTotalPhys / (1024 * 1024))
}

pub(super) fn fallback_gpu() -> Option<Gpu> {
    None
}
