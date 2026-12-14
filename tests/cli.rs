use assert_cmd::Command;

/// Every test binary runs with an empty PATH: the real notifier, browser,
/// clipboard tools and mpv must be unreachable, or an error test pops up a
/// desktop notification on the developer's screen (`fail_for`).
fn chevren() -> Command {
    let mut c = Command::cargo_bin("chevren").unwrap();
    c.env("PATH", "");
    // The interface language follows the system locale and `app.toml`: pin
    // Turkish and keep the real config folder out of reach (tests that need a
    // config folder set `XDG_CONFIG_HOME` themselves, later and so winning).
    c.env("LC_ALL", "tr_TR.UTF-8");
    c.env("LANG", "tr_TR.UTF-8");
    c.env(
        "XDG_CONFIG_HOME",
        std::env::temp_dir().join("chevren-cli-test-no-config"),
    );
    c
}

#[test]
fn version_prints_name_and_version() {
    chevren()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicates::str::starts_with("chevren 2.0.0"));
}

// `directories` honours XDG_* only on Linux; elsewhere these tests would hit
// the real user cache/config, so they run on Linux only.
#[cfg(target_os = "linux")]
mod xdg_redirected {
    use super::*;
    use predicates::prelude::*;

    #[test]
    fn cache_list_on_empty_cache_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        chevren()
            .env("XDG_CACHE_HOME", dir.path())
            .args(["cache", "list"])
            .assert()
            .success();
    }

    #[test]
    fn usage_reads_config_and_usage_file_and_hides_the_key() {
        let cfg = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(cfg.path().join("chevren")).unwrap();
        std::fs::write(
            cfg.path().join("chevren").join("config.toml"),
            "[[engines]]\nkind = \"gemini\"\nmodels = [\"gemini-3.5-flash-lite\"]\napi_keys = [\"TEST-KEY-NOT-REAL\"]\n",
        )
        .unwrap();
        let out = chevren()
            .env("XDG_CONFIG_HOME", cfg.path())
            .env("XDG_CACHE_HOME", cache.path())
            .args(["usage", "--json"])
            .assert()
            .success()
            .stdout(predicates::str::contains("\"schema\": 1"))
            .stdout(predicates::str::contains("TEST-KEY-NOT-REAL").not())
            .get_output()
            .stdout
            .clone();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["models"][0]["rpd"], 500);
        assert_eq!(v["models"][0]["used"], 0);
        chevren()
            .env("XDG_CONFIG_HOME", cfg.path())
            .env("XDG_CACHE_HOME", cache.path())
            .arg("kota")
            .assert()
            .success()
            .stdout(predicates::str::contains("gemini-3.5-flash-lite"));
    }

    #[test]
    fn config_path_prints_a_path() {
        let dir = tempfile::tempdir().unwrap();
        chevren()
            .env("XDG_CONFIG_HOME", dir.path())
            .args(["config", "path"])
            .assert()
            .success()
            .stdout(predicates::str::contains("config.toml"));
    }

    #[test]
    fn invalid_input_fails_with_turkish_error() {
        let cfg = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        chevren()
            .env("XDG_CONFIG_HOME", cfg.path())
            .env("XDG_CACHE_HOME", cache.path())
            .args(["--no-play", "nonexistent://x"])
            .assert()
            .code(1)
            .stderr(predicates::str::starts_with("chevren:"))
            .stderr(predicates::str::contains("panicked").not());
    }

    fn seed(root: &std::path::Path) {
        let d = root.join("chevren").join("dQw4w9WgXcQ");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("tr.srt"),
            "1\n00:00:00,000 --> 00:00:01,000\nMerhaba\n",
        )
        .unwrap();
        std::fs::write(d.join("tr.done"), "").unwrap();
        std::fs::write(
            d.join("meta.json"),
            r#"{"title":"Deneme videosu","source":"u","created":1,"updated":1796000000,"kinds":{"tr":"auto"}}"#,
        )
        .unwrap();
    }

    fn cached(root: &std::path::Path) -> Command {
        let mut c = chevren();
        c.env("XDG_CACHE_HOME", root);
        c
    }

    #[test]
    fn cache_list_shows_title_langs_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        cached(dir.path())
            .args(["cache", "list"])
            .assert()
            .success()
            .stdout(predicates::str::contains("Deneme videosu"))
            .stdout(predicates::str::contains("tr✓"))
            .stdout(predicates::str::contains("otomatik"));
    }

    #[test]
    fn cache_path_export_and_rm_resolve_a_url_without_network() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        let url = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        cached(dir.path())
            .args(["cache", "path", url])
            .assert()
            .success()
            .stdout(predicates::str::contains("dQw4w9WgXcQ"));
        let out = dir.path().join("out.srt");
        cached(dir.path())
            .args(["cache", "export", url, "--lang", "tr"])
            .arg(&out)
            .assert()
            .success();
        assert!(std::fs::read_to_string(&out).unwrap().contains("Merhaba"));
        cached(dir.path())
            .args(["cache", "rm", url, "--lang", "tr"])
            .assert()
            .success()
            .stdout(predicates::str::contains("tr.srt"));
        cached(dir.path())
            .args(["cache", "rm", url])
            .assert()
            .success()
            .stdout(predicates::str::contains("tüm video"));
        cached(dir.path())
            .args(["cache", "rm", url])
            .assert()
            .failure()
            .stderr(predicates::str::contains("önbellekte"));
    }

    #[test]
    fn cache_clear_without_a_tty_and_without_yes_refuses() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        cached(dir.path())
            .args(["cache", "clear"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("--yes"));
        cached(dir.path())
            .args(["cache", "list"])
            .assert()
            .success()
            .stdout(predicates::str::contains("Deneme videosu"));
    }

    #[test]
    fn cache_restore_without_prev_fails_and_clear_yes_empties() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        cached(dir.path())
            .args(["cache", "restore", "dQw4w9WgXcQ", "--lang", "tr"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("önceki sürümü yok"));
        cached(dir.path())
            .args(["cache", "clear", "--yes"])
            .assert()
            .success();
        cached(dir.path())
            .args(["cache", "list"])
            .assert()
            .success()
            .stderr(predicates::str::contains("önbellek boş"));
    }

    #[test]
    fn bad_chevren_link_is_rejected_before_anything_runs() {
        let cfg = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        chevren()
            .env("XDG_CONFIG_HOME", cfg.path())
            .env("XDG_CACHE_HOME", cache.path())
            .args(["chevren://open?v=--exec"])
            .assert()
            .code(1)
            .stderr(predicates::str::contains("chevren://"));
        assert!(std::fs::read_dir(cache.path()).unwrap().next().is_none());
    }

    #[test]
    fn english_locale_gives_english_messages() {
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        cached(dir.path())
            .env("LC_ALL", "en_US.UTF-8")
            .env("LANG", "en_US.UTF-8")
            .args(["cache", "restore", "dQw4w9WgXcQ", "--lang", "tr"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("has no previous"));
        cached(dir.path())
            .env("LC_ALL", "en_US.UTF-8")
            .env("LANG", "en_US.UTF-8")
            .arg("--help")
            .assert()
            .success()
            .stdout(predicates::str::contains("Translates YouTube subtitles"));
    }

    #[test]
    fn app_toml_language_beats_the_system_locale() {
        let cfg = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        seed(dir.path());
        std::fs::create_dir_all(cfg.path().join("chevren")).unwrap();
        std::fs::write(cfg.path().join("chevren/app.toml"), "ui_lang = \"en\"\n").unwrap();
        cached(dir.path())
            .env("XDG_CONFIG_HOME", cfg.path())
            .args(["cache", "restore", "dQw4w9WgXcQ", "--lang", "tr"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("has no previous"));
        // A broken file never breaks the command line: it follows the system.
        std::fs::write(cfg.path().join("chevren/app.toml"), "ui_lang = [\n").unwrap();
        cached(dir.path())
            .env("XDG_CONFIG_HOME", cfg.path())
            .args(["cache", "restore", "dQw4w9WgXcQ", "--lang", "tr"])
            .assert()
            .failure()
            .stderr(predicates::str::contains("önceki sürümü yok"));
    }
}
