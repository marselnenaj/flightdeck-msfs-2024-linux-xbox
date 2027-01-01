use crate::*;
use iced::widget::{column, progress_bar};
use model::Action::*;

pub(crate) fn fenix_hook_failure(data: &Value) -> Option<&str> {
    let job = &data["job"];
    // A persisted running record is not evidence that an app is still alive.
    // Current work takes precedence over the previous invocation's result.
    if model::active(job) || yes(data, "fenix_running") {
        return None;
    }
    let attempt = &data["last_attempt"];
    if (attempt.is_null() || yes(data, "last_attempt_superseded"))
        && ["installer", "repair"].contains(&s(job, "operation"))
    {
        if job["state"] == "failed" {
            return Some(s(job, "operation"));
        }
        if job["state"] == "complete" {
            return None;
        }
    }
    (attempt["scope"] == "latest_recorded_attempt"
        && attempt["status"] == "failed"
        && ["installer", "repair"].contains(&s(attempt, "operation")))
    .then(|| s(attempt, "operation"))
}

impl App {
    pub(crate) fn fenix_update_controls<'a>(&'a self, data: &'a Value) -> Element<'a, Message> {
        let mut manage = column![].spacing(14);
        if !model::active(&data["job"]) && ["preparing", "committing"].contains(&s(data, "state")) {
            manage = manage.push(self.paragraph(if yes(data, "can_retry") {
                self.tr(
                    "Die Fenix-Einrichtung wurde unterbrochen. Du kannst sie erneut starten; dein bisheriges Profil und deine Einstellungen bleiben erhalten.",
                    "Fenix setup was interrupted. You can retry; your existing profile and settings are retained.",
                )
            } else {
                self.tr(
                    "Die Fenix-Einrichtung wurde unterbrochen und muss unter Mods wiederhergestellt werden.",
                    "Fenix setup was interrupted and needs recovery under Mods.",
                )
            }));
            if yes(data, "can_retry") {
                manage = manage.push(
                    self.control(
                        self.tr("Fenix-Einrichtung erneut versuchen", "Retry Fenix setup"),
                        self.request(&Fenix("install"))
                            .map(|_| Message::Action(Fenix("install"))),
                        true,
                    ),
                );
            }
        }
        let installed = s(data, "installed_version");
        if !installed.is_empty() {
            manage = manage.push(self.paragraph(format!(
                "{}: {installed}",
                self.tr("Patch-Version", "Patch version")
            )));
        } else if data["state"] == "legacy" {
            manage = manage.push(self.paragraph(self.tr(
                "Installierter Patch: lokale Einrichtung, Version nicht bestätigt.",
                "Installed patch: local setup, version unverified.",
            )));
        }
        if installed.is_empty() && !s(data, "version").is_empty() {
            manage = manage.push(self.paragraph(format!(
                "{}: {}",
                self.tr("Verfügbarer Patch", "Available patch"),
                s(data, "version")
            )));
        }
        if yes(data, "migration_required") {
            if yes(data, "automatic_adoption_paused") {
                manage=manage.push(self.paragraph(self.tr(
                    "Nach der Wiederherstellung ist die automatische Übernahme pausiert. Du kannst sie hier erneut starten.",
                    "Automatic adoption is paused after restoration. You can start it again here.",
                )));
            }
            manage = manage.push(self.paragraph(self.tr(
                "Vorhandene Einrichtung übernehmen und auf den aktuellen Patch aktualisieren. Flightdeck prüft die Dateien und sichert den bisherigen Stand.",
                "Adopt the existing setup and update to the current patch. Flightdeck verifies the files and backs up the previous state.",
            ))).push(self.action("Einrichtung übernehmen & aktualisieren", Fenix("migrate")));
        }
        if data["patch_update"]["state"] == "checking" {
            manage = manage.push(self.paragraph(self.tr(
                "Fenix-Updates werden geprüft …",
                "Checking for Fenix updates …",
            )));
        } else if yes(&data["patch_update"], "requires_launcher_update") {
            manage = manage.push(self.paragraph(self.tr(
                "Für den neuesten Fenix-Patch ist zuerst ein Flightdeck-Update erforderlich.",
                "Update Flightdeck first to use the latest Fenix patch.",
            )));
        } else if data["patch_update"]["state"] == "failed" {
            manage = manage.push(self.paragraph(self.tr("Die Fenix-Updateprüfung ist fehlgeschlagen. Der installierte Patch bleibt nutzbar. Versuche es später erneut.", "The Fenix update check failed. Your installed patch remains available. Try again later.")));
        } else if data["patch_update"]["state"] == "complete"
            && yes(data, "installed")
            && !yes(data, "update_available")
        {
            manage = manage.push(self.paragraph(self.tr(
                "Der Fenix-Patch ist aktuell.",
                "The Fenix patch is up to date.",
            )));
        }
        if yes(data, "update_available") {
            let note = if self.is_steam() {
                self.tr(
                    "Beende Steam, MSFS und Fenix und wähle „Patch aktualisieren“.",
                    "Close Steam, MSFS and Fenix, then choose Update patch.",
                )
            } else {
                self.tr("Wird vor dem nächsten MSFS- oder Fenix-Start automatisch installiert. MSFS und Fenix vorher schließen.", "Installs automatically before the next MSFS or Fenix launch. Close MSFS and Fenix first.")
            };
            manage = manage.push(self.paragraph(format!(
                "{}: {}. {note}",
                self.tr("Neuer Fenix-Patch", "New Fenix patch"),
                s(data, "version")
            )));
        }
        manage = manage.push(
            self.control(
                self.tr("Fenix-Updates prüfen", "Check Fenix updates"),
                self.request(&Fenix("check-update"))
                    .map(|_| Message::Action(Fenix("check-update"))),
                false,
            ),
        );
        if yes(data, "update_available") {
            manage = manage.push(self.action("Patch aktualisieren", Fenix("install")));
        }
        manage.into()
    }

    fn addon_action<'a>(&self, title: &str, action: model::Action) -> Element<'a, Message> {
        let message = self.request(&action).map(|_| Message::Action(action));
        self.control(title, message, true)
    }

