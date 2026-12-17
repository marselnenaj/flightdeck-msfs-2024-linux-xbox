use crate::*;
use iced::widget::{checkbox, column, progress_bar, text_input};
use model::{Action::*, active, bytes, number};
use std::collections::BTreeMap;

static TRANSLATIONS: LazyLock<BTreeMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../catalog.json")).expect("compiled UI catalog")
});

#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    id: String,
    label: String,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

impl App {
    pub(crate) fn help_link<'a>(&self, title: &str, link: HelpLink) -> Element<'a, Message> {
        button(label(
            format!("{} ↗", self.t(title)),
            14.0,
            Weight::Semibold,
            self.edition.accent(),
        ))
        .padding([6, 0])
        .on_press_maybe((!self.exporting).then_some(Message::OpenHelp(link)))
        .style(button::text)
        .into()
    }
    pub(crate) fn t<'a>(&self, text: &'a str) -> &'a str {
        if self.language == Language::En {
            TRANSLATIONS.get(text).map(String::as_str).unwrap_or(text)
        } else {
            text
        }
    }
    pub(crate) fn paragraph<'a>(
        &self,
        text: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Element<'a, Message> {
        label(text, 16.0, Weight::Normal, MUTED)
            .line_height(1.5)
            .into()
    }
    pub(crate) fn heading<'a>(
        &self,
        text: impl Into<std::borrow::Cow<'a, str>>,
    ) -> Element<'a, Message> {
        label(text, 26.0, Weight::Semibold, INK)
            .weight(650)
            .tracking(-0.7)
            .into()
    }
    pub(crate) fn card<'a>(
        &self,
        title: &str,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        container(column![self.heading(self.t(title).to_string()), content.into()].spacing(18))
            .padding(26)
            .width(Length::Fill)
            .style(card_style)
            .into()
    }
    pub(crate) fn disclosure<'a>(
        &self,
        section: Disclosure,
        title: &str,
        summary: &str,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let expanded = self.expanded.contains(&section);
        let mut title_row =
            row![label(self.t(title).to_string(), 20.0, Weight::Semibold, INK).tracking(-0.4)]
                .spacing(12)
                .align_y(alignment::Vertical::Center);
        let badge = match section {
            Disclosure::Fenix => Some("Community-Patch"),
            Disclosure::Gsx
            | Disclosure::Navigraph
            | Disclosure::Orbx
            | Disclosure::Mobiflight
            | Disclosure::SayIntentions => Some("Experimentell"),
            _ => None,
        };
        if let Some(badge) = badge {
            title_row = title_row.push(
                container(label(
                    self.t(badge).to_string(),
                    11.0,
                    Weight::Semibold,
                    self.edition.accent(),
                ))
                .padding([4, 9])
                .style(|_| {
                    container::Style::default()
                        .background(iced::color!(0x19343e))
                        .border(Border {
                            color: LINE,
                            width: 1.0,
                            radius: 20.0.into(),
                        })
                }),
            );
        }
        let mut heading = column![title_row.wrap()].spacing(5);
        if !summary.is_empty() {
            heading = heading.push(label(
                self.t(summary).to_string(),
                13.0,
                Weight::Normal,
                MUTED,
            ));
        }
        let toggle = button(
            row![
                heading.width(Length::Fill),
                svg(svg::Handle::from_memory(format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{}" fill="none" stroke="#a6b8c9" stroke-width="2"/></svg>"##,if expanded { "m5 15 7-7 7 7" } else { "m5 9 7 7 7-7" }).into_bytes())).width(20).height(20)
            ]
            .spacing(18)
            .align_y(alignment::Vertical::Center),
        )
        .width(Length::Fill)
        .padding([21, 24])
        .on_press(Message::Toggle(section))
        .style(|_, status| button::Style {
            background: matches!(status, button::Status::Hovered)
                .then_some(iced::color!(0x17303e).into()),
            text_color: INK,
            border: Border {
                radius: 14.0.into(),
                ..Default::default()
            },
            ..Default::default()
        });
        let mut body = column![toggle];
        if expanded {
            body = body
                .push(separator())
                .push(container(content.into()).padding(24).width(Length::Fill));
        }
        container(body).width(Length::Fill).style(card_style).into()
    }
    pub(crate) fn control<'a>(
        &self,
        title: &str,
        message: Option<Message>,
        primary: bool,
    ) -> Element<'a, Message> {
        let accent = self.edition.accent();
        let enabled = message.is_some();
        let color = if !enabled {
            MUTED.scale_alpha(0.48)
        } else if primary {
            BG
        } else {
            INK
        };
        button(label(
            self.t(title).to_string(),
            14.0,
            Weight::Semibold,
            color,
        ))
        .padding([11, 16])
        .on_press_maybe(message)
        .style(move |_, status| {
            let background = if primary && enabled {
                accent
            } else if status == button::Status::Hovered {
                iced::color!(0x19303e)
            } else {
                iced::color!(0x10212c)
            };
            button::Style {
                background: Some(background.into()),
                text_color: color,
                border: Border {
                    color: if primary && enabled { accent } else { LINE },
                    width: 1.0,
                    radius: 8.0.into(),
                },
                ..Default::default()
            }
        })
        .into()
    }
    pub(crate) fn refresh_button<'a>(&self) -> Element<'a, Message> {
        self.control(
            "Status neu laden",
            (!self.pending).then_some(Message::Refresh),
            false,
        )
    }
    pub(crate) fn action<'a>(&self, title: &str, action: Action) -> Element<'a, Message> {
        let allowed = self.request(&action).is_some();
        let primary = matches!(
            action,
            Launch
                | Backup
                | SetupCheck
                | SetupStart
                | SetupControl("retry")
                | ModsOpen
                | ModsRemove
                | Report
                | Graphics
                | VrSave
                | Proton
                | MaintenanceStart
                | Launcher("install" | "restart")
                | Game("start" | "sign-in")
                | Fenix("install" | "migrate" | "configure")
                | Gsx("prepare" | "configure")
                | Navigraph("install-hub" | "configure")
        );
        self.control(title, allowed.then_some(Message::Action(action)), primary)
    }
    pub(crate) fn actions<'a>(&self, items: &[(&str, Action)]) -> Element<'a, Message> {
        iced::widget::Row::with_children(
            items
                .iter()
                .map(|(title, action)| self.action(title, action.clone())),
        )
        .spacing(10)
        .wrap()
        .into()
    }
    pub(crate) fn input<'a>(
        &'a self,
        title: &str,
        field: &'static str,
        placeholder: &str,
        pick: Option<Action>,
    ) -> Element<'a, Message> {
        let mut input = text_input(placeholder, self.forms.get(field))
            .id(field)
            .padding(12)
            .size(16)
            .style(|theme, status| {
                let mut style = text_input::default(theme, status);
                style.background = BG.into();
                style.border = Border {
                    color: LINE,
                    width: 1.0,
                    radius: 8.0.into(),
                };
                style
            });
        if self.can_edit_field(field) {
            input = input.on_input(move |v| Message::Field(field, v));
        }
        let mut line = iced::widget::Row::new()
            .push(input.width(Length::Fill))
            .spacing(10);
        if let Some(action) = pick {
            line = line.push(self.action(
                if matches!(action, FenixPick("installer") | NavigraphPick(_)) {
                    "Datei wählen"
                } else {
                    "Ordner wählen"
                },
                action,
            ));
        }
        column![
            label(self.t(title).to_string(), 14.0, Weight::Semibold, INK),
            line
        ]
        .spacing(8)
        .into()
    }
    pub(crate) fn choices<'a>(
        &self,
        title: &str,
        field: &'static str,
        choices: impl IntoIterator<Item = (String, String)>,
    ) -> Element<'a, Message> {
        let choices: Vec<_> = choices
            .into_iter()
            .map(|(id, label)| Choice { id, label })
            .collect();
        let selected = choices
            .iter()
            .find(|c| c.id == self.forms.get(field))
            .cloned();
        let control: Element<'a, Message> = if self.can_edit_field(field) {
            pick_list(choices, selected, move |c: Choice| {
                Message::Field(field, c.id)
            })
            .placeholder(self.tr("Bitte auswählen …", "Select …"))
            .width(Length::Fill)
            .padding(12)
            .text_size(16)
            .style(|theme, status| {
                let mut style = iced::widget::pick_list::default(theme, status);
                style.background = BG.into();
                style.border = Border {
                    color: LINE,
                    width: 1.0,
                    radius: 8.0.into(),
                };
                style
            })
            .into()
        } else {
            container(label(
                selected.map(|c| c.label).unwrap_or_default(),
                14.0,
                Weight::Normal,
                MUTED,
            ))
            .padding(12)
            .width(Length::Fill)
            .style(card_style)
            .into()
        };
        column![
            label(self.t(title).to_string(), 14.0, Weight::Semibold, INK),
            container(control).id(field).width(Length::Fill)
        ]
        .spacing(8)
        .into()
    }
    pub(crate) fn options<'a>(
        &self,
        title: &str,
        field: &'static str,
        items: &[(&str, &str)],
    ) -> Element<'a, Message> {
        self.choices(
            title,
            field,
            items
                .iter()
                .map(|(id, label)| (id.to_string(), self.t(label).to_string())),
        )
    }
    pub(crate) fn flag<'a>(&self, title: &str, field: &'static str) -> Element<'a, Message> {
        let mut control = checkbox(self.forms.flag(field))
            .label(self.t(title).to_string())
            .size(18)
            .text_size(16);
        if !self.pending {
            control = control.on_toggle(move |v| Message::Flag(field, v));
        }
        control.into()
    }
    pub(crate) fn checks<'a>(&self, checks: &Value) -> Element<'a, Message> {
        let mut rows = Column::new().spacing(16);
        for check in checks.as_array().into_iter().flatten().take(100) {
            let (mark, color) = match check["ok"].as_bool() {
                Some(true) => ("✓", self.edition.accent()),
                Some(false) => ("!", iced::color!(0xff9199)),
                None => ("·", MUTED),
            };
            rows = rows
                .push(
                    row![
                        if mark == "✓" {
                            icon("check-circle", 32.0, color)
                        } else {
                            label(mark, 20.0, Weight::Bold, color).width(32).into()
                        },
                        column![
                            label(s(check, "label").to_string(), 14.0, Weight::Semibold, INK),
                            label(s(check, "detail").to_string(), 13.0, Weight::Normal, MUTED)
                        ]
                        .spacing(4)
                    ]
                    .spacing(18)
                    .align_y(alignment::Vertical::Center),
                )
                .push(separator());
        }
        rows.into()
    }
    pub(crate) fn pairs<'a>(&self, data: &Value, fields: &[(&str, &str)]) -> Element<'a, Message> {
        let mut rows = Column::new().spacing(8);
        for (key, title) in fields {
            let v = &data[*key];
            if v.is_null() {
                continue;
            }
            let value = if let Some(text) = v.as_str() {
                text.to_string()
            } else if let Some(value) = v.as_bool() {
                self.tr(
                    if value { "Ja" } else { "Nein" },
                    if value { "Yes" } else { "No" },
                )
                .into()
            } else if v.is_number() {
                v.to_string()
            } else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            rows = rows.push(
                row![
                    label(self.t(title).to_string(), 13.0, Weight::Medium, MUTED).width(190),
                    label(value, 14.0, Weight::Normal, INK).width(Length::Fill)
                ]
                .spacing(14),
            );
        }
        rows.into()
    }
    pub(crate) fn download_retry_view(&self) -> Element<'_, Message> {
        self.card(
            "Download unterbrochen",
            column![
                self.job("setup"),
                self.actions(&[
                    ("Download erneut versuchen", SetupControl("retry")),
                    ("Abbrechen", SetupControl("cancel"))
                ]),
                self.link(self.t("Diagnose öffnen"), Page::Diagnostics),
            ]
            .spacing(16),
        )
    }
    pub(crate) fn job<'a>(&self, key: &str) -> Element<'a, Message> {
        let data = self.data(key);
        let job = &data["job"];
        let mut out = Column::new().spacing(12);
        for key in [
            "_error",
            "unavailable_reason",
            "message",
            "error",
            "startup_error",
        ] {
            if let Some(text) = data[key].as_str().filter(|v| !v.is_empty()) {
                out = out.push(self.paragraph(text.to_string()));
            }
        }
        if job.is_object() {
            if !s(job, "message").is_empty() {
                out = out.push(self.paragraph(s(job, "message").to_string()));
            }
            if !s(job, "error").is_empty() && job["error"] != job["message"] {
                out = out.push(label(
                    s(job, "error").to_string(),
                    14.0,
                    Weight::Medium,
                    iced::color!(0xff9199),
                ));
            }
            if job["state"] == "failed" {
                for (key, de, en) in [
                    ("download_exit_code", "Downloadcode", "Download code"),
                    ("login_exit_code", "Anmeldecode", "Sign-in code"),
                ] {
                    if let Some(code) = job[key].as_i64().filter(|code| *code != 0) {
                        out = out.push(self.paragraph(format!("{}: {code}", self.tr(de, en))));
                    }
                }
            }
            if active(job) || (yes(job, "can_retry") && job["transfer"].is_object()) {
                let transfer = &job["transfer"];
                if !transfer.is_null() {
                    let received = number(&transfer["received_bytes"]);
                    let total = number(&transfer["total_bytes"]);
                    let verified = number(&transfer["verified_bytes"]);
                    out = out.push(self.paragraph(format!(
                        "{} / {} · {} {}",
                        bytes(received),
                        if total > 0 { bytes(total) } else { "?".into() },
                        bytes(verified),
                        self.tr("geprüft", "verified")
                    )));
                    if let Some(progress) = model::transfer_progress(transfer) {
                        out = out.push(progress_bar(0.0..=100.0, progress));
                    }
                } else if let Some(progress) = job["progress"].as_f64().filter(|v| v.is_finite()) {
                    out = out.push(progress_bar(0.0..=100.0, progress.clamp(0.0, 100.0) as f32));
                } else {
                    out = out.push(
                        self.paragraph(self.tr("Vorgang läuft …", "Operation in progress …")),
                    );
                }
            }
            out = out.push(self.checks(&job["checks"]));
        }
        out.into()
    }
    pub(crate) fn confirmation_view<'a>(&self, request: &client::Request) -> Element<'a, Message> {
        self.card(
            "Bitte prüfen",
            column![
                self.paragraph(
                    self.t(request.confirmation.unwrap_or("Bitte prüfen"))
                        .to_string()
                ),
                self.paragraph(request.runtime.clone()),
                self.pairs(
                    if request.path == "mods/remove" {
                        &self.data("mods")["job"]
                    } else {
                        &Value::Null
                    },
                    &[
                        ("addon_id", "Add-on"),
                        ("entry_path", "Betroffener Eintrag")
                    ]
                ),
                row![
                    button(self.tr("Bestätigen", "Confirm"))
                        .on_press(Message::Confirm)
                        .padding(12),
                    button(self.tr("Abbrechen", "Cancel"))
                        .on_press(Message::CancelConfirm)
                        .padding(12)
                ]
                .spacing(12)
            ]
            .spacing(15),
        )
    }
}
