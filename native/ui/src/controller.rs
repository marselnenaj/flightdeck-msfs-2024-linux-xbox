use crate::*;
use serde_json::json;
use std::time::Duration;

impl App {
    pub fn poll_interval(&self) -> Duration {
        let game_state = self.status()["game"]["state"].as_str().unwrap_or("stopped");
        let game_running = matches!(game_state, "running" | "external");
        let game_transition = matches!(game_state, "starting" | "stopping");
        let cloud_syncing = self.status()["cloud"]["state"] == "syncing";
        // An active Xbox cloud-auto session holds setup.busy for the whole
        // flight; only treat it as fast-polling while starting/stopping/syncing.
        let reserved_for_poll = self.reserved()
            && !(game_running && !cloud_syncing && yes(&self.status()["setup"], "game_session"));
        let busy = !self.online
            || self.pending
            || reserved_for_poll
            || game_transition
            || cloud_syncing
            || model::active(&self.data("launcher-update")["job"]);
        if busy {
            Duration::from_secs(2)
        } else if game_running && !self.focused {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(10)
        }
    }
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            iced::time::every(self.poll_interval()).map(|_| Message::Tick),
            iced::event::listen_with(|event, _, _| {
                if matches!(event, iced::Event::Window(iced::window::Event::Focused)) {
                    return Some(Message::WindowFocus(true));
                }
                if matches!(event, iced::Event::Window(iced::window::Event::Unfocused)) {
                    return Some(Message::WindowFocus(false));
                }
                let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
                    key, modifiers, ..
                }) = event
                else {
                    return None;
                };
                match key {
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape) => {
                        Some(Message::CancelConfirm)
                    }
                    iced::keyboard::Key::Named(iced::keyboard::key::Named::Tab) => {
                        Some(Message::Focus(modifiers.shift()))
                    }
                    _ => None,
                }
            }),
        ])
    }
    pub(crate) fn refresh(&mut self) -> Task<Message> {
        self.refresh_inner(false)
    }
    fn refresh_inner(&mut self, reset_scroll: bool) -> Task<Message> {
        let scroll = || {
            iced::widget::operation::scroll_to(
                iced::widget::Id::new("main-scroll"),
                scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
            )
        };
        if self.polling || self.pending || self.restarting {
            return if reset_scroll { scroll() } else { Task::none() };
        }
        if self.reconnect
            && let Some(connector) = self.connector.clone()
        {
            self.polling = true;
            let generation = self.generation;
            let reconnect = Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || connector())
                        .await
                        .map_err(|_| "Local reconnect interrupted".to_string())?
                },
                move |result| Message::Reconnected(generation, result),
            );
            return if reset_scroll {
                Task::batch([scroll(), reconnect])
            } else {
                reconnect
            };
        }
        let Some(client) = self.client.clone() else {
            return if reset_scroll { scroll() } else { Task::none() };
        };
        self.polling = true;
        let generation = self.generation;
        let language = self.language.code();
        let game_running = matches!(
            self.status()["game"]["state"].as_str(),
            Some("running" | "external")
        );
        let unfocused_flight = game_running
            && !self.focused
            && self.snapshot.contains_key("status")
            && (!self.reserved() || yes(&self.status()["setup"], "game_session"))
            && !model::active(&self.data("launcher-update")["job"]);
        let heavy = !game_running
            && (self.poll_interval() >= Duration::from_secs(10)
                || self.poll_count.is_multiple_of(5));
        self.poll_count = self.poll_count.wrapping_add(1);
        let mut keys = if unfocused_flight {
            Vec::new()
        } else {
            vec!["setup", "launcher-update", "installations"]
        };
        if !unfocused_flight {
            match self.page {
                Page::Overview => {
                    keys.push("fenix");
                    if !game_running || !self.snapshot.contains_key("game-update") {
                        keys.push("game-update");
                    }
                }
                Page::Setup => {
                    keys.extend(["proton", "maintenance"]);
                    if self.is_steam() {
                        keys.push("fenix");
                    }
                    for key in ["proton/discover", "setup/discover"] {
                        if !self.discoveries.contains_key(key) {
                            keys.push(key);
                        }
                    }
                }
                Page::Updates => keys.extend(["game-update", "fenix"]),
                Page::Saves => keys.push("cloud-saves"),
                Page::Mods => {
                    keys.extend([
                        "fenix",
                        "gsx",
                        "navigraph",
                        "orbx",
                        "mobiflight",
                        "ffbtools",
                        "sayintentions",
                    ]);
                    if heavy
                        || !self.snapshot.contains_key("mods")
                        || model::active(&self.data("mods")["job"])
                        || self.data("mods")["job"]["state"] == "ready"
                    {
                        keys.push("mods");
                    }
                }
                Page::Credits => {}
                Page::Diagnostics => {
                    keys.push("store-check");
                    if self.is_steam() {
                        keys.push("fenix");
                    }
                    if heavy || !self.snapshot.contains_key("diagnostics") {
                        keys.extend(["diagnostics", "problem-reports"]);
                    }
                }
            }
        }
        let poll = Task::perform(
            async move { client.poll(language, keys).await },
            move |result| Message::Loaded(generation, result),
        );
        let combined = if reset_scroll {
            Task::batch([scroll(), poll])
        } else {
            poll
        };
        let (task, handle) = combined.abortable();
        self.poll_task = Some(handle.abort_on_drop());
        task
    }
    fn submit(&mut self, action: Action, request: client::Request) -> Task<Message> {
        let Some(client) = self.client.clone() else {
            return Task::none();
        };
        self.pending = true;
        self.pending_action = Some(action.clone());
        self.confirmation = None;
        self.generation += 1;
        self.polling = false;
        self.poll_task = None;
        let generation = self.generation;
        let language = self.language.code();
        Task::perform(
            async move { client.post(&request, language).await },
            move |result| Message::Completed(generation, action.clone(), result),
        )
    }
    fn reset_startup_check(&mut self) {
        self.startup_checked = false;
        self.startup_attempt = None;
        self.startup_inflight = None;
        self.startup_retry = false;
    }
    pub(crate) fn startup_due(&self, now: std::time::Instant) -> bool {
        let game_active = matches!(
            self.status()["game"]["state"].as_str(),
            Some("running" | "external" | "starting" | "stopping")
        );
        !self.restarting
            && !game_active
            && self.startup_inflight.is_none()
            && (!self.startup_checked
                || self.startup_attempt.is_some_and(|attempt| {
                    now.saturating_duration_since(attempt)
                        >= Duration::from_secs(if self.startup_retry { 30 } else { 300 })
                }))
    }
    fn check_startup(&mut self) -> Task<Message> {
        let Some(request) = self.request(&Action::Startup) else {
            return Task::none();
        };
        let Some(client) = self.client.clone() else {
            return Task::none();
        };
        self.startup_sequence = self.startup_sequence.wrapping_add(1);
        let sequence = self.startup_sequence;
        self.startup_inflight = Some(sequence);
        self.startup_checked = true;
        self.startup_attempt = Some(std::time::Instant::now());
        let runtime = request.runtime.clone();
        let language = self.language.code();
        // Version discovery has its own completion token. It neither reserves
        // the UI nor invalidates a poll/action when the user changes pages.
        // The service throttles network checks (30 min success / 5 min failure).
        Task::perform(
            async move { client.post(&request, language).await },
            move |result| Message::StartupCompleted(sequence, runtime.clone(), result),
        )
    }
    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.confirmation.is_some()
            && matches!(
                message,
                Message::Action(_)
                    | Message::Field(..)
                    | Message::EditDescription(_)
                    | Message::Flag(..)
                    | Message::Select(_)
                    | Message::Navigate(_)
                    | Message::Toggle(_)
                    | Message::Language(_)
                    | Message::Focus(_)
            )
        {
            return Task::none();
        }
        match message {
            Message::Reconnected(generation, result) => {
                if generation != self.generation {
                    return Task::none();
                }
                self.polling = false;
                match result {
                    Ok(client) => {
                        self.client = Some(client);
                        self.reconnect = false;
                        self.snapshot.clear();
                        self.confirmation = None;
                        self.connect_after_check = None;
                        self.reset_startup_check();
                        return self.refresh();
                    }
                    Err(error) => self.notice = Some(error),
                }
            }
            Message::Focus(previous) => {
                return if previous {
                    iced::widget::operation::focus_previous()
                } else {
                    iced::widget::operation::focus_next()
                };
            }
            Message::WindowFocus(focused) => {
                self.focused = focused;
                if focused {
                    self.poll_count = 0;
                    return self.refresh();
                }
            }
            Message::Tick => return self.refresh(),
            Message::Refresh => {
                self.poll_count = 0;
                if self.page == Page::Setup && !self.pending {
                    self.discoveries.clear();
                }
                return self.refresh();
            }
            Message::Loaded(generation, result) => {
                if generation != self.generation {
                    return Task::none();
                }
                self.polling = false;
                self.poll_task = None;
                self.pending_action = None;
                match result {
                    Ok(mut snapshot) => {
                        let old_root = self.runtime().to_string();
                        let first = !self.snapshot.contains_key("status");
                        let new_root = snapshot
                            .get("status")
                            .map(|s| s["runtime"]["path"].as_str().unwrap_or(""))
                            .unwrap_or("");
                        if old_root != new_root {
                            self.snapshot.clear();
                            self.poll_count = 0;
                            self.reset_startup_check();
                        }
                        let discovered = ["proton/discover", "setup/discover"]
                            .map(|key| (key, snapshot.remove(key)));
                        self.snapshot.extend(snapshot);
                        self.online = true;
                        if old_root != self.runtime() || first {
                            self.confirmation = None;
                            self.discoveries.clear();
                            self.proton_active = None;
                            self.forms.text.insert("proton", String::new());
                            self.forms.text.remove("proton_path");
                            if yes(&self.status()["runtime"], "configured") {
                                self.edition = if self.status()["runtime"]["game_id"] == "msfs2020"
                                {
                                    Edition::Msfs2020
                                } else {
                                    Edition::Msfs2024
                                };
                            }
                            self.forms.text.insert("game_id", self.edition.id().into());
                            for (field, value) in [
                                ("runtime_path", self.runtime().to_string()),
                                (
                                    "graphics",
                                    s(&self.status()["graphics"], "nvidia_mode").to_string(),
                                ),
                                ("vr", s(&self.status()["vr"], "mode").to_string()),
                            ] {
                                self.forms.text.insert(field, value);
                            }
                            for field in [
                                "destination_path",
                                "artifacts_path",
                                "game_path",
                                "runner_path",
                                "prefix_path",
                                "media_plugins_path",
                                "market",
                            ] {
                                if let Some(value) = self.data("setup")["defaults"][field]
                                    .as_str()
                                    .filter(|v| !v.is_empty())
                                    .map(str::to_string)
                                {
                                    self.forms.text.entry(field).or_insert(value);
                                }
                            }
                            if first && yes(&self.status()["runtime"], "configured") {
                                self.forms.text.insert("mode", "existing".into());
                            }
                        }
                        for (key, value) in discovered {
                            if let Some(value) = value {
                                self.discoveries.insert(key, value);
                            }
                        }
                        self.sync_proton_selection();
                        if let Some(id) = &self.connect_after_check {
                            let job = &self.data("setup")["job"];
                            if s(job, "id") != id
                                || ["failed", "cancelled", "complete"].contains(&s(job, "state"))
                            {
                                self.connect_after_check = None;
                            } else if job["state"] == "ready" && job["mode"] == "existing" {
                                self.connect_after_check = None;
                                return self.update(Message::Action(Action::SetupStart));
                            }
                        }
                        let startup = self.check_startup();
                        if self.page == Page::Setup
                            && !self.discoveries.contains_key("proton/discover")
                        {
                            return Task::batch([startup, self.refresh()]);
                        }
                        return startup;
                    }
                    Err(error) => {
                        self.online = false;
                        self.reconnect = true;
                        self.confirmation = None;
                        self.notice = Some(error);
                    }
                }
            }
            Message::Action(action) => {
                if action == Action::Startup {
                    return self.check_startup();
                }
                if let Some(request) = self.request(&action) {
                    if request.confirmation.is_some() {
                        self.confirmation = Some((action, request));
                    } else {
                        return self.submit(action, request);
                    }
                }
            }
            Message::Confirm => {
                if let Some((action, reviewed)) = self.confirmation.take() {
                    if self.request(&action).as_ref() == Some(&reviewed) {
                        return self.submit(action, reviewed);
                    }
                    self.notice = Some(
                        self.tr(
                            "Der Status hat sich geändert. Bitte die Aktion erneut prüfen.",
                            "The state changed. Please review the action again.",
                        )
                        .into(),
                    );
                }
            }
            Message::CancelConfirm => self.confirmation = None,
            Message::StartupCompleted(sequence, runtime, result) => {
                if self.startup_inflight != Some(sequence) || self.runtime() != runtime {
                    return Task::none();
                }
                self.startup_inflight = None;
                self.startup_retry = result
                    .as_ref()
                    .map_or(true, |value| value["deferred"] == true);
                return self.refresh();
            }
            Message::Completed(generation, action, result) => {
                if generation != self.generation {
                    return Task::none();
                }
                self.pending = false;
                self.poll_count = 0;
                match result {
                    Ok(value) => {
                        self.notice = value["message"]
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .map(str::to_string);
                        match action {
                            Action::Pick(field) if value["cancelled"] != true => {
                                if let Some(path) =
                                    value["path"].as_str().filter(|v| v.starts_with('/'))
                                {
                                    let path = if field == "destination_path" {
                                        format!(
                                            "{}/{}",
                                            path.trim_end_matches('/'),
                                            self.forms.get("game_id")
                                        )
                                    } else {
                                        path.to_string()
                                    };
                                    self.forms.text.insert(field, path);
                                }
                            }
                            Action::NavigraphPick(app) if value["cancelled"] != true => {
                                if let Some(path) =
                                    value["path"].as_str().filter(|v| v.starts_with('/'))
                                {
                                    let field = if app == "hub" {
                                        "navigraph_hub_installer_path"
                                    } else {
                                        "navigraph_simlink_installer_path"
                                    };
                                    self.forms.text.insert(field, path.to_string());
                                }
                            }
                            Action::FenixPick(kind) if value["cancelled"] != true => {
                                if let Some(path) =
                                    value["path"].as_str().filter(|v| v.starts_with('/'))
                                {
                                    self.forms.text.insert(
                                        if kind == "installer" {
                                            "installer_path"
                                        } else {
                                            "bundle_path"
                                        },
                                        path.to_string(),
                                    );
                                }
                            }
                            Action::SayIntentionsPick if value["cancelled"] != true => {
                                if let Some(path) =
                                    value["path"].as_str().filter(|v| v.starts_with('/'))
                                {
                                    self.forms
                                        .text
                                        .insert("sayintentions_installer_path", path.to_string());
                                }
                            }
                            Action::SetupCheck if self.forms.get("mode") == "existing" => {
                                self.connect_after_check =
                                    value["job"]["id"].as_str().map(str::to_string);
                            }
                            Action::XboxSetup => {
                                self.page = Page::Setup;
                                self.forms.text.insert("mode", "install".into());
                                self.forms.text.remove("destination_path");
                            }
                            Action::Launcher("restart") => {
                                self.restarting = true;
                                return iced::exit();
                            }
                            Action::Report => {
                                self.report_dirty = false;
                                self.snapshot.insert("problem-reports", value);
                            }
                            Action::ReportDiscard => {
                                self.report_dirty = false;
                                self.forms.text.insert("description", String::new());
                                self.description = iced::widget::text_editor::Content::new();
                            }
                            _ => {}
                        }
                    }
                    Err(error) => {
                        self.pending_action = None;
                        self.notice = Some(error);
                    }
                }
                // A POST result is not a new status. Disable further actions
                // until the complete post-mutation snapshot has arrived.
                self.online = false;
                return self.refresh();
            }
            Message::Select(edition) => {
                if self.request(&Action::Select(edition)).is_some() {
                    if yes(&self.status()["versions"][edition.id()], "installed")
                        || yes(&self.status()["versions"][edition.id()], "ready")
                    {
                        return self.update(Message::Action(Action::Select(edition)));
                    }
                    self.forms.text.insert("game_id", edition.id().into());
                    self.page = Page::Setup;
                    self.forms.text.insert("mode", "install".into());
                    self.forms.text.insert("destination_path", String::new());
                }
            }
            Message::Language(language) => {
                if self.pending {
                    return Task::none();
                }
                self.language = language;
                self.confirmation = None;
                self.notice = None;
                if let Some(request) = self.request(&Action::Preferences(language.code())) {
                    return self.submit(Action::Preferences(language.code()), request);
                }
                self.generation += 1;
                self.polling = false;
                self.online = false;
                return self.refresh();
            }
            Message::Navigate(page) => {
                self.page = page;
                self.confirmation = None;
                self.poll_count = 0;
                if !self.pending {
                    self.generation += 1;
                    self.polling = false;
                    self.poll_task = None;
                }
                return self.refresh_inner(true);
            }
            Message::Toggle(section) => {
                if !self.expanded.remove(&section) {
                    if let Some(group) = section.group() {
                        self.expanded.retain(|item| item.group() != Some(group));
                    }
                    self.expanded.insert(section);
                }
            }
            Message::EditDescription(action) => {
                if self.pending || self.confirmation.is_some() {
                    return Task::none();
                }
                self.description.perform(action);
                let value = self.description.text();
                let limited: String = value.chars().take(4000).collect();
                if limited != value {
                    self.description = iced::widget::text_editor::Content::with_text(&limited);
                }
                if limited != self.forms.get("description") {
                    self.report_dirty = true;
                    self.forms.text.insert("description", limited);
                }
            }
            Message::Field(field, value) => {
                if !self.can_edit_field(field) {
                    return Task::none();
                }
                if field == "proton"
                    && yes(self.data("proton"), "fenix")
                    && self
                        .discoveries
                        .get("proton/discover")
                        .and_then(|v| v["choices"].as_array())
                        .is_some_and(|items| {
                            items
                                .iter()
                                .any(|item| s(item, "path") == value && !yes(item, "fenix"))
                        })
                {
                    return Task::none();
                }
                self.confirmation = None;
                if ["description", "category"].contains(&field) {
                    self.report_dirty = true;
                }
                if field == "game_id"
                    && self.forms.get(field) != value
                    && self.forms.get("mode") == "install"
                {
                    self.forms.text.insert("destination_path", String::new());
                }
                self.forms.text.insert(
                    field,
                    value
                        .chars()
                        .take(if field == "description" { 4000 } else { 4096 })
                        .collect(),
                );
            }
            Message::Flag(field, value) => {
                if self.pending {
                    return Task::none();
                }
                self.confirmation = None;
                if ["keep_data", "delete_packages"].contains(&field)
                    && self.data("maintenance")["job"]["state"] == "ready"
                {
                    // Invalidate a reviewed destructive plan before any options change.
                    let task = self.update(Message::Action(Action::MaintenanceDiscard));
                    self.forms.flags.insert(field, value);
                    if !self.forms.flag("delete_packages") {
                        self.forms.flags.insert("keep_data", true);
                    }
                    return task;
                }
                if !["keep_data", "delete_packages"].contains(&field) {
                    self.report_dirty = true;
                }
                self.forms.flags.insert(field, value);
                if !self.forms.flag("delete_packages") {
                    self.forms.flags.insert("keep_data", true);
                }
            }
            Message::Discover(path) => {
                if !["setup/discover", "proton/discover"].contains(&path)
                    || self.pending
                    || !self.online
                    || (path == "proton/discover" && !self.can_edit_field("proton"))
                {
                    return Task::none();
                }
                if let Some(client) = self.client.clone() {
                    self.pending = true;
                    self.generation += 1;
                    self.polling = false;
                    let generation = self.generation;
                    let language = self.language.code();
                    return Task::perform(
                        async move { client.discover(path, language).await },
                        move |result| Message::Discovered(generation, path, result),
                    );
                }
            }
            Message::Discovered(generation, path, result) => {
                if generation != self.generation {
                    return Task::none();
                }
                self.pending = false;
                match result {
                    Ok(value) => {
                        self.discoveries.insert(path, value);
                        self.sync_proton_selection();
                    }
                    Err(error) => {
                        self.discoveries.insert(path, json!({"_error":error}));
                        self.notice = Some(error);
                    }
                }
                return self.refresh();
            }
            Message::MailReport => {
                if self.exporting {
                    return Task::none();
                }
                if let Some(uri) = self.mail_uri() {
                    self.exporting = true;
                    self.notice=Some(self.tr("Der E-Mail-Entwurf wird geöffnet. Prüfe ihn im Mailprogramm vor dem Senden.","Opening an email draft. Review it in your mail application before sending.").into());
                    return Task::perform(open_draft(uri), Message::Exported);
                }
            }
            Message::OpenHelp(link) => {
                if !self.exporting {
                    self.exporting = true;
                    return Task::perform(open_help(link), Message::Exported);
                }
            }
            Message::OpenReleaseLink(url) => {
                if !self.exporting && release_notes::safe_url(&url).is_some() {
                    self.exporting = true;
                    return Task::perform(open_url(url), Message::Exported);
                }
            }
            Message::CopyReport => {
                if let Some(report) = self.report_text() {
                    self.notice = Some(
                        self.tr("In die Zwischenablage kopiert.", "Copied to clipboard.")
                            .into(),
                    );
                    return iced::clipboard::write(report);
                }
            }
            Message::CopyFfbtoolsAccess => {
                let command =
                    s(&self.data("ffbtools")["device_access"], "udev_command").to_string();
                if !command.is_empty() {
                    self.notice = Some(
                        self.tr("In die Zwischenablage kopiert.", "Copied to clipboard.")
                            .into(),
                    );
                    return iced::clipboard::write(command);
                }
            }
            Message::CopyDiagnostics => {
                if let Some(report) = self.diagnostics_text() {
                    self.notice = Some(
                        self.tr("In die Zwischenablage kopiert.", "Copied to clipboard.")
                            .into(),
                    );
                    return iced::clipboard::write(report);
                }
            }
            Message::SaveReport | Message::SaveDiagnostics => {
                if self.exporting {
                    return Task::none();
                }
                let report = if matches!(message, Message::SaveReport) {
                    self.report_text()
                } else {
                    self.diagnostics_text()
                };
                if let Some(report) = report {
                    self.exporting = true;
                    let filename = if matches!(message, Message::SaveReport) {
                        "flightdeck-report.json"
                    } else {
                        "flightdeck-diagnose.json"
                    };
                    return Task::perform(export(report, filename), Message::Exported);
                }
            }
            Message::Exported(result) => {
                self.exporting = false;
                match result {
                    Ok(Some(path)) => {
                        self.notice = Some(format!("{}: {path}", self.tr("Gespeichert", "Saved")))
                    }
                    Ok(None) => {}
                    Err(error) => self.notice = Some(self.t(&error).to_string()),
                }
            }
            Message::Dismiss => self.notice = None,
        }
        Task::none()
    }
    pub fn can_edit_field(&self, field: &str) -> bool {
        if self.pending {
            return false;
        }
        if ["proton", "proton_path"].contains(&field) {
            return self.idle()
                && self.fresh("proton")
                && s(self.data("proton"), "runtime_path") == self.runtime()
                && !model::active(&self.data("proton")["job"])
                && !["syncing", "playing"].contains(&s(&self.status()["cloud"], "state"));
        }
        if [
            "mode",
            "game_id",
            "runtime_path",
            "destination_path",
            "artifacts_path",
            "game_path",
            "runner_path",
            "prefix_path",
            "media_plugins_path",
            "market",
        ]
        .contains(&field)
        {
            let job = &self.data("setup")["job"];
            return !self.reserved()
                && !(["checking", "installing", "ready"].contains(&s(job, "state"))
                    && job["mode"] != "update");
        }
        true
    }
    fn sync_proton_selection(&mut self) {
        let data = self.data("proton");
        if !self.fresh("proton") || s(data, "runtime_path") != self.runtime() {
            return;
        }
        let active = (
            yes(data, "experimental"),
            s(data, "selected").to_string(),
            s(data, "selected_path").to_string(),
        );
        let choices = &self
            .discoveries
            .get("proton/discover")
            .unwrap_or(&Value::Null)["choices"];
        let valid = ["default", "custom"].contains(&self.forms.get("proton"))
            || choices
                .as_array()
                .into_iter()
                .flatten()
                .any(|item| s(item, "path") == self.forms.get("proton"));
        if self.proton_active.as_ref() != Some(&active) || !valid {
            let selection = if active.0 {
                choices
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|item| {
                        if active.2.is_empty() {
                            s(item, "version") == active.1
                        } else {
                            s(item, "path") == active.2
                        }
                    })
                    .map(|item| s(item, "path"))
                    .unwrap_or("")
            } else {
                "default"
            };
            self.forms.text.insert("proton", selection.to_string());
        }
        self.proton_active = Some(active);
    }
}

