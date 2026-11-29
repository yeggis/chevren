//! `chevren setup`: registers the `chevren://` handler (a user-level
//! `.desktop` file) and, optionally, the clipboard watcher as a systemd user
//! service. Linux only; file content is built by pure functions.

use std::path::{Path, PathBuf};

pub const DESKTOP_FILE: &str = "chevren-url.desktop";
pub const SERVICE_FILE: &str = "chevren-watch.service";

/// Empty paths and control characters that end a line (or a C string) would
/// let a path inject extra keys into a `.desktop` file or unit; refuse them.
fn check_exe_text(s: &str) -> Result<(), String> {
    if s.is_empty() || s.contains(['\n', '\r', '\0']) {
        return Err(crate::messages::ERR_SETUP_BAD_EXE_PATH.to_string());
    }
    Ok(())
}

/// Quotes one argument for a `.desktop` `Exec=` line.
fn desktop_quote(s: &str) -> Result<String, String> {
    check_exe_text(s)?;
    let plain = s
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_.-+,:@".contains(c));
    if plain {
        return Ok(s.to_string());
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

/// Quotes one argument for a systemd `ExecStart=` line.
fn unit_quote(s: &str) -> Result<String, String> {
    check_exe_text(s)?;
    let s = s.replace('%', "%%").replace('$', "$$");
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/_.-+,:@%$".contains(c))
    {
        return Ok(s);
    }
    Ok(format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

pub fn desktop_entry(exe: &Path) -> Result<String, String> {
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=chevren\nComment=Open YouTube links in chevren\nExec={} %u\nMimeType=x-scheme-handler/chevren;\nNoDisplay=true\nTerminal=false\n",
        desktop_quote(&exe.to_string_lossy())?
    ))
}

pub fn service_unit(exe: &Path) -> Result<String, String> {
    Ok(format!(
        "[Unit]\nDescription=chevren clipboard watcher\n\n[Service]\nExecStart={} watch\nRestart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n",
        unit_quote(&exe.to_string_lossy())?
    ))
}

pub fn desktop_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.data_dir().join("applications"))
}

pub fn service_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.config_dir().join("systemd").join("user"))
}

/// Writes `name` with `content` into `dir` (created if needed).
pub fn write_file(dir: &Path, name: &str, content: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let p = dir.join(name);
    std::fs::write(&p, content)?;
    Ok(p)
}

