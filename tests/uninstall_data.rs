// `directories` ignores XDG_* outside Linux; elsewhere this would touch real data.
#![cfg(target_os = "linux")]

use assert_cmd::Command;
use predicates::prelude::*;

fn cmd(home: &std::path::Path) -> Command {
    let mut c = Command::cargo_bin("chevren").unwrap();
    c.env("HOME", home)
        .env("XDG_CACHE_HOME", home.join("c"))
        .env("XDG_DATA_HOME", home.join("d"))
        .env("XDG_CONFIG_HOME", home.join("f"))
        .env("LC_ALL", "tr_TR.UTF-8")
        .env("LANG", "tr_TR.UTF-8")
        .env("PATH", ""); // no systemctl/xdg-mime: only files are touched
    c
}

#[test]
fn lists_then_deletes_with_yes_and_cleans_mimeapps() {
    let t = tempfile::tempdir().unwrap();
    let h = t.path();
    std::fs::create_dir_all(h.join("c/chevren/vid")).unwrap();
    std::fs::write(h.join("c/chevren/vid/a.srt"), "x").unwrap();
    std::fs::create_dir_all(h.join("d/chevren/models")).unwrap();
    std::fs::write(h.join("d/chevren/models/m.bin"), "xx").unwrap();
    std::fs::create_dir_all(h.join("d/applications")).unwrap();
    std::fs::write(h.join("d/applications/chevren-url.desktop"), "x").unwrap();
    std::fs::create_dir_all(h.join("f")).unwrap();
    std::fs::write(
        h.join("f/mimeapps.list"),
        "[Default Applications]\nx-scheme-handler/chevren=chevren-url.desktop\n",
    )
    .unwrap();

    // Without a TTY and without --yes nothing is deleted.
    cmd(h)
        .arg("uninstall-data")
        .assert()
        .failure()
        .stderr(predicate::str::contains("--yes"));
    assert!(h.join("c/chevren").exists());

    cmd(h)
        .args(["uninstall-data", "--yes"])
        .assert()
        .success()
        .stderr(predicate::str::contains("cache"));
    assert!(!h.join("c/chevren").exists());
    assert!(!h.join("d/chevren").exists());
    assert!(!h.join("d/applications/chevren-url.desktop").exists());
    assert!(
        !std::fs::read_to_string(h.join("f/mimeapps.list"))
            .unwrap()
            .contains("chevren")
    );

    cmd(h)
        .args(["uninstall-data", "--yes"])
        .assert()
        .success()
        .stderr(predicate::str::contains("silinecek kişisel veri yok"));
}