async fn export(contents: String, filename: &'static str) -> Result<Option<String>, String> {
    use crate::platform::{DIALOG_FAILED, DIALOG_TIMEOUT, EXPORT_FAILED, selected_path};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;
    let available = |name: &str| {
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|p| {
                p.join(name)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
        })
    };
    let mut command = if available("zenity") {
        let mut c = tokio::process::Command::new("zenity");
        c.args([
            "--file-selection",
            "--save",
            "--title=Flightdeck",
            "--filename",
            filename,
        ]);
        c
    } else if available("kdialog") {
        let mut c = tokio::process::Command::new("kdialog");
        c.args(["--getsavefilename", filename]);
        c
    } else {
        return Err("Kein Dateidialog verfügbar. Bitte zenity oder kdialog installieren; der Bericht kann auch kopiert werden.".into());
    };
    let output = tokio::time::timeout(
        Duration::from_secs(130),
        command
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output(),
    )
    .await
    .map_err(|_| DIALOG_TIMEOUT.to_string())?
    .map_err(|_| DIALOG_FAILED.to_string())?;
    let Some(path) = selected_path(output.status.code(), &output.stdout).map_err(str::to_owned)?
    else {
        return Ok(None);
    };
    // create_new rejects existing files and symlinks; export never overwrites.
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
        .await
        .map_err(|_| EXPORT_FAILED.to_string())?;
    file.write_all(contents.as_bytes())
        .await
        .map_err(|_| EXPORT_FAILED.to_string())?;
    file.sync_all()
        .await
        .map_err(|_| EXPORT_FAILED.to_string())?;
    Ok(Some(path))
}
async fn open_draft(uri: String) -> Result<Option<String>, String> {
    use std::process::Stdio;
    let status = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new("xdg-open")
            .arg(uri)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await
    .map_err(|_| "Das Mailprogramm antwortet nicht. Bitte den Bericht kopieren.".to_string())?
    .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(None)
    } else {
        Err("Das Mailprogramm konnte nicht geöffnet werden. Bitte den Bericht kopieren.".into())
    }
}

async fn open_help(link: HelpLink) -> Result<Option<String>, String> {
    let local = link
        .document()
        .and_then(|name| credits::installed_document(&std::env::current_exe().ok()?, name));
    open_url(
        local
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|| link.url().to_string()),
    )
    .await
}

async fn open_url(url: String) -> Result<Option<String>, String> {
    use std::process::Stdio;
    let status = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new("xdg-open")
            .arg(url)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await
    .map_err(|_| "Der Browser antwortet nicht.".to_string())?
    .map_err(|e| e.to_string())?;
    if status.success() {
        Ok(None)
    } else {
        Err("Der Browser konnte nicht geöffnet werden.".into())
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod startup_tests;
