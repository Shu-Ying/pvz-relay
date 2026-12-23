#![cfg(feature = "online-server")]
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn check(path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pvz-relay-server"))
        .arg("--check-config")
        .arg(path)
        .env("PVZ_RELAY_SERVER_CONFIG", "missing.yaml")
        .output()
        .unwrap()
}

#[test]
fn deployment_and_config_check_exit_status() {
    let result = check(Path::new("../deploy/pvz-relay-server.yaml"));
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    assert!(result.stderr.is_empty());
    assert!(String::from_utf8_lossy(&result.stdout).contains("max_rooms=200"));
    let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::write(&path, "max_roooms: 5\nextra: {nested: true}").unwrap();
    let result = check(&path);
    assert!(result.status.success());
    let log = String::from_utf8_lossy(&result.stderr);
    assert!(log.contains("WARN") && log.contains("max_roooms") && log.contains("extra.nested"));
    for text in [
        "",
        "# empty",
        "max_rooms: 513",
        "max_rooms: wrong",
        "max_rooms: 2\n  bind: bad",
        "server_password: 123",
    ] {
        fs::write(&path, text).unwrap();
        let result = check(&path);
        assert_eq!(result.status.code(), Some(1), "{text}: {result:?}");
        let log = String::from_utf8_lossy(&result.stderr);
        assert!(log.contains("line") && log.contains("column"), "{log}");
    }
    fs::remove_file(&path).unwrap();
    let json = path.with_extension("json");
    fs::write(&json, r#"{"max_rooms":32,"typo":{"deep":true}}"#).unwrap();
    let result = check(&json);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("typo.deep"));
    fs::write(&json, "max_rooms: 1").unwrap();
    assert!(!check(&json).status.success());
    fs::remove_file(json).unwrap();
}
