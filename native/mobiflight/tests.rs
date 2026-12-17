// SPDX-License-Identifier: MIT
use super::*;
use std::io::Cursor;
fn fixture() -> (tempfile::TempDir, Profile) {
    let temp = tempfile::tempdir().expect("fixture");
    files::private_dir(&temp.path().join("local/msfs-prefix/drive_c")).expect("prefix");
    files::private_dir(&temp.path().join("private")).expect("metadata");
    let profile = Profile::xbox(temp.path()).expect("profile");
    (temp, profile)
}
#[test]
fn hubhop_long_event_scripts_are_valid_but_invalid_or_unbounded_exports_are_rejected() {
    let mut events = String::from("//Synthetic HubHop export\n");
    for index in 0..100 {
        events.push_str(&format!("Test_{index}#1 (>L:Test, Number)\n"));
    }
    // The real 2026-10-30 export contains a 138,367-byte event line.
    events.push_str("Long_Event#");
    events.push_str(&"1 ".repeat(70_000));
    validate_wasm_events(events.as_bytes()).expect("official-sized long event");
    assert!(validate_wasm_events(b"<html>Service unavailable</html>").is_err());
    assert!(validate_wasm_events(b"//Invalid UTF-8\n\xff").is_err());
    let mut nul = events.clone().into_bytes();
    nul.push(0);
    assert!(validate_wasm_events(&nul).is_err());
    events.push_str(&"x".repeat(EVENTS_LIMIT));
    assert!(validate_wasm_events(events.as_bytes()).is_err());
}
#[test]
fn interrupted_stage_recovery_checks_identity_and_preserves_published_and_foreign_files() {
    let (_temp, profile) = fixture();
    let parent = profile.prefix.join("drive_c");
    let stage = new_stage(&profile, &parent, "program").expect("stage");
    files::atomic(&stage.join("partial"), b"only staged files").expect("partial");
    files::atomic(&parent.join("keep"), b"unrelated").expect("unrelated");
    recover(&profile).expect("recover");
    assert!(!stage.exists());
    assert_eq!(
        files::read(&parent.join("keep"), 100).expect("kept"),
        b"unrelated"
    );
    let stage = new_stage(&profile, &parent, "program").expect("stage");
    let mut record = runtime::value(&profile.root.join(JOURNAL)).expect("journal");
    record["prefix_id"] = json!([0, 0]);
    files::atomic_json(&profile.root.join(JOURNAL), &record).expect("stale journal");
    recover(&profile).expect("preserve journal from a replaced profile");
    assert!(stage.is_dir());
    assert!(!profile.root.join(JOURNAL).exists());
    let archived = fs::read_dir(profile.root.join("private"))
        .expect("metadata")
        .map(|entry| entry.expect("entry").path())
        .find(|path| {
            path.file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with("mobiflight-install-before-profile-change-")
        })
        .expect("original journal preserved");
    assert_eq!(
        runtime::value(&archived).expect("preserved journal"),
        record
    );
    // A new attempt uses a different stage and never reuses/deletes the
    // old profile's paths merely because their names still exist.
    let next = new_stage(&profile, &parent, "program").expect("new attempt");
    assert_ne!(next, stage);
    recover(&profile).expect("recover current attempt");
    assert!(stage.is_dir());
    assert!(!next.exists());
    assert!(archived.is_file());
}
#[test]
fn existing_module_and_user_events_are_preserved_without_downloading() {
    let (_temp, profile) = fixture();
    let community = profile.prefix.join("drive_c/Actual Packages/Community");
    let module = community.join(MODULE);
    files::private_dir(&module.join("modules")).expect("module");
    files::atomic_json(
        &profile.root.join("private/runtime.json"),
        &json!({"game_id":"msfs2024","community_path":community}),
    )
    .expect("actual community");
    for (name, bytes) in [
        (
            "modules/MobiFlightWasmModule.wasm",
            b"newer user module".as_slice(),
        ),
        ("modules/events.txt", b"existing official events"),
        ("modules/events.user.txt", b"my custom events"),
    ] {
        files::atomic(&module.join(name), bytes).expect("user file");
    }
    prepare_wasm(
        &profile,
        Path::new("/unused-program"),
        &AtomicBool::new(false),
    )
    .expect("preserved");
    assert_eq!(
        files::read(&module.join("modules/events.user.txt"), 100).expect("user data"),
        b"my custom events"
    );
    assert_eq!(
        files::read(&module.join("modules/events.txt"), 100).expect("events"),
        b"existing official events"
    );
    assert_eq!(
        files::read(&module.join("modules/MobiFlightWasmModule.wasm"), 100).expect("module"),
        b"newer user module"
    );
}
#[test]
#[ignore = "requires network and FLIGHTDECK_MOBIFLIGHT_ARCHIVE pointing to the official ZIP"]
fn official_hubhop_export_completes_interrupted_wasm_setup() {
    let archive = PathBuf::from(
        std::env::var_os("FLIGHTDECK_MOBIFLIGHT_ARCHIVE")
            .expect("explicit official archive fixture"),
    );
    let spec = lock().expect("pins");
    assert_eq!(
        tx::digest(&archive).expect("archive hash"),
        spec["archive_sha256"]
    );
    let (_temp, profile) = fixture();
    let program = profile.prefix.join(PROGRAM);
    files::private_dir(&program).expect("program");
    extract_zip(
        files::open_at(rustix::fs::CWD, &archive, false, false).expect("archive"),
        &program,
        &AtomicBool::new(false),
    )
    .expect("official archive");
    let community = profile.prefix.join("drive_c/Actual Packages/Community");
    files::private_dir(&community).expect("community");
    files::atomic_json(
        &profile.root.join("private/runtime.json"),
        &json!({"game_id":"msfs2024","community_path":community}),
    )
    .expect("actual community");
    let interrupted = new_stage(&profile, &community, "module").expect("interrupted setup");
    files::atomic(&interrupted.join("partial"), b"incomplete download").expect("partial");
    files::atomic(&community.join("keep.txt"), b"unrelated add-on").expect("unrelated");
    recover(&profile).expect("resume interrupted setup");
    assert!(!interrupted.exists());

    prepare_wasm(&profile, &program, &AtomicBool::new(false)).expect("live HubHop export");
    let module = community.join(MODULE);
    let events = module.join("modules/events.txt");
    let expected_events = tx::digest(&events).expect("published official events");
    let layout = runtime::value(&module.join("layout.json")).expect("layout");
    let entry = layout["content"]
        .as_array()
        .expect("content")
        .iter()
        .find(|entry| entry["path"] == "modules/events.txt")
        .expect("events entry");
    assert_eq!(
        entry["size"],
        fs::metadata(&events).expect("events metadata").len()
    );
    assert!(!profile.root.join(JOURNAL).exists());
    assert!(program.join(EXE).is_file());
    files::atomic(&module.join("modules/events.user.txt"), b"my events").expect("custom events");
    // With a published module, repair needs neither the source package nor a
    // second HubHop download and must retain the user's event definitions.
    prepare_wasm(
        &profile,
        Path::new("/unused-program"),
        &AtomicBool::new(false),
    )
    .expect("repair again");
    assert_eq!(
        tx::digest(&events).expect("retained events"),
        expected_events
    );
    assert_eq!(
        files::read(&module.join("modules/events.user.txt"), 100).expect("user events"),
        b"my events"
    );
    assert_eq!(
        files::read(&community.join("keep.txt"), 100).expect("unrelated"),
        b"unrelated add-on"
    );
}
#[test]
#[cfg(feature = "bundled-mobiflight")]
#[ignore = "requires FLIGHTDECK_MOBIFLIGHT_ARCHIVE pointing to the original official ZIP"]
fn official_archive_can_be_staged_and_the_hid_fix_is_idempotent_with_original_backup() {
    let path = PathBuf::from(
        std::env::var_os("FLIGHTDECK_MOBIFLIGHT_ARCHIVE")
            .expect("explicit official archive fixture"),
    );
    let spec = lock().expect("pins");
    assert_eq!(
        tx::digest(&path).expect("archive digest"),
        spec["archive_sha256"]
    );
    let temp = tempfile::tempdir().expect("stage");
    let program = temp.path().join("program");
    files::private_dir(&program).expect("program stage");
    extract_zip(
        files::open_at(rustix::fs::CWD, &path, false, false).expect("archive"),
        &program,
        &AtomicBool::new(false),
    )
    .expect("official extraction constraints");
    for (name, hash) in MODULE_FILES {
        assert_eq!(
            tx::digest(&program.join("MSFS2020-module").join(MODULE).join(name))
                .expect("module file"),
            *hash
        );
    }
    assert_eq!(
        hidsharp_patch::state(&program.join("HidSharp.dll")),
        "required"
    );
    let backup = temp.path().join("backup");
    hidsharp_patch::apply(&program, &backup, &AtomicBool::new(false))
        .expect("known original patched");
    assert_eq!(
        hidsharp_patch::state(&program.join("HidSharp.dll")),
        "ready"
    );
    assert_eq!(
        tx::digest(&backup.join(format!("HidSharp-{}.dll", hidsharp_patch::ORIGINAL)))
            .expect("original backup"),
        hidsharp_patch::ORIGINAL
    );
    hidsharp_patch::apply(&program, &backup, &AtomicBool::new(false)).expect("idempotent");
}
#[test]
fn unsafe_zip_paths_and_links_are_rejected_before_publication() {
    for (name, mode) in [
        ("../escape", 0o100600),
        ("C:/escape", 0o100600),
        ("a\\escape", 0o100600),
        ("x.", 0o100600),
    ] {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                name,
                zip::write::SimpleFileOptions::default().unix_permissions(mode),
            )
            .expect("entry");
        writer.write_all(b"x").expect("write");
        let archive = writer.finish().expect("archive").into_inner();
        let temp = tempfile::tempdir().expect("target");
        assert!(
            extract_zip(Cursor::new(archive), temp.path(), &AtomicBool::new(false)).is_err(),
            "{name}"
        );
    }
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for name in ["one.dll", "ONE.DLL"] {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .expect("entry");
        writer.write_all(b"x").expect("write");
    }
    let archive = writer.finish().expect("archive").into_inner();
    let temp = tempfile::tempdir().expect("target");
    assert!(extract_zip(Cursor::new(archive), temp.path(), &AtomicBool::new(false)).is_err());
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .add_symlink(
            "link",
            "../escape",
            zip::write::SimpleFileOptions::default(),
        )
        .expect("link");
    let archive = writer.finish().expect("archive").into_inner();
    assert!(extract_zip(Cursor::new(archive), temp.path(), &AtomicBool::new(false)).is_err());
}
