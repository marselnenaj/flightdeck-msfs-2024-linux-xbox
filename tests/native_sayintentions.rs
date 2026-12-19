// SPDX-License-Identifier: MIT
//! SayIntentions.AI process classification, interrupted-setup gating and profile fencing.
#![allow(clippy::unwrap_used)]
use flightdeck::{
    backend::Launcher, files, sayintentions, supervisor, transaction as tx, wine_processes,
};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    sync::atomic::AtomicBool,
};

#[test]
fn classifies_sayintentions_webview2_and_session_processes() {
    let by_exe = vec![
        r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\132.0.0.0\msedgewebview2.exe"
            .into(),
        "--webview-exe-name=SayIntentionsAI.exe".into(),
    ];
    assert_eq!(wine_processes::name(&by_exe), "sayintentions-webview2");
    assert!(wine_processes::session_process("sayintentions-webview2"));
    assert!(wine_processes::session_process("sayintentionsai.exe"));
    assert!(wine_processes::session_process("sayintentionsupdater3.exe"));

    let by_dir = vec![
        r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\132.0.0.0\msedgewebview2.exe"
            .into(),
        r"--user-data-dir=C:\users\steamuser\AppData\Local\SayIntentionsAI\EBWebView".into(),
    ];
    assert_eq!(wine_processes::name(&by_dir), "sayintentions-webview2");
}

#[test]
fn interrupted_sayintentions_marker_blocks_game_launch_until_recovered() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    files::private_dir(&root.join("private")).unwrap();
    files::atomic_json(&root.join("private/runtime.json"), &json!({"market": "AT"})).unwrap();
    assert!(sayintentions::complete(root));

    files::atomic_json(
        &root.join(sayintentions::MARKER),
        &json!({
            "format": 1,
            "id": "0123456789abcdef0123456789abcdef",
            "state": "preparing",
        }),
    )
    .unwrap();
    assert!(!sayintentions::complete(root));
    assert!(supervisor::game_environment(root, Default::default()).is_err());

    files::atomic_json(
        &root.join(sayintentions::MARKER),
        &json!({
            "format": 1,
            "id": "0123456789abcdef0123456789abcdef",
            "state": "ready",
        }),
    )
    .unwrap();
    assert!(sayintentions::complete(root));
    assert!(supervisor::game_environment(root, Default::default()).is_ok());
}

#[test]
fn recover_restores_heavy_sim_packages_from_interrupted_commit() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let root = base.join("runtime");
    let prefix = root.join("local/msfs-prefix");
    let runner = base.join("runner");
    for name in ["wine", "wineserver"] {
        let bin = runner.join("files/bin").join(name);
        files::private_dir(bin.parent().unwrap()).unwrap();
        files::atomic(&bin, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    }
    files::private_dir(&root.join("tools")).unwrap();
    files::atomic(&root.join("tools/play-msfs.sh"), b"#!/bin/sh\n").unwrap();
    files::private_dir(&root.join("private")).unwrap();
    files::private_dir(&prefix.join("drive_c/windows/system32")).unwrap();
    files::atomic(&prefix.join("system.reg"), b"original-reg").unwrap();
    symlink(&runner, root.join("runner")).unwrap();

    let msfs =
        prefix.join("drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024");
    fs::create_dir_all(msfs.join("Packages/Community/my-scenery")).unwrap();
    fs::write(
        msfs.join("Packages/Community/my-scenery/layout.json"),
        vec![9u8; 65_536],
    )
    .unwrap();
    fs::write(msfs.join("RollingCache.ccc"), vec![4u8; 65_536]).unwrap();

    let cancel = AtomicBool::new(false);
    let heavy = tx::heavy_sim_paths(&prefix).unwrap();
    assert_eq!(heavy.len(), 2);
    let full_size = tx::prefix_size(&prefix, &cancel).unwrap();
    let trimmed = tx::staging_bytes(&prefix, &root.join("local"), 1024, &heavy, &cancel).unwrap();
    assert!(trimmed < full_size);

    let id = "abcdef0123456789abcdef0123456789";
    let staged = root.join(format!("local/.sayintentions-prefix-{id}"));
    let backup = root.join(format!("local/msfs-prefix.before-sayintentions-{id}"));
    tx::copy_tree_excluding(&prefix, &staged, &heavy, &cancel).unwrap();
    assert!(!tx::has_heavy_paths(&staged, &heavy));

    // Simulate crash right after moving heavy paths into staged and publishing prefix -> backup.
    files::atomic_json(
        &root.join(sayintentions::MARKER),
        &json!({
            "format": 1,
            "id": id,
            "state": "committing",
            "heavy_paths": tx::encode_heavy_paths(&heavy).unwrap(),
            "prior": null,
        }),
    )
    .unwrap();
    tx::move_heavy_paths(&prefix, &staged, &heavy).unwrap();
    tx::publish(&prefix, &backup).unwrap();
    assert!(!prefix.exists());
    assert!(tx::has_heavy_paths(&staged, &heavy));
    assert!(!tx::has_heavy_paths(&backup, &heavy));

    let app = Launcher::new(base.join("state"), Some(root.to_str().unwrap())).unwrap();
    let ctx = app.reserve("sayintentions", "recover", false).unwrap();
    sayintentions::recover(&ctx).unwrap();

    assert!(prefix.exists());
    assert!(!staged.exists());
    assert!(!backup.exists());
    assert!(sayintentions::complete(&root));
    assert_eq!(
        fs::read(prefix.join(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/Packages/Community/my-scenery/layout.json"
        ))
        .unwrap()
        .len(),
        65_536
    );
    assert_eq!(
        fs::read(prefix.join(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/RollingCache.ccc"
        ))
        .unwrap()
        .len(),
        65_536
    );
}
