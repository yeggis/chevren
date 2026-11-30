//! Writing files that may hold API keys: owner-only on Unix.

use std::path::Path;

// Platform code is gated once per module, never per item.
#[cfg(unix)]
mod imp {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    pub fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true).mode(0o600);
        opts.open(path)?.write_all(contents.as_bytes())
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        #[test]
        fn created_file_is_owner_only() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            write_private(&path, "x").unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}

#[cfg(not(unix))]
mod imp {
    use std::io::Write;
    use std::path::Path;

    pub fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        opts.open(path)?.write_all(contents.as_bytes())
    }
}

/// Writes a new file readable only by the owner on Unix (it may hold API keys).
pub fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    imp::write_private(path, contents)
}
