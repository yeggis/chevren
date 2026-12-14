//! Linux hardware probes: DRM sysfs (non-NVIDIA GPUs) and `/proc/meminfo`.

use std::path::Path;

use super::{Gpu, Vendor, parse_meminfo};

pub(super) fn configure_command(_cmd: &mut tokio::process::Command) {}

pub(super) fn ram_mb() -> Option<u64> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// Vendor from the sysfs `vendor` file text (`0x1002` ...).
fn vendor_from_id(s: &str) -> Vendor {
    match s.trim().to_ascii_lowercase().as_str() {
        "0x10de" => Vendor::Nvidia,
        "0x1002" => Vendor::Amd,
        "0x8086" => Vendor::Intel,
        _ => Vendor::Other,
    }
}

/// A GPU from the two sysfs file contents. Without a VRAM figure (Intel integrated,
/// most others) there is nothing to size a model against, so it is not a GPU here.
pub(super) fn gpu_from_sysfs(vendor: &str, vram_total: Option<&str>) -> Option<Gpu> {
    let vram_bytes: u64 = vram_total?.trim().parse().ok()?;
    let vram_mb = vram_bytes / (1024 * 1024);
    if vram_mb == 0 {
        return None;
    }
    let vendor = vendor_from_id(vendor);
    let name = match vendor {
        Vendor::Amd => "AMD GPU",
        Vendor::Intel => "Intel GPU",
        Vendor::Nvidia => "NVIDIA GPU",
        Vendor::Other => "GPU",
    };
    Some(Gpu {
        name: name.to_owned(),
        vram_mb,
        vendor,
    })
}

fn is_card_dir(name: &str) -> bool {
    name.strip_prefix("card")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn scan_drm(root: &Path) -> Option<Gpu> {
    std::fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(is_card_dir))
        .filter_map(|e| {
            let dev = e.path().join("device");
            let vendor = std::fs::read_to_string(dev.join("vendor")).ok()?;
            let vram = std::fs::read_to_string(dev.join("mem_info_vram_total")).ok();
            gpu_from_sysfs(&vendor, vram.as_deref())
        })
        .max_by_key(|g| g.vram_mb)
}

/// Largest non-NVIDIA-smi GPU found under `/sys/class/drm`.
pub(super) fn fallback_gpu() -> Option<Gpu> {
    scan_drm(Path::new("/sys/class/drm"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sysfs_cases() {
        let amd = gpu_from_sysfs("0x1002\n", Some("8589934592\n")).unwrap();
        assert_eq!((amd.vram_mb, amd.vendor), (8192, Vendor::Amd));
        assert!(gpu_from_sysfs("0x8086\n", None).is_none());
        assert!(gpu_from_sysfs("0x1002", Some("garbage")).is_none());
        assert!(gpu_from_sysfs("0x1002", Some("0")).is_none());
        assert_eq!(
            gpu_from_sysfs("0x8086", Some("17179869184"))
                .unwrap()
                .vendor,
            Vendor::Intel
        );
    }

    #[test]
    fn card_dir_names() {
        assert!(is_card_dir("card0"));
        assert!(is_card_dir("card12"));
        assert!(!is_card_dir("card0-DP-1"));
        assert!(!is_card_dir("card"));
        assert!(!is_card_dir("renderD128"));
    }

    #[test]
    fn scan_picks_largest_and_skips_missing() {
        let d = tempfile::tempdir().unwrap();
        for (card, vendor, vram) in [
            ("card0", "0x8086", None),
            ("card1", "0x1002", Some("4294967296")),
            ("card2", "0x1002", Some("8589934592")),
            ("card1-DP-1", "0x1002", Some("17179869184")),
        ] {
            let dev = d.path().join(card).join("device");
            std::fs::create_dir_all(&dev).unwrap();
            std::fs::write(dev.join("vendor"), vendor).unwrap();
            if let Some(v) = vram {
                std::fs::write(dev.join("mem_info_vram_total"), v).unwrap();
            }
        }
        assert_eq!(scan_drm(d.path()).unwrap().vram_mb, 8192);
        assert!(scan_drm(&d.path().join("nope")).is_none());
    }
}
