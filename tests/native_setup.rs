// SPDX-License-Identifier: MIT
#![allow(clippy::unwrap_used)]
use flightdeck::{backend::Launcher, bootstrap, files, game_package, games::Game, runtime, setup};
use serde_json::json;
use std::{fs, os::unix::fs::symlink, path::Path};
fn write(path: &Path, data: &[u8]) {
    files::private_dir(path.parent().unwrap()).unwrap();
    files::atomic(path, data).unwrap();
}
fn config(store: &str) -> String {
    format!(
        r#"<Game><Identity Name="Flightdeck.Synthetic" Publisher="CN=Test &amp; Test" Version="1.2.3.4"/><Executable Name="FlightSimulator2024.exe"/><StoreId>{store}</StoreId></Game>"#
    )
}
#[test]
fn utf16_and_namespaced_packages_have_the_same_identity() {
    let xml = config(Game::Msfs2024.store_id());
    let first = game_package::parse(xml.as_bytes()).unwrap();
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(
        first.identity,
        game_package::parse(&utf16).unwrap().identity
    );
    assert_eq!(first.identity.unwrap().publisher, "CN=Test & Test");
    let namespaced = xml
        .replace("<Game>", "<g:Game xmlns:g=\"urn:test\">")
        .replace("</Game>", "</g:Game>");
    assert_eq!(
        game_package::parse(namespaced.as_bytes()).unwrap().store_id,
        Game::Msfs2024.store_id()
    );
}
#[test]
fn ambiguous_and_entity_declared_packages_fail() {
    let xml = config(Game::Msfs2024.store_id());
    for bad in [
        format!("<!DOCTYPE Game [<!ENTITY e 'x'>]>{xml}"),
        xml.replace("</Game>", "<StoreId>different</StoreId></Game>"),
        xml.replace("</Game>", "<Identity Name=\"duplicate\"/></Game>"),
        xml.replace("</Game>", "</Other>"),
    ] {
        assert!(game_package::parse(bad.as_bytes()).is_err(), "{bad}");
    }
    assert!(game_package::version("1.2.65536.0").is_err());
    assert!(game_package::version("1.2.3").is_err());
}
#[test]
fn incomplete_or_wrong_game_download_is_rejected() {
    let temp = tempfile::tempdir().unwrap();
    write(
        &temp.path().join("MicrosoftGame.Config"),
        config(Game::Msfs2024.store_id()).as_bytes(),
    );
    write(
        &temp.path().join("FlightSimulator2024.exe"),
        b"encrypted bytes",
    );
    write(&temp.path().join(".xodus-streaming.msixvc"), b"complete");
    game_package::validate_download(temp.path(), Game::Msfs2024).unwrap();
    assert!(game_package::validate_download(temp.path(), Game::Msfs2020).is_err());
    write(&temp.path().join(".xodus-streaming-tmp.msixvc"), b"partial");
    assert!(game_package::validate_download(temp.path(), Game::Msfs2024).is_err());
}
#[test]
fn prepare_copies_profile_and_relocates_internal_links_without_touching_source() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let prefix = base.join("input-prefix");
    let runner = base.join("runner");
    let artifacts = base.join("artifacts");
    let game = base.join("game");
    files::private_dir(&game).unwrap();
    write(
        &prefix.join("drive_c/windows/system32/keep.dll"),
        b"original",
    );
    write(&prefix.join("system.reg"), b"registry");
    write(&prefix.join("user.reg"), b"user registry");
    files::private_dir(&prefix.join("dosdevices")).unwrap();
    symlink(prefix.join("drive_c"), prefix.join("dosdevices/c:")).unwrap();
    write(
        &runner.join("files/lib/wine/x86_64-windows/xgameruntime.dll"),
        b"original runtime",
    );
    let mut hashes = json!({});
    let spec = json!({"features":["connected-storage-read-v1"],"files":flightdeck::resources::json("compat/bootstrap.lock.json").unwrap()["native"]["files"]});
    for name in bootstrap::artifact_names(&spec).unwrap() {
        let data = format!("synthetic {name}");
        write(&artifacts.join(name), data.as_bytes());
        hashes[name] = json!(files::sha256(data.as_bytes()));
    }
    let destination = base.join("new-runtime");
    let app = Launcher::new(base.join("state"), None).unwrap();
    let ctx = app.reserve("setup", "prepare", false).unwrap();
    let plan = json!({"mode":"prepare","game_id":"msfs2024","market":"AT","local_saves":true,"destination_path":destination,"prefix_path":prefix,"runner_path":runner,"game_path":game,"artifacts_path":artifacts,"original_hash":files::sha256(b"original runtime"),"manifest":{"format":1,"features":["connected-storage-read-v1"],"files":hashes}});
    setup::prepare(&plan, &ctx, None).unwrap();
    assert_eq!(
        destination
            .join("local/msfs-prefix/dosdevices/c:")
            .canonicalize()
            .unwrap(),
        destination.join("local/msfs-prefix/drive_c")
    );
    write(
        &destination.join("local/msfs-prefix/dosdevices/c:/windows/system32/keep.dll"),
        b"trial only",
    );
    assert_eq!(
        fs::read(prefix.join("drive_c/windows/system32/keep.dll")).unwrap(),
        b"original"
    );
    assert!(destination.join("private/local-saves.enabled").exists());
    assert!(setup::prepare(&plan, &ctx, None).is_err());
}
#[test]
fn ready_cancellation_and_shutdown_release_the_setup_reservation() {
    let temp = tempfile::tempdir().unwrap();
    let app = Launcher::new(temp.path().join("state"), None).unwrap();
    let ctx = app.reserve("setup", "check", false).unwrap();
    app.finish(&ctx, Ok(json!({"state":"ready"})), true);
    app.cancel("setup", &ctx.id).unwrap();
    assert!(app.lock().active.is_none());
    let ctx = app.reserve("setup", "check", false).unwrap();
    app.finish(&ctx, Ok(json!({"state":"ready"})), true);
    app.close();
    assert!(app.lock().active.is_none());
}
#[test]
fn self_contained_install_relocates_game_runner_and_xdg_and_survives_move() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let work = base.join(format!(".flightdeck-install-{}", "a".repeat(32)));
    let prefix = work.join("prefix");
    let runner = work.join("proton-xodus-test");
    let artifacts = work.join("artifacts");
    let game = work.join("game");
    let xdg = work.join("xdg");
    write(
        &game.join("MicrosoftGame.Config"),
        config(Game::Msfs2024.store_id()).as_bytes(),
    );
    write(&game.join("FlightSimulator2024.exe"), b"synthetic game");
    write(&game.join(".xodus-streaming.msixvc"), b"complete");
    write(&xdg.join("token"), b"session");
    write(
        &prefix.join("drive_c/windows/system32/keep.dll"),
        b"original",
    );
    write(&prefix.join("system.reg"), b"registry");
    write(&prefix.join("user.reg"), b"user registry");
    write(
        &runner.join("files/lib/wine/x86_64-windows/xgameruntime.dll"),
        b"original runtime",
    );
    write(&runner.join("files/bin/wine"), b"#!/bin/sh\n");
    write(&runner.join("files/bin/wineserver"), b"#!/bin/sh\n");
    let mut hashes = json!({});
    let spec = json!({"features":["connected-storage-read-v1"],"files":flightdeck::resources::json("compat/bootstrap.lock.json").unwrap()["native"]["files"]});
    for name in bootstrap::artifact_names(&spec).unwrap() {
        let data = format!("synthetic {name}");
        write(&artifacts.join(name), data.as_bytes());
        hashes[name] = json!(files::sha256(data.as_bytes()));
    }
    let destination = base.join("msfs2024");
    let app = Launcher::new(base.join("state"), None).unwrap();
    let ctx = app.reserve("setup", "install", false).unwrap();
    let plan = json!({"mode":"prepare","game_id":"msfs2024","market":"AT","local_saves":true,"destination_path":destination,"prefix_path":prefix,"runner_path":runner,"game_path":game,"artifacts_path":artifacts,"original_hash":files::sha256(b"original runtime"),"manifest":{"format":1,"features":["connected-storage-read-v1"],"files":hashes}});
    setup::prepare_self_contained(&plan, &ctx, Some(&xdg), &work).unwrap();
    assert!(
        !work.exists(),
        "temporary install workspace should be removed"
    );
    assert_eq!(
        fs::read_link(destination.join("games/MSFS2024")).unwrap(),
        Path::new("../private/installed-game")
    );
    assert_eq!(
        fs::read_link(destination.join("runner")).unwrap(),
        Path::new("local/installed-runner/proton-xodus-test")
    );
    assert!(
        !fs::symlink_metadata(destination.join("private/xdg"))
            .unwrap()
            .is_symlink()
    );
    assert_eq!(
        fs::read(destination.join("private/xdg/token")).unwrap(),
        b"session"
    );
    assert!(
        destination
            .join("games/MSFS2024/FlightSimulator2024.exe")
            .is_file()
    );

    let moved = base.join("relocated-msfs2024");
    fs::rename(&destination, &moved).unwrap();
    assert!(
        moved
            .join("games/MSFS2024/FlightSimulator2024.exe")
            .is_file()
    );
    assert!(moved.join("runner/files/bin/wine").is_file());
    assert!(moved.join("private/xdg/token").is_file());
}
#[test]
fn heal_links_recovers_moved_workspace_backups_updates_and_edition_fallback() {
    use std::os::unix::fs::PermissionsExt;
    let make_game = |dir: &Path, version: &str, game_id: Game| {
        let exe = game_id.executable();
        let store = game_id.store_id();
        write(
            &dir.join("MicrosoftGame.Config"),
            format!(
                r#"<Game><Identity Name="Flightdeck.Synthetic" Publisher="CN=Test" Version="{version}"/><Executable Name="{exe}"/><StoreId>{store}</StoreId></Game>"#
            )
            .as_bytes(),
        );
        write(&dir.join(exe), b"synthetic exe");
    };
    let make_runtime = |root: &Path, game_id: Option<Game>| {
        write(&root.join("tools/play-msfs.sh"), b"#!/bin/sh\n");
        fs::set_permissions(
            root.join("tools/play-msfs.sh"),
            fs::Permissions::from_mode(0o700),
        )
        .unwrap();
        files::private_dir(&root.join("games")).unwrap();
        files::private_dir(&root.join("private")).unwrap();
        write(&root.join("local/msfs-prefix/system.reg"), b"reg");
        write(
            &root.join("local/msfs-prefix/drive_c/windows/system32/xgameruntime.dll"),
            b"dll",
        );
        if let Some(id) = game_id {
            files::atomic_json(
                &root.join("private/runtime.json"),
                &json!({"format":1,"game_id":id.id(),"market":"US"}),
            )
            .unwrap();
        }
    };

    // 1. Moved .flightdeck-install-<hex> sibling heals game, runner and xdg links.
    let t1 = tempfile::tempdir().unwrap();
    let root1 = t1.path().join("msfs2024");
    make_runtime(&root1, Some(Game::Msfs2024));
    let ws_name = format!(".flightdeck-install-{}", "1".repeat(32));
    let ws1 = t1.path().join(&ws_name);
    make_game(&ws1.join("game"), "1.2.3.4", Game::Msfs2024);
    write(&ws1.join("proton-xodus/files/bin/wine"), b"#!/bin/sh\n");
    write(
        &ws1.join("proton-xodus/files/bin/wineserver"),
        b"#!/bin/sh\n",
    );
    fs::set_permissions(
        ws1.join("proton-xodus/files/bin/wine"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    fs::set_permissions(
        ws1.join("proton-xodus/files/bin/wineserver"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    files::private_dir(&ws1.join("xdg")).unwrap();
    symlink(
        format!("/old-mount/{ws_name}/game"),
        root1.join("games/MSFS2024"),
    )
    .unwrap();
    symlink(
        format!("/old-mount/{ws_name}/proton-xodus"),
        root1.join("runner"),
    )
    .unwrap();
    symlink(
        format!("/old-mount/{ws_name}/xdg"),
        root1.join("private/xdg"),
    )
    .unwrap();
    assert!(!runtime::ready(&root1));
    assert!(runtime::heal_links(&root1));
    assert!(runtime::ready(&root1));
    assert!(root1.join("runner/files/bin/wine").is_file());
    assert!(root1.join("private/xdg").is_dir());

    // 2. Startup heals a dangling active link from a rollback backup in games/.
    let t2 = tempfile::tempdir().unwrap();
    let root2 = t2.path().join("msfs2024");
    make_runtime(&root2, Some(Game::Msfs2024));
    let backup_target = t2.path().join("kept-backup");
    make_game(&backup_target, "1.3.0.0", Game::Msfs2024);
    symlink(t2.path().join("deleted-game"), root2.join("games/MSFS2024")).unwrap();
    symlink(
        &backup_target,
        root2
            .join("games")
            .join(format!(".MSFS2024-before-{}", "b".repeat(32))),
    )
    .unwrap();
    let state2 = t2.path().join("state");
    files::private_dir(&state2).unwrap();
    files::atomic_json(
        &state2.join("config.json"),
        &json!({"schema":1,"runtime_path":root2,"runtimes":{"msfs2024":root2}}),
    )
    .unwrap();
    let _app = Launcher::new(state2, None).unwrap();
    assert!(runtime::ready(&root2));
    assert_eq!(
        root2.join("games/MSFS2024").canonicalize().unwrap(),
        backup_target.canonicalize().unwrap()
    );

    // 3. Internal private/game-updates/update-*/game heals a missing active link.
    let t3 = tempfile::tempdir().unwrap();
    let root3 = t3.path().join("msfs2024");
    make_runtime(&root3, Some(Game::Msfs2024));
    let updated = root3.join("private/game-updates/update-newer/game");
    make_game(&updated, "1.5.0.0", Game::Msfs2024);
    assert!(runtime::heal_links(&root3));
    assert!(runtime::ready(&root3));

    // 4. Missing runtime.json falls back to MSFS 2020 when only MSFS 2020 is present.
    let t4 = tempfile::tempdir().unwrap();
    let root4 = t4.path().join("msfs2020");
    make_runtime(&root4, None);
    let game2020 = t4.path().join("game2020");
    make_game(&game2020, "1.38.2.0", Game::Msfs2020);
    symlink(&game2020, root4.join("games/MSFS2020")).unwrap();
    assert_eq!(Game::for_runtime(&root4).unwrap(), Game::Msfs2020);
    assert!(runtime::ready(&root4));
}
