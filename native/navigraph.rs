// SPDX-License-Identifier: MIT
//! Official Navigraph Hub and Simlink inside the selected simulator profile.
//! Sign-in, subscriptions and navdata stay with Navigraph's own applications.
mod handler;
use crate::{
    Error, Result,
    addon_apps::{self, Profile},
    backend::{Context, Launcher, string},
    error::require,
    fenix_setup, files, installer, process, runtime,
    wine::Wine,
    wine_processes,
    xml::{self, Element, Item},
};
pub use handler::{callback_app, forward, handler_bytes, handler_registered, register_handler};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
pub const STARTUP: &str = "private/navigraph-startup.json";
const HUB_DIR: &str = "AppData/Local/Programs/navigraph-hub";
const HUB_EXE: &str = "Navigraph Hub.exe";
// Hub 1.2.x wraps 7-Zip in Process Governor, whose job-object freeze call
// fails in Wine (Win32Exception 87). Without the file, Hub runs 7za directly.
const GOVERNOR: &str = "resources/assets/bin/procgov.exe";
const SIMLINK_DIRS: &[&str] = &[
    "drive_c/Program Files/Navigraph/Simlink",
    "drive_c/Program Files (x86)/Navigraph/Simlink",
];
const SIMLINK_EXE: &str = "NavigraphSimlink.exe";
/// Simlink's QSettings file, shared with the Charts desktop app.
const SIMLINK_SETTINGS: &str = "AppData/Roaming/Navigraph/Charts/.settings";
pub const HUB: &[&str] = &["navigraph hub.exe"];
pub const SIMLINK: &[&str] = &["navigraphsimlink.exe"];
pub(super) const HUB_FLAGS: &[&str] = &[
    "--no-sandbox",
    "--disable-gpu",
    "--disable-gpu-sandbox",
    "--disable-features=HideCursorWhileTyping",
];
/// Browser sign-in returns through these private URI schemes.
pub const SCHEMES: &[(&str, App)] = &[
    ("navigraph-desktop", App::Hub),
    ("navigraph-traffic-desktop", App::Simlink),
];
const HANDLER: &str = "flightdeck-navigraph.desktop";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Hub,
    Simlink,
}
impl App {
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Hub => HUB,
            Self::Simlink => SIMLINK,
        }
    }
    fn executable(self, prefix: &Path) -> Result<Option<PathBuf>> {
        match self {
            Self::Hub => hub(prefix).map(|v| v.map(|d| d.join(HUB_EXE))),
            Self::Simlink => simlink(prefix),
        }
    }
}
fn contained(path: &Path, prefix: &Path) -> Result<()> {
    require(
        path.canonicalize()?.starts_with(prefix.canonicalize()?),
        "Der Navigraph-Ordner muss innerhalb des gewählten Windows-Profils liegen.",
    )
}
fn executable_file(path: &Path) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    require(
        files::open_at(rustix::fs::CWD, path, false, false)?
            .metadata()?
            .len()
            <= 512 * 1024 * 1024,
        "Ungültige Navigraph-Programmdatei.",
    )?;
    Ok(true)
}
/// The per-user Hub installation folder, if exactly one Windows user has it.
pub fn hub(prefix: &Path) -> Result<Option<PathBuf>> {
    if !prefix.join("drive_c/users").is_dir() {
        return Ok(None);
    }
    let mut found = Vec::new();
    for user in fenix_setup::user_folders(prefix)? {
        let directory = user.join(HUB_DIR);
        if executable_file(&directory.join(HUB_EXE))? {
            contained(&directory, prefix)?;
            found.push(directory);
        }
    }
    require(
        found.len() <= 1,
        "Navigraph Hub ist für mehrere Windows-Benutzer installiert.",
    )?;
    Ok(found.pop())
}
pub fn simlink(prefix: &Path) -> Result<Option<PathBuf>> {
    for directory in SIMLINK_DIRS {
        let path = prefix.join(directory).join(SIMLINK_EXE);
        if executable_file(&path)? {
            contained(&path, prefix)?;
            return Ok(Some(path));
        }
    }
    Ok(None)
}
fn simlink_settings(prefix: &Path) -> Result<Vec<PathBuf>> {
    if !prefix.join("drive_c/users").is_dir() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for user in fenix_setup::user_folders(prefix)? {
        let path = user.join(SIMLINK_SETTINGS);
        if path.is_file() {
            contained(&path, prefix)?;
            found.push(path);
        }
    }
    Ok(found)
}
fn ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == format!("[{section}]");
        } else if inside
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim());
        }
    }
    None
}
/// Whether Simlink holds a Navigraph sign-in. Only the presence of a refresh
/// token is checked; no token leaves the file.
pub fn simlink_signed_in(prefix: &Path) -> Result<bool> {
    for path in simlink_settings(prefix)? {
        let raw = files::read(&path, 1024 * 1024)?;
        if ini_value(&String::from_utf8_lossy(&raw), "user", "refresh_token")
            .is_some_and(|v| !v.is_empty())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
/// Simlink's settings with its own Windows login start turned off, if it was on.
fn without_login_start(text: &str) -> Option<String> {
    let mut inside = false;
    let mut changed = false;
    let mut lines = Vec::new();
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            inside = trimmed == "[simlink]";
        } else if inside
            && let Some((name, value)) = trimmed.split_once('=')
            && name.trim() == "autostart_app"
            && value.trim() != "0"
        {
            let ending = &line[line.trim_end().len()..];
            lines.push(format!("autostart_app=0{ending}"));
            changed = true;
            continue;
        }
        lines.push(line.to_string());
    }
    changed.then(|| lines.concat())
}
/// Simlink writes itself back into Windows login startup on every start while
/// its own setting is on; MSFS starts it through exe.xml instead.
pub fn simlink_without_login_start(prefix: &Path) -> Result<()> {
    for path in simlink_settings(prefix)? {
        let raw = files::read(&path, 1024 * 1024)?;
        if let Some(text) = without_login_start(&String::from_utf8_lossy(&raw)) {
            files::atomic(&path, text.as_bytes())?;
        }
    }
    Ok(())
}
/// Move Process Governor aside. Hub updates restore it, so this runs before
/// every start; a previously disabled copy is replaced by the newer file.
pub fn disable_governor(directory: &Path) -> Result<bool> {
    let mut dir = files::directory(directory, false)?;
    for part in ["resources", "assets", "bin"] {
        match files::open_at(&dir, part, true, false) {
            Ok(next) => dir = next,
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    match rustix::fs::statat(&dir, "procgov.exe", rustix::fs::AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => {
            require(
                (stat.st_mode & 0o170000) == 0o100000,
                "Ungültige Navigraph-Hilfsdatei.",
            )?;
            rustix::fs::renameat(&dir, "procgov.exe", &dir, "procgov.exe.flightdeck-disabled")?;
            dir.sync_all()?;
            Ok(true)
        }
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(error) => Err(error.into()),
    }
}
/// Make closing Hub's window quit it and keep it out of Windows login startup.
/// Hub otherwise keeps running in the background, which Flightdeck's setup
/// step and the simulator launch would wait for.
pub fn prefer_foreground(directory: &Path) -> Result<()> {
    let user = directory
        .ancestors()
        .nth(4)
        .ok_or(Error::Invalid("Ungültiger Navigraph-Programmpfad."))?;
    let mut dir = files::directory(user, false)?;
    for part in ["AppData", "Roaming", "navigraph-hub"] {
        match rustix::fs::mkdirat(&dir, part, rustix::fs::Mode::from_raw_mode(0o700)) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
        dir = files::open_at(&dir, part, true, false)?;
    }
    let mut config = match files::open_at(&dir, "config.json", false, false) {
        Ok(file) => serde_json::from_slice::<Value>(&files::read_file(file, 4 * 1024 * 1024)?)?,
        Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(error) => return Err(error),
    };
    let settings = config
        .as_object_mut()
        .ok_or(Error::Invalid("Ungültige Navigraph-Hub-Einstellungen."))?;
    if settings.get("runInBackground") == Some(&json!(false))
        && settings.get("autoLaunch") == Some(&json!(false))
    {
        return Ok(());
    }
    settings.insert("runInBackground".into(), json!(false));
    settings.insert("autoLaunch".into(), json!(false));
    files::atomic_at(
        &dir,
        "config.json",
        format!("{}\n", serde_json::to_string_pretty(&config)?).as_bytes(),
    )
}
fn governor_active(directory: &Path) -> bool {
    files::exists(&directory.join(GOVERNOR))
}
fn windows_path(path: &Path, prefix: &Path) -> Result<String> {
    let relative = path
        .canonicalize()?
        .strip_prefix(prefix.join("drive_c").canonicalize()?)
        .map_err(|_| Error::Invalid("Ungültiger Navigraph-Programmpfad."))?
        .to_string_lossy()
        .replace('/', "\\");
    Ok(format!("C:\\{relative}"))
}
/// The edition's settings folder that holds the active UserCfg.opt. Hub uses
/// the same file to detect MSFS 2020 and 2024 and their package location.
pub fn settings_folder(root: &Path) -> Result<PathBuf> {
    settings_folder_for(&Profile::xbox(root)?)
}
pub(crate) fn settings_folder_for(profile: &Profile) -> Result<PathBuf> {
    let prefix = &profile.prefix;
    let game = profile.game;
    let family = profile.family()?;
    let mut found = Vec::new();
    for user in fenix_setup::user_folders(prefix)? {
        let mut folders = vec![user.join("AppData/Roaming").join(game.user_config())];
        if let Some(family) = &family {
            folders.push(
                user.join("AppData/Local/Packages")
                    .join(family)
                    .join("LocalCache"),
            );
        }
        for folder in folders {
            if files::exists(&folder.join("UserCfg.opt")) {
                contained(&folder, prefix)?;
                found.push(folder);
            }
        }
    }
    require(
        found.len() == 1,
        "Starte MSFS einmal, damit die Simulator-Einstellungen angelegt werden.",
    )?;
    Ok(found.remove(0))
}
fn is_simlink(element: &Element) -> bool {
    element.named("Launch.Addon")
        && element.child("Path").is_some_and(|v| {
            v.text()
                .trim()
                .trim_matches('"')
                .replace('\\', "/")
                .rsplit('/')
                .next()
                .is_some_and(|name| SIMLINK.contains(&name.to_lowercase().as_str()))
        })
}
fn enabled(element: &Element) -> bool {
    element
        .child("Disabled")
        .is_none_or(|v| v.text().trim().to_lowercase() != "true")
}
/// Whether exe.xml starts Simlink with the simulator.
fn startup_entry(folder: &Path) -> Result<bool> {
    let path = folder.join("exe.xml");
    if !files::exists(&path) {
        return Ok(false);
    }
    let tree = xml::parse(&files::read(&path, 2 * 1024 * 1024)?)?;
    Ok(enabled(&tree)
        && tree
            .items
            .iter()
            .any(|v| matches!(v, Item::Element(v) if is_simlink(v) && enabled(v))))
}
/// Add or update the single Simlink entry; other add-ons stay unchanged.
pub fn startup_document(raw: Option<&[u8]>, executable: &str, enable: bool) -> Result<Vec<u8>> {
    let mut tree = if let Some(raw) = raw {
        xml::parse(raw)?
    } else {
        let mut tree = Element::new("SimBase.Document");
        tree.start.push_attribute(("Type", "Launch"));
        tree.start.push_attribute(("version", "1,0"));
        for (key, value) in [
            ("Descr", "Launch"),
            ("Filename", "exe.xml"),
            ("Disabled", "False"),
        ] {
            tree.set(key, value);
        }
        tree
    };
    require(
        !enable || enabled(&tree),
        "Der automatische Add-on-Start ist in exe.xml ausgeschaltet.",
    )?;
    let mut found = false;
    tree.items.retain(|v| {
        if let Item::Element(v) = v
            && is_simlink(v)
        {
            if found {
                return false;
            }
            found = true;
        }
        true
    });
    if !found {
        if !enable {
            return tree.bytes();
        }
        let mut node = Element::new("Launch.Addon");
        node.set("Path", executable);
        tree.items.push(Item::Element(node));
    }
    let entry = tree
        .items
        .iter_mut()
        .find_map(|v| match v {
            Item::Element(v) if is_simlink(v) => Some(v),
            _ => None,
        })
        .ok_or(Error::Invalid("Ungültiger Simlink-Starteintrag."))?;
    for (key, value) in [
        ("Name", "Navigraph Simlink"),
        ("Disabled", if enable { "False" } else { "True" }),
        ("ManualLoad", "False"),
        ("Path", executable),
    ] {
        entry.set(key, value);
    }
    tree.bytes()
}
pub fn configure(root: &Path, enable: bool) -> Result<()> {
    configure_for(&Profile::xbox(root)?, enable)
}
pub(crate) fn configure_for(profile: &Profile, enable: bool) -> Result<()> {
    let root = &profile.root;
    let prefix = &profile.prefix;
    let executable = simlink(prefix)?.ok_or(Error::Invalid(
        "Installiere zuerst Navigraph Simlink in diesem Profil.",
    ))?;
    let folder = settings_folder_for(profile)?;
    let path = folder.join("exe.xml");
    let raw = if files::exists(&path) {
        let raw = files::read(&path, 2 * 1024 * 1024)?;
        files::atomic(
            &root.join("private").join(format!(
                "navigraph-exe-{}.xml",
                uuid::Uuid::new_v4().simple()
            )),
            &raw,
        )?;
        Some(raw)
    } else {
        None
    };
    let bytes = startup_document(raw.as_deref(), &windows_path(&executable, prefix)?, enable)?;
    files::atomic(&path, &bytes)?;
    files::atomic_json(
        &root.join(STARTUP),
        &json!({"format":1,"enabled":enable,"prefix_id":crate::fenix::identity(&profile.prefix)?}),
    )
}
pub fn startup_enabled(root: &Path) -> bool {
    runtime::value(&root.join(STARTUP))
        .is_ok_and(|v| v["format"].as_u64() == Some(1) && v["enabled"] == true)
}
/// Navigraph packages in the one configured Community folder.
pub fn packages(root: &Path) -> Result<Vec<String>> {
    packages_for(&Profile::xbox(root)?)
}
fn packages_for(profile: &Profile) -> Result<Vec<String>> {
    let (locations, limited) = profile.locations()?;
    if limited {
        return Ok(Vec::new());
    }
    let paths: BTreeSet<_> = locations
        .into_iter()
        .map(|(p, _)| p.canonicalize())
        .filter_map(std::io::Result::ok)
        .collect();
    let Some(community) = paths.iter().next().filter(|_| paths.len() == 1) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for (n, entry) in fs::read_dir(community)?.enumerate() {
        if n >= 8192 {
            break;
        }
        let name = entry?.file_name();
        if let Some(name) = name.to_str()
            && name.to_lowercase().starts_with("navigraph-")
        {
            found.push(name.to_string());
        }
    }
    found.sort();
    found.truncate(32);
    Ok(found)
}
pub fn snapshot(app: &Launcher) -> Value {
    let (selected, context, (busy, playing, closing, job)) =
        addon_apps::snapshot_context(app, "navigraph");
    let mut value = json!({"state":"unavailable","message":"","hub_installed":false,"governor_disabled":false,"simlink_installed":false,"simlink_signed_in":false,"settings_found":false,"startup":false,"handler":false,"packages":[],"hub_running":false,"simlink_running":false,"idle":false,"runtime_path":context,"job":job,"busy":busy||playing,"can_change":false,"can_stop":false});
    if let Ok(profile) = &selected {
        value["profile_token"] = json!(profile.revision);
        value["source"] = json!(if profile.item.is_some() {
            "steam"
        } else {
            "xbox"
        });
        value["installation_id"] = json!(profile.item.as_ref().map(|i| &i.id));
        let result = (|| -> Result<()> {
            profile.validate(false)?;
            let prefix = &profile.prefix;
            let directory = hub(prefix)?;
            value["state"] = json!("available");
            value["game"] = json!(profile.game.id());
            value["hub_installed"] = json!(directory.is_some());
            value["governor_disabled"] =
                json!(directory.as_deref().is_some_and(|d| !governor_active(d)));
            value["simlink_installed"] = json!(simlink(prefix)?.is_some());
            value["simlink_signed_in"] = json!(simlink_signed_in(prefix)?);
            let folder = settings_folder_for(profile);
            value["settings_found"] = json!(folder.is_ok());
            value["startup"] = json!(
                profile.enabled(STARTUP)
                    && folder.is_ok_and(|f| startup_entry(&f).unwrap_or(false))
            );
            value["handler"] = json!(handler_registered(&app.state_dir));
            value["packages"] = json!(packages_for(profile).unwrap_or_default());
            value["message"] = json!(
                "Anmeldung, Abonnement und Navdata prüft Navigraph. Navigraph unterstützt Linux offiziell nicht."
            );
            let processes = wine_processes::Processes::new(prefix)?;
            let hub_running = processes.any(Some(HUB));
            let simlink_running = processes.any(Some(SIMLINK));
            let game = processes.any(Some(wine_processes::GAMES));
            let idle = !processes.any(None);
            value["hub_running"] = json!(hub_running);
            value["simlink_running"] = json!(simlink_running);
            value["idle"] = json!(idle);
            value["can_change"] = json!(idle && !busy && !playing && !closing);
            let interactive = job["state"] == "running"
                && ["open-hub", "open-simlink"].contains(&job["operation"].as_str().unwrap_or(""))
                && job["stopping"] != true;
            value["can_stop"] = json!(
                (hub_running || simlink_running)
                    && !playing
                    && !game
                    && !closing
                    && (interactive || !busy)
            );
            Ok(())
        })();
        if let Err(error) = result {
            value["message"] = json!(error.to_string());
        }
    }
    if let Err(error) = selected {
        value["message"] = json!(error.to_string());
    }
    value
}
/// Delete Hub's Windows login autostart: in Wine it would start Hub with the
/// simulator's profile and keep package extraction running beside MSFS.
fn remove_run_entries(wine: &Wine, prefix: &Path) -> Result<()> {
    let path = prefix.join("user.reg");
    if !files::exists(&path) {
        return Ok(());
    }
    let raw = files::read(&path, 32 * 1024 * 1024)?;
    let text = String::from_utf8_lossy(&raw);
    let mut inside = false;
    let mut names = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line
                .to_ascii_lowercase()
                .starts_with(r"[software\\microsoft\\windows\\currentversion\\run]");
        } else if inside
            // Hub and Simlink start with Windows by default; under Wine that is
            // every program start in the profile, and MSFS starts Simlink itself.
            && ["navigraph-hub", "navigraphsimlink.exe"]
                .iter()
                .any(|v| line.to_ascii_lowercase().contains(v))
            && let Some(name) = line
                .strip_prefix('"')
                .and_then(|v| v.split_once("\"="))
                .map(|(name, _)| name.replace("\\\\", "\\"))
        {
            names.push(name);
        }
    }
    for name in names {
        wine.run(
            &[
                "reg",
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                &name,
                "/f",
            ],
            None,
            &[0, 1],
            Duration::from_secs(180),
        )?;
    }
    Ok(())
}
fn interactive(
    ctx: &Context,
    profile: &Profile,
    wine: &Wine,
    arguments: &[&Path],
    names: &[&str],
) -> Result<()> {
    crate::addon_apps::interactive(
        ctx,
        profile,
        wine,
        arguments,
        names,
        "Die Navigraph-Anwendung wurde unerwartet beendet. Details stehen im Navigraph-Protokoll.",
    )
}

