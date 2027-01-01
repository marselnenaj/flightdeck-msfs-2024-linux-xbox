// SPDX-License-Identifier: MIT
//! No device access, Wine execution or downloads are needed.
#![allow(clippy::unwrap_used)]
use flightdeck::{ffbtools, files, mobiflight};

#[test]
fn only_a_real_application_inside_the_profile_is_adopted() {
    let temp = tempfile::tempdir().unwrap();
    let prefix = temp.path().join("prefix");
    let external = temp.path().join("external");
    files::private_dir(&prefix.join("drive_c")).unwrap();
    files::private_dir(&external).unwrap();
    files::atomic(&external.join("FFBTools.exe"), b"outside").unwrap();
    assert_eq!(ffbtools::manager(&prefix).unwrap(), None);
    let program = prefix.join("drive_c/Flightdeck FFBTools");
    std::os::unix::fs::symlink(&external, &program).unwrap();
    assert!(ffbtools::manager(&prefix).is_err());
    std::fs::remove_file(&program).unwrap();
    files::private_dir(&program).unwrap();
    files::atomic(&program.join("FFBTools.exe"), b"installed").unwrap();
    assert_eq!(ffbtools::manager(&prefix).unwrap(), Some(program));
}
#[test]
fn startup_shares_exe_xml_with_mobiflight_without_touching_its_entry() {
    let other =
        mobiflight::startup_document(None, r"C:\Flightdeck MobiFlight\MFConnector.exe", true)
            .unwrap();
    let enabled = ffbtools::startup_document(Some(&other), true).unwrap();
    assert_eq!(
        ffbtools::startup_document(Some(&enabled), true).unwrap(),
        enabled
    );
    let text = String::from_utf8(enabled.clone()).unwrap();
    assert_eq!(text.matches("<Launch.Addon>").count(), 2);
    assert!(text.contains(r"C:\Flightdeck FFBTools\FFBTools.exe"));
    let text =
        String::from_utf8(ffbtools::startup_document(Some(&enabled), false).unwrap()).unwrap();
    assert_eq!(text.matches("<Disabled>True</Disabled>").count(), 1);
    assert!(text.contains("MFConnector.exe"));
}
#[test]
fn device_rule_is_limited_to_flitesim_products_and_the_local_session() {
    assert!(ffbtools::UDEV_RULE.contains("572c|573[2-9a-e]"));
    assert!(ffbtools::UDEV_RULE.contains("uaccess") && !ffbtools::UDEV_RULE.contains("MODE"));
}
#[test]
fn the_offered_command_writes_exactly_the_documented_rule() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    // Stands in for sudo: records its arguments and input, and changes nothing.
    let sudo = temp.path().join("sudo");
    std::fs::write(
        &sudo,
        "#!/bin/sh\necho \"$*\" >> \"$LOG\"\n[ \"$1\" = tee ] && cat > \"$LOG.rule\"\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(&sudo, std::fs::Permissions::from_mode(0o700)).unwrap();
    let log = temp.path().join("log");
    let path = format!("{}:/usr/bin:/bin", temp.path().display());
    let status = std::process::Command::new("sh")
        .args(["-c", ffbtools::UDEV_COMMAND])
        .env("PATH", path)
        .env("LOG", &log)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "tee /etc/udev/rules.d/70-flightdeck-flitesim.rules\nudevadm control --reload-rules\nudevadm trigger --subsystem-match=hidraw --action=change\n"
    );
    let rule = std::fs::read_to_string(temp.path().join("log.rule")).unwrap();
    assert!(ffbtools::UDEV_RULE.ends_with(&rule));
    for guide in ["docs/ffbtools.md", "docs/ffbtools.de.md"] {
        let text = std::fs::read_to_string(guide).unwrap();
        assert!(text.contains(ffbtools::UDEV_COMMAND), "{guide}");
    }
}
#[test]
fn an_unknown_hidapi_is_never_replaced() {
    let temp = tempfile::tempdir().unwrap();
    let program = temp.path().join("app");
    files::private_dir(&program).unwrap();
    let path = program.join("hidapi.dll");
    files::atomic(&path, b"future vendor release").unwrap();
    let backup = temp.path().join("backup");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(ffbtools::HIDAPI.state(&path), "unsupported");
    assert!(ffbtools::HIDAPI.apply(&program, &backup, &cancel).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"future vendor release");
    assert!(!backup.exists());
    assert!(!ffbtools::HIDAPI.verified_payload(b"MZ untrusted patch"));
}
