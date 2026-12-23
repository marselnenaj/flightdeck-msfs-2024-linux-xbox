// SPDX-License-Identifier: MIT
use super::handler::managed_release;
use super::*;

#[test]
fn callback_links_select_their_application_only() {
    assert_eq!(
        callback_app("navigraph-desktop://callback?code=1").ok(),
        Some(App::Hub)
    );
    assert_eq!(
        callback_app("Navigraph-Traffic-Desktop://signin#x").ok(),
        Some(App::Simlink)
    );
    for url in [
        "https://navigraph.com",
        "navigraph-desktop:",
        "navigraph-desktop://",
        "navigraph-desktop://a\nb",
        "file:///etc/passwd",
    ] {
        assert!(callback_app(url).is_err(), "{url}");
    }
}

#[test]
fn startup_entry_is_added_once_and_keeps_other_addons() {
    let raw = br#"<?xml version="1.0" encoding="Windows-1252"?>
<SimBase.Document Type="Launch" version="1,0">
  <Descr>Launch</Descr>
  <Filename>exe.xml</Filename>
  <Disabled>False</Disabled>
  <Launch.Addon><Name>FenixA320</Name><Disabled>False</Disabled><Path>C:\Program Files\FenixSim A320\deps\FenixBootstrapper.exe</Path></Launch.Addon>
  <Launch.Addon><Name>Old</Name><Path>"C:\Program Files\Navigraph\Simlink\NavigraphSimlink.exe"</Path></Launch.Addon>
  <Launch.Addon><Name>Duplicate</Name><Path>C:\x\navigraphsimlink.exe</Path></Launch.Addon>
</SimBase.Document>"#;
    let path = r"C:\Program Files\Navigraph\Simlink\NavigraphSimlink.exe";
    let bytes = startup_document(Some(raw), path, true).expect("updated");
    let tree = xml::parse(&bytes).expect("valid");
    let entries: Vec<_> = tree
        .items
        .iter()
        .filter_map(|v| match v {
            Item::Element(v) if v.named("Launch.Addon") => Some(v),
            _ => None,
        })
        .collect();
    assert_eq!(entries.len(), 2);
    assert!(
        entries[0]
            .child("Name")
            .is_some_and(|v| v.text() == "FenixA320")
    );
    assert!(is_simlink(entries[1]) && enabled(entries[1]));
    assert_eq!(
        entries[1].child("Path").map(Element::text).as_deref(),
        Some(path)
    );
    let disabled = startup_document(Some(&bytes), path, false).expect("disabled");
    let tree = xml::parse(&disabled).expect("valid");
    assert!(
        tree.items
            .iter()
            .any(|v| matches!(v, Item::Element(v) if is_simlink(v) && !enabled(v)))
    );
    let fresh = startup_document(None, path, true).expect("created");
    assert!(
        xml::parse(&fresh)
            .expect("valid")
            .items
            .iter()
            .any(|v| matches!(v, Item::Element(v) if is_simlink(v)))
    );
    assert!(startup_document(None, path, false).is_ok());
}

#[test]
fn disabled_startup_document_is_not_reenabled() {
    let raw = br#"<SimBase.Document Type="Launch" version="1,0"><Disabled>True</Disabled></SimBase.Document>"#;
    assert!(startup_document(Some(raw), r"C:\a\NavigraphSimlink.exe", true).is_err());
}

#[test]
fn governor_is_moved_aside_and_replaced_after_updates() {
    let root = tempfile::tempdir().expect("fixture");
    let bin = root.path().join("resources/assets/bin");
    fs::create_dir_all(&bin).expect("bin");
    fs::write(bin.join("procgov.exe"), b"old").expect("governor");
    assert!(disable_governor(root.path()).expect("disabled"));
    assert!(!governor_active(root.path()));
    assert!(!disable_governor(root.path()).expect("unchanged"));
    fs::write(bin.join("procgov.exe"), b"new").expect("updated governor");
    assert!(disable_governor(root.path()).expect("disabled again"));
    assert_eq!(
        fs::read(bin.join("procgov.exe.flightdeck-disabled")).expect("kept"),
        b"new"
    );
}

