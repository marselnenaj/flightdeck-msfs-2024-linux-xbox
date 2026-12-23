use crate::*;
use iced::widget::{column, text_editor};
use model::{Action::*, active, bytes, number};

impl App {
    pub(crate) fn page_view(&self) -> Element<'_, Message> {
        if self.is_steam() && !matches!(self.page, Page::Updates | Page::Credits) {
            return self.steam_page();
        }
        match self.page {
            Page::Setup => self.setup_page(),
            Page::Updates => self.updates_page(),
            Page::Saves => self.saves_page(),
            Page::Mods => self.mods_page(),
            Page::Diagnostics => self.diagnostics_page(),
            Page::Credits => self.credits_page(),
            Page::Overview => Column::new().into(),
        }
    }
    pub(crate) fn overview_details(&self, width: f32, _compact: bool) -> Element<'_, Message> {
        if self.is_steam() {
            return self.steam_page();
        }
        let updates = self.card(
            "Updates",
            column![
                self.overview_update_status("launcher-update", "Flightdeck"),
                self.overview_update_status("game-update", "Simulator"),
                self.overview_fenix_update(),
                label(
                    self.tr("Automatische Updateprüfung.", "Automatic update checks."),
                    13.0,
                    Weight::Normal,
                    MUTED
                ),
                self.link(self.tr("Updates öffnen", "Open updates"), Page::Updates)
            ]
            .spacing(12),
        );
        let installation = self.card(
            "Installation",
            column![
                self.paragraph(self.edition.name()),
                self.checks(&self.status()["runtime"]["checks"]),
                self.link(
                    self.tr("Installationen verwalten", "Manage installations"),
                    Page::Setup
                ),
                self.link(
                    self.tr("Updates & Dateiprüfung", "Updates & file verification"),
                    Page::Updates
                )
            ]
            .spacing(14),
        );
        let saves = self.card(
            "Lokale Spielstände",
            column![
                self.save_summary(),
                separator(),
                self.automatic_saves(),
                self.link(
                    self.tr("Spielstände verwalten", "Manage saves"),
                    Page::Saves
                )
            ]
            .spacing(14),
        );
        let details: Element<'_, Message> = if width < 760.0 {
            column![installation, saves].spacing(20).into()
        } else {
            row![
                container(installation).width(Length::FillPortion(11)),
                container(saves).width(Length::FillPortion(10))
            ]
            .spacing(22)
            .into()
        };
        column![updates, details].spacing(20).into()
    }
    fn overview_update_status(&self, key: &'static str, name: &str) -> Element<'_, Message> {
        let data = self.data(key);
        let status = if !self.fresh(key) {
            self.tr("Status nicht verfügbar", "Status unavailable")
                .to_string()
        } else if key == "launcher-update" {
            self.t(presentation::launcher_update(data)).to_string()
        } else {
            self.t(presentation::game_update(data)).to_string()
        };
        let available = self.fresh(key) && yes(data, "update_available");
        let version = if available {
            format!(" · {}", s(data, "latest_version"))
        } else {
            String::new()
        };
        label(
            format!("{name}: {status}{version}"),
            15.0,
            if available {
                Weight::Semibold
            } else {
                Weight::Normal
            },
            if available {
                self.edition.accent()
            } else {
                MUTED
            },
        )
        .into()
    }
    fn overview_fenix_update(&self) -> Element<'_, Message> {
        let data = self.data("fenix");
        if !self.fresh("fenix")
            || s(data, "runtime_path") != self.runtime()
            || !(yes(data, "installed")
                || data["state"] == "legacy"
                || ["preparing", "committing"].contains(&s(data, "state"))
                || model::active(&data["job"])
                || data["job"]["state"] == "failed")
        {
            return Space::new().height(0).into();
        }
        let failed = data["job"]["state"] == "failed";
        let interrupted = ["preparing", "committing"].contains(&s(data, "state"));
        let attention = failed
            || interrupted
            || yes(data, "update_available")
            || yes(data, "migration_required");
        let status = if model::active(&data["job"]) {
            self.tr("Einrichtung läuft …", "Setup in progress …")
        } else if failed {
            self.tr(
                "Einrichtung fehlgeschlagen – siehe Updates",
                "Setup failed – see Updates",
            )
        } else if interrupted {
            self.tr(
                "Einrichtung unterbrochen – siehe Updates",
                "Setup interrupted – see Updates",
            )
        } else if yes(data, "migration_required") {
            self.tr(
                "Einrichtung übernehmen & aktualisieren",
                "Adopt setup & update",
            )
        } else if yes(data, "update_available") {
            self.tr("Update verfügbar", "Update available")
        } else if data["patch_update"]["state"] == "checking" {
            self.tr(
                "Fenix-Updates werden geprüft …",
                "Checking for Fenix updates …",
            )
        } else if data["patch_update"]["state"] == "failed" {
            self.tr("Updateprüfung fehlgeschlagen", "Update check failed")
        } else {
            s(data, "installed_version")
        };
        label(
            format!("Fenix: {status}"),
            15.0,
            if attention {
                Weight::Semibold
            } else {
                Weight::Normal
            },
            if attention {
                self.edition.accent()
            } else {
                MUTED
            },
        )
        .into()
    }
    fn save_summary(&self) -> Element<'_, Message> {
        let saves = &self.status()["saves"];
        row![
            icon("drive", 30.0, MUTED),
            column![
                label(
                    if yes(saves, "available") {
                        self.tr("Lokaler Speicher aktiv", "Local storage active")
                    } else {
                        self.tr(
                            "Lokaler Speicher nicht verfügbar",
                            "Local storage unavailable",
                        )
                    },
                    14.0,
                    Weight::Semibold,
                    INK
                ),
                label(
                    format!(
                        "{} · {} {} · {} {}",
                        bytes(number(&saves["bytes"])),
                        number(&saves["files"]),
                        self.tr("Dateien", "files"),
                        number(&saves["backups"]),
                        self.tr(
                            if saves["backups"] == 1 {
                                "Backup"
                            } else {
                                "Backups"
                            },
                            if saves["backups"] == 1 {
                                "backup"
                            } else {
                                "backups"
                            }
                        )
                    ),
                    13.0,
                    Weight::Normal,
                    MUTED
                )
            ]
            .spacing(10)
        ]
        .spacing(20)
        .into()
    }
    pub(crate) fn automatic_saves(&self) -> Element<'_, Message> {
        let cloud = &self.status()["cloud"];
        if !yes(cloud, "enabled") {
            return Column::new().into();
        }
        let mut content=column![label(self.tr("Flightdeck gleicht deine Xbox-Spielstände vor dem Start und nach dem Beenden ab. Vor Änderungen bleibt eine lokale Sicherung erhalten.","Flightdeck syncs your Xbox saves before starting and after exiting. A local backup is kept before changes."),14.0,Weight::Normal,MUTED)].spacing(12);
        for key in ["message", "error"] {
            if !s(cloud, key).is_empty() {
                content = content.push(self.paragraph(s(cloud, key)));
            }
        }
        if yes(cloud, "conflict") {
            content=content.push(self.paragraph(self.tr("Lokal und in der Cloud gibt es unterschiedliche Änderungen. Wähle den Stand, den du behalten möchtest.","Local and cloud saves have changed. Choose the version you want to keep."))).push(self.pairs(&cloud["summary"],&[("add_count","Neu"),("replace_count","Ersetzen"),("delete_count","Löschen"),("conflict_count","Konflikte")]))
        }
        let mut buttons = Column::new().spacing(10);
        let mut has_buttons = false;
        for (title, op) in [
            ("Erneut versuchen", "retry"),
            ("Anmelden", "sign-in"),
            ("Lokal spielen", "play-local"),
            ("Abbrechen", "cancel-auto"),
            ("Cloud-Stand verwenden", "cloud"),
            ("Lokalen Stand verwenden", "local"),
        ] {
            let action = Automatic(op);
            if self.request(&action).is_some() {
                buttons = buttons.push(self.action(title, action));
                has_buttons = true;
            }
        }
        if has_buttons {
            content = content.push(buttons);
        }
        column![
            label(
                self.t("Automatisch vor und nach dem Spielen").to_string(),
                20.0,
                Weight::Semibold,
                INK
            ),
            content
        ]
        .spacing(12)
        .into()
    }
    fn update_panel<'a>(
        &self,
        title: &str,
        icon_name: &str,
        status: &str,
        data: &Value,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let version = |key, fallback| {
            let value = s(data, key);
            if value.is_empty() {
                self.t(fallback).to_string()
            } else {
                value.to_string()
            }
        };
        let metric = |title: &str, value: String| {
            container(
                column![
                    label(self.t(title).to_string(), 13.0, Weight::Normal, MUTED),
                    label(value, 22.0, Weight::Semibold, INK)
                ]
                .spacing(6),
            )
            .padding(18)
            .width(Length::Fill)
            .style(|_| {
                container::Style::default().background(BG).border(Border {
                    color: LINE,
                    width: 1.0,
                    radius: 10.0.into(),
                })
            })
        };
        container(
            column![
                row![
                    icon(icon_name, 34.0, self.edition.accent()),
                    column![
                        label(title.to_string(), 13.0, Weight::Semibold, MUTED),
                        label(status.to_string(), 26.0, Weight::Semibold, INK)
                            .weight(650)
                            .tracking(-0.6)
                    ]
                    .spacing(5)
                ]
                .spacing(18)
                .align_y(alignment::Vertical::Center),
                row![
                    metric(
                        "Installierte Version",
                        version("installed_version", "Nicht bekannt")
                    ),
                    metric(
                        "Verfügbare Version",
                        version("latest_version", "Noch nicht geprüft")
                    )
                ]
                .spacing(16),
                content.into()
            ]
            .spacing(22),
        )
        .padding(26)
        .width(Length::Fill)
        .style(card_style)
        .into()
    }
    fn updates_page(&self) -> Element<'_, Message> {
        if self.request(&SetupControl("retry")).is_some()
            && self.data("setup")["job"]["mode"] == "update"
        {
            return self.download_retry_view();
        }
        let launcher = self.data("launcher-update");
        let game = self.data("game-update");
        let mut launcher_buttons = row![].spacing(10);
        if yes(launcher, "pending_restart") {
            let action = Launcher("restart");
            launcher_buttons = launcher_buttons.push(self.control(
                "Flightdeck jetzt neu starten",
                self.request(&action).map(|_| Message::Action(action)),
                true,
            ));
        } else if yes(launcher, "can_install") {
            let action = Launcher("install");
            launcher_buttons = launcher_buttons.push(self.control(
                "Herunterladen & installieren",
                self.request(&action).map(|_| Message::Action(action)),
                true,
            ));
        }
        if !active(&launcher["job"]) && !yes(launcher, "pending_restart") {
            launcher_buttons =
                launcher_buttons.push(self.action("Nach Updates suchen", Launcher("check")));
        }
        if active(&launcher["job"]) {
            launcher_buttons = launcher_buttons.push(self.action("Abbrechen", Launcher("cancel")));
        }
        let mut launcher_view = column![self.paragraph(
            self.t("Lade neue Flightdeck-Versionen direkt von GitHub. Deine Einstellungen bleiben erhalten.")
                .to_string()
        )]
        .spacing(16);
        if !self.stopped() {
            launcher_view = launcher_view.push(label(
                self.tr(
                    "MSFS läuft gerade. Beende den Simulator, um Flightdeck zu aktualisieren oder neu zu starten.",
                    "MSFS is currently running. Close the simulator to update or restart Flightdeck.",
                ),
                14.0,
                Weight::Semibold,
                iced::color!(0xf2cb78),
            ));
        } else if self.reserved() && !active(&launcher["job"]) {
            launcher_view = launcher_view.push(label(
                self.tr(
                    "Es läuft bereits ein anderer Vorgang. Launcher-Updates werden danach freigegeben.",
                    "Another operation is already running. Launcher updates will become available once it finishes.",
                ),
                14.0,
                Weight::Semibold,
                iced::color!(0xf2cb78),
            ));
        }
        launcher_view = launcher_view
            .push(self.job("launcher-update"))
            .push(launcher_buttons.wrap());
        if !s(launcher, "unavailable_reason").is_empty() {
            launcher_view = launcher_view.push(self.paragraph(s(launcher, "unavailable_reason")));
        }
        if !s(launcher, "notes").is_empty() {
            launcher_view = launcher_view
                .push(self.release_notes(s(launcher, "notes"), s(launcher, "release_url")));
        }
        if yes(launcher, "can_rollback") {
            launcher_view = launcher_view.push(self.disclosure(
                Disclosure::LauncherRollback,
                "Vorherige Launcher-Version",
                "",
                self.action("Vorherige Version wiederherstellen", Launcher("rollback")),
            ));
        }
        let launcher_title = if yes(launcher, "update_available")
            && !active(&launcher["job"])
            && !yes(launcher, "pending_restart")
            && launcher["job"]["state"] != "failed"
        {
            self.tr(
                "Flightdeck {version} ist verfügbar",
                "Flightdeck {version} is available",
            )
            .replace("{version}", s(launcher, "latest_version"))
        } else {
            self.t(presentation::launcher_update(launcher)).into()
        };
        if self.is_steam() {
            return column![
                self.heading(self.tr(
                    "Updates für Flightdeck & Simulator",
                    "Flightdeck & simulator updates"
                )),
                self.update_panel(
                    self.t("Flightdeck · GitHub-Releases"),
                    "refresh",
                    &launcher_title,
                    launcher,
                    launcher_view
                ),
                self.steam_page(),
                self.steam_fenix_card()
            ]
            .spacing(20)
            .into();
        }
        let update_available = yes(game, "update_available");
        let update_ready = game["job"]["state"] == "ready" && yes(game, "can_start");
        let mut game_buttons = row![].spacing(10);
        if update_ready {
            let action = Game("start");
            let label_text = if game["job"]["operation"] == "repair" {
                "Reparatur starten"
            } else {
                "Update herunterladen & installieren"
            };
            game_buttons = game_buttons.push(self.control(
                label_text,
                self.request(&action).map(|_| Message::Action(action)),
                true,
            ));
        } else if !active(&game["job"]) {
            if yes(game, "auth_required") {
                let action = Game("sign-in");
                game_buttons = game_buttons.push(self.control(
                    "Mit Microsoft anmelden und prüfen",
                    self.request(&action).map(|_| Message::Action(action)),
                    true,
                ));
            } else if update_available {
                let action = Game("install");
                game_buttons = game_buttons.push(self.control(
                    "Update herunterladen & installieren",
                    self.request(&action).map(|_| Message::Action(action)),
                    true,
                ));
                game_buttons = game_buttons.push(self.action("Erneut prüfen", Game("check")));
            } else {
                game_buttons = game_buttons.push(self.action("Nach Updates suchen", Game("check")));
            }
        }
        for (title, op) in [
            ("Download pausieren", "pause"),
            ("Download fortsetzen", "resume"),
            ("Download erneut versuchen", "retry"),
            ("Abbrechen", "cancel"),
        ] {
            if self.request(&SetupControl(op)).is_some() {
                game_buttons = game_buttons.push(self.action(title, SetupControl(op)));
            }
        }
        game_buttons = game_buttons.push(self.refresh_button());
        let blocker_notice: Option<(&str, Option<(&str, Page)>)> = if !self.stopped() {
            Some((
                self.tr(
                    "MSFS läuft gerade. Beende den Simulator, um Spielupdates oder Dateiprüfungen zu starten.",
                    "MSFS is currently running. Close the simulator to start game updates or file checks.",
                ),
                None,
            ))
        } else if s(&self.status()["cloud"], "state") == "attention" {
            Some((
                self.tr(
                    "Für deine Spielstände steht eine Aktion aus. Öffne „Spielstände“, bevor du Spielupdates oder Reparaturen startest.",
                    "A cloud-save notice needs your attention. Open Saves before starting game updates or repairs.",
                ),
                Some((
                    self.tr("Spielstände öffnen", "Open Saves"),
                    Page::Saves,
                )),
            ))
        } else if ["syncing", "playing"].contains(&s(&self.status()["cloud"], "state")) {
            Some((
                self.tr(
                    "Die Spielstand-Synchronisierung läuft gerade. Spielupdates werden danach freigegeben.",
                    "Cloud save synchronization is currently in progress. Game updates will become available once it finishes.",
                ),
                None,
            ))
        } else if self.reserved() && !active(&game["job"]) {
            Some((
                self.tr(
                    "Es läuft bereits ein anderer Vorgang. Spielupdates werden danach freigegeben.",
                    "Another operation is already running. Game updates will become available once it finishes.",
                ),
                None,
            ))
        } else {
            None
        };
        let message: String = if game["available"] == false {
            s(game, "unavailable_reason").into()
        } else if update_available && !s(game, "latest_version").is_empty() {
            self.tr(
                "Version {version} ist verfügbar. Starte das Update direkt hier; deine bisherige Version bleibt für eine Rückkehr erhalten.",
                "Version {version} is available. Start the update right here; your previous version is kept for rollback.",
            )
            .replace("{version}", s(game, "latest_version"))
        } else {
            self.t("Die Prüfung lädt kein Update herunter. Du startest den Download anschließend selbst.")
                .into()
        };
        let mut game_view = column![self.paragraph(message)].spacing(16);
        if let Some((reason, target)) = blocker_notice {
            let mut banner = column![label(
                reason.to_string(),
                14.0,
                Weight::Semibold,
                iced::color!(0xf2cb78)
            )]
            .spacing(10);
            if let Some((link_label, page)) = target {
                banner =
                    banner.push(self.control(link_label, Some(Message::Navigate(page)), false));
            }
            game_view = game_view.push(banner);
        }
        game_view = game_view
            .push(self.job("game-update"))
            .push(game_buttons.wrap());
        let integrity = &game["integrity"];
        let integrity_status = if integrity["available"] == false {
            s(integrity, "unavailable_reason")
        } else if integrity["result"].is_object() {
            self.t(if yes(&integrity["result"], "healthy") {
                "Keine Abweichungen gefunden."
            } else {
                "Die Dateiprüfung hat Abweichungen gefunden."
            })
        } else {
            self.t("Noch keine Dateiprüfung durchgeführt.")
        };
        let integrity_view = column![
            self.paragraph(integrity_status),
            self.pairs(
                &integrity["result"],
                &[
                    ("checked", "Geprüft"),
                    ("missing", "Fehlend"),
                    ("changed", "Verändert"),
                    ("unreadable", "Nicht lesbar"),
                    ("total", "Gesamt")
                ]
            ),
            self.actions(&[
                ("Dateien prüfen", Game("verify")),
                ("Reparatur vorbereiten", Game("repair"))
            ])
        ]
        .spacing(16);
        let fenix = self.data("fenix");
        let fenix_view: Element<'_, Message> = if self.fresh("fenix")
            && s(fenix, "runtime_path") == self.runtime()
            && (yes(fenix, "installed")
                || fenix["state"] == "legacy"
                || ["preparing", "committing"].contains(&s(fenix, "state"))
                || model::active(&fenix["job"])
                || fenix["job"]["state"] == "failed")
        {
            self.card(
                "Fenix Linux-Patch",
                column![
                    self.fenix_update_controls(fenix),
                    self.job("fenix"),
                    self.link(
                        self.tr("Fenix-Patch verwalten", "Manage Fenix patch"),
                        Page::Mods
                    )
                ]
                .spacing(12),
            )
        } else {
            container(
                row![
                    column![
                        label(
                            self.t("Fenix Linux-Patch").to_string(),
                            16.0,
                            Weight::Semibold,
                            INK
                        ),
                        self.paragraph(
                            self.t(
                                "Den passenden Patch lädt Flightdeck unter Mods automatisch von GitHub."
                            )
                            .to_string()
                        )
                    ]
                    .spacing(5)
                    .width(Length::Fill),
                    self.control(
                        "Fenix-Patch verwalten",
                        Some(Message::Navigate(Page::Mods)),
                        false
                    )
                ]
                .spacing(20)
                .align_y(alignment::Vertical::Center),
            )
            .padding(22)
            .width(Length::Fill)
            .style(card_style)
            .into()
        };
        let mut page = column![
            self.heading(self.tr(
                "Updates für Flightdeck & Simulator",
                "Flightdeck & simulator updates"
            )),
            self.paragraph(
                self.t("Aktualisiere Flightdeck und deinen Simulator direkt hier im Launcher.")
                    .to_string()
            ),
            self.update_panel(
                self.t("Flightdeck · GitHub-Releases"),
                "refresh",
                &launcher_title,
                launcher,
                launcher_view
            ),
            fenix_view,
            self.update_panel(
                &self.edition.name(),
                "download",
                self.t(presentation::game_update(game)),
                game,
                game_view
            ),
            self.card("Spieldateien", integrity_view)
        ]
        .spacing(20);
        if yes(game, "can_rollback") {
            page = page.push(self.action("Vorherige Version wiederherstellen", Game("rollback")));
        }
        page.into()
    }
    fn saves_page(&self) -> Element<'_, Message> {
        let cloud = self.data("cloud-saves");
        let plan = &cloud["plan"];
        let mut manual = column![
            self.paragraph(self.tr(
                "Manueller Abgleich: Prüfe die Änderungen vor dem Übernehmen oder Hochladen. Bestehende lokale Daten werden vor Änderungen gesichert.",
                "Manual sync: review changes before importing or uploading. Existing local data is backed up before changes."
            )),
            self.job("cloud-saves"),
            self.pairs(&cloud["job"]["result"], &[
                ("container_count", "Container"), ("blob_count", "Dateien"), ("total_bytes", "Bytes")
            ])
        ].spacing(16);
        if plan.is_object() {
            manual = manual
                .push(self.heading(self.t("Vorschau")))
                .push(self.pairs(
                    plan,
                    &[
                        ("container_count", "Cloud-Container"),
                        ("local_container_count", "Lokale Container"),
                        ("blob_count", "Dateien"),
                        ("total_bytes", "Bytes"),
                        ("add_count", "Neu"),
                        ("replace_count", "Ersetzen"),
                        ("delete_count", "Löschen"),
                        ("unchanged_count", "Unverändert"),
                        ("conflict_count", "Konflikte"),
                    ],
                ));
            if number(&plan["conflict_count"]) > 0 {
                manual = manual.push(self.paragraph(self.tr(
                    "Die Spielstände unterscheiden sich ohne gemeinsamen Vergleichsstand. Wähle bewusst, welchen Stand du behalten möchtest.",
                    "These saves differ without a common baseline. Choose which version you want to keep."
                )));
            }
            if plan["container_count"] == 0 && number(&plan["local_container_count"]) > 0 {
                manual = manual.push(self.paragraph(self.tr(
                    "Die Cloud ist leer. Beim Übernehmen werden die vorhandenen lokalen Spielstände entfernt und vorher gesichert.",
                    "The cloud is empty. Importing it will back up and remove the existing local saves."
                )));
            }
            manual = manual.push(self.paragraph(format!(
                "{}: {} {} · {} {} · {} {}",
                self.tr("Beim Hochladen", "When uploading"),
                number(&plan["delete_count"]),
                self.tr("hinzufügen", "add"),
                number(&plan["replace_count"]),
                self.tr("ersetzen", "replace"),
                number(&plan["add_count"]),
                self.tr("entfernen", "remove")
            )));
        }
        manual = manual.push(self.actions(&[
            ("Cloud prüfen", Cloud("check")),
            ("Cloud herunterladen", Cloud("download")),
            ("Änderungen prüfen", Cloud("prepare-import")),
            ("Cloud-Stand übernehmen", Cloud("import")),
            ("Lokalen Stand hochladen", Cloud("upload")),
            ("Plan verwerfen", Cloud("discard-plan")),
            ("Sicherung wiederherstellen", Cloud("restore")),
            ("Abbrechen", Cloud("cancel")),
        ]));
        let saves = &self.status()["saves"];
        let metric = |title, value| {
            column![
                label(self.t(title).to_string(), 14.0, Weight::Normal, MUTED),
                label(value, 25.0, Weight::Normal, INK)
            ]
            .spacing(8)
            .width(Length::Fill)
        };
        let metrics = container(
            row![
                metric("Speicherplatz", bytes(number(&saves["bytes"]))),
                rule::vertical(1),
                metric("Dateien", number(&saves["files"]).to_string()),
                rule::vertical(1),
                metric("Backups", number(&saves["backups"]).to_string())
            ]
            .spacing(28),
        )
        .padding(28)
        .width(Length::Fill)
        .style(card_style);
        let backup = container(
            row![
                column![
                    self.heading(self.t("Lokales Backup").to_string()),
                    self.paragraph(
                        self.t("Lege eine zusätzliche lokale Kopie deiner Spielstände an.")
                            .to_string()
                    ),
                    label(
                        self.t(if self.request(&Backup).is_some() {
                            "Du kannst jetzt ein Backup anlegen."
                        } else {
                            "Beende zuerst das Spiel und laufende Einrichtungsvorgänge."
                        })
                        .to_string(),
                        14.0,
                        Weight::Normal,
                        MUTED
                    )
                ]
                .spacing(8)
                .width(Length::Fill),
                self.action("Backup erstellen", Backup)
            ]
            .spacing(20)
            .align_y(alignment::Vertical::Center),
        )
        .padding(28)
        .width(Length::Fill)
        .style(card_style);
        let mut page = column![
            self.heading(self.t("Deine Spielstände").to_string()),
            self.paragraph(
                self.t("Deine Spielstände werden automatisch abgeglichen. Lokale Sicherungen bleiben auf diesem Rechner.")
                    .to_string()
            ),
        ]
        .spacing(20);
        if yes(&self.status()["cloud"], "enabled") {
            page = page.push(
                container(self.automatic_saves())
                    .padding(26)
                    .width(Length::Fill)
                    .style(card_style),
            );
        }
        page.push(metrics)
            .push(backup)
            .push(self.pairs(
                &saves["last_backup"],
                &[("created_at", "Letztes Backup"), ("name", "Datei")],
            ))
            .push(self.card(
                "Backups bleiben lokal.",
                self.paragraph(
                    self.t("MSFS speichert während des Spiels lokal. Flightdeck gleicht vor dem Start und nach dem Beenden mit der Xbox-Cloud ab. Zusätzliche Backups bleiben auf diesem Rechner.")
                        .to_string(),
                ),
            ))
            .push(self.disclosure(
                Disclosure::Cloud,
                "Erweiterte Spielstandwerkzeuge",
                "",
                self.card("Xbox-Cloud-Spielstände", manual),
            ))
            .into()
    }
    pub(crate) fn diagnostic_summary<'a>(&self, summary: &Value) -> Element<'a, Message> {
        let mut out = Column::new().spacing(14);
        for (key, title) in [
            ("graphics", "Grafik und Vulkan"),
            ("proton", "Proton-Version"),
            ("fenix", "Fenix-Einrichtung"),
            ("audio", "Audio und Medien"),
            ("vr", "Virtual Reality"),
            ("cloud_sync", "Xbox-Cloud-Abgleich"),
            ("store_session", "Store-Sitzungsverlauf"),
            ("exit", "Letztes Sitzungsende"),
        ] {
            if summary[key].is_null() {
                continue;
            }
            let text = serde_json::to_string_pretty(&summary[key]).unwrap_or_default();
            out = out
                .push(label(
                    self.t(title).to_string(),
                    15.0,
                    Weight::Semibold,
                    INK,
                ))
                .push(label(
                    text.chars().take(12000).collect::<String>(),
                    12.0,
                    Weight::Normal,
                    MUTED,
                ));
        }
        out.into()
    }
    fn diagnostics_page(&self) -> Element<'_, Message> {
        let data = self.data("diagnostics");
        let store = self.data("store-check");
        let diagnostics = column![
            row![
                self.control(
                    "Aktualisieren",
                    (!self.pending).then_some(Message::Refresh),
                    false
                ),
                self.control(
                    "Diagnose kopieren",
                    self.diagnostics_text()
                        .is_some()
                        .then_some(Message::CopyDiagnostics),
                    false
                ),
                self.control(
                    "Diagnose speichern",
                    (!self.exporting && self.diagnostics_text().is_some())
                        .then_some(Message::SaveDiagnostics),
                    false
                )
            ]
            .spacing(12)
            .wrap(),
            self.job("diagnostics"),
            self.checks(&data["checks"]),
            self.disclosure(
                Disclosure::Diagnostics,
                "Details anzeigen",
                "",
                self.diagnostic_summary(&data["summary"])
            )
        ]
        .spacing(16);
        let mut store_actions = vec![
            ("Store-Prüfung starten", Store("start")),
            ("Microsoft-Anmeldung erneuern", Store("sign-in")),
        ];
        if active(&store["job"]) {
            store_actions.push(("Abbrechen", Store("cancel")));
        }
        let mut store_view = column![
            self.paragraph(self.t("Prüft Anmeldung, Produktkatalog, Spiellizenz, Bibliothek und die Anzeige des Store-Fensters. Dabei wird keine Kaufseite geöffnet und kein Kauf ausgeführt.").to_string()),
            self.paragraph(self.t("Abgelaufene Tickets werden automatisch erneuert. Falls Microsoft eine neue Anmeldung verlangt, beende den Simulator und melde dich hier erneut an.").to_string()),
        ]
        .spacing(16);
        if !self.stopped() || (self.reserved() && !active(&store["job"])) {
            store_view = store_view.push(label(
                self.tr(
                    "Beende MSFS und laufende Vorgänge, bevor du die Store-Prüfung startest.",
                    "Close MSFS and running tasks before starting the store check.",
                ),
                14.0,
                Weight::Semibold,
                iced::color!(0xf2cb78),
            ));
        }
        store_view = store_view
            .push(self.actions(&store_actions))
            .push(self.job("store-check"));
        for step in store["job"]["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .take(30)
        {
            store_view = store_view.push(self.pairs(
                step,
                &[
                    ("stage", "Prüfschritt"),
                    ("state", "Status"),
                    ("code", "Ergebnis"),
                    ("message", "Details"),
                ],
            ));
        }
        let desc_len = self.forms.get("description").trim().chars().count();
        let mut desc_block = column![
            label(
                self.t("Was ist passiert?").to_string(),
                14.0,
                Weight::Semibold,
                INK
            ),
            text_editor(&self.description)
                .placeholder(self.tr("Mindestens 10 Zeichen", "At least 10 characters"))
                .height(150)
                .padding(12)
                .on_action(Message::EditDescription)
        ]
        .spacing(8);
        if desc_len < 10 {
            desc_block = desc_block.push(label(
                format!(
                    "{desc_len}/10 {}",
                    self.tr(
                        "Zeichen (bitte mindestens 10 Zeichen eingeben).",
                        "characters (please enter at least 10 characters)."
                    )
                ),
                12.0,
                Weight::Normal,
                MUTED,
            ));
        }
        let mut report = column![
            self.paragraph(self.tr(
                "Bitte keine Passwörter oder privaten Rohlogs einfügen.",
                "Please do not include passwords or private raw logs."
            )),
            self.options(
                "Kategorie",
                "category",
                &[
                    ("graphics", "Grafik / NVIDIA"),
                    ("cloud", "Cloud-Sync"),
                    ("marketplace", "Marketplace"),
                    ("installation", "Installation / Start"),
                    ("other", "Anderer Fehler")
                ]
            ),
            desc_block
        ]
        .spacing(16);
        if self.forms.get("category") == "graphics" {
            for (field, title) in [
                ("menus_visible", "Menüs sind sichtbar"),
                ("main_view_black", "Die Hauptansicht ist schwarz"),
                (
                    "second_window_works",
                    "Ein zweites Renderfenster funktioniert",
                ),
                (
                    "second_window_crashes",
                    "Ein zweites Renderfenster verursacht einen Absturz",
                ),
            ] {
                report = report.push(self.flag(title, field));
            }
        }
        report = report.push(self.action("Bericht vorbereiten", Report));
        if let Some(text) = self.report_text() {
            report = report
                .push(self.paragraph(self.tr(
                    "Prüfe den Bericht vor dem Weitergeben. Es wird nichts automatisch versendet.",
                    "Review the report before sharing. Nothing is sent automatically.",
                )))
                .push(self.pairs(self.data("problem-reports"), &[("recipient", "Empfänger")]))
                .push(
                    row![
                        button(self.tr("Bericht kopieren", "Copy report"))
                            .on_press(Message::CopyReport)
                            .padding(12),
                        button(self.tr("Bericht speichern", "Save report"))
                            .on_press_maybe((!self.exporting).then_some(Message::SaveReport))
                            .padding(12)
                    ]
                    .spacing(12),
                )
                .push(
                    button(self.tr("E-Mail-Entwurf öffnen", "Open email draft"))
                        .padding(12)
                        .on_press_maybe(
                            (!self.exporting && self.mail_uri().is_some())
                                .then_some(Message::MailReport),
                        ),
                );
            if self.mail_uri().is_none() {
                report = report.push(self.paragraph(self.tr(
                    "Der Bericht ist zu groß für einen direkten E-Mail-Link. Kopiere oder speichere ihn stattdessen als Datei.",
                    "This report is too large for a direct email link. Copy or save it as a file instead.",
                )));
            }
            report = report
                .push(self.action("Entwurf löschen", ReportDiscard))
                .push(label(text, 12.0, Weight::Normal, MUTED));
        }
        let mut report_card=column![self.paragraph(self.t("Beschreibe den Fehler. Flightdeck ergänzt bereinigte Diagnosedaten für einen E-Mail-Bericht. Du brauchst kein zusätzliches Konto.").to_string()),self.control("Fehlerbericht erstellen",Some(Message::Toggle(Disclosure::Report)),false)].spacing(16);
        if self.expanded.contains(&Disclosure::Report) || self.report_text().is_some() {
            report_card = report_card.push(report);
        }
        column![
            self.heading(self.t("Einblick ohne private Rohlogs").to_string()),
            self.paragraph(self.t("Dieser Bericht enthält die vom lokalen Dienst freigegebenen Status- und Prüfdaten. Er enthält keine Anmeldetokens oder privaten Spielprotokolle.").to_string()),
            self.card("Problem melden",report_card),
            self.card("Community", column![
                self.paragraph(self.tr("Fragen stellen, Erfahrungen teilen und gemeinsam an Flightdeck arbeiten.", "Ask questions, share experiences and work on Flightdeck together.")),
                self.help_link("Discord-Community", HelpLink::Discord)
            ].spacing(12)),
            self.card("Store prüfen", store_view),
            diagnostics
        ]
        .spacing(20)
        .into()
    }
}
