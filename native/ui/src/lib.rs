//! Native Flightdeck desktop interface, backed by the verified local service.
mod addons;
mod client;
mod controller;
mod controller_status;
mod controls;
mod credits;
mod model;
mod pages;
pub mod platform;
mod presentation;
mod release_notes;
mod setup_page;
mod shell;
mod steam;
pub use client::{Client, Request, Snapshot};
use iced::{Subscription, Task};
pub use model::Action;
pub type Connector = std::sync::Arc<dyn Fn() -> Result<Client, String> + Send + Sync>;
use model::{Forms, s, yes};
use serde_json::Value;

mod typography;
include!(concat!(env!("OUT_DIR"), "/icons.rs"));

use iced::font::Weight;
use iced::widget::{
    Column, Space, button, container, image, pick_list, responsive, row, rule, scrollable, stack,
    svg,
};
use iced::{
    Background, Border, Color, ContentFit, Element, Font, Length, Padding, Settings, Size, Theme,
    alignment, border,
};
use std::sync::LazyLock;

const BG: Color = iced::color!(0x09131d);
const INK: Color = iced::color!(0xf3f6fb);
const MUTED: Color = iced::color!(0xa6b8c9);
const LINE: Color = iced::color!(0x213b4b);
const FONT: Font = Font::with_name("Manrope");
const FONT_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/manrope-variable.ttf"));
static SCENE_2024: LazyLock<image::Handle> =
    LazyLock::new(|| scene(include_bytes!("../../../ui/flight-panorama.png")));
static SCENE_2020: LazyLock<image::Handle> =
    LazyLock::new(|| scene(include_bytes!("../../../ui/flight-panorama-2020.png")));
fn scene(bytes: &'static [u8]) -> image::Handle {
    // The renderer evicts hidden images. Keep decoded pixels so returning to
    // Overview does not synchronously decompress the panorama on every visit.
    let pixels = ::image::load_from_memory(bytes)
        .expect("embedded panorama")
        .into_rgba8();
    image::Handle::from_rgba(pixels.width(), pixels.height(), pixels.into_raw())
}
static MARK: LazyLock<svg::Handle> =
    LazyLock::new(|| svg::Handle::from_memory(include_bytes!("../../../ui/mark.svg").as_slice()));

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Edition {
    #[default]
    Msfs2024,
    Msfs2020,
}