/// Removes `name` from `dir`; false when it was not there.
pub fn remove_file(dir: &Path, name: &str) -> std::io::Result<bool> {
    match std::fs::remove_file(dir.join(name)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// True when `name` is an executable file on `PATH`.
pub fn in_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
        .unwrap_or(false)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::messages;
    use std::process::Command;

    fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
        let out = Command::new(cmd)
            .args(args)
            .output()
            .map_err(|e| messages::err_setup_cmd(cmd, &e.to_string()))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(messages::err_setup_cmd(
                cmd,
                String::from_utf8_lossy(&out.stderr).trim(),
            ))
        }
    }

    fn io(e: std::io::Error) -> String {
        format!("dosya hatası: {e}")
    }

    pub fn setup_url(remove: bool) -> Result<(), String> {
        let dir = desktop_dir().ok_or(messages::ERR_SETUP_NO_HOME)?;
        if remove {
            let had = remove_file(&dir, DESKTOP_FILE).map_err(io)?;
            if in_path("update-desktop-database") {
                let _ = run("update-desktop-database", &[&dir.to_string_lossy()]);
            }
            let msg = if had {
                messages::INFO_SETUP_URL_REMOVED
            } else {
                messages::INFO_SETUP_URL_NOT_FOUND
            };
            println!("{msg}");
            return Ok(());
        }
        if !in_path("xdg-mime") {
            return Err(messages::err_setup_cmd("xdg-mime", "bulunamadı"));
        }
        let exe = std::env::current_exe().map_err(io)?;
        let p = write_file(&dir, DESKTOP_FILE, &desktop_entry(&exe)?).map_err(io)?;
        println!("{}: {}", messages::INFO_SETUP_WROTE, p.display());
        if in_path("update-desktop-database") {
            run("update-desktop-database", &[&dir.to_string_lossy()])?;
            println!("{}", messages::INFO_SETUP_DB_UPDATED);
        }
        run(
            "xdg-mime",
            &["default", DESKTOP_FILE, "x-scheme-handler/chevren"],
        )?;
        println!("{}", messages::INFO_SETUP_MIME_SET);
        println!("{}", messages::INFO_SETUP_URL_DONE);
        Ok(())
    }

    pub fn setup_watch(remove: bool) -> Result<(), String> {
        let dir = service_dir().ok_or(messages::ERR_SETUP_NO_HOME)?;
        if !in_path("systemctl") {
            return Err(messages::err_setup_cmd("systemctl", "bulunamadı"));
        }
        if remove {
            let _ = run("systemctl", &["--user", "disable", "--now", SERVICE_FILE]);
            let had = remove_file(&dir, SERVICE_FILE).map_err(io)?;
            let _ = run("systemctl", &["--user", "daemon-reload"]);
            println!(
                "{}",
                if had {
                    messages::INFO_SETUP_WATCH_REMOVED
                } else {
                    messages::INFO_SETUP_WATCH_NOT_FOUND
                }
            );
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(io)?;
        let p = write_file(&dir, SERVICE_FILE, &service_unit(&exe)?).map_err(io)?;
        println!("{}: {}", messages::INFO_SETUP_WROTE, p.display());
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", "--now", SERVICE_FILE])?;
        println!("{}", messages::INFO_SETUP_WATCH_DONE);
        Ok(())
    }
}

/// Runs `chevren setup [--watch] [--remove]`.
pub fn run_setup(watch: bool, remove: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if watch {
            linux::setup_watch(remove)
        } else {
            linux::setup_url(remove)
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (watch, remove);
        Err(crate::messages::ERR_SETUP_UNSUPPORTED.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_has_the_required_keys() {
        let d = desktop_entry(Path::new("/home/u/.cargo/bin/chevren")).unwrap();
        assert!(d.starts_with("[Desktop Entry]\n"));
        assert!(d.contains("\nExec=/home/u/.cargo/bin/chevren %u\n"));
        assert!(d.contains("\nMimeType=x-scheme-handler/chevren;\n"));
        assert!(d.contains("\nNoDisplay=true\n"));
        assert!(d.contains("\nTerminal=false\n"));
        assert!(d.contains("\nType=Application\n"));
    }

    #[test]
    fn desktop_exec_quotes_awkward_paths() {
        let d = desktop_entry(Path::new("/opt/my apps/chev\"ren")).unwrap();
        assert!(d.contains("Exec=\"/opt/my apps/chev\\\"ren\" %u\n"), "{d}");
    }

    #[test]
    fn service_unit_restarts_on_failure_and_runs_watch() {
        let u = service_unit(Path::new("/usr/bin/chevren")).unwrap();
        assert!(u.contains("\nExecStart=/usr/bin/chevren watch\n"));
        assert!(u.contains("\nRestart=on-failure\n"));
        assert!(u.contains("WantedBy=default.target"));
        let q = service_unit(Path::new("/opt/a b/100%/chevren")).unwrap();
        assert!(
            q.contains("ExecStart=\"/opt/a b/100%%/chevren\" watch\n"),
            "{q}"
        );
    }

    #[test]
    fn exe_paths_that_could_inject_lines_are_refused() {
        for bad in ["", "/a\nExec=evil", "/a\rb", "/a\0b"] {
            let p = Path::new(bad);
            assert!(desktop_entry(p).is_err(), "{bad:?}");
            assert!(service_unit(p).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn write_then_remove_round_trips() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("a/b");
        let p = write_file(&dir, DESKTOP_FILE, "x").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "x");
        assert!(remove_file(&dir, DESKTOP_FILE).unwrap());
        assert!(!remove_file(&dir, DESKTOP_FILE).unwrap());
    }
}
