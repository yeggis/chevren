use assert_cmd::Command;
use predicates::prelude::*;

fn chevren() -> Command {
    Command::cargo_bin("chevren").unwrap()
}

#[test]
fn version_prints_name_and_version() {
    chevren()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicates::str::starts_with("chevren 2.0.0-dev"));
}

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