    /// Why MSFS would not start the Fenix companion, and what the last
    /// session observed. Shared by the Xbox and the Steam panel.
    pub(crate) fn fenix_autostart_notice<'a>(&self, data: &Value) -> Option<Element<'a, Message>> {
        let problem = match data["autostart"].as_str() {
            Some("missing") => Some(self.tr(
                "MSFS startet Fenix derzeit nicht: Der Autostart-Eintrag in exe.xml fehlt. Flightdeck trägt ihn beim nächsten MSFS-Start wieder ein, oder wähle „Einstellungen erneut anwenden“.",
                "MSFS will not start Fenix right now: the auto-start entry in exe.xml is missing. Flightdeck adds it again at the next MSFS start, or choose “Reapply settings”.",
            )),
            Some("disabled") => Some(self.tr(
                "MSFS startet Fenix derzeit nicht: Der Autostart-Eintrag in exe.xml ist ausgeschaltet. Flightdeck schaltet ihn beim nächsten MSFS-Start wieder ein, oder wähle „Einstellungen erneut anwenden“.",
                "MSFS will not start Fenix right now: the auto-start entry in exe.xml is disabled. Flightdeck enables it again at the next MSFS start, or choose “Reapply settings”.",
            )),
            Some("wrong_path") => Some(self.tr(
                "MSFS startet Fenix derzeit nicht: Der Autostart-Eintrag zeigt nicht auf den installierten Fenix-Bootstrapper. Flightdeck korrigiert ihn beim nächsten MSFS-Start, oder wähle „Einstellungen erneut anwenden“.",
                "MSFS will not start Fenix right now: the auto-start entry does not point to the installed Fenix bootstrapper. Flightdeck corrects it at the next MSFS start, or choose “Reapply settings”.",
            )),
            Some("bootstrapper_missing") => Some(self.tr(
                "MSFS kann Fenix nicht starten: FenixBootstrapper.exe fehlt im Fenix-Programmordner. Installiere das Flugzeug in der Fenix-App erneut.",
                "MSFS cannot start Fenix: FenixBootstrapper.exe is missing from the Fenix program folder. Reinstall the aircraft in the Fenix app.",
            )),
            Some("no_settings_folder") => Some(self.tr(
                "Der MSFS-Einstellungsordner mit exe.xml wurde nicht eindeutig gefunden. Starte MSFS einmal, beende es und wähle dann „Einstellungen erneut anwenden“.",
                "The MSFS settings folder with exe.xml could not be identified. Start MSFS once, quit it, then choose “Reapply settings”.",
            )),
            Some("unreadable") => Some(self.tr(
                "exe.xml im MSFS-Einstellungsordner ist ungültig, daher startet MSFS keine Add-ons. Sammle die Fenix-Logs und prüfe die Datei.",
                "exe.xml in the MSFS settings folder is invalid, so MSFS starts no add-ons. Collect the Fenix logs and check the file.",
            )),
            _ => None,
        };
        // While MSFS runs, or after a check without a session, the finished
        // session before it is the last one with a result.
        let record = &data["autostart_record"];
        let session = if record["session"]["ended_at"].is_string() {
            &record["session"]
        } else {
            &record["previous_session"]
        };
        let observed = (session.is_object() && session["ended_at"].is_string()).then(|| {
            match (session["bootstrapper_seen"] == true, session["fenix_seen"] == true) {
                (_, true) => self.tr(
                    "Letzte MSFS-Sitzung: Fenix wurde gestartet.",
                    "Last MSFS session: Fenix was started.",
                ),
                (true, false) => self.tr(
                    "Letzte MSFS-Sitzung: Der Fenix-Bootstrapper lief, hat Fenix aber nicht gestartet. Falls du die Fenix geladen hattest, sammle die Fenix-Logs und schick sie mit.",
                    "Last MSFS session: the Fenix bootstrapper ran but did not start Fenix. If you loaded the Fenix, collect the Fenix logs and include them in your report.",
                ),
                (false, false) => self.tr(
                    "Letzte MSFS-Sitzung: MSFS hat den Fenix-Bootstrapper nicht gestartet. Sammle die Fenix-Logs und schick sie mit.",
                    "Last MSFS session: MSFS did not start the Fenix bootstrapper. Collect the Fenix logs and include them in your report.",
                ),
            }
        });
        if problem.is_none() && observed.is_none() {
            return None;
        }
        let mut notice = column![].spacing(8);
        if let Some(problem) = problem {
            notice = notice.push(label(
                problem,
                14.0,
                Weight::Semibold,
                iced::color!(0xff9199),
            ));
        }
        if let Some(observed) = observed {
            notice = notice.push(self.paragraph(observed));
        }
        Some(notice.into())
    }

    fn addon_facts<'a>(&self, facts: &[(&str, bool)]) -> Element<'a, Message> {
        let mut items = row![].spacing(10);
        for (name, detected) in facts {
            items = items.push(
                container(label(
                    format!("{} {}", if *detected { "✓" } else { "–" }, name),
                    12.0,
                    Weight::Medium,
                    MUTED,
                ))
                .padding([6, 10])
                .style(|_| {
                    container::Style::default().background(BG).border(Border {
                        color: LINE,
                        width: 1.0,
                        radius: 6.0.into(),
                    })
                }),
            );
        }
        items.wrap().into()
    }

    // Only the current runtime's validated snapshot may supply feedback. Keep
    // the last error and live progress beside the next action; full checks are
    // available in the management section below.
    pub(crate) fn addon_feedback<'a>(&self, data: &Value) -> Element<'a, Message> {
        let mut content = column![].spacing(8);
        for key in ["message", "unavailable_reason", "error", "startup_error"] {
            if !s(data, key).is_empty() && !(key == "message" && data["state"] == "legacy") {
                content = content.push(self.paragraph(s(data, key).to_string()));
            }
        }
        let job = &data["job"];
        if job["state"] == "failed" || model::active(job) {
            if job["state"] == "failed" {
                content = content.push(label(
                    self.tr("Letzter Vorgang fehlgeschlagen", "Last operation failed"),
                    13.0,
                    Weight::Semibold,
                    iced::color!(0xff9199),
                ));
            }
            for key in ["message", "error"] {
                if !s(job, key).is_empty() && (key != "error" || job["error"] != job["message"]) {
                    content = content.push(self.paragraph(s(job, key).to_string()));
                }
            }
            if model::active(job) {
                let transfer = &job["transfer"];
                if !transfer.is_null() {
                    content = content.push(self.paragraph(format!(
                        "{} / {}",
                        model::bytes(model::number(&transfer["received_bytes"])),
                        if model::number(&transfer["total_bytes"]) > 0 {
                            model::bytes(model::number(&transfer["total_bytes"]))
                        } else {
                            "?".into()
                        }
                    )));
                }
                let progress = model::transfer_progress(transfer).or_else(|| {
                    job["progress"]
                        .as_f64()
                        .filter(|v| v.is_finite())
                        .map(|v| v.clamp(0.0, 100.0) as f32)
                });
                if let Some(progress) = progress {
                    content = content.push(progress_bar(0.0..=100.0, progress));
                }
            }
        }
        content.into()
    }

