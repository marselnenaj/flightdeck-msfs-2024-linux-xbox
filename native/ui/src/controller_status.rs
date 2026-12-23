use crate::*;
use serde_json::json;

impl App {
    fn mod_recovery_needed(&self) -> bool {
        self.status()["runtime"]["checks"]
            .as_array()
            .is_some_and(|checks| {
                checks.iter().any(|c| {
                    c["ok"] == false
                        && matches!(
                            s(c, "id"),
                            "gsx"
                                | "gsx_setup"
                                | "sayintentions"
                                | "sayintentions_setup"
                                | "fenix_setup"
                        )
                })
            })
    }
    pub fn launch_label(&self) -> &str {
        if self.status()["game"]["state"] == "starting" && self.is_steam() {
            self.tr(
                "Steam startet den Simulator …",
                "Steam is starting the simulator …",
            )
        } else if self.pending_action == Some(Action::Launch) {
            self.tr("Start wird vorbereitet …", "Preparing launch …")
        } else if self.pending_action == Some(Action::Stop)
            || self.status()["game"]["state"] == "stopping"
        {
            self.tr("Simulator wird beendet …", "Stopping simulator …")
        } else if self.status()["cloud"]["state"] == "syncing" {
            if self.status()["cloud"]["phase"] == "recovery" {
                self.tr("Sitzung wird geprüft …", "Checking session …")
            } else if self.status()["cloud"]["phase"] == "after_exit" {
                self.tr("Spielstände sichern …", "Saving progress …")
            } else {
                self.tr("Spielstände abgleichen …", "Syncing saves …")
            }
        } else if yes(&self.status()["game"], "can_stop") {
            self.tr("Simulator beenden", "Stop simulator")
        } else if matches!(s(&self.status()["game"], "state"), "running" | "external") {
            self.tr("Simulator läuft", "Simulator is running")
        } else if self.status()["game"]["state"] == "starting" {
            self.tr("Simulator wird gestartet …", "Starting simulator …")
        } else if self.reserved() {
            self.tr("Vorgang läuft …", "Working …")
        } else if self.status()["cloud"]["state"] == "attention" {
            self.tr("Start blockiert", "Launch blocked")
        } else if !yes(&self.status()["runtime"], "configured")
            || !yes(&self.status()["runtime"], "ready")
        {
            if self.mod_recovery_needed() {
                self.tr("Mods öffnen", "Open Mods")
            } else {
                self.tr("Simulator einrichten", "Set up simulator")
            }
        } else {
            self.tr("Simulator starten", "Start simulator")
        }
    }
    pub fn launch_message(&self) -> Option<Message> {
        if self.request(&Action::Stop).is_some() {
            Some(Message::Action(Action::Stop))
        } else if self.request(&Action::Launch).is_some() {
            Some(Message::Action(Action::Launch))
        } else if self.online && !yes(&self.status()["runtime"], "ready") {
            Some(Message::Navigate(if self.mod_recovery_needed() {
                Page::Mods
            } else {
                Page::Setup
            }))
        } else {
            None
        }
    }
    pub(crate) fn session_failed(&self) -> bool {
        self.online
            && !self.pending
            && self.status()["game"]["state"] == "stopped"
            && self.status()["cloud"]["state"] != "syncing"
            && self.status()["game"]["exit_code"]
                .as_i64()
                .is_some_and(|code| ![0, 130, 143].contains(&code))
    }
    /// The launch note, naming the process that still blocks a fenced session.
    pub fn launch_note(&self) -> std::borrow::Cow<'_, str> {
        let note = self.launch_note_text();
        let process = &self.status()["cloud"]["error_details"]["blocking_process"];
        if self.status()["cloud"]["state"] == "attention"
            && self.status()["cloud"]["error_code"] == "unsafe_session"
            && let (Some(name), Some(pid)) = (process["name"].as_str(), process["pid"].as_u64())
        {
            return format!(
                "{note} {}: {name} (PID {pid}{})",
                self.tr("Prozess", "Process"),
                if process["unkillable"] == true {
                    self.tr(", Zustand D", ", state D")
                } else {
                    ""
                }
            )
            .into();
        }
        note.into()
    }
    fn launch_note_text(&self) -> &str {
        if self.is_steam() {
            if !s(&self.status()["game"], "message").is_empty() {
                return s(&self.status()["game"], "message");
            }
            return self.tr(
                "Start und Spielupdates werden von Steam verwaltet.",
                "Steam manages game launch and updates.",
            );
        }
        if self.pending_action == Some(Action::Launch) {
            self.tr(
                "Dein Start wurde angefordert. Flightdeck bereitet den Simulator vor.",
                "Launch requested. Flightdeck is preparing the simulator.",
            )
        } else if self.pending_action == Some(Action::Stop)
            || self.status()["game"]["state"] == "stopping"
        {
            self.tr(
                "Flightdeck wartet, bis die Prozesse des Simulators geschlossen sind.",
                "Flightdeck is waiting for the simulator's processes to close.",
            )
        } else if ["syncing", "attention"].contains(&s(&self.status()["cloud"], "state"))
            && !s(&self.status()["cloud"], "message").is_empty()
        {
            s(&self.status()["cloud"], "message")
        } else if !self.online {
            self.tr(
                "Warte auf den aktuellen Installationsstatus.",
                "Waiting for the current installation status.",
            )
        } else if self.reserved() {
            self.tr(
                "Es läuft gerade ein Vorgang. Der Start wird danach wieder freigegeben.",
                "An operation is currently in progress. Launch will become available once it finishes.",
            )
        } else if !yes(&self.status()["runtime"], "configured")
            || !yes(&self.status()["runtime"], "ready")
        {
            if self.mod_recovery_needed() {
                self.tr(
                    "Eine Add-on-Einrichtung ist unvollständig. Öffne Mods, um sie wiederherzustellen.",
                    "An add-on setup is incomplete. Open Mods to recover it.",
                )
            } else {
                self.tr(
                    "Richte deine Installation vor dem ersten Start ein.",
                    "Set up your installation before the first launch.",
                )
            }
        } else if self.session_failed() {
            self.tr(
                "Die letzte Simulator-Sitzung ist fehlgeschlagen. Details findest du unter Diagnose; du kannst erneut starten.",
                "The last simulator session failed. Check Diagnostics for details; you can try starting again.",
            )
        } else if yes(&self.status()["cloud"], "enabled") {
            self.tr(
                "Deine Spielstände werden vor dem Start automatisch abgeglichen.",
                "Your saves are synced automatically before starting.",
            )
        } else {
            self.tr(
                "Der automatische Cloud-Abgleich ist für diese Installation nicht aktiv.",
                "Automatic cloud sync is not active for this installation.",
            )
        }
    }
    pub fn launch_state(&self) -> &str {
        if self.pending_action == Some(Action::Launch) {
            return self.tr("Start wird vorbereitet …", "Preparing launch …");
        }
        if self.pending_action == Some(Action::Stop) {
            return self.tr("Simulator wird beendet …", "Stopping simulator …");
        }
        if !self.online {
            return self.tr("Verbindung wird hergestellt …", "Connecting …");
        }
        if self.status()["cloud"]["state"] == "attention" {
            return self.tr(
                "Start blockiert · Hinweis beachten",
                "Launch blocked · check the message",
            );
        }
        if self.status()["cloud"]["state"] == "syncing" {
            if self.status()["cloud"]["phase"] == "recovery" {
                return self.tr("Sitzung wird geprüft …", "Checking session …");
            }
            return self.tr(
                "Cloud-Abgleich · Status unten beachten",
                "Cloud sync · check status below",
            );
        }
        if self.reserved() {
            return self.tr("Vorgang läuft …", "Working …");
        }
        match s(&self.status()["game"], "state") {
            "starting" => self.tr("Simulator wird gestartet …", "Starting simulator …"),
            "running" => self.tr("Simulator läuft", "Simulator is running"),
            "stopping" => self.tr("Simulator wird beendet …", "Stopping simulator …"),
            "external" => self.tr(
                "Installation wird außerhalb von Flightdeck verwendet",
                "Installation is in use outside Flightdeck",
            ),
            "stopped" if self.session_failed() => self.tr(
                "Simulator-Sitzung fehlgeschlagen",
                "Simulator session failed",
            ),
            "stopped" if yes(&self.status()["runtime"], "ready") => {
                self.tr("Bereit zum Start", "Ready to start")
            }
            "stopped" => self.tr("Einrichtung erforderlich", "Setup required"),
            _ => self.tr("Status unbekannt", "Unknown state"),
        }
    }
    pub fn report_text(&self) -> Option<String> {
        let report = &self.data("problem-reports")["draft"]["report"];
        (!self.report_dirty && self.fresh("problem-reports") && report.is_object())
            .then(|| serde_json::to_string_pretty(report).ok())
            .flatten()
    }
    pub fn mail_uri(&self) -> Option<String> {
        let report = self.report_text()?;
        let recipient = s(self.data("problem-reports"), "recipient");
        let (local, domain) = recipient.split_once('@')?;
        if local.is_empty()
            || domain.is_empty()
            || !domain.contains('.')
            || recipient.len() > 254
            || !recipient
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
        {
            return None;
        }
        let encode = |value: &str| {
            value
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    }
                })
                .collect::<String>()
        };
        let uri = format!(
            "mailto:{recipient}?subject=Flightdeck%20report&body={}",
            encode(&report.replace('\n', "\r\n"))
        );
        (uri.len() <= 24000).then_some(uri)
    }
    pub fn diagnostics_text(&self) -> Option<String> {
        self.fresh("diagnostics").then(||{let data=self.data("diagnostics");serde_json::to_string_pretty(&json!({"summary":data["summary"],"checks":data["checks"],"generated_at":data["generated_at"]})).ok()}).flatten()
    }
}
