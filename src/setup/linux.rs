//! Linux `setup`: `.desktop` handler via xdg-mime, watcher via systemctl.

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
    messages::err_io(&e)
}

fn setup_url(remove: bool) -> Result<(), String> {
    let dir = desktop_dir().ok_or(messages::mx().err_setup_no_home)?;
    if remove {
        let had = remove_file(&dir, DESKTOP_FILE).map_err(io)?;
        if in_path("update-desktop-database") {
            let _ = run("update-desktop-database", &[&dir.to_string_lossy()]);
        }
        let msg = if had {
            messages::mx().info_setup_url_removed
        } else {
            messages::mx().info_setup_url_not_found
        };
        println!("{msg}");
        return Ok(());
    }
    if !in_path("xdg-mime") {
        return Err(messages::err_setup_cmd(
            "xdg-mime",
            messages::err_not_found(),
        ));
    }
    let exe = std::env::current_exe().map_err(io)?;
    let p = write_file(&dir, DESKTOP_FILE, &desktop_entry(&exe)?).map_err(io)?;
    println!("{}: {}", messages::mx().info_setup_wrote, p.display());
    if in_path("update-desktop-database") {
        run("update-desktop-database", &[&dir.to_string_lossy()])?;
        println!("{}", messages::mx().info_setup_db_updated);
    }
    run(
        "xdg-mime",
        &["default", DESKTOP_FILE, "x-scheme-handler/chevren"],
    )?;
    println!("{}", messages::mx().info_setup_mime_set);
    println!("{}", messages::mx().info_setup_url_done);
    Ok(())
}

fn setup_watch(remove: bool) -> Result<(), String> {
    let dir = service_dir().ok_or(messages::mx().err_setup_no_home)?;
    if !in_path("systemctl") {
        return Err(messages::err_setup_cmd(
            "systemctl",
            messages::err_not_found(),
        ));
    }
    if remove {
        let _ = run("systemctl", &["--user", "disable", "--now", SERVICE_FILE]);
        let had = remove_file(&dir, SERVICE_FILE).map_err(io)?;
        let _ = run("systemctl", &["--user", "daemon-reload"]);
        println!(
            "{}",
            if had {
                messages::mx().info_setup_watch_removed
            } else {
                messages::mx().info_setup_watch_not_found
            }
        );
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(io)?;
    let p = write_file(&dir, SERVICE_FILE, &service_unit(&exe)?).map_err(io)?;
    println!("{}: {}", messages::mx().info_setup_wrote, p.display());
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", SERVICE_FILE])?;
    println!("{}", messages::mx().info_setup_watch_done);
    Ok(())
}

pub fn run_setup(watch: bool, remove: bool) -> Result<(), String> {
    if watch {
        setup_watch(remove)
    } else {
        setup_url(remove)
    }
}
