// SPDX-License-Identifier: MIT
mod common;
use flightdeck_ui::{Action, Disclosure, Language, Message, Page, settings};
use iced::Size;
use serde_json::json;

/// As long as the real one, for the screenshots.
const ACCESS_COMMAND: &str = r#"echo 'SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="572c|573[2-9a-e]", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-flightdeck-flitesim.rules >/dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change"#;

fn fixture(language: Language) -> flightdeck_ui::App {
    let mut app = common::localized_fixture(language);
    app.page = Page::Mods;
    app.snapshot.insert("ffbtools", json!({"state":"available","runtime_path":"/synthetic/msfs2024","profile_token":"selected-profile","installed":true,"hid_fix":"ready","payload_available":true,"startup":false,"idle":true,"can_change":true,"device_access":{"state":"ready","devices":[{"vendor":"0483","product":"572C","read_write":true}]},"winebus":{"state":"ready"}}));
    let _ = app.update(Message::Toggle(Disclosure::Ffbtools));
    app
}

#[test]
fn actions_bind_the_current_profile_and_require_idle() {
    let mut app = fixture(Language::En);
    let request = app.request(&Action::Ffbtools("open")).expect("ready");
    assert_eq!(request.body["runtime_path"], "/synthetic/msfs2024");
    assert_eq!(request.body["profile_token"], "selected-profile");
    assert!(app.request(&Action::Ffbtools("install")).is_none());
    assert!(app.request(&Action::Ffbtools("configure-hid")).is_none());
    app.snapshot.get_mut("ffbtools").expect("fixture")["can_change"] = json!(false);
    for operation in ["open", "startup-enable", "startup-disable", "stop"] {
        assert!(app.request(&Action::Ffbtools(operation)).is_none());
    }
}

#[test]
fn builds_without_the_hid_payload_cannot_install_or_repair() {
    let mut app = fixture(Language::En);
    let data = app.snapshot.get_mut("ffbtools").expect("fixture");
    data["payload_available"] = json!(false);
    data["hid_fix"] = json!("required");
    assert!(app.request(&Action::Ffbtools("configure-hid")).is_none());
    app.snapshot.get_mut("ffbtools").expect("fixture")["installed"] = json!(false);
    assert!(app.request(&Action::Ffbtools("install")).is_none());
}

#[test]
fn card_offers_the_next_step_in_both_languages() -> Result<(), Box<dyn std::error::Error>> {
    for (language, install, hid, open, denied) in [
        (
            Language::De,
            "FFBTools installieren",
            "HID-Zugriff einrichten",
            "FFBTools öffnen",
            "Linux verweigert den Zugriff auf dein FliteSim-Gerät. Führe diesen Befehl einmal in einem Terminal aus. Er fragt nach deinem Administratorpasswort und gibt nur FliteSim-Geräte frei. Bleibt dieser Hinweis danach stehen, verbinde das Gerät neu.",
        ),
        (
            Language::En,
            "Install FFBTools",
            "Configure HID access",
            "Open FFBTools",
            "Linux denies access to your FliteSim device. Run this command once in a terminal. It asks for your administrator password and allows access to FliteSim devices only. If this message stays, reconnect the device.",
        ),
    ] {
        for (installed, fix, winebus, label, operation) in [
            (false, "missing", "required", install, "install"),
            (true, "ready", "required", hid, "configure-hid"),
            (true, "required", "ready", hid, "configure-hid"),
            (true, "ready", "ready", open, "open"),
            // An unknown vendor DLL is never changed and must not block the app.
            (true, "unsupported", "required", open, "open"),
        ] {
            let mut app = fixture(language);
            let data = app.snapshot.get_mut("ffbtools").expect("fixture");
            data["installed"] = json!(installed);
            data["hid_fix"] = json!(fix);
            data["winebus"]["state"] = json!(winebus);
            data["device_access"]["state"] = json!("permission_required");
            let mut ui =
                iced_test::Simulator::with_size(settings(), Size::new(1280.0, 2400.0), app.view());
            ui.find(denied)?;
            ui.click(label)?;
            assert!(matches!(
                ui.into_messages().next(),
                Some(Message::Action(Action::Ffbtools(op))) if op == operation
            ));
        }
    }
    Ok(())
}

#[test]
fn the_access_command_can_be_copied_only_while_linux_denies_access()
-> Result<(), Box<dyn std::error::Error>> {
    for (language, copy, copied, hid) in [
        (
            Language::De,
            "Befehl kopieren",
            "In die Zwischenablage kopiert.",
            "HID-Zugriff",
        ),
        (
            Language::En,
            "Copy command",
            "Copied to clipboard.",
            "HID access",
        ),
    ] {
        let mut app = fixture(language);
        let view = Size::new(1280.0, 2400.0);
        assert!(
            iced_test::Simulator::with_size(settings(), view, app.view())
                .find(copy)
                .is_err()
        );
        iced_test::Simulator::with_size(settings(), view, app.view())
            .find(format!("✓ {hid}").as_str())?;
        let access = &mut app.snapshot.get_mut("ffbtools").expect("fixture")["device_access"];
        access["state"] = json!("permission_required");
        access["udev_command"] = json!("synthetic command");
        let mut ui = iced_test::Simulator::with_size(settings(), view, app.view());
        ui.find("synthetic command")?;
        ui.find(format!("– {hid}").as_str())?;
        ui.click(copy)?;
        let message = ui.into_messages().next().expect("message");
        assert!(matches!(message, Message::CopyFfbtoolsAccess));
        let _ = app.update(message);
        assert_eq!(app.notice.as_deref(), Some(copied));
    }
    Ok(())
}

#[test]
#[ignore = "writes FFBTools screenshots with the production software renderer"]
fn capture_ffbtools() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../build/native-ui");
    std::fs::create_dir_all(&directory)?;
    for (language, code) in [(Language::De, "de"), (Language::En, "en")] {
        for (width, state) in [
            (750, "ready"),
            (1280, "ready"),
            (750, "denied"),
            (1280, "denied"),
        ] {
            let app = iced::application(
                move || {
                    let mut app = fixture(language);
                    if state == "denied" {
                        let data = app.snapshot.get_mut("ffbtools").expect("fixture");
                        data["device_access"]["state"] = json!("permission_required");
                        data["device_access"]["udev_command"] = json!(ACCESS_COMMAND);
                    }
                    app
                },
                |_: &mut flightdeck_ui::App, _: Message| iced::Task::none(),
                flightdeck_ui::App::view,
            )
            .settings(settings())
            .theme(|_: &flightdeck_ui::App| flightdeck_ui::theme());
            let shot = iced_test::screenshot(
                &app,
                &flightdeck_ui::theme(),
                Size::new(width as f32, 1400.0),
                1.0,
                std::time::Duration::from_millis(80),
            );
            image::save_buffer(
                directory.join(format!("ffbtools-{state}-{code}-{width}.png")),
                &shot.rgba,
                width,
                1400,
                image::ColorType::Rgba8,
            )?;
        }
    }
    Ok(())
}
