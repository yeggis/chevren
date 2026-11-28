#[test]
fn version_prints_name_and_version() {
    assert_cmd::Command::cargo_bin("chevren")
        .unwrap()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicates::str::starts_with("chevren 2.0.0-dev"));
}
