// SPDX-License-Identifier: MIT
//! Desktop URI handler registration and OAuth callback forwarding for Navigraph.
use super::*;
fn applications_dir() -> PathBuf {
    files::xdg("XDG_DATA_HOME", ".local/share").join("applications")
}
fn launcher_path() -> Result<PathBuf> {
    let installed = files::home().join(".local/bin/flightdeck");
    let current = std::env::current_exe()?;
    let wrapper = fs::read_to_string(&installed).ok();
    Ok(if managed_release(&current, wrapper.as_deref()) {
        installed
    } else {
        current
    })
}
/// A managed release moves on every update, so links go through the stable
/// wrapper that selects it. Any other build, such as one under test, handles
/// its own links.
pub(super) fn managed_release(current: &Path, wrapper: Option<&str>) -> bool {
    let mut ancestors = current.ancestors();
    let release = ancestors.nth(3).is_some_and(|p| p.ends_with("releases"));
    release
        && ancestors.next().zip(wrapper).is_some_and(|(root, script)| {
            script.contains(&format!("--managed-root '{}'", root.display()))
        })
}
pub fn handler_bytes(launcher: &Path, state_dir: &Path) -> Result<Vec<u8>> {
    let mime: String = SCHEMES
        .iter()
        .map(|(scheme, _)| format!("x-scheme-handler/{scheme};"))
        .collect();
    Ok(format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=Flightdeck Navigraph sign-in\nExec=\"{}\" --state-dir \"{}\" navigraph-url -- %u\nTerminal=false\nNoDisplay=true\nMimeType={mime}\nStartupNotify=false\n",
        installer::exec_argument(launcher)?,
        installer::exec_argument(state_dir)?,
    )
    .into_bytes())
}
/// Default handlers recorded in mimeapps.list, as written by xdg-mime.
pub fn handler_registered(state_dir: &Path) -> bool {
    let desktop = applications_dir().join(HANDLER);
    let expected = launcher_path().and_then(|l| handler_bytes(&l, state_dir));
    if !expected.is_ok_and(|v| files::read(&desktop, 64 * 1024).is_ok_and(|raw| raw == v)) {
        return false;
    }
    let list = files::xdg("XDG_CONFIG_HOME", ".config").join("mimeapps.list");
    let Ok(raw) = files::read(&list, 1024 * 1024) else {
        return false;
    };
    let text = String::from_utf8_lossy(&raw);
    let mut defaults = false;
    let mut found = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            defaults = line == "[Default Applications]";
        } else if defaults
            && let Some((key, value)) = line.split_once('=')
            && value.split(';').next().map(str::trim) == Some(HANDLER)
        {
            found.insert(key.trim().to_string());
        }
    }
    SCHEMES
        .iter()
        .all(|(scheme, _)| found.contains(&format!("x-scheme-handler/{scheme}")))
}
/// Return browser sign-ins to the Windows applications in Flightdeck's profiles.
pub fn register_handler(state_dir: &Path) -> Result<()> {
    let program = process::which("xdg-mime").ok_or(Error::Invalid(
        "xdg-mime fehlt. Installiere xdg-utils, damit die Navigraph-Anmeldung zurückkehren kann.",
    ))?;
    let directory = applications_dir();
    fs::create_dir_all(&directory)?;
    files::atomic(
        &directory.join(HANDLER),
        &handler_bytes(&launcher_path()?, state_dir)?,
    )?;
    let mut command = Command::new(program);
    command.args(["default", HANDLER]);
    for (scheme, _) in SCHEMES {
        command.arg(format!("x-scheme-handler/{scheme}"));
    }
    require(
        process::run(
            &mut command,
            Duration::from_secs(30),
            &AtomicBool::new(false),
        )?
        .success(),
        "Die Navigraph-Anmeldung konnte nicht als Link-Handler eingetragen werden.",
    )?;
    if let Some(update) = process::which("update-desktop-database") {
        let _ = process::run(
            Command::new(update).arg(&directory),
            Duration::from_secs(30),
            &AtomicBool::new(false),
        );
    }
    require(
        handler_registered(state_dir),
        "Die Navigraph-Anmeldung konnte nicht als Link-Handler eingetragen werden.",
    )
}
pub fn callback_app(url: &str) -> Result<App> {
    require(
        url.len() <= 16 * 1024
            && !url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\')),
        "Ungültiger Navigraph-Link.",
    )?;
    let parsed =
        reqwest::Url::parse(url).map_err(|_| Error::Invalid("Ungültiger Navigraph-Link."))?;
    let (scheme, rest) = url
        .split_once("://")
        .ok_or(Error::Invalid("Ungültiger Navigraph-Link."))?;
    require(
        !rest.is_empty() && parsed.scheme().eq_ignore_ascii_case(scheme),
        "Ungültiger Navigraph-Link.",
    )?;
    SCHEMES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(scheme))
        .map(|(_, app)| *app)
        .ok_or(Error::Invalid("Ungültiger Navigraph-Link."))
}
fn known_runtimes(state_dir: &Path) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    if let Ok(value) = runtime::value(&state_dir.join("config.json")) {
        let paths = value["runtimes"]
            .as_object()
            .into_iter()
            .flat_map(|v| v.values())
            .chain(std::iter::once(&value["runtime_path"]));
        for path in paths.filter_map(Value::as_str) {
            if let Ok(path) = runtime::validate(path) {
                found.insert(path);
            }
        }
    }
    found.into_iter().collect()
}
/// Hand a sign-in link to the waiting application. Electron and Simlink pass
/// the second instance's argument to the running one in the same profile.
pub fn forward(state_dir: &Path, url: &str) -> Result<()> {
    let app = callback_app(url)?;
    let mut running = Vec::new();
    let mut installed = Vec::new();
    let mut profiles = std::collections::BTreeMap::new();
    for root in known_runtimes(state_dir) {
        if let Ok(profile) = Profile::xbox(&root) {
            profiles.insert(profile.context.clone(), profile);
        }
    }
    if let Ok(registry) = crate::installations::load(state_dir) {
        for item in registry.entries {
            if item.steam() {
                let profile = Profile::steam(state_dir, item);
                profiles.insert(profile.context.clone(), profile);
            }
        }
    }
    for profile in profiles.into_values() {
        let Ok(Some(executable)) = app.executable(&profile.prefix) else {
            continue;
        };
        if wine_processes::Processes::new(&profile.prefix).is_ok_and(|p| p.any(Some(app.names()))) {
            running.push((profile.clone(), executable.clone()));
        }
        installed.push((profile, executable));
    }
    let waiting = !running.is_empty();
    let mut candidates = if !waiting { installed } else { running };
    require(
        candidates.len() == 1,
        if candidates.is_empty() {
            "Die Navigraph-Anwendung wurde in keiner Flightdeck-Installation gefunden."
        } else {
            "Die Navigraph-Anwendung läuft in mehreren Installationen. Schließe die nicht benötigte."
        },
    )?;
    let (profile, executable) = candidates.remove(0);
    profile.validate(false)?;
    if !waiting {
        wine_processes::idle(&profile.prefix)?;
    }
    profile.prepare()?;
    let cancel = AtomicBool::new(false);
    let mut wine = profile.wine_with_cancel(&cancel, "navigraph-sign-in.log")?;
    if waiting {
        wine.match_live_session();
    }
    let mut command = wine.command()?;
    command.arg(&executable);
    if app == App::Hub {
        command.args(HUB_FLAGS);
    }
    command
        .arg(url)
        .current_dir(executable.parent().unwrap_or(&profile.root));
    let mut child = process::spawn(&mut command, None)?;
    // A forwarding instance exits quickly; a freshly started one keeps running.
    let end = Instant::now() + Duration::from_secs(20);
    while Instant::now() < end {
        if child.try_wait()?.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}