fn install_hub(ctx: &Context, profile: &Profile, installer: &Path) -> Result<()> {
    let prefix = profile.prefix.clone();
    ctx.progress("Navigraph Hub wird im Windows-Profil installiert …");
    let wine = profile.wine(ctx, "navigraph-hub-setup.log")?;
    // electron-builder's NSIS installer: per-user, silent and without autostart.
    wine.run(
        &[installer.to_string_lossy().into_owned(), "/S".into()],
        None,
        &[0],
        Duration::from_secs(1800),
    )?;
    profile.stop(HUB)?;
    let directory = hub(&prefix)?.ok_or(Error::Invalid(
        "Navigraph Hub wurde nicht vollständig installiert. Details stehen im Navigraph-Protokoll.",
    ))?;
    disable_governor(&directory)?;
    prefer_foreground(&directory)?;
    remove_run_entries(&wine, &prefix)?;
    profile.stop(HUB)
}
fn open_hub(ctx: &Context, profile: &Profile) -> Result<()> {
    let prefix = profile.prefix.clone();
    let directory = hub(&prefix)?.ok_or(Error::Invalid("Installiere zuerst Navigraph Hub."))?;
    disable_governor(&directory)?;
    prefer_foreground(&directory)?;
    let wine = profile.wine(ctx, "navigraph-hub.log")?;
    ctx.progress(
        "Melde dich in Navigraph Hub an und installiere die Navdata. Schließe Hub danach vollständig.",
    );
    let hub_exe = directory.join(HUB_EXE);
    let mut args: Vec<&Path> = Vec::with_capacity(1 + HUB_FLAGS.len());
    args.push(&hub_exe);
    args.extend(HUB_FLAGS.iter().map(Path::new));
    let result = interactive(ctx, profile, &wine, &args, HUB);
    let cleanup = remove_run_entries(&wine, &prefix);
    let stopped = profile.stop(HUB);
    result.and(cleanup).and(stopped)
}
fn install_simlink(ctx: &Context, profile: &Profile, installer: &Path) -> Result<()> {
    let wine = profile.wine(ctx, "navigraph-simlink-setup.log")?;
    ctx.progress("Navigraph Simlink wird im Windows-Profil installiert …");
    // Inno Setup's wizard leaves its hidden application window visible under
    // Wine, so the installer runs unattended into its default folder.
    wine.run(
        &[
            installer.to_string_lossy().into_owned(),
            "/VERYSILENT".into(),
            "/SUPPRESSMSGBOXES".into(),
            "/NORESTART".into(),
            "/SP-".into(),
        ],
        None,
        &[0],
        Duration::from_secs(1800),
    )?;
    profile.stop(SIMLINK)?;
    simlink_without_login_start(&profile.prefix)?;
    remove_run_entries(&wine, &profile.prefix)?;
    profile.stop(SIMLINK)?;
    require(
        simlink(&profile.prefix)?.is_some(),
        "Simlink wurde nicht vollständig installiert. Details stehen im Navigraph-Protokoll.",
    )
}
fn open_simlink(ctx: &Context, profile: &Profile) -> Result<()> {
    let executable =
        simlink(&profile.prefix)?.ok_or(Error::Invalid("Installiere zuerst Navigraph Simlink."))?;
    let wine = profile.wine(ctx, "navigraph-simlink.log")?;
    let prefix = profile.prefix.clone();
    simlink_without_login_start(&prefix)?;
    ctx.progress(
        "Melde dich in Simlink an. Schließe Simlink danach mit „Navigraph schließen“, denn sein Fenster blendet es nur aus.",
    );
    let result = interactive(ctx, profile, &wine, &[&executable], SIMLINK);
    // The first start creates the settings file with login start turned on.
    let settings = simlink_without_login_start(&prefix);
    let cleanup = remove_run_entries(&wine, &prefix);
    let stopped = profile.stop(SIMLINK);
    result.and(settings).and(cleanup).and(stopped)
}
fn installer_path(data: &Value, app: App) -> Result<PathBuf> {
    let path = PathBuf::from(string(data, "installer_path")?.trim());
    let name = path
        .file_name()
        .map(|v| v.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    require(
        path.is_absolute()
            && name.ends_with(".exe")
            // Both install silently, so only Navigraph's own installer is accepted.
            && name.contains("navigraph")
            && name.contains(match app {
                App::Hub => "hub",
                App::Simlink => "simlink",
            })
            && executable_file(&path)?,
        match app {
            App::Hub => "Wähle die heruntergeladene Navigraph-Hub-Installer-Datei (.exe).",
            App::Simlink => "Wähle die heruntergeladene Simlink-Installer-Datei (.exe).",
        },
    )?;
    Ok(path.canonicalize()?)
}
pub fn pick(app: &Launcher, data: &Value) -> Result<Value> {
    let title = match data["app"].as_str() {
        Some("hub") => "--title=Navigraph Hub",
        Some("simlink") => "--title=Navigraph Simlink",
        _ => return Err(Error::Invalid("Unbekannter Navigraph-Installer.")),
    };
    {
        let s = app.lock();
        Launcher::open(&s)?;
        require(
            s.active.is_none(),
            "Bitte die laufende Einrichtung zuerst abschließen oder abbrechen.",
        )?;
    }
    let _guard = crate::setup::PICKER
        .try_lock()
        .map_err(|_| Error::Invalid("Ein Dateidialog ist bereits geöffnet."))?;
    let (name, program) = crate::setup::picker().ok_or(Error::Invalid(
        "Kein Dateidialog verfügbar. Bitte den Pfad direkt eingeben.",
    ))?;
    let mut command = Command::new(program);
    if name == "zenity" {
        command.args([
            "--file-selection",
            title,
            "--file-filter=Windows Installer | *.exe",
        ]);
    } else {
        command.arg("--getopenfilename").arg(files::home());
    }
    let path = crate::dialog::select(&mut command, Duration::from_secs(120))?;
    Ok(if let Some(path) = path {
        json!({"ok":true,"path":path})
    } else {
        json!({"ok":true,"cancelled":true})
    })
}
const OPERATIONS: &[&str] = &[
    "install-hub",
    "open-hub",
    "install-simlink",
    "open-simlink",
    "configure",
    "disable",
    "handler",
    "stop",
];
pub fn start(app: &Arc<Launcher>, operation: &str, data: &Value) -> Result<Value> {
    require(
        OPERATIONS.contains(&operation),
        "Unbekannter Navigraph-Vorgang.",
    )?;
    let profile = Profile::selected(app)?;
    require(
        profile.context == string(data, "runtime_path")?,
        "Die ausgewählte Runtime hat sich geändert. Navigraph-Status neu laden.",
    )?;
    if operation == "handler" {
        register_handler(&app.state_dir)?;
        return Ok(json!({"ok":true}));
    }
    if operation == "stop" {
        require(
            snapshot(app)["can_stop"] == true,
            "Beende MSFS und laufende Installationen, bevor du Navigraph schließt.",
        )?;
        let mut s = app.lock();
        Launcher::open(&s)?;
        if s.active.as_ref().is_some_and(|v| v.kind == "navigraph")
            && s.jobs.get("navigraph").is_some_and(|v| {
                v["state"] == "running"
                    && !["install-hub", "install-simlink"]
                        .contains(&v["operation"].as_str().unwrap_or(""))
            })
        {
            if let Some(active) = &s.active {
                active.pause.store(true, Ordering::Relaxed);
            }
            let job = s
                .jobs
                .get_mut("navigraph")
                .ok_or(Error::Invalid("Navigraph läuft nicht."))?;
            job["stopping"] = json!(true);
            return Ok(json!({"ok":true,"job_id":job["id"]}));
        }
    } else {
        profile.validate(false)?;
    }
    let installer = match operation {
        "install-hub" => Some(installer_path(data, App::Hub)?),
        "install-simlink" => Some(installer_path(data, App::Simlink)?),
        _ => None,
    };
    if profile.item.is_some() {
        require(
            data["profile_token"] == profile.revision,
            "Die Installation oder Proton-Auswahl hat sich geändert. Add-on-Status neu laden.",
        )?;
    }
    let operation = operation.to_string();
    app.start_job("navigraph", &operation.clone(), profile.item.is_none(), move |ctx| {
        profile.current(&ctx.launcher)?;
        let _held=profile.lease()?;
        if operation != "stop" {profile.validate(false)?;wine_processes::idle(&profile.prefix)?;}
        match operation.as_str() {
            "install-hub" => install_hub(
                ctx,
                &profile,
                installer
                    .as_deref()
                    .ok_or(Error::Invalid("Fehlende Navigraph-Hub-Installer-Datei."))?,
            )?,
            "open-hub" => open_hub(ctx, &profile)?,
            "install-simlink" => install_simlink(
                ctx,
                &profile,
                installer
                    .as_deref()
                    .ok_or(Error::Invalid("Fehlende Simlink-Installer-Datei."))?,
            )?,
            "open-simlink" => open_simlink(ctx, &profile)?,
            "stop" => {
                let mut names = HUB.to_vec();
                names.extend(SIMLINK);
                profile.stop(&names)?
            }
            _ => {
                if operation == "configure" {
                    simlink_without_login_start(&profile.prefix)?;
                }
                configure_for(&profile, operation == "configure")?
            }
        }
        let message = match operation.as_str() {
            "install-hub" => "Navigraph Hub ist installiert. Öffne Hub, melde dich an und installiere die Navdata.",
            "open-hub" => "Navigraph Hub wurde geschlossen. Die Navdata-Pakete werden neu geprüft.",
            "install-simlink" => "Simlink ist installiert. Richte den automatischen Start mit MSFS ein.",
            "open-simlink" => "Simlink wurde geschlossen.",
            "configure" => "Simlink startet jetzt mit MSFS. Die Verbindung im Simulator ist noch unbestätigt.",
            "disable" => "Der automatische Simlink-Start ist ausgeschaltet.",
            _ => "Navigraph wurde geschlossen.",
        };
        Ok(json!({"state":"complete","message":message,"stopping":false}))
    })
}

#[cfg(test)]
mod tests;