#[test]
fn hub_quits_with_its_window_and_keeps_other_settings() {
    let root = tempfile::tempdir().expect("fixture");
    let user = root.path().join("users/steamuser");
    let directory = user.join(HUB_DIR);
    fs::create_dir_all(&directory).expect("hub");
    prefer_foreground(&directory).expect("created");
    let path = user.join("AppData/Roaming/navigraph-hub/config.json");
    let value: Value = files::json(&path, 4096).expect("config");
    assert_eq!(value, json!({"runInBackground":false,"autoLaunch":false}));
    fs::write(&path, br#"{"runInBackground":true,"language":"de"}"#).expect("changed");
    prefer_foreground(&directory).expect("updated");
    let value: Value = files::json(&path, 4096).expect("config");
    assert_eq!(value["language"], "de");
    assert_eq!(value["runInBackground"], false);
    fs::write(&path, b"[]").expect("invalid");
    assert!(prefer_foreground(&directory).is_err());
}

#[test]
fn simlink_sign_in_and_login_start_come_from_its_settings() {
    let settings = "[simlink]\r\nautocheck_update=1\r\nautostart_app=1\r\n\r\n[user]\r\nrefresh_token=abc\r\nautostart_app=1\r\n";
    assert_eq!(ini_value(settings, "user", "refresh_token"), Some("abc"));
    assert_eq!(ini_value(settings, "simlink", "refresh_token"), None);
    let changed = without_login_start(settings).expect("changed");
    assert_eq!(
        changed,
        "[simlink]\r\nautocheck_update=1\r\nautostart_app=0\r\n\r\n[user]\r\nrefresh_token=abc\r\nautostart_app=1\r\n"
    );
    assert_eq!(without_login_start(&changed), None);
    let root = tempfile::tempdir().expect("fixture");
    let prefix = root.path();
    let path = prefix
        .join("drive_c/users/steamuser")
        .join(SIMLINK_SETTINGS);
    fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    fs::write(&path, "[user]\nrefresh_token=\n").expect("settings");
    assert!(!simlink_signed_in(prefix).expect("empty token"));
    fs::write(&path, settings).expect("settings");
    assert!(simlink_signed_in(prefix).expect("token"));
    simlink_without_login_start(prefix).expect("login start");
    assert_eq!(fs::read_to_string(&path).expect("settings"), changed);
}
#[test]
fn hub_installs_only_from_its_own_installer() {
    let root = tempfile::tempdir().expect("fixture");
    let select = |name: &str, app| {
        let path = root.path().join(name);
        fs::write(&path, b"MZ").expect("installer");
        installer_path(&json!({ "installer_path": path }), app).is_ok()
    };
    assert!(select("Navigraph Hub 1.2.25.exe", App::Hub));
    assert!(select("navigraph-hub-setup.EXE", App::Hub));
    assert!(!select("Navigraph+Simlink.exe", App::Hub));
    assert!(!select("setup.exe", App::Hub));
    assert!(!select("Navigraph Hub.msi", App::Hub));
    assert!(select("Navigraph+Simlink.exe", App::Simlink));
    assert!(!select("Navigraph Hub 1.2.25.exe", App::Simlink));
    assert!(!select("setup.exe", App::Simlink));
    assert!(
        !installer_path(
            &json!({"installer_path":"relative/Navigraph Hub.exe"}),
            App::Hub
        )
        .is_ok()
    );
}
#[test]
fn only_a_managed_release_hands_links_to_its_wrapper() {
    let wrapper = "exec '/data/releases/abc/bin/flightdeck' --managed-root '/data' \"$@\"\n";
    let release = Path::new("/data/releases/abc/bin/flightdeck");
    assert!(managed_release(release, Some(wrapper)));
    assert!(!managed_release(release, None));
    assert!(!managed_release(
        Path::new("/other/releases/abc/bin/flightdeck"),
        Some(wrapper)
    ));
    assert!(!managed_release(
        Path::new("/work/target/debug/flightdeck-rust"),
        Some(wrapper)
    ));
}
#[test]
fn handler_entry_quotes_paths_and_lists_both_schemes() {
    let bytes =
        handler_bytes(Path::new("/opt/flight deck/$bin"), Path::new("/state")).expect("entry");
    let text = String::from_utf8(bytes).expect("utf-8");
    assert!(
        text.contains(r#"Exec="/opt/flight deck/\\$bin" --state-dir "/state" navigraph-url -- %u"#)
    );
    assert!(text.contains(
        "MimeType=x-scheme-handler/navigraph-desktop;x-scheme-handler/navigraph-traffic-desktop;"
    ));
    assert!(callback_app("navigraph-desktop://auth?code=ok").is_ok());
    assert!(callback_app("navigraph-desktop://auth?code=bad value").is_err());
    assert!(callback_app("navigraph-desktop://auth?code=bad\"quote").is_err());
    assert!(callback_app("https://example.com").is_err());
}
