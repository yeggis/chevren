use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

pub fn prepare(socket: &Path) -> std::io::Result<()> {
    if let Some(dir) = socket.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    // A live mpv answers: its socket is not ours to unlink.
    if std::os::unix::net::UnixStream::connect(socket).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "mpv socket in use",
        ));
    }
    match std::fs::remove_file(socket) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_makes_a_private_dir_and_removes_the_stale_socket() {
        let t = tempfile::tempdir().unwrap();
        let sock = t.path().join("a").join("chevren").join("mpv-gui.sock");
        prepare(&sock).unwrap();
        let mode = std::fs::metadata(sock.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        std::fs::write(&sock, b"x").unwrap();
        prepare(&sock).unwrap();
        assert!(!sock.exists());
        // A leftover file nobody listens on is stale; a live one is kept.
        drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
        prepare(&sock).unwrap();
        assert!(!sock.exists());
        let live = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        assert!(prepare(&sock).is_err());
        assert!(sock.exists());
        drop(live);
    }
}
