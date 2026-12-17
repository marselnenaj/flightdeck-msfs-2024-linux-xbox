use super::*;

fn snapshot(root: &str) -> Snapshot {
    Snapshot::from([
        (
            "status",
            json!({
                "runtime":{"path":root,"configured":true,"ready":true,"game_id":"msfs2024"},
                "game":{"state":"stopped","can_start":true},
                "setup":{"busy":false},"cloud":{"state":"idle"}
            }),
        ),
        ("setup", json!({})),
    ])
}

fn app() -> App {
    let mut app = App::new(Edition::Msfs2024);
    // Tasks remain unpolled: these tests exercise message ordering without
    // opening a socket, checking GitHub or launching a simulator.
    app.client = Some(Client::new(9, "a".repeat(32)).expect("synthetic client"));
    let _ = app.update(Message::Loaded(0, Ok(snapshot("/synthetic/2024"))));
    app
}

#[test]
fn background_check_does_not_block_actions_or_lose_completion_after_generation_change() {
    let mut app = app();
    assert!(!app.pending);
    assert_eq!(app.startup_inflight, Some(1));
    assert!(app.request(&Action::Launch).is_some());
    let _ = app.update(Message::Loaded(0, Ok(snapshot("/synthetic/2024"))));
    assert_eq!(
        app.startup_sequence, 1,
        "polls must not duplicate an active check"
    );
    let _ = app.update(Message::Action(Action::Select(Edition::Msfs2020)));
    assert!(app.pending);
    assert_eq!(app.generation, 1);
    let _ = app.update(Message::StartupCompleted(
        1,
        "/synthetic/2024".into(),
        Ok(json!({"ok":true})),
    ));
    assert_eq!(app.startup_inflight, None);
    assert!(
        app.pending,
        "background completion must not complete the user's action"
    );
    assert_eq!(app.generation, 1);
}

#[test]
fn switched_runtime_ignores_old_completion_without_clearing_its_new_check() {
    let mut app = app();
    let _ = app.update(Message::Loaded(0, Ok(snapshot("/synthetic/2020"))));
    assert_eq!(app.startup_inflight, Some(2));
    let _ = app.update(Message::StartupCompleted(
        1,
        "/synthetic/2024".into(),
        Err("old runtime".into()),
    ));
    assert_eq!(app.startup_inflight, Some(2));
    assert!(!app.startup_retry);
    let _ = app.update(Message::StartupCompleted(
        2,
        "/synthetic/2020".into(),
        Ok(json!({"ok":true})),
    ));
    assert_eq!(app.startup_inflight, None);
    assert_eq!(app.runtime(), "/synthetic/2020");
}

#[test]
fn deferred_and_unreachable_checks_retry_with_a_bound_and_successes_periodically() {
    for result in [
        Ok(json!({"ok":true,"deferred":true})),
        Err("offline".into()),
        Ok(json!({"ok":true})),
    ] {
        let mut app = app();
        let retry = result
            .as_ref()
            .map_or(true, |value| value["deferred"] == true);
        let attempt = app.startup_attempt.expect("attempt recorded");
        let _ = app.update(Message::StartupCompleted(
            1,
            "/synthetic/2024".into(),
            result,
        ));
        let seconds = if retry { 30 } else { 300 };
        assert!(!app.startup_due(attempt + Duration::from_secs(seconds - 1)));
        assert!(app.startup_due(attempt + Duration::from_secs(seconds)));
        app.startup_attempt = Some(std::time::Instant::now() - Duration::from_secs(seconds));
        app.online = false;
        assert!(
            app.request(&Action::Startup).is_none(),
            "offline polling must not queue checks"
        );
        app.online = true;
        let _ = app.update(Message::Action(Action::Startup));
        assert_eq!(app.startup_inflight, Some(2));
        assert!(!app.pending);
    }
}
