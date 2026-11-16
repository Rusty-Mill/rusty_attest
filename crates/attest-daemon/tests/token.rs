//! `attest-daemon --new-token` never writes a secret into an unsafe file (D80).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("attest-token-{name}-{}", std::process::id()))
}

fn mint(file: &PathBuf) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_attest-daemon"))
        .args(["--new-token", "nano", "--token-file"])
        .arg(file)
        .output()
        .unwrap()
}

#[test]
fn an_existing_group_readable_file_is_refused_and_left_empty() {
    let file = path("unsafe");
    std::fs::write(&file, "").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = mint(&file);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty(), "no secret is printed");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn a_new_file_is_private_and_holds_the_credential() {
    let file = path("new");
    let _ = std::fs::remove_file(&file);
    let out = mint(&file);
    assert!(out.status.success(), "{out:?}");
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o077, 0);
    let text = std::fs::read_to_string(&file).unwrap();
    assert_eq!(text.trim(), String::from_utf8_lossy(&out.stdout).trim());
    assert!(text.starts_with("nano:"));
    // A second credential appends to the now-private file.
    assert!(mint(&file).status.success());
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 2);
    std::fs::remove_file(&file).unwrap();
}
