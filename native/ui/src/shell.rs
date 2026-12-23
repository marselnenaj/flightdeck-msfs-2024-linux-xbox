use crate::*;
use iced::widget::column;

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        responsive(move |size| self.layout(size)).into()
    }

    fn layout(&self, size: Size) -> Element<'_, Message> {
        let compact = size.width <= 1180.0;
        // Tiling compositors can ignore a window's logical minimum at HiDPI.
        let rail = size.width < 960.0;
        let side_width = if rail {
            76.0
        } else if compact {
            210.0
        } else {
            236.0
        };
        let horizontal = if compact {
            22.0
        } else if size.width >= 1600.0 {
            40.0
        } else {
            26.0
        };
        let hero_height = if size.width >= 1600.0 { 460.0 } else { 414.0 };
        // Match the original desktop content width, including its 15 px scrollbar gutter.
        let content_width = (size.width - side_width - horizontal * 2.0 - 15.0).max(300.0);
        let top = if compact { 24.0 } else { 28.0 };
        let mut main = column![self.header(compact), Space::new().height(21)];
        if let Some(notice) = self.notice.as_deref().or_else(|| {
            self.status()["service"]["message"]
                .as_str()
                .filter(|s| !s.is_empty())
        }) {
            let mut banner = row![label(notice, 14.0, Weight::Normal, INK).width(Length::Fill)]
                .spacing(12)
                .align_y(alignment::Vertical::Center);
            if self.notice.is_some() {
                banner = banner.push(button("×").on_press(Message::Dismiss));
            }
            main = main
                .push(container(banner).padding(14).style(card_style))
                .push(Space::new().height(15));
        }
        if self.page != Page::Setup
            && self.data("installations")["installations"]
                .as_array()
                .is_some_and(|items| items.iter().any(|i| i["source"] == "steam"))
        {
            main = main
                .push(self.installation_picker())
                .push(Space::new().height(15));
        }
        if self.page == Page::Overview {
            main = main
                .push(if self.is_steam() {
                    Space::new().height(0).into()
                } else {
                    self.edition_picker()
                })
                .push(Space::new().height(15))
                .push(self.hero(content_width, compact, hero_height))
                .push(Space::new().height(20))
                .push(self.overview_details(content_width, compact))
                .push(Space::new().height(20));
        } else {
            main = main.push(self.page_view());
        }
        let content = container(main.width(content_width))
            .padding(Padding {
                top,
                right: horizontal + 15.0,
                bottom: 32.0,
                left: horizontal,
            })
            .width(Length::Fill);
        let scroll = scrollable(content)
            .id(iced::widget::Id::new("main-scroll"))
            .height(Length::Fill)
            .width(Length::Fill)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(10)
                    .scroller_width(9)
                    .margin(3),
            ))
            .style(|theme, status| {
                let mut style = scrollable::default(theme, status);
                style.vertical_rail.background = Some(iced::color!(0x242424).into());
                style.vertical_rail.scroller.background = iced::color!(0x969696).into();
                style
            });
        let sidebar = if rail {
            self.sidebar_rail()
        } else {
            self.sidebar(side_width, compact)
        };
        let base: Element<'_, Message> = container(row![sidebar, scroll].height(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style::default().background(BG).color(INK))
            .into();
        if let Some((_, request)) = &self.confirmation {
            stack![
                base,
                iced::widget::opaque(
                    container(container(self.confirmation_view(request)).max_width(680))
                        .padding(30)
                        .center(Length::Fill)
                        .style(|_| container::Style::default()
                            .background(Color::from_rgba8(0, 0, 0, 0.72)))
                )
            ]
            .into()
        } else {
            base
        }
    }

    fn has_update_notice(&self) -> bool {
        ["launcher-update", "game-update"]
            .iter()
            .any(|key| self.fresh(key) && yes(self.data(key), "update_available"))
            || self.fresh("fenix")
                && s(self.data("fenix"), "runtime_path") == self.runtime()
                && (yes(self.data("fenix"), "update_available")
                    || yes(self.data("fenix"), "migration_required"))
    }
    fn sidebar_rail(&self) -> Element<'_, Message> {
        let mut content = column![
            container(svg(MARK.clone()).width(38).height(38)).center_x(Length::Fill),
            Space::new().height(20)
        ]
        .spacing(8);
        for (page, name) in [
            (Page::Overview, "home"),
            (Page::Setup, "settings"),
            (Page::Updates, "download"),
            (Page::Saves, "folder"),
            (Page::Mods, "mods"),
            (Page::Diagnostics, "pulse"),
        ] {
            let active = page == self.page;
            let notice = page == Page::Updates && self.has_update_notice();
            let color = if active || notice {
                self.edition.accent()
            } else {
                MUTED
            };
            let mut symbol = stack![container(icon(name, 24.0, color)).center(Length::Fill)];
            if notice {
                symbol = symbol.push(
                    container(label("●", 10.0, Weight::Semibold, color))
                        .width(Length::Fill)
                        .align_x(alignment::Horizontal::Right)
                        .padding([3, 6]),
                );
            }
            let control = button(symbol)
                .width(60)
                .height(50)
                .padding(0)
                .on_press(Message::Navigate(page))
                .style(move |_, status| button::Style {
                    background: Some(
                        if active || matches!(status, button::Status::Hovered) {
                            iced::color!(0x19333f)
                        } else {
                            Color::TRANSPARENT
                        }
                        .into(),
                    ),
                    border: Border {
                        radius: 6.0.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                });
            content = content.push(iced::widget::tooltip(
                control,
                container(label(self.page_name(page), 14.0, Weight::Medium, INK))
                    .padding(10)
                    .style(card_style),
                iced::widget::tooltip::Position::Right,
            ));
        }
        content = content
            .push(Space::new().height(Length::Fill))
            .push(self.credits_navigation(true));
        container(content)
            .padding([28, 8])
            .width(76)
            .height(Length::Fill)
            .style(|_| container::Style::default().background(iced::color!(0x101e2a)))
            .into()
    }

    fn sidebar(&self, width: f32, compact: bool) -> Element<'_, Message> {
        let accent = self.edition.accent();
        let logo_size = if compact { 35.0 } else { 43.0 };
        let brand = container(
            row![
                svg(MARK.clone()).width(logo_size).height(logo_size),
                label(
                    "flightdeck",
                    if compact { 20.0 } else { 23.0 },
                    Weight::Bold,
                    INK
                )
                .weight(750)
                .tracking(-0.8)
            ]
            .spacing(9)
            .align_y(alignment::Vertical::Center),
        )
        .padding(Padding {
            top: 12.0,
            right: 25.0,
            bottom: 37.0,
            left: if compact { 21.0 } else { 25.0 },
        });
        let mut navigation = Column::new().spacing(7);
        for (page, name) in [
            (Page::Overview, "home"),
            (Page::Setup, "settings"),
            (Page::Updates, "download"),
            (Page::Saves, "folder"),
            (Page::Mods, "mods"),
            (Page::Diagnostics, "pulse"),
        ] {
            let active = page == self.page;
            let notice = page == Page::Updates && self.has_update_notice();
            let color = if active || notice {
                accent
            } else {
                iced::color!(0xb7c9dc)
            };
            let mut item = row![
                container(Space::new()).width(3).height(56).style(move |_| {
                    container::Style::default().background(if active {
                        accent
                    } else {
                        Color::TRANSPARENT
                    })
                }),
                container(
                    row![
                        icon(name, 24.0, color),
                        label(
                            self.page_name(page),
                            if compact { 14.0 } else { 15.0 },
                            Weight::Medium,
                            color
                        )
                    ]
                    .spacing(if compact { 14 } else { 18 })
                    .align_y(alignment::Vertical::Center)
                )
                .padding(Padding {
                    top: 0.0,
                    right: 15.0,
                    bottom: 0.0,
                    left: if compact { 22.0 } else { 30.0 }
                })
                .height(56)
                .align_y(alignment::Vertical::Center)
            ];
            if notice {
                item = item
                    .push(Space::new().width(Length::Fill))
                    .push(container(label("●", 11.0, Weight::Semibold, accent)).padding([0, 12]));
            }
            navigation = navigation.push(
                button(item)
                    .on_press(Message::Navigate(page))
                    .padding(0)
                    .width(Length::Fill)
                    .style(move |_, status| button::Style {
                        background: Some(
                            if active || matches!(status, button::Status::Hovered) {
                                iced::color!(0x19333f)
                            } else {
                                Color::TRANSPARENT
                            }
                            .into(),
                        ),
                        text_color: color,
                        border: Border {
                            radius: border::Radius {
                                top_left: 0.0,
                                top_right: 5.0,
                                bottom_right: 5.0,
                                bottom_left: 0.0,
                            },
                            ..Border::default()
                        },
                        ..button::Style::default()
                    }),
            );
        }
        let footer = container(column![
            container(
                row![
                    icon("flask", 24.0, MUTED),
                    label(
                        self.tr("Experimentell", "Experimental"),
                        14.0,
                        Weight::Normal,
                        MUTED
                    )
                ]
                .spacing(20)
                .align_y(alignment::Vertical::Center)
            )
            .padding(Padding {
                top: 20.0,
                right: 0.0,
                bottom: 25.0,
                left: 0.0
            }),
            separator(),
            container(self.credits_navigation(false)).padding(Padding {
                top: 12.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0
            }),
            container(label(
                concat!("Flightdeck ", env!("FLIGHTDECK_UI_VERSION")),
                10.0,
                Weight::Normal,
                iced::color!(0x678498)
            ))
            .padding(Padding {
                top: 15.0,
                right: 0.0,
                bottom: 0.0,
                left: 42.0
            })
        ])
        .padding(Padding {
            top: 0.0,
            right: 16.0,
            bottom: 0.0,
            left: 24.0,
        });
        container(
            column![brand, navigation, Space::new().height(Length::Fill), footer]
                .height(Length::Fill),
        )
        .width(width)
        .height(Length::Fill)
        .padding(Padding {
            top: 27.0,
            right: 8.0,
            bottom: 20.0,
            left: 0.0,
        })
        .style(|_| {
            container::Style::default().background(gradient(
                115.0,
                iced::color!(0x101e2a),
                iced::color!(0x0d1923),
            ))
        })
        .into()
    }

    fn header(&self, compact: bool) -> Element<'_, Message> {
        let attention =
            self.online && self.status()["cloud"]["state"] == "attention" || self.session_failed();
        let language = pick_list(
            [Language::De, Language::En],
            Some(self.language),
            Message::Language,
        )
        .text_size(12)
        .font(FONT)
        .padding([9, 10])
        .width(72)
        .style(|_, _| pick_list::Style {
            text_color: MUTED,
            placeholder_color: MUTED,
            handle_color: MUTED,
            background: iced::color!(0x101f2b).into(),
            border: Border {
                color: LINE,
                width: 1.0,
                radius: 6.0.into(),
            },
        });
        let running = self.online && !self.stopped();
        let working = self.online
            && !running
            && (self.reserved() || s(&self.status()["cloud"], "state") == "syncing");
        let status = row![
            icon(
                if attention || !self.online || working {
                    "info"
                } else {
                    "check-circle"
                },
                25.0,
                if attention {
                    iced::color!(0xf2cb78)
                } else if running || self.online {
                    self.edition.accent()
                } else {
                    MUTED
                }
            ),
            label(
                if attention {
                    self.tr("Hinweis beachten", "Action needed")
                } else if running {
                    self.tr("Simulator läuft", "Simulator running")
                } else if working {
                    self.tr("Vorgang läuft …", "Working …")
                } else if self.online {
                    self.tr("Flightdeck bereit", "Flightdeck ready")
                } else {
                    self.tr("Verbindung wird hergestellt …", "Connecting …")
                },
                13.0,
                Weight::Normal,
                iced::color!(0xc4d6e7)
            )
        ]
        .spacing(9)
        .align_y(alignment::Vertical::Center);
        container(
            row![
                label(
                    self.page_name(self.page),
                    if compact { 34.0 } else { 40.0 },
                    Weight::Bold,
                    INK
                )
                .line_height(1.2)
                .tracking(-1.3),
                Space::new().width(Length::Fill),
                row![language, status]
                    .spacing(18)
                    .align_y(alignment::Vertical::Center)
            ]
            .align_y(alignment::Vertical::Center),
        )
        .align_y(alignment::Vertical::Center)
        .padding([4, if compact { 0 } else { 10 }])
        .into()
    }

    fn edition_picker(&self) -> Element<'_, Message> {
        responsive(move |size| {
            let choices = container(
                row![
                    self.edition_button(Edition::Msfs2024),
                    self.edition_button(Edition::Msfs2020)
                ]
                .spacing(10),
            )
            .width(560.0_f32.min((size.width - 36.0).max(0.0)));
            let title = label(
                self.tr("Simulator auswählen", "Select simulator"),
                14.0,
                Weight::Semibold,
                MUTED,
            );
            let content: Element<'_, Message> = if size.width < 760.0 {
                column![title, choices].spacing(12).into()
            } else {
                row![title, choices]
                    .spacing(20)
                    .align_y(alignment::Vertical::Center)
                    .into()
            };
            container(content)
                .padding([14, 18])
                .width(Length::Fill)
                .style(|_| {
                    container::Style::default()
                        .background(iced::color!(0x101f2b))
                        .border(Border {
                            color: LINE,
                            width: 1.0,
                            radius: 12.0.into(),
                        })
                })
                .into()
        })
        .into()
    }

    fn edition_button(&self, edition: Edition) -> Element<'_, Message> {
        let active = if self.page == Page::Setup {
            self.forms.get("game_id") == edition.id()
        } else {
            self.edition == edition
        };
        let accent = if self.page == Page::Setup {
            edition.accent()
        } else {
            self.edition.accent()
        };
        let message = if self.page == Page::Setup {
            (self.online && self.can_edit_field("game_id") && !active)
                .then(|| Message::Field("game_id", edition.id().into()))
        } else {
            (self.request(&Action::Select(edition)).is_some() && !active)
                .then_some(Message::Select(edition))
        };
        let unavailable = message.is_none() && !active;
        let active_bg = if edition == Edition::Msfs2020 {
            iced::color!(0x3a2e22)
        } else {
            iced::color!(0x173542)
        };
        button(
            row![
                label(
                    format!("MSFS {}", edition.year()),
                    17.0,
                    Weight::Bold,
                    if unavailable { MUTED } else { INK }
                ),
                Space::new().width(Length::Fill),
                label(
                    if self.pending_action == Some(Action::Select(edition)) {
                        self.tr("Wird vorbereitet …", "Preparing …")
                    } else if self.page == Page::Setup && active {
                        self.tr("Ausgewählt", "Selected")
                    } else if self.page == Page::Setup {
                        self.tr("Auswählen", "Select")
                    } else if active {
                        self.tr("Aktiv", "Active")
                    } else if unavailable {
                        self.tr("Nicht verfügbar", "Unavailable")
                    } else {
                        self.tr("Wechseln", "Switch")
                    },
                    12.0,
                    Weight::Normal,
                    if active { accent } else { MUTED }
                )
            ]
            .spacing(10)
            .align_y(alignment::Vertical::Center),
        )
        .on_press_maybe(message)
        .height(52)
        .width(Length::Fill)
        .padding([10, 17])
        .style(move |_, status| button::Style {
            background: Some(
                if active {
                    active_bg
                } else if matches!(status, button::Status::Disabled) {
                    iced::color!(0x101b25)
                } else if matches!(status, button::Status::Hovered) {
                    iced::color!(0x19333f)
                } else {
                    iced::color!(0x0b1a25)
                }
                .into(),
            ),
            text_color: if unavailable { MUTED } else { INK },
            border: Border {
                color: if active || matches!(status, button::Status::Hovered) {
                    accent
                } else if matches!(status, button::Status::Disabled) {
                    LINE
                } else {
                    iced::color!(0x496579)
                },
                width: if active { 2.0 } else { 1.0 },
                radius: 9.0.into(),
            },
            ..button::Style::default()
        })
        .into()
    }

    fn hero(&self, width: f32, compact: bool, height: f32) -> Element<'_, Message> {
        let accent = self.edition.accent();
        let attention = self.status()["cloud"]["state"] == "attention";
        let warning = attention || self.session_failed();
        let launch_message = self.launch_message();
        let launch_ink = if launch_message.is_some() {
            iced::color!(0x061721)
        } else {
            MUTED
        };
        let left = if compact { 31.0 } else { 45.0 };
        let title_size = if compact { 35.0 } else { 42.0 };
        let scene = if self.edition == Edition::Msfs2020 {
            SCENE_2020.clone()
        } else {
            SCENE_2024.clone()
        };
        let art = image(scene)
            .width(width)
            .height(height)
            .content_fit(ContentFit::Cover)
            .border_radius(12);
        let shade = container(Space::new())
            .width(Length::Fill)
            .height(height)
            .style(|_| {
                container::Style::default()
                    .background(iced::Gradient::Linear(
                        iced::gradient::Linear::new(std::f32::consts::FRAC_PI_2)
                            .add_stop(0.0, Color::from_rgba8(5, 16, 26, 0.90))
                            .add_stop(0.28, Color::from_rgba8(5, 16, 26, 0.52))
                            .add_stop(0.58, Color::from_rgba8(5, 16, 26, 0.0)),
                    ))
                    .border(Border {
                        radius: 12.0.into(),
                        ..Border::default()
                    })
            });
        let launch = button(
            container(
                row![
                    icon(if attention { "info" } else { "play" }, 28.0, launch_ink),
                    label(self.launch_label(), 18.0, Weight::Bold, launch_ink)
                ]
                .spacing(13)
                .align_y(alignment::Vertical::Center),
            )
            .id("launch-control")
            .center(Length::Fill),
        )
        // Keep every localized launch/sync/stop label on one centered line.
        .width(340)
        .height(62)
        .padding([0, 20])
        .on_press_maybe(launch_message)
        .style(move |_, status| button::Style {
            background: Some(
                if matches!(status, button::Status::Disabled) {
                    iced::color!(0x203443)
                } else if matches!(status, button::Status::Hovered) {
                    Color { a: 0.9, ..accent }
                } else {
                    accent
                }
                .into(),
            ),
            text_color: launch_ink,
            border: Border {
                radius: 8.0.into(),
                color: if matches!(status, button::Status::Disabled) {
                    iced::color!(0x496579)
                } else {
                    Color::TRANSPARENT
                },
                width: if matches!(status, button::Status::Disabled) {
                    1.0
                } else {
                    0.0
                },
            },
            ..button::Style::default()
        });
        let recovery = Action::Automatic("retry");
        let launch_actions: Element<'_, Message> = if self.status()["cloud"]["error_code"]
            == "unsafe_session"
            && self.request(&recovery).is_some()
        {
            row![
                launch,
                button(label(
                    self.tr("Sitzung prüfen", "Check session"),
                    15.0,
                    Weight::Semibold,
                    INK
                ))
                .padding([14, 18])
                .on_press(Message::Action(recovery))
            ]
            .spacing(12)
            .align_y(alignment::Vertical::Center)
            .into()
        } else {
            launch.into()
        };
        let content = column![
            label(self.edition.name(), title_size, Weight::Bold, INK)
                .line_height(1.16)
                .tracking(-1.2)
                .width(
                    (if compact { 535.0_f32 } else { 522.0_f32 })
                        .min((width - left - 24.0).max(200.0))
                ),
            Space::new().height(7),
            label(
                if self.is_steam() {
                    self.tr("Steam-Version · Linux", "Steam version · Linux")
                } else {
                    self.tr("Xbox-PC-Version · Linux", "Xbox PC version · Linux")
                },
                18.0,
                Weight::Normal,
                iced::color!(0xbdd1e5)
            ),
            Space::new().height(28),
            row![
                icon(
                    if warning
                        || !self.online
                        || self.reserved()
                        || !yes(&self.status()["runtime"], "ready")
                    {
                        "info"
                    } else {
                        "check-circle"
                    },
                    28.0,
                    if warning {
                        iced::color!(0xf2cb78)
                    } else if !self.online {
                        MUTED
                    } else {
                        accent
                    }
                ),
                label(
                    self.launch_state(),
                    15.0,
                    Weight::Normal,
                    iced::color!(0xc9d8e5)
                )
            ]
            .spacing(12)
            .align_y(alignment::Vertical::Center),
            Space::new().height(22),
            launch_actions,
            Space::new().height(9),
            label(
                self.launch_note(),
                12.0,
                Weight::Normal,
                iced::color!(0xb3c7d7)
            )
            .width(450)
        ];
        let foreground = container(content)
            .padding(Padding {
                top: 44.0,
                right: 0.0,
                bottom: 65.0,
                left,
            })
            .width(Length::Fill);
        let bottom = container(
            row![
                row![
                    icon("monitor", 24.0, iced::color!(0xc4d6e7)),
                    label(
                        self.tr("Läuft lokal unter Linux", "Runs locally on Linux"),
                        14.0,
                        Weight::Normal,
                        iced::color!(0xc4d6e7)
                    )
                ]
                .spacing(16)
                .align_y(alignment::Vertical::Center),
                Space::new().width(Length::Fill),
                label(
                    self.tr("Lokale Sitzung", "Local session"),
                    11.0,
                    Weight::Normal,
                    iced::color!(0xc4d6e7)
                )
            ]
            .align_y(alignment::Vertical::Center),
        )
        .width(Length::Fill)
        .height(height)
        .align_y(alignment::Vertical::Bottom)
        .padding(Padding {
            top: 0.0,
            right: 33.0,
            bottom: 26.0,
            left,
        });
        // tiny-skia 0.14 does not apply image border radii. The vector frame
        // supplies the same rounded corners on both CPU and GPU renderers.
        let frame = hero_frame(width, height);
        stack![
            container(Space::new()).width(width).height(height),
            art,
            shade,
            frame,
            foreground,
            bottom
        ]
        .width(width)
        .height(height)
        .clip(true)
        .into()
    }

    pub(crate) fn link(&self, title: &'static str, page: Page) -> Element<'_, Message> {
        let accent = self.edition.accent();
        column![
            separator(),
            Space::new().height(19),
            button(
                row![
                    label(title, 14.0, Weight::Semibold, accent).weight(600),
                    icon("arrow", 19.0, accent)
                ]
                .spacing(10)
                .align_y(alignment::Vertical::Center)
            )
            .on_press(Message::Navigate(page))
            .padding(0)
            .style(button::text)
        ]
        .into()
    }
}