impl Edition {
    pub fn id(self) -> &'static str {
        match self {
            Self::Msfs2024 => "msfs2024",
            Self::Msfs2020 => "msfs2020",
        }
    }
    fn year(self) -> &'static str {
        match self {
            Self::Msfs2024 => "2024",
            Self::Msfs2020 => "2020",
        }
    }
    fn name(self) -> String {
        format!("Microsoft Flight Simulator {}", self.year())
    }
    fn accent(self) -> Color {
        match self {
            Self::Msfs2024 => iced::color!(0x64e7f2),
            Self::Msfs2020 => iced::color!(0xf5c873),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    De,
    En,
}
impl Language {
    pub fn code(self) -> &'static str {
        if self == Self::En { "en" } else { "de" }
    }
}
impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::De => "DE",
            Self::En => "EN",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Setup,
    Updates,
    Saves,
    Mods,
    Diagnostics,
    Credits,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Disclosure {
    Graphics,
    Vr,
    Proton,
    Maintenance,
    Removal,
    AdvancedSetup,
    Fenix,
    FenixAdvanced,
    FenixManage,
    Gsx,
    GsxManage,
    Navigraph,
    NavigraphManage,
    Orbx,
    OrbxManage,
    Mobiflight,
    MobiflightManage,
    Ffbtools,
    FfbtoolsManage,
    SayIntentions,
    SayIntentionsManage,
    Cloud,
    Report,
    Diagnostics,
    LauncherRollback,
    Installations,
}
impl Disclosure {
    fn group(self) -> Option<u8> {
        match self {
            Self::Graphics | Self::Vr | Self::Proton | Self::Maintenance => Some(0),
            Self::Fenix
            | Self::Gsx
            | Self::Navigraph
            | Self::Orbx
            | Self::Mobiflight
            | Self::Ffbtools
            | Self::SayIntentions => Some(1),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum HelpLink {
    Discord,
    Project(&'static str),
    LauncherLicenses,
    RustLicenses,
    RuntimeLicenses,
    GraphicsLicenses,
    DependencyInventory,
    ReleaseSources,
    FenixInstaller,
    FenixProject,
    Gsx,
    Navigraph,
    Orbx,
    Mobiflight,
    Ffbtools,
    SayIntentions,
    Vr,
    Install,
}
impl HelpLink {
    fn document(self) -> Option<&'static str> {
        match self {
            Self::LauncherLicenses => Some("THIRD-PARTY-NOTICES.txt"),
            Self::RustLicenses => Some("RUST-STANDARD-LIBRARY-NOTICES.html"),
            Self::RuntimeLicenses => Some("resources/native/THIRD-PARTY-NOTICES.txt"),
            Self::GraphicsLicenses => Some("resources/graphics/LICENSE"),
            _ => None,
        }
    }
    fn url(self) -> &'static str {
        match self {
            Self::Discord => "https://discord.gg/fAhHR2DkqN",
            Self::Project(url) => url,
            Self::LauncherLicenses => concat!(
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/download/v",
                env!("FLIGHTDECK_UI_VERSION"),
                "/THIRD-PARTY-NOTICES.txt"
            ),
            Self::RustLicenses => "https://rust-lang.org/policies/licenses/",
            Self::RuntimeLicenses => concat!(
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/v",
                env!("FLIGHTDECK_UI_VERSION"),
                "/compat/THIRD_PARTY_NOTICES.md"
            ),
            Self::GraphicsLicenses => concat!(
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/v",
                env!("FLIGHTDECK_UI_VERSION"),
                "/docs/nvidia-renderer.md"
            ),
            Self::DependencyInventory => concat!(
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/download/v",
                env!("FLIGHTDECK_UI_VERSION"),
                "/launcher-dependencies.json"
            ),
            Self::ReleaseSources => concat!(
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/releases/tag/v",
                env!("FLIGHTDECK_UI_VERSION")
            ),
            Self::FenixInstaller => "https://fenixsim.com/dashboard/",
            Self::FenixProject => "https://github.com/marselnenaj/fenix-a320-linux-patch",
            Self::Gsx => "https://www.fsdreamteam.com/products_gsxpro.html",
            Self::Navigraph => "https://navigraph.com/downloads",
            Self::Orbx => "https://orbxdirect.com/central",
            Self::Mobiflight => {
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/main/docs/mobiflight.md"
            }
            Self::Ffbtools => {
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/main/docs/ffbtools.md"
            }
            Self::SayIntentions => "https://sayintentions.ai/",
            Self::Vr => {
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/main/docs/vr.md"
            }
            Self::Install => {
                "https://github.com/marselnenaj/flightdeck-msfs-2024-linux-xbox/blob/main/docs/install.md"
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Select(Edition),
    Language(Language),
    Navigate(Page),
    Toggle(Disclosure),
    OpenHelp(HelpLink),
    OpenReleaseLink(String),
    Action(Action),
    Tick,
    Refresh,
    Loaded(u64, Result<Snapshot, String>),
    Reconnected(u64, Result<Client, String>),
    Completed(u64, Action, Result<Value, String>),
    StartupCompleted(u64, String, Result<Value, String>),
    Field(&'static str, String),
    Flag(&'static str, bool),
    Discover(&'static str),
    Discovered(u64, &'static str, Result<Value, String>),
    Confirm,
    CancelConfirm,
    CopyReport,
    MailReport,
    EditDescription(iced::widget::text_editor::Action),
    SaveReport,
    SaveDiagnostics,
    CopyDiagnostics,
    CopyFfbtoolsAccess,
    Focus(bool),
    WindowFocus(bool),
    Exported(Result<Option<String>, String>),
    Dismiss,
}

pub struct App {
    pub edition: Edition,
    pub language: Language,
    pub page: Page,
    pub notice: Option<String>,
    pub client: Option<Client>,
    connector: Option<Connector>,
    reconnect: bool,
    pub snapshot: Snapshot,
    pub forms: Forms,
    pub online: bool,
    pub focused: bool,
    pub pending: bool,
    pending_action: Option<Action>,
    polling: bool,
    poll_task: Option<iced::task::Handle>,
    poll_count: u8,
    generation: u64,
    pub confirmation: Option<(Action, client::Request)>,
    pub startup_checked: bool,
    startup_attempt: Option<std::time::Instant>,
    startup_inflight: Option<u64>,
    startup_sequence: u64,
    startup_retry: bool,
    pub restarting: bool,
    pub discoveries: std::collections::BTreeMap<&'static str, Value>,
    pub expanded: std::collections::BTreeSet<Disclosure>,
    proton_active: Option<(bool, String, String)>,
    connect_after_check: Option<String>,
    report_dirty: bool,
    description: iced::widget::text_editor::Content,
    exporting: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new(Edition::default())
    }
}

impl App {
    pub fn new(edition: Edition) -> Self {
        Self {
            edition,
            language: Language::De,
            page: Page::Overview,
            notice: None,
            client: None,
            connector: None,
            reconnect: false,
            snapshot: Snapshot::new(),
            forms: Forms::default(),
            online: false,
            focused: true,
            pending: false,
            pending_action: None,
            polling: false,
            poll_task: None,
            poll_count: 0,
            generation: 0,
            confirmation: None,
            startup_checked: false,
            startup_attempt: None,
            startup_inflight: None,
            startup_sequence: 0,
            startup_retry: false,
            restarting: false,
            discoveries: Default::default(),
            expanded: Default::default(),
            proton_active: None,
            connect_after_check: None,
            report_dirty: false,
            description: iced::widget::text_editor::Content::new(),
            exporting: false,
        }
    }

    fn tr<'a>(&self, de: &'a str, en: &'a str) -> &'a str {
        match self.language {
            Language::De => de,
            Language::En => en,
        }
    }

    fn page_name(&self, page: Page) -> &'static str {
        match page {
            Page::Overview => self.tr("Übersicht", "Overview"),
            Page::Setup => self.tr("Einrichtung", "Setup"),
            Page::Updates => "Updates",
            Page::Saves => self.tr("Spielstände", "Saves"),
            Page::Mods => "Mods",
            Page::Diagnostics => self.tr("Diagnose", "Diagnostics"),
            Page::Credits => "Credits",
        }
    }
}

fn label<'a>(
    value: impl Into<std::borrow::Cow<'a, str>>,
    size: f32,
    weight: Weight,
    color: Color,
) -> typography::Label<'a> {
    let weight = match weight {
        Weight::Normal => 400,
        Weight::Medium => 550,
        Weight::Semibold => 650,
        Weight::Bold => 700,
        _ => 400,
    };
    typography::Label::new(value, size, weight, color)
}

fn separator<'a>() -> Element<'a, Message> {
    rule::horizontal(1)
        .style(|_| rule::Style {
            color: LINE,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

fn gradient(degrees: f32, first: Color, last: Color) -> Background {
    iced::Gradient::Linear(
        iced::gradient::Linear::new(degrees.to_radians())
            .add_stop(0.0, first)
            .add_stop(1.0, last),
    )
    .into()
}

fn card_style(_: &Theme) -> container::Style {
    container::Style::default()
        .background(gradient(
            120.0,
            iced::color!(0x101e2a),
            iced::color!(0x10202b),
        ))
        .border(Border {
            color: LINE,
            width: 1.0,
            radius: 12.0.into(),
        })
}

fn hero_frame<'a>(width: f32, height: f32) -> Element<'a, Message> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<(u32, u32), svg::Handle>>,
    > = std::sync::OnceLock::new();
    let key = (width.to_bits(), height.to_bits());
    let handle = CACHE
        .get_or_init(Default::default)
        .lock()
        .ok()
        .map(|mut cache| {
            if let Some(handle) = cache.get(&key) {
                return handle.clone();
            }
            if cache.len() >= 16 {
                cache.clear();
            }
            let right = width - 12.0;
            let bottom = height - 12.0;
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\"><path fill=\"#09131d\" d=\"M0 12V0H12A12 12 0 0 0 0 12ZM{right} 0H{width}V12A12 12 0 0 0 {right} 0ZM{width} {bottom}V{height}H{right}A12 12 0 0 0 {width} {bottom}ZM12 {height}H0V{bottom}A12 12 0 0 0 12 {height}Z\"/><rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" rx=\"11.5\" fill=\"none\" stroke=\"#213b4b\"/></svg>",
                width - 1.0,
                height - 1.0
            );
            let handle = svg::Handle::from_memory(svg.into_bytes());
            cache.insert(key, handle.clone());
            handle
        })
        .unwrap_or_else(|| svg::Handle::from_memory(Vec::new()));
    svg::Svg::new(handle).width(width).height(height).into()
}

fn icon<'a>(name: &str, size: f32, color: Color) -> Element<'a, Message> {
    // Use the existing icon paths rather than introducing a different icon set.
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::BTreeMap<String, svg::Handle>>,
    > = std::sync::OnceLock::new();
    let handle = CACHE
        .get_or_init(Default::default)
        .lock()
        .ok()
        .map(|mut cache| {
            if let Some(handle) = cache.get(name) {
                return handle.clone();
            }
            let contents = icon_source(name);
            let contents = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"{}\" stroke=\"white\" stroke-width=\"{}\" stroke-linecap=\"round\" stroke-linejoin=\"round\">{contents}</svg>",
                if name == "play" { "white" } else { "none" },
                if name == "play" { 1.0 } else { 1.8 }
            );
            let handle = svg::Handle::from_memory(contents.into_bytes());
            cache.insert(name.to_owned(), handle.clone());
            handle
        })
        .unwrap_or_else(|| svg::Handle::from_memory(Vec::new()));
    svg(handle)
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}

pub fn settings() -> Settings {
    typography::load_font(FONT_BYTES);
    Settings {
        default_font: FONT,
        fonts: vec![FONT_BYTES.into()],
        default_text_size: 16.into(),
        ..Settings::default()
    }
}

pub fn theme() -> Theme {
    Theme::custom(
        "Flightdeck",
        iced::theme::Palette {
            background: BG,
            text: INK,
            primary: iced::color!(0x1b4658),
            success: iced::color!(0x7ce98b),
            danger: iced::color!(0xff9199),
            warning: iced::color!(0xf2cb78),
        },
    )
}

pub fn run(client: Client, language: Language, connector: Option<Connector>) -> iced::Result {
    iced::application(
        move || {
            let mut app = App::new(Edition::default());
            app.client = Some(client.clone());
            app.connector = connector.clone();
            app.language = language;
            let task = app.refresh();
            (app, task)
        },
        App::update,
        App::view,
    )
    .title("Flightdeck")
    .settings(settings())
    .theme(|_: &App| theme())
    .subscription(App::subscription)
    .window(iced::window::Settings {
        size: (1280.0, 900.0).into(),
        min_size: Some((960.0, 700.0).into()),
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "flightdeck".into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .run()
}
