//! SayIntentions.AI controls stay bound to the current profile and render in both languages.
mod common;
use flightdeck_ui::{Action, Disclosure, Language, Message, Page, settings};
use iced::Size;
use serde_json::json;

fn fixture(language: Language, prepared: bool, client: bool) -> flightdeck_ui::App {
    let mut app = common::localized_fixture(language);
    app.page = Page::Mods;
    app.snapshot.insert(
        "sayintentions",
        json!({
            "state": "available",
            "runtime_path": "/synthetic/msfs2024",
            "profile_token": "tok-1",
            "prepared": prepared,
            "hub_installed": prepared,
            "client_installed": client,
            "dotnet_ready": prepared,
            "vc_runtime_ready": prepared,
            "webview2_ready": prepared,
            "settings_found": prepared,
            "startup": false,
            "community_packages": [],
            "can_recover": false,
            "can_change": true,
            "can_open_client": client,
            "can_stop": false,
            "idle": true,
            "game_running": false,
            "running": false,
        }),
    );
    let _ = app.update(Message::Toggle(Disclosure::SayIntentions));
    app
}

#[test]
fn actions_stay_bound_to_current_profile_and_state() {
    let mut app = fixture(Language::En, false, false);
    let req = app
        .request(&Action::SayIntentions("prepare"))
        .expect("prepare enabled when idle");
    assert_eq!(req.body["runtime_path"], "/synthetic/msfs2024");
    assert_eq!(req.body["profile_token"], "tok-1");
    assert!(app.request(&Action::SayIntentions("open")).is_none());
    assert!(app.request(&Action::SayIntentions("open-client")).is_none());

    app.snapshot
        .get_mut("sayintentions")
        .expect("sayintentions")["runtime_path"] = json!("/other/profile");
    assert!(app.request(&Action::SayIntentions("prepare")).is_none());

    let mut interrupted = fixture(Language::En, false, false);
    interrupted
        .snapshot
        .get_mut("sayintentions")
        .expect("sayintentions")["state"] = json!("interrupted");
    interrupted
        .snapshot
        .get_mut("sayintentions")
        .expect("sayintentions")["can_recover"] = json!(true);
    assert!(
        interrupted
            .request(&Action::SayIntentions("recover"))
            .is_some()
    );
    assert!(
        interrupted
            .request(&Action::SayIntentions("prepare"))
            .is_none()
    );
}

#[test]
fn renders_prepare_and_open_actions_in_both_languages() -> Result<(), Box<dyn std::error::Error>> {
    for language in [Language::De, Language::En] {
        let app = fixture(language, false, false);
        let mut ui =
            iced_test::Simulator::with_size(settings(), Size::new(1280.0, 1500.0), app.view());
        ui.click(if language == Language::De {
            "SayIntentions.AI vorbereiten"
        } else {
            "Prepare SayIntentions.AI"
        })?;
        assert!(matches!(
            ui.into_messages().next(),
            Some(Message::Action(Action::SayIntentions("prepare")))
        ));

        let ready = fixture(language, true, true);
        let mut ui =
            iced_test::Simulator::with_size(settings(), Size::new(1280.0, 1500.0), ready.view());
        ui.click(if language == Language::De {
            "SayIntentions.AI öffnen"
        } else {
            "Open SayIntentions.AI"
        })?;
        assert!(matches!(
            ui.into_messages().next(),
            Some(Message::Action(Action::SayIntentions("open-client")))
        ));
    }
    Ok(())
}

#[test]
fn open_client_and_stop_work_while_msfs_is_running_and_autostart_toggles()
-> Result<(), Box<dyn std::error::Error>> {
    for language in [Language::De, Language::En] {
        let mut live = fixture(language, true, true);
        live.snapshot.get_mut("status").expect("status")["game"]["state"] = json!("external");
        let si = live
            .snapshot
            .get_mut("sayintentions")
            .expect("sayintentions");
        si["can_change"] = json!(false);
        si["idle"] = json!(false);
        si["game_running"] = json!(true);
        si["can_open_client"] = json!(true);

        assert!(live.request(&Action::SayIntentions("prepare")).is_none());
        assert!(
            live.request(&Action::SayIntentions("startup-enable"))
                .is_none()
        );
        let req = live
            .request(&Action::SayIntentions("open-client"))
            .expect("open-client stays enabled while MSFS is running");
        assert_eq!(req.path, "sayintentions/open-client");

        let mut ui =
            iced_test::Simulator::with_size(settings(), Size::new(1280.0, 1500.0), live.view());
        ui.click(if language == Language::De {
            "SayIntentions.AI öffnen"
        } else {
            "Open SayIntentions.AI"
        })?;
        assert!(matches!(
            ui.into_messages().next(),
            Some(Message::Action(Action::SayIntentions("open-client")))
        ));

        let si = live
            .snapshot
            .get_mut("sayintentions")
            .expect("sayintentions");
        si["running"] = json!(true);
        si["can_open_client"] = json!(false);
        si["can_stop"] = json!(true);
        assert!(
            live.request(&Action::SayIntentions("open-client"))
                .is_none()
        );
        assert_eq!(
            live.request(&Action::SayIntentions("stop"))
                .expect("stop works while MSFS is running")
                .path,
            "sayintentions/stop"
        );

        let idle_app = fixture(language, true, true);
        assert_eq!(
            idle_app
                .request(&Action::SayIntentions("startup-enable"))
                .expect("startup-enable available when idle")
                .path,
            "sayintentions/startup-enable"
        );
        assert!(
            idle_app
                .request(&Action::SayIntentions("startup-disable"))
                .is_none()
        );
    }
    Ok(())
}