    fn fenix_installer(&self, manager: bool) -> Element<'_, Message> {
        column![
            self.help_link(
                "Offiziellen Installer im Fenix-Konto herunterladen",
                HelpLink::FenixInstaller
            ),
            self.input(
                "Fenix-Installer-Datei",
                "installer_path",
                "/home/…/FenixInstaller.exe",
                Some(FenixPick("installer"))
            ),
            self.control(
                if manager {
                    "Installer erneut ausführen"
                } else {
                    "Installer starten"
                },
                self.request(&Fenix("installer"))
                    .map(|_| Message::Action(Fenix("installer"))),
                !manager,
            ),
        ]
        .spacing(12)
        .into()
    }

    fn fenix_card(&self) -> Element<'_, Message> {
        let raw = self.data("fenix");
        let current = self.fresh("fenix") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let progress = presentation::fenix(data, self.status());
        let manager = yes(data, "manager_installed");
        let active = model::active(&data["job"]);
        let failure = fenix_hook_failure(data);
        let failed_repair = failure == Some("repair");
        let offer_repair = failure == Some("installer") && yes(data, "can_repair_installer");
        let supported = !progress.steps.is_empty() || data["state"] == "legacy";
        let mut content = column![].spacing(14);
        if current {
            content = content.push(self.addon_feedback(data));
            if failure.is_some() && data["job"]["state"] != "failed" {
                content = content.push(label(
                    self.tr("Letzter Vorgang fehlgeschlagen", "Last operation failed"),
                    13.0,
                    Weight::Semibold,
                    iced::color!(0xff9199),
                ));
            }
            if !progress.busy.is_empty() {
                content = content.push(self.paragraph(self.t(progress.busy).to_string()));
            }
            if active || yes(data, "fenix_running") {
                if progress.busy.is_empty() {
                    content = content.push(self.paragraph(self.t(progress.detail).to_string()));
                }
                if yes(data, "can_stop") {
                    content = content.push(self.addon_action("Fenix beenden", Fenix("stop")));
                }
            } else if supported {
                content = content.push(label(
                    self.tr(
                        if progress.ready && failure.is_none() {
                            "Einrichtung abgeschlossen"
                        } else {
                            "Als Nächstes"
                        },
                        if progress.ready && failure.is_none() {
                            "Setup complete"
                        } else {
                            "Next step"
                        },
                    ),
                    13.0,
                    Weight::Semibold,
                    self.edition.accent(),
                ));
                if failed_repair {
                    content = content
                        .push(self.paragraph(self.tr(
                            "Die letzte Reparatur ist fehlgeschlagen. Prüfe den Diagnosebericht, bevor du einen weiteren Versuch startest.",
                            "The last repair failed. Review the diagnostics before trying again.",
                        )))
                        .push(self.control(
                            "Diagnose öffnen",
                            Some(Message::Navigate(Page::Diagnostics)),
                            true,
                        ));
                } else if offer_repair {
                    content = content
                        .push(self.paragraph(self.t("Führt den Einrichtungsschritt der vorhandenen Fenix-App erneut aus. Dein Flugzeug wird dabei nicht installiert.").to_string()))
                        .push(self.addon_action("Fenix-App reparieren", Fenix("repair")));
                } else {
                    content = content.push(self.paragraph(self.t(progress.detail).to_string()));
                    if progress.ready {
                        content = content.push(self.control(
                            "Zur Übersicht und MSFS starten",
                            Some(Message::Navigate(Page::Overview)),
                            true,
                        ));
                        if data["readouts"] == false && !yes(data, "readouts_preference_retained") {
                            // Otherwise only reachable in the collapsed management section.
                            let action = Fenix("configure");
                            let message = self.request(&action).map(|_| Message::Action(action));
                            content = content.push(self.control(
                                "Einstellungen erneut anwenden",
                                message,
                                false,
                            ));
                        }
                    } else if data["state"] == "legacy" {
                        content = content.push(
                            self.action("Einrichtung übernehmen & aktualisieren", Fenix("migrate")),
                        );
                        if yes(data, "fenix_installed") {
                            content =
                                content.push(self.addon_action("Fenix öffnen", Fenix("open")));
                        } else if manager {
                            content = content
                                .push(self.addon_action("Fenix-App öffnen", Fenix("manager")));
                        }
                    } else {
                        content = match progress.next {
                            1 => content.push(self.addon_action(
                                if yes(data, "can_retry") {
                                    "Einrichtung reparieren"
                                } else {
                                    "Patch einrichten"
                                },
                                Fenix("install"),
                            )),
                            2 if manager => content
                                .push(self.addon_action("Fenix-App öffnen", Fenix("manager"))),
                            2 => content.push(self.fenix_installer(false)),
                            3 => content.push(self.addon_action("Fenix öffnen", Fenix("open"))),
                            _ => content.push(
                                self.addon_action("Einrichtung abschließen", Fenix("configure")),
                            ),
                        };
                    }
                }
            } else if yes(data, "can_restore") {
                content = content
                    .push(self.paragraph(self.t(progress.detail).to_string()))
                    .push(self.addon_action("Patch rückgängig machen", Fenix("restore")));
            }
            if supported {
                content = content.push(self.addon_facts(&[
                    (
                        self.tr("Linux-Patch", "Linux patch"),
                        yes(data, "installed") || data["state"] == "legacy",
                    ),
                    (self.tr("Fenix-App", "Fenix app"), manager),
                    (
                        self.tr("Fenix-Dateien", "Fenix files"),
                        yes(data, "fenix_installed"),
                    ),
                    (
                        self.tr("Anzeigen & Autostart", "Displays & auto-start"),
                        yes(data, "configured")
                            && data["autostart"].as_str().is_none_or(|v| v == "ready"),
                    ),
                    (
                        self.tr("Legacy-FCU-Anzeigen", "Legacy FCU readouts"),
                        yes(data, "configured") && data["readouts"] != false,
                    ),
                ]));
            }
            if let Some(notice) = self.fenix_autostart_notice(data) {
                content = content.push(notice);
            }
            let display_note = match data["display_renderer"].as_str() {
                Some("CPU") => self.tr(
                    "MSFS 2024 · CPU-Renderer · Legacy-FCU, ohne Wetterradar. Eigene Fenix-Lizenz nötig.",
                    "MSFS 2024 · CPU renderer · Legacy FCU, no weather radar. Own Fenix license required.",
                ),
                Some("GPU") => self.tr(
                    "MSFS 2024 · GPU-Renderer · Legacy-FCU. Eigene Fenix-Lizenz nötig.",
                    "MSFS 2024 · GPU renderer · Legacy FCU readouts. Own Fenix license required.",
                ),
                _ => self.tr(
                    "MSFS 2024 · Anzeigen & Legacy-FCU. Eigene Fenix-Lizenz nötig.",
                    "MSFS 2024 · Displays & Legacy FCU readouts. Own Fenix license required.",
                ),
            };
            content = content.push(self.paragraph(display_note));
            if !self.is_steam() && yes(data, "configured") && yes(data, "gpu_supported") {
                content = content.push(self.paragraph(if data["display_renderer_override"] == "CPU" {
                    self.tr(
                        "Du hast CPU-Anzeigen gewählt. Die Wahl bleibt bei Updates und Proton-Wechseln erhalten.",
                        "You chose CPU displays. The choice is kept across updates and Proton changes.",
                    )
                } else {
                    self.tr(
                        "Friert MSFS beim Laden der Fenix ein oder bleiben ihre Anzeigen schwarz, stelle unter „Verwalten & reparieren“ auf CPU-Anzeigen um. Sie sind langsamer und haben kein Wetterradar.",
                        "If MSFS freezes while the Fenix loads or its displays stay black, switch to CPU displays under “Manage & repair”. They are slower and have no weather radar.",
                    )
                }));
            }
            let mut manage = column![].spacing(14);
            let mut actions = vec![];
            if manager && !(progress.next == 2 && !offer_repair && !failed_repair && !active) {
                actions.push(("Installer & Liveries", Fenix("manager")));
            }
            if yes(data, "fenix_installed") && progress.ready {
                actions.push(("Fenix öffnen", Fenix("open")));
            }
            if yes(data, "can_repair_installer") && !offer_repair {
                actions.push(("Fenix-App reparieren", Fenix("repair")));
            }
            if yes(data, "configured") {
                actions.push(("Einstellungen erneut anwenden", Fenix("configure")));
            }
            // GPU displays share textures with the simulator; on an unverified
            // driver CPU displays are the slower fallback without that.
            let renderer_choice =
                !self.is_steam() && yes(data, "configured") && yes(data, "gpu_supported");
            if renderer_choice && data["display_renderer_override"] == "CPU" {
                actions.push(("Empfohlenen GPU-Renderer verwenden", Fenix("renderer-auto")));
            } else if renderer_choice {
                actions.push(("Fenix-Anzeigen auf der CPU zeichnen", Fenix("renderer-cpu")));
            }
            for (title, action) in actions {
                let message = self.request(&action).map(|_| Message::Action(action));
                manage = manage.push(self.control(title, message, false));
            }
            let installer_is_next = progress.next == 2
                && !manager
                && !active
                && !failed_repair
                && !yes(data, "fenix_running");
            if yes(data, "installed") && !installer_is_next {
                manage = manage
                    .push(self.paragraph(
                        self.tr("Fenix-App neu installieren", "Reinstall the Fenix app"),
                    ))
                    .push(self.fenix_installer(true));
            }
            if yes(data, "installed") || data["state"] == "legacy" {
                let action = Fenix("logs");
                let message = self.request(&action).map(|_| Message::Action(action));
                manage = manage.push(self.control("Fenix-Logs sammeln", message, false));
            }
            manage = manage.push(self.fenix_update_controls(data)).push(self.job("fenix"))
                .push(self.disclosure(Disclosure::FenixAdvanced, "Lokales Patch-Paket und Wiederherstellung", "", column![
                    self.input("Entpacktes Release (leer = geprüfter Download)", "bundle_path", self.tr("Automatisch herunterladen", "Download automatically"), Some(FenixPick("bundle"))),
                    self.paragraph(self.t("Die Wiederherstellung verwendet das Profil von vor dem Patch. Das neuere Profil bleibt als Sicherung erhalten.").to_string()),
                    self.action("Patch rückgängig machen", Fenix("restore")),
                ].spacing(14)))
                .push(self.help_link("Projekt und Anleitung", HelpLink::FenixProject));
            content = content.push(self.disclosure(
                Disclosure::FenixManage,
                self.tr("Verwalten & reparieren", "Manage & repair"),
                "",
                manage,
            ));
        } else {
            content = content.push(self.paragraph(self.tr("Der Status dieser Installation ist noch nicht verfügbar. Lade ihn erneut, bevor du die Einrichtung fortsetzt.", "The status of this installation is not available yet. Refresh before continuing setup.")));
        }
        content = content.push(self.refresh_button());
        self.disclosure(
            Disclosure::Fenix,
            "Fenix A320",
            if failed_repair {
                "Fenix-Reparatur fehlgeschlagen"
            } else {
                progress.title
            },
            content,
        )
    }

    pub(crate) fn gsx_card(&self) -> Element<'_, Message> {
        let raw = self.data("gsx");
        let current = self.fresh("gsx") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let progress = presentation::gsx(data);
        let active = model::active(&data["job"]);
        let mut content = column![
            label(self.tr("Funktion im Simulator unbestätigt", "Simulator functionality unconfirmed"), 15.0, Weight::Semibold, iced::color!(0xf5c873)),
            self.paragraph(self.tr("Flightdeck kann FSDT vorbereiten und den Autostart einrichten. Lizenz, GSX-Menü und Bodendienste sind unter Linux noch nicht verifiziert.", "Flightdeck can prepare FSDT and configure auto-start. Licensing, the GSX menu and ground services have not been verified on Linux.")),
        ].spacing(14);
        if current {
            content = content.push(self.addon_feedback(data));
            content = content.push(self.paragraph(self.t(progress.detail).to_string()));
            if active || yes(data, "manager_running") {
                if yes(data, "can_stop") {
                    content = content.push(self.addon_action("FSDT schließen", Gsx("stop")));
                }
            } else if yes(data, "can_recover") {
                content = content
                    .push(self.addon_action("GSX-Vorbereitung wiederherstellen", Gsx("recover")));
            } else if data["state"] == "available" {
                let (title, action) = match progress.next {
                    _ if yes(data, "prepared") && !yes(data, "engine_ready") => (
                        self.tr("GSX-Engine reparieren", "Repair GSX engine"),
                        Gsx("repair-engine"),
                    ),
                    1 => ("FSDT vorbereiten", Gsx("prepare")),
                    3 if yes(data, "startup_found") => {
                        ("Automatischen Start einrichten", Gsx("configure"))
                    }
                    _ => ("FSDT-Installer öffnen", Gsx("open")),
                };
                if data["idle"] == false
                    || yes(data, "busy")
                    || !["", "stopped"].contains(&s(&self.status()["game"], "state"))
                {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS oder die laufende Einrichtung, bevor du GSX änderst.",
                        "Close MSFS or the running setup before making changes to GSX.",
                    )));
                }
                if progress.ready {
                    content = content.push(self.control(
                        "Zur Übersicht und MSFS starten",
                        Some(Message::Navigate(Page::Overview)),
                        true,
                    ));
                } else {
                    content = content.push(self.addon_action(title, action));
                }
            }
            if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    (
                        self.tr("FSDT vorbereitet", "FSDT prepared"),
                        yes(data, "prepared"),
                    ),
                    (
                        self.tr("GSX-Engine", "GSX engine"),
                        yes(data, "engine_ready"),
                    ),
                    (
                        self.tr("GSX-Dateien", "GSX files"),
                        yes(data, "package_installed"),
                    ),
                    (
                        self.tr("Autostart eingerichtet", "Auto-start configured"),
                        yes(data, "configured"),
                    ),
                ]));
            }
            let mut manage = column![].spacing(14);
            if yes(data, "prepared") {
                if yes(data, "can_repair_engine") {
                    manage = manage.push(self.paragraph(self.tr(
                        "Die Engine-Reparatur lädt geprüfte FSDT-Laufzeitdateien. GSX-Produktdateien und eine gültige Lizenz werden weiterhin benötigt.",
                        "Engine repair downloads verified FSDT runtime files. GSX product files and a valid license are still required.",
                    ))).push(self.control(
                        self.tr("GSX-Engine reparieren", "Repair GSX engine"),
                        self.request(&Gsx("repair-engine"))
                            .map(|_| Message::Action(Gsx("repair-engine"))),
                        false,
                    ));
                }
                if progress.ready || active || (progress.next == 3 && yes(data, "startup_found")) {
                    manage = manage.push(self.action("FSDT-Installer öffnen", Gsx("open")));
                }
                manage = manage.push(
                    self.control(
                        "FSDT-Installer reparieren",
                        self.request(&Gsx("prepare"))
                            .map(|_| Message::Action(Gsx("prepare"))),
                        false,
                    ),
                );
            }
            if yes(data, "configured") {
                manage = manage.push(self.action("GSX-Autostart ausschalten", Gsx("disable")));
            }
            manage = manage
                .push(self.job("gsx"))
                .push(self.help_link("GSX bei FSDreamTeam", HelpLink::Gsx));
            content = content.push(self.disclosure(
                Disclosure::GsxManage,
                self.tr("Verwalten & reparieren", "Manage & repair"),
                "",
                manage,
            ));
        } else {
            content = content.push(self.paragraph(self.tr("Der Status dieser Installation ist noch nicht verfügbar. Lade ihn erneut, bevor du die Einrichtung fortsetzt.", "The status of this installation is not available yet. Refresh before continuing setup.")));
        }
        content = content.push(self.refresh_button());
        self.disclosure(Disclosure::Gsx, "GSX Pro", progress.title, content)
    }

    pub(crate) fn mobiflight_card(&self) -> Element<'_, Message> {
        let raw = self.data("mobiflight");
        let current = self.fresh("mobiflight") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let installed = yes(data, "installed");
        let module_ready = yes(data, "wasm_installed") && yes(data, "wasm_events_ready");
        let mut content = column![self.paragraph(self.tr(
            "MobiFlight verbindet Cockpit-Hardware mit MSFS. Flightdeck richtet die offizielle App, das WASM-Modul und den geprüften HID-Fix im ausgewählten MSFS-Profil ein. Die Geräteverbindung im Simulator ist noch unbestätigt.",
            "MobiFlight connects cockpit hardware to MSFS. Flightdeck prepares the official app, WASM module and verified HID fix in the selected MSFS profile. The device connection in the simulator is still unconfirmed.",
        ))].spacing(14);
        let title = if !current {
            self.tr("Status wird geladen …", "Loading status …")
        } else if yes(data, "running") {
            self.tr("MobiFlight läuft", "MobiFlight is running")
        } else if installed && !module_ready {
            self.tr(
                "App vorhanden · Einrichtung unvollständig",
                "App detected · setup incomplete",
            )
        } else if installed {
            self.tr(
                "App vorhanden · Verbindung unbestätigt",
                "App detected · connection unconfirmed",
            )
        } else {
            self.tr("MobiFlight einrichten", "Set up MobiFlight")
        };
        if current {
            content = content.push(self.addon_feedback(data));
            if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    (self.tr("App vorhanden", "App detected"), installed),
                    ("HID-Fix", data["hid_fix"] == "ready"),
                    (
                        self.tr("WASM & Ereignisse", "WASM & events"),
                        yes(data, "wasm_installed") && yes(data, "wasm_events_ready"),
                    ),
                    (self.tr("Autostart", "Auto-start"), yes(data, "startup")),
                ]));
                if !yes(data, "payload_available") {
                    content = content.push(self.paragraph(self.tr(
                        "Das MobiFlight-HID-Paket ist in diesem Flightdeck-Build nicht enthalten.",
                        "The MobiFlight HID package is not bundled in this Flightdeck build.",
                    )));
                }
                if !yes(data, "can_change") && !yes(data, "running") && !model::active(&data["job"])
                {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS und andere laufende Aufgaben, bevor du MobiFlight änderst oder öffnest.",
                        "Close MSFS and other running tasks before modifying or opening MobiFlight.",
                    )));
                }
                if yes(data, "can_stop") {
                    content = content.push(self.addon_action(
                        self.tr("MobiFlight schließen", "Close MobiFlight"),
                        Mobiflight("stop"),
                    ));
                } else if !installed {
                    content = content.push(self.addon_action(
                        self.tr("MobiFlight installieren", "Install MobiFlight"),
                        Mobiflight("install"),
                    ));
                } else if !module_ready {
                    content = content.push(self.addon_action(
                        self.tr(
                            "MobiFlight vorbereiten / reparieren",
                            "Prepare / repair MobiFlight",
                        ),
                        Mobiflight("prepare"),
                    ));
                } else {
                    content = content.push(self.addon_action(
                        self.tr("MobiFlight öffnen", "Open MobiFlight"),
                        Mobiflight("open"),
                    ));
                }
                let access = &data["device_access"];
                if access["state"] == "denied" || access["state"] == "permission_required" {
                    content = content.push(self.paragraph(self.tr(
                        "Linux verweigert den Zugriff auf ein WinWing-Gerät. Die Anleitung unten beschreibt die gezielte udev-Freigabe für deine aktive Sitzung.",
                        "Linux denies access to a WinWing device. The guide below explains a targeted udev permission for your active session.",
                    )));
                }
                if yes(access, "possible_input_remapper_grab") {
                    content = content.push(self.paragraph(self.tr(
                        "input-remapper läuft möglicherweise mit exklusivem Gerätezugriff. Prüfe seine aktiven Presets, wenn ein Gerät in MobiFlight fehlt.",
                        "input-remapper may have exclusive device access. Check its active presets if a device is missing from MobiFlight.",
                    )));
                }
                let mut manage = column![self.paragraph(self.tr(
                    "MSFS und Begleitprogramme vor Änderungen schließen. Eigene Profile und Ereignisse bleiben erhalten; unbekannte DLL-Versionen werden nicht automatisch geändert.",
                    "Close MSFS and companion apps before making changes. Custom profiles and events are retained; unknown DLL versions are left unchanged.",
                ))].spacing(14);
                if installed {
                    let secondary_action =
                        Mobiflight(if module_ready { "prepare" } else { "open" });
                    manage = manage.push(
                        self.control(
                            if module_ready {
                                self.tr(
                                    "MobiFlight vorbereiten / reparieren",
                                    "Prepare / repair MobiFlight",
                                )
                            } else {
                                self.tr("MobiFlight öffnen", "Open MobiFlight")
                            },
                            self.request(&secondary_action)
                                .map(|_| Message::Action(secondary_action)),
                            false,
                        ),
                    );
                    let startup_action = Mobiflight(if yes(data, "startup") {
                        "startup-disable"
                    } else {
                        "startup-enable"
                    });
                    manage = manage.push(
                        self.control(
                            if yes(data, "startup") {
                                self.tr(
                                    "MobiFlight-Autostart ausschalten",
                                    "Disable MobiFlight auto-start",
                                )
                            } else {
                                self.tr("MobiFlight mit MSFS starten", "Start MobiFlight with MSFS")
                            },
                            self.request(&startup_action)
                                .map(|_| Message::Action(startup_action)),
                            false,
                        ),
                    );
                }
                if data["winebus"]["state"] == "required" {
                    manage = manage.push(
                        self.control(
                            self.tr("WinWing-HID einrichten", "Configure WinWing HID"),
                            self.request(&Mobiflight("configure-hid"))
                                .map(|_| Message::Action(Mobiflight("configure-hid"))),
                            false,
                        ),
                    );
                }
                manage = manage.push(self.job("mobiflight")).push(self.help_link(
                    self.tr("MobiFlight- & Geräteanleitung", "MobiFlight & device guide"),
                    HelpLink::Mobiflight,
                ));
                content = content.push(self.disclosure(
                    Disclosure::MobiflightManage,
                    self.tr("Verwalten & reparieren", "Manage & repair"),
                    "",
                    manage,
                ));
            }
        } else {
            content = content.push(self.paragraph(self.tr(
                "Lade den Status dieser Installation erneut, bevor du fortsetzt.",
                "Refresh this installation's status before continuing.",
            )));
        }
        content = content.push(self.refresh_button());
        self.disclosure(
            Disclosure::Mobiflight,
            "MobiFlight / WinWing",
            title,
            content,
        )
    }

    pub(crate) fn ffbtools_card(&self) -> Element<'_, Message> {
        let raw = self.data("ffbtools");
        let current = self.fresh("ffbtools") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let installed = yes(data, "installed");
        let access = &data["device_access"];
        let connected = access["devices"].as_array().is_some_and(|d| !d.is_empty());
        let hid_fix = s(data, "hid_fix");
        let hid_required =
            hid_fix == "required" || (hid_fix == "ready" && data["winebus"]["state"] == "required");
        let mut content = column![self.paragraph(self.tr(
            "FFBTools steuert FliteSim-Yokes mit Force Feedback wie den CLS-60. Flightdeck richtet die offizielle App und den HID-Zugriff im ausgewählten MSFS-Profil ein. Im Simulator bisher nur mit dem CLS-60 in MSFS 2024 geprüft.",
            "FFBTools drives FliteSim force-feedback yokes such as the CLS-60. Flightdeck prepares the official app and HID access in the selected MSFS profile. Simulator use has so far been checked only with the CLS-60 in MSFS 2024.",
        ))].spacing(14);
        let title = if !current {
            self.tr("Status wird geladen …", "Loading status …")
        } else if yes(data, "running") {
            self.tr("FFBTools läuft", "FFBTools is running")
        } else if !installed {
            self.tr("FFBTools einrichten", "Set up FFBTools")
        } else if connected {
            self.tr(
                "App vorhanden · Gerät angeschlossen",
                "App detected · device connected",
            )
        } else {
            self.tr(
                "App vorhanden · kein Gerät angeschlossen",
                "App detected · no device connected",
            )
        };
        if current {
            content = content.push(self.addon_feedback(data));
            if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    (self.tr("App vorhanden", "App detected"), installed),
                    (
                        self.tr("HID-Zugriff", "HID access"),
                        hid_fix == "ready"
                            && data["winebus"]["state"] == "ready"
                            && access["state"] != "permission_required",
                    ),
                    (
                        self.tr("Gerät angeschlossen", "Device connected"),
                        connected,
                    ),
                    (self.tr("Autostart", "Auto-start"), yes(data, "startup")),
                ]));
                if !yes(data, "payload_available") && hid_fix != "ready" {
                    content = content.push(self.paragraph(self.tr(
                        "Das FFBTools-HID-Paket ist in diesem Flightdeck-Build nicht enthalten.",
                        "The FFBTools HID package is not bundled in this Flightdeck build.",
                    )));
                }
                if !yes(data, "can_change") && !yes(data, "running") && !model::active(&data["job"])
                {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS und andere laufende Aufgaben, bevor du FFBTools änderst oder öffnest.",
                        "Close MSFS and other running tasks before modifying or opening FFBTools.",
                    )));
                }
                let (label, action) = if yes(data, "can_stop") {
                    (self.tr("FFBTools schließen", "Close FFBTools"), "stop")
                } else if !installed {
                    (
                        self.tr("FFBTools installieren", "Install FFBTools"),
                        "install",
                    )
                } else if hid_required {
                    (
                        self.tr("HID-Zugriff einrichten", "Configure HID access"),
                        "configure-hid",
                    )
                } else {
                    (self.tr("FFBTools öffnen", "Open FFBTools"), "open")
                };
                content = content.push(self.addon_action(label, Ffbtools(action)));
                if access["state"] == "permission_required" {
                    content = content.push(self.paragraph(self.tr(
                        "Linux verweigert den Zugriff auf dein FliteSim-Gerät. Führe diesen Befehl einmal in einem Terminal aus. Er fragt nach deinem Administratorpasswort und gibt nur FliteSim-Geräte frei. Bleibt dieser Hinweis danach stehen, verbinde das Gerät neu.",
                        "Linux denies access to your FliteSim device. Run this command once in a terminal. It asks for your administrator password and allows access to FliteSim devices only. If this message stays, reconnect the device.",
                    )));
                    let command = s(access, "udev_command");
                    if !command.is_empty() {
                        // The interface font joins `--` into one dash.
                        content = content.push(
                            iced::widget::container(
                                iced::widget::text(command.to_string())
                                    .size(13)
                                    .line_height(1.5)
                                    .font(iced::Font::MONOSPACE)
                                    .color(INK),
                            )
                            .padding([12, 14])
                            .width(Length::Fill)
                            .style(|_| {
                                iced::widget::container::Style::default()
                                    .background(BG)
                                    .border(iced::border::rounded(8).width(1).color(LINE))
                            }),
                        );
                        content = content.push(self.control(
                            self.tr("Befehl kopieren", "Copy command"),
                            Some(Message::CopyFfbtoolsAccess),
                            false,
                        ));
                    }
                }
                let mut manage = column![self.paragraph(self.tr(
                    "MSFS und Begleitprogramme vor Änderungen schließen. Firmware nur unter Windows aktualisieren. Eigene FFBTools-Profile bleiben erhalten.",
                    "Close MSFS and companion apps before making changes. Update firmware on Windows only. Your FFBTools profiles are retained.",
                ))].spacing(14);
                if installed {
                    let (label, action) = if yes(data, "startup") {
                        (
                            self.tr(
                                "FFBTools-Autostart ausschalten",
                                "Disable FFBTools auto-start",
                            ),
                            Ffbtools("startup-disable"),
                        )
                    } else {
                        (
                            self.tr("FFBTools mit MSFS starten", "Start FFBTools with MSFS"),
                            Ffbtools("startup-enable"),
                        )
                    };
                    manage = manage.push(self.control(
                        label,
                        self.request(&action).map(|_| Message::Action(action)),
                        false,
                    ));
                }
                manage = manage.push(self.job("ffbtools")).push(self.help_link(
                    self.tr("FFBTools- & Geräteanleitung", "FFBTools & device guide"),
                    HelpLink::Ffbtools,
                ));
                content = content.push(self.disclosure(
                    Disclosure::FfbtoolsManage,
                    self.tr("Verwalten & reparieren", "Manage & repair"),
                    "",
                    manage,
                ));
            }
        } else {
            content = content.push(self.paragraph(self.tr(
                "Lade den Status dieser Installation erneut, bevor du fortsetzt.",
                "Refresh this installation's status before continuing.",
            )));
        }
        content = content.push(self.refresh_button());
        self.disclosure(Disclosure::Ffbtools, "FliteSim FFBTools", title, content)
    }

    fn navigraph_installer(&self, app: &'static str, rerun: bool) -> Element<'_, Message> {
        let (download, title, field, placeholder, operation, button) = if app == "hub" {
            (
                "Navigraph Hub bei Navigraph herunterladen",
                "Navigraph-Hub-Installer-Datei",
                "navigraph_hub_installer_path",
                "/home/…/Navigraph Hub.exe",
                "install-hub",
                if rerun {
                    "Navigraph Hub neu installieren"
                } else {
                    "Navigraph Hub installieren"
                },
            )
        } else {
            (
                "Simlink bei Navigraph herunterladen",
                "Simlink-Installer-Datei",
                "navigraph_simlink_installer_path",
                "/home/…/Navigraph+Simlink.exe",
                "install-simlink",
                if rerun {
                    "Simlink neu installieren"
                } else {
                    "Simlink installieren"
                },
            )
        };
        column![
            self.help_link(download, HelpLink::Navigraph),
            self.input(title, field, placeholder, Some(NavigraphPick(app))),
            self.control(
                button,
                self.request(&Navigraph(operation))
                    .map(|_| Message::Action(Navigraph(operation))),
                !rerun,
            ),
        ]
        .spacing(12)
        .into()
    }

    pub(crate) fn navigraph_card(&self) -> Element<'_, Message> {
        let raw = self.data("navigraph");
        let current = self.fresh("navigraph") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let progress = presentation::navigraph(data);
        let active = model::active(&data["job"]);
        let packages: Vec<_> = data["packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut content = column![
            label(self.tr("Von Navigraph nicht offiziell unterstützt", "Not officially supported by Navigraph"), 15.0, Weight::Semibold, iced::color!(0xf5c873)),
            self.paragraph(self.tr("Flightdeck installiert Navigraph Hub für Navdata und Simlink für die Flugzeugposition in Navigraph Charts, jeweils im Profil dieser MSFS-Version. Anmeldung und Abonnement bleiben bei Navigraph.", "Flightdeck installs Navigraph Hub for navdata and Simlink for the aircraft position in Navigraph Charts, each in this MSFS edition's profile. Sign-in and subscription remain with Navigraph.")),
        ].spacing(14);
        if current {
            content = content.push(self.addon_feedback(data));
            content = content.push(self.paragraph(self.t(progress.detail).to_string()));
            if active || yes(data, "hub_running") || yes(data, "simlink_running") {
                if yes(data, "can_stop") {
                    content =
                        content.push(self.addon_action("Navigraph schließen", Navigraph("stop")));
                }
            } else if data["state"] == "available" {
                if data["idle"] == false
                    || yes(data, "busy")
                    || !["", "stopped"].contains(&s(&self.status()["game"], "state"))
                {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS oder die laufende Einrichtung, bevor du Navigraph änderst.",
                        "Close MSFS or the running setup before making changes to Navigraph.",
                    )));
                }
                content = match progress.next {
                    0 => content.push(self.control(
                        "Zur Übersicht und MSFS starten",
                        Some(Message::Navigate(Page::Overview)),
                        true,
                    )),
                    1 => content.push(
                        self.addon_action("Navigraph-Anmeldung einrichten", Navigraph("handler")),
                    ),
                    2 => content.push(self.navigraph_installer("hub", false)),
                    3 => content
                        .push(self.addon_action("Navigraph Hub öffnen", Navigraph("open-hub"))),
                    4 => content.push(self.navigraph_installer("simlink", false)),
                    5 => content.push(
                        self.addon_action("Simlink öffnen und anmelden", Navigraph("open-simlink")),
                    ),
                    _ => content.push(
                        self.addon_action("Simlink-Autostart einrichten", Navigraph("configure")),
                    ),
                };
            }
            if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    (self.tr("Anmeldung", "Sign-in"), yes(data, "handler")),
                    ("Navigraph Hub", yes(data, "hub_installed")),
                    ("Navdata", !packages.is_empty()),
                    ("Simlink", yes(data, "simlink_installed")),
                    (
                        self.tr("Simlink-Anmeldung", "Simlink sign-in"),
                        yes(data, "simlink_signed_in"),
                    ),
                    (
                        self.tr("Simlink-Autostart", "Simlink auto-start"),
                        yes(data, "startup"),
                    ),
                ]));
                if !packages.is_empty() {
                    content = content.push(self.paragraph(format!(
                        "{}: {}",
                        self.tr(
                            "Navigraph-Pakete im Community-Ordner",
                            "Navigraph packages in the Community folder"
                        ),
                        packages.join(", ")
                    )));
                }
            }
            let mut manage = column![].spacing(14);
            if yes(data, "hub_installed") {
                if progress.next != 3 {
                    manage =
                        manage.push(self.action("Navigraph Hub öffnen", Navigraph("open-hub")));
                }
                manage = manage.push(self.navigraph_installer("hub", true));
            }
            if yes(data, "simlink_installed") {
                if progress.next != 5 {
                    manage = manage.push(self.action("Simlink öffnen", Navigraph("open-simlink")));
                }
                manage = manage.push(self.navigraph_installer("simlink", true));
            } else if progress.next != 4 && data["state"] == "available" {
                manage = manage.push(self.navigraph_installer("simlink", false));
            }
            if yes(data, "startup") {
                manage =
                    manage.push(self.action("Simlink-Autostart ausschalten", Navigraph("disable")));
            }
            manage = manage
                .push(self.job("navigraph"))
                .push(self.help_link("Navigraph-Downloads", HelpLink::Navigraph));
            content = content.push(self.disclosure(
                Disclosure::NavigraphManage,
                self.tr("Verwalten & reparieren", "Manage & repair"),
                "",
                manage,
            ));
        } else {
            content = content.push(self.paragraph(self.tr("Der Status dieser Installation ist noch nicht verfügbar. Lade ihn erneut, bevor du die Einrichtung fortsetzt.", "The status of this installation is not available yet. Refresh before continuing setup.")));
        }
        content = content.push(self.refresh_button());
        self.disclosure(Disclosure::Navigraph, "Navigraph", progress.title, content)
    }

    pub(crate) fn orbx_card(&self) -> Element<'_, Message> {
        let raw = self.data("orbx");
        let current = self.fresh("orbx") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let active = model::active(&data["job"]);
        let installed = yes(data, "installed");
        let configured = yes(data, "configured");
        let title = if active {
            if data["job"]["operation"] == "open" {
                "Orbx Central ist geöffnet"
            } else {
                "Orbx Central wird eingerichtet …"
            }
        } else if installed && configured {
            "Orbx lokal eingerichtet · Funktion unbestätigt"
        } else {
            "Orbx-Central-Einrichtung"
        };
        let mut content=column![self.paragraph(self.tr(
            "Orbx Central verwaltet deine Orbx-Szenerien im vorhandenen Windows-Profil dieser MSFS-Installation. Anmeldung und Produktlizenzen bleiben bei Orbx.",
            "Orbx Central manages your Orbx scenery in this MSFS installation's existing Windows profile. Sign-in and product licenses remain with Orbx."))].spacing(14);
        if current {
            content = content.push(self.addon_feedback(data));
            if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    ("Orbx Central", installed),
                    (
                        self.tr("Simulatorerkennung", "Simulator detection"),
                        configured,
                    ),
                ]));
                if !yes(data, "can_change") && !yes(data, "running") && !active {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS und andere laufende Aufgaben, bevor du Orbx einrichtest oder öffnest.",
                        "Close MSFS and other running tasks before setting up or opening Orbx.",
                    )));
                }
                if yes(data, "can_stop") {
                    content =
                        content.push(self.addon_action("Orbx Central schließen", Orbx("stop")));
                } else if !active && !yes(data, "running") {
                    if !yes(data, "settings_found") {
                        content=content.push(self.paragraph(self.tr("Starte MSFS einmal, damit Orbx seine Einstellungen und den Community-Ordner findet.","Start MSFS once so Orbx can find its settings and Community folder.")));
                    } else if !installed {
                        content = content
                            .push(self.addon_action("Orbx Central einrichten", Orbx("install")));
                    } else if !configured {
                        content =
                            content.push(self.addon_action(
                                "Orbx-Simulatorerkennung einrichten",
                                Orbx("configure"),
                            ));
                    } else if yes(data, "worker_busy") {
                        content=content.push(self.paragraph(self.tr("Schließe andere Orbx-Central-Instanzen, bevor du Orbx für diese Installation öffnest.","Close other Orbx Central instances before opening Orbx for this installation.")));
                    } else {
                        content =
                            content.push(self.addon_action("Orbx Central öffnen", Orbx("open")));
                    }
                }
                let manage = column![
                    self.action("Orbx-Einrichtung erneut prüfen", Orbx("install")),
                    self.job("orbx"),
                    self.help_link("Orbx Central bei Orbx", HelpLink::Orbx)
                ]
                .spacing(14);
                content = content.push(self.disclosure(
                    Disclosure::OrbxManage,
                    self.tr("Verwalten & reparieren", "Manage & repair"),
                    "",
                    manage,
                ));
            }
        } else {
            content=content.push(self.paragraph(self.tr("Der Status dieser Installation ist noch nicht verfügbar. Lade ihn erneut, bevor du die Einrichtung fortsetzt.","The status of this installation is not available yet. Refresh before continuing setup.")));
        }
        content = content.push(self.refresh_button());
        self.disclosure(Disclosure::Orbx, "Orbx Central", self.t(title), content)
    }

    pub(crate) fn sayintentions_card(&self) -> Element<'_, Message> {
        let raw = self.data("sayintentions");
        let current = self.fresh("sayintentions") && s(raw, "runtime_path") == self.runtime();
        let data = if current { raw } else { &Value::Null };
        let active = model::active(&data["job"]);
        let prepared = yes(data, "prepared");
        let hub_installed = yes(data, "hub_installed");
        let client_installed = yes(data, "client_installed");
        let packages: Vec<&str> = data["community_packages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let title = if active {
            match data["job"]["operation"].as_str() {
                Some("open" | "open-client") => "SayIntentions.AI ist geöffnet",
                Some("recover") => "SayIntentions-Profil wird wiederhergestellt …",
                _ => "SayIntentions.AI wird eingerichtet …",
            }
        } else if yes(data, "running") {
            "SayIntentions.AI läuft"
        } else if yes(data, "can_recover") {
            "SayIntentions-Einrichtung unterbrochen"
        } else if prepared && client_installed && yes(data, "startup") {
            "SayIntentions.AI eingerichtet · Autostart aktiv"
        } else if prepared && client_installed {
            "SayIntentions.AI eingerichtet · Flugbetrieb unbestätigt"
        } else if prepared {
            "Update Hub bereit · Im Hub anmelden"
        } else {
            "SayIntentions.AI-Einrichtung"
        };
        let mut content = column![self.paragraph(self.tr(
            "SayIntentions.AI läuft im vorhandenen Windows-Profil dieser MSFS-Installation. Flightdeck installiert .NET 4.8, Visual C++, WebView2 und den Update Hub in einer isolierten Profilkopie, damit dein Proton-/Wine-Profil geschützt bleibt.",
            "SayIntentions.AI runs in this MSFS installation's existing Windows profile. Flightdeck installs .NET 4.8, Visual C++, WebView2 and the Update Hub in an isolated profile copy so your Proton/Wine prefix stays safe."
        ))]
        .spacing(14);
        if current {
            content = content.push(self.addon_feedback(data));
            if yes(data, "can_recover") {
                content = content.push(self.addon_action(
                    "Vorheriges Profil wiederherstellen",
                    SayIntentions("recover"),
                ));
            } else if data["state"] == "available" {
                content = content.push(self.addon_facts(&[
                    (".NET 4.8", yes(data, "dotnet_ready")),
                    ("Visual C++ x64", yes(data, "vc_runtime_ready")),
                    ("WebView2", yes(data, "webview2_ready")),
                    ("Update Hub", hub_installed),
                    ("Client", client_installed),
                    (
                        self.tr("Autostart mit MSFS", "Auto-start with MSFS"),
                        yes(data, "startup"),
                    ),
                ]));
                if !packages.is_empty() {
                    content = content.push(self.paragraph(format!(
                        "{}: {}",
                        self.tr(
                            "SayIntentions-Pakete im Community-Ordner",
                            "SayIntentions packages in the Community folder"
                        ),
                        packages.join(", ")
                    )));
                }
                if self.is_steam() && prepared && client_installed && !yes(data, "game_running") {
                    content = content.push(self.paragraph(self.tr(
                        "Für Steam-MSFS: Aktiviere den Autostart mit MSFS oder starte zuerst MSFS und öffne SayIntentions.AI danach. Läuft SayIntentions.AI schon vor dem Steam-Start, wartet Proton (waitforexitandrun) auf das beendete Profil.",
                        "For Steam MSFS: enable auto-start with MSFS, or start MSFS first and open SayIntentions.AI afterwards. Leaving SayIntentions.AI running before starting Steam causes Proton (waitforexitandrun) to wait for the profile to exit."
                    )));
                }
                if !yes(data, "can_change")
                    && !yes(data, "can_open_client")
                    && !yes(data, "running")
                    && !active
                {
                    content = content.push(self.paragraph(self.tr(
                        "Beende MSFS und andere laufende Aufgaben, bevor du SayIntentions.AI einrichtest oder öffnest.",
                        "Close MSFS and other running tasks before setting up or opening SayIntentions.AI.",
                    )));
                }
                if yes(data, "can_stop") {
                    content = content.push(
                        self.addon_action("SayIntentions.AI schließen", SayIntentions("stop")),
                    );
                } else if !active && !yes(data, "running") {
                    if !prepared {
                        content = content.push(self.addon_action(
                            "SayIntentions.AI vorbereiten",
                            SayIntentions("prepare"),
                        ));
                    } else if client_installed {
                        content =
                            content.push(self.addon_action(
                                "SayIntentions.AI öffnen",
                                SayIntentions("open-client"),
                            ));
                        if !yes(data, "startup")
                            && yes(data, "settings_found")
                            && yes(data, "can_change")
                        {
                            content = content.push(self.action(
                                "SayIntentions.AI mit MSFS starten",
                                SayIntentions("startup-enable"),
                            ));
                        } else if !yes(data, "settings_found") {
                            content = content.push(self.paragraph(self.tr(
                                "Starte MSFS einmal, damit der Einstellungsordner mit exe.xml für den Autostart gefunden wird.",
                                "Start MSFS once so the settings folder with exe.xml can be found for auto-start.",
                            )));
                        }
                    } else {
                        content = content.push(self.addon_action(
                            "SayIntentions-Update-Hub öffnen",
                            SayIntentions("open"),
                        ));
                    }
                }
                let mut manage = column![
                    self.input(
                        "Optional: eigener Update-Hub-Installer (.exe)",
                        "sayintentions_installer_path",
                        "/home/…/SayIntentionsAI_UpdateHub.exe",
                        Some(SayIntentionsPick),
                    ),
                    self.action(
                        "SayIntentions-Einrichtung prüfen / reparieren",
                        SayIntentions("prepare"),
                    ),
                ]
                .spacing(14);
                if client_installed {
                    manage = manage.push(self.action(
                        if yes(data, "startup") {
                            "SayIntentions-Autostart ausschalten"
                        } else {
                            "SayIntentions.AI mit MSFS starten"
                        },
                        SayIntentions(if yes(data, "startup") {
                            "startup-disable"
                        } else {
                            "startup-enable"
                        }),
                    ));
                }
                if hub_installed && client_installed {
                    manage = manage.push(
                        self.action("SayIntentions-Update-Hub öffnen", SayIntentions("open")),
                    );
                }
                manage = manage
                    .push(self.job("sayintentions"))
                    .push(self.help_link("SayIntentions.AI-Website", HelpLink::SayIntentions));
                content = content.push(self.disclosure(
                    Disclosure::SayIntentionsManage,
                    self.tr("Verwalten & reparieren", "Manage & repair"),
                    "",
                    manage,
                ));
            }
        } else {
            content = content.push(self.paragraph(self.tr(
                "Der Status dieser Installation ist noch nicht verfügbar. Lade ihn erneut, bevor du die Einrichtung fortsetzt.",
                "The status of this installation is not available yet. Refresh before continuing setup.",
            )));
        }
        content = content.push(self.refresh_button());
        self.disclosure(
            Disclosure::SayIntentions,
            "SayIntentions.AI",
            self.t(title),
            content,
        )
    }

    pub(crate) fn community_card(&self) -> Element<'_, Message> {
        let mods = self.data("mods");
        let mut inventory = column![
            row![
                self.action("Community-Ordner öffnen", ModsOpen),
                self.refresh_button()
            ]
            .spacing(10)
            .wrap(),
            self.job("mods"),
            self.paragraph(s(mods, "folder_path")),
        ]
        .spacing(16);
        let job = &mods["job"];
        if job["state"] == "ready" && job["operation"] == "remove" {
            inventory=inventory.push(self.card("Deinstallation prüfen",column![
                self.pairs(job,&[("addon_id","Add-on"),("entry_path","Betroffener Eintrag")]),
                self.paragraph(if yes(job,"is_link") { self.tr("Nur die Verknüpfung im Community-Ordner wird entfernt. Die Originaldateien bleiben erhalten.","Only the link in the Community folder will be removed. The original files will be kept.").to_string() } else { format!("{} · {}",model::bytes(model::number(&job["bytes"])),self.tr("Der ausgewählte Add-on-Ordner wird dauerhaft gelöscht, einschließlich darin gespeicherter Einstellungen.","The selected add-on folder and any settings it contains will be permanently deleted.")) }),
                self.actions(&[("Deinstallieren",ModsRemove),("Abbrechen",ModsDiscard)])].spacing(16)));
        } else if self.request(&ModsDiscard).is_some() {
            inventory = inventory.push(self.action("Abbrechen", ModsDiscard));
        }
        if let Some(path) = job["quarantine_path"].as_str() {
            inventory = inventory.push(self.paragraph(format!(
                "{}: {path}",
                self.tr("Zurückgehaltener Zwischenordner", "Retained staging folder")
            )));
        }
        if mods["state"] == "ready" {
            inventory = inventory.push(label(
                format!(
                    "{}: {}",
                    self.tr("Gefundene Ordner", "Folders found"),
                    model::number(&mods["count"])
                ),
                18.0,
                Weight::Semibold,
                INK,
            ));
            if mods["mods"].as_array().is_some_and(Vec::is_empty) {
                inventory=inventory.push(self.paragraph(self.t("Noch keine Add-ons in diesem Community-Ordner.").to_string()))
                    .push(self.paragraph(self.t("Öffne den Ordner und folge der Installationsanleitung deines Add-on-Anbieters. Aktualisiere danach diese Liste.").to_string()));
            }
        }
        for item in mods["mods"].as_array().into_iter().flatten().take(500) {
            inventory = inventory
                .push(separator())
                .push(label(
                    if s(item, "name").is_empty() {
                        s(item, "id")
                    } else {
                        s(item, "name")
                    },
                    18.0,
                    Weight::Semibold,
                    INK,
                ))
                .push(self.pairs(
                    item,
                    &[
                        ("creator", "Ersteller"),
                        ("version", "Version"),
                        ("id", "Ordner"),
                        ("status", "Status"),
                    ],
                ));
            if yes(mods, "can_remove") {
                inventory = inventory.push(self.action(
                    "Deinstallation prüfen",
                    ModsPreview(s(item, "id").to_string()),
                ));
            }
        }
        if yes(mods, "limited") {
            inventory = inventory.push(
                self.paragraph(
                    self.t("Die Liste ist begrenzt und zeigt möglicherweise nicht alle Ordner.")
                        .to_string(),
                ),
            );
        }
        self.card("Community-Ordner", inventory)
    }
    pub(crate) fn mods_page(&self) -> Element<'_, Message> {
        let mut page = column![
            self.heading(self.t("Deine Add-ons").to_string()),
            self.paragraph(
                self.t("Öffne die Einrichtung eines Add-ons oder verwalte unten deinen Community-Ordner.")
                    .to_string()
            ),
        ]
        .spacing(16);
        if s(&self.status()["cloud"], "state") == "attention" {
            page = page.push(
                container(
                    column![
                        label(
                            self.tr(
                                "Für deine Spielstände steht eine Aktion aus. Öffne „Spielstände“, bevor du Add-ons einrichtest oder änderst.",
                                "A cloud-save notice needs your attention. Open Saves before setting up or changing add-ons.",
                            ),
                            14.0,
                            Weight::Semibold,
                            iced::color!(0xf2cb78)
                        ),
                        self.control(
                            self.tr("Spielstände öffnen", "Open Saves"),
                            Some(Message::Navigate(Page::Saves)),
                            false
                        )
                    ]
                    .spacing(10),
                )
                .padding(16)
                .width(Length::Fill)
                .style(card_style),
            );
        }
        page.push(self.fenix_card())
            .push(self.gsx_card())
            .push(self.navigraph_card())
            .push(self.orbx_card())
            .push(self.mobiflight_card())
            .push(self.ffbtools_card())
            .push(self.sayintentions_card())
            .push(self.community_card())
            .push(self.paragraph(self.tr(
                "Fenix und GSX vollständig deinstallieren: Öffne den jeweiligen offiziellen Installer oben. Das Entfernen eines Community-Eintrags entfernt keine Windows-Begleitprogramme.",
                "To fully uninstall Fenix or GSX, open its official installer above. Removing a Community entry does not uninstall Windows companion applications.",
            )))
            .push(
                self.paragraph(
                    self.t("Diese Liste zeigt Dateien im Community-Ordner. Sie bestätigt weder eine Lizenz noch die Kompatibilität eines Add-ons mit MSFS oder Linux.")
                        .to_string(),
                ),
            )
            .into()
    }
}
