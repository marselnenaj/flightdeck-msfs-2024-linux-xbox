// SPDX-License-Identifier: MIT
//! SayIntentions.AI process classification, interrupted-setup gating and profile fencing.
#![allow(clippy::unwrap_used)]
use flightdeck::{files, sayintentions, supervisor, wine_processes};
use serde_json::json;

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
