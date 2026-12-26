// SPDX-License-Identifier: MIT
//! Official SayIntentions.AI setup in retained Wine copies; sign-in and subscriptions stay with SayIntentions.AI.
use crate::{
    Error, Result,
    addon_apps::{self, Profile},
    backend::{Context, Launcher, string},
    bootstrap,
    error::require,
    fenix, fenix_setup, files, framework, framework_repair, navigraph, process, runtime,
    transaction as tx,
    wine::{StagedWine, Wine},
    wine_processes,
    xml::{self, Element, Item},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub const MARKER: &str = "private/sayintentions-setup.json";
pub const STARTUP: &str = "private/sayintentions-startup.json";
const PROGRAM: &str = "drive_c/Program Files/SayIntentions.AI";
const UPDATER_EXE: &str = "SayIntentionsUpdater3.exe";
const CLIENT_EXES: &[&str] = &[
    "SayIntentionsAI.exe",
    "SayIntentionsAI/SayIntentionsAI.exe",
    "MainApp/SayIntentionsAI.exe",
    "sayintentions.exe",
];
pub const PROCESSES: &[&str] = &[
    "sayintentionsupdater3.exe",
    "sayintentionsai.exe",
    "sayintentions.exe",
    "sayintentions-webview2",
];

pub const UPDATE_HUB_URL: &str = "https://cdn.sayintentions.ai/cdn/SayIntentionsAI_UpdateHub.exe";
pub const UPDATE_HUB_SHA256: &str =
    "0b8d17b81935bc2c23497008ad7fa49df3cd4c4d1b1bce646ecef73acb7d78d6";
pub const VCREDIST_X64_URL: &str = "https://download.visualstudio.microsoft.com/download/pr/ced55bd0-7b56-4221-832d-ba87f2f40e8c/CC0FF0EB1DC3F5188AE6300FAEF32BF5BEEBA4BDD6E8E445A9184072096B713B/VC_redist.x64.exe";
pub const VCREDIST_X64_SHA256: &str =
    "cc0ff0eb1dc3f5188ae6300faef32bf5beeba4bdd6e8e445a9184072096b713b";
pub const WEBVIEW2_X64_URL: &str = "https://msedge.sf.dl.delivery.mp.microsoft.com/filestreamingservice/files/43207df9-e138-4c66-b6d4-73b5f82d6702/MicrosoftEdgeWebView2RuntimeInstallerX64.exe";
pub const WEBVIEW2_X64_SHA256: &str =
    "00e9d4b9a1fc262393234092f4aa5ec565479caed2801d2df01634a7429674eb";

const WEBVIEW2_GUID: &str = "{f3017226-fe2a-4295-8bdf-00c3a9a7e4c5}";
const WEBVIEW2_POLICY_HKLM: &str =
    r"HKLM\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments";
const WEBVIEW2_POLICY_HKCU: &str =
    r"HKCU\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments";
const WEBVIEW2_EXTRA_FLAGS: &[&str] = &[
    "--no-sandbox",
    "--in-process-gpu",
    "--disable-gpu",
    "--disable-gpu-sandbox",
    "--disable-gpu-compositing",
    "--disable-software-rasterizer",
    "--disable-direct-composition",
    "--disable-features=HideCursorWhileTyping",
];
// Windows exit codes truncated to low byte under Wine: 0 = success,
// 194 = ERROR_SUCCESS_REBOOT_REQUIRED (3010), 102 = ERROR_PRODUCT_VERSION (1638, newer installed).
const RUNTIME_INSTALLER_CODES: &[i32] = &[0, 194, 102];
const INCOMPLETE: &str =
    "Die SayIntentions-Einrichtung ist unvollständig. Unter Mods wiederherstellen.";

fn contained(path: &Path, prefix: &Path) -> Result<()> {
    require(
        path.canonicalize()?.starts_with(prefix.canonicalize()?),
        "Der SayIntentions-Ordner muss im ausgewählten Windows-Profil liegen.",
    )
}

fn executable_file(path: &Path) -> Result<bool> {
    if !path.is_file() {
        return Ok(false);
    }
    let len = files::open_at(rustix::fs::CWD, path, false, false)?
        .metadata()?
        .len();
    require(
        len > 0 && len <= 512 * 1024 * 1024,
        "Ungültige SayIntentions-Programmdatei.",
    )?;
    Ok(true)
}

/// Validate a user-picked local installer binary (regular file, bounded size, valid PE header).
pub fn validate_installer(path: &Path) -> Result<PathBuf> {
    require(
        path.is_absolute(),
        "Wähle eine gültige SayIntentions-Installer-Datei (.exe).",
    )?;
    let resolved = path.canonicalize()?;
    let mut file = files::open_at(rustix::fs::CWD, &resolved, false, false)?;
    let len = file.metadata()?.len();
    require(
        (256..=256 * 1024 * 1024).contains(&len),
        "Die gewählte SayIntentions-Installer-Datei ist ungültig.",
    )?;
    let mut header = vec![0u8; (len as usize).min(4096)];
    file.read_exact(&mut header)?;
    let valid_pe = framework::is_native_pe_header(&header, framework::PE_MACHINE_AMD64)
        || framework::is_native_pe_header(&header, framework::PE_MACHINE_I386);
    require(
        valid_pe,
        "Die gewählte Datei ist kein gültiger Windows-Installer für SayIntentions.AI.",
    )?;
    Ok(resolved)
}

/// Locate the SayIntentions.AI installation folder if exactly one valid copy exists.
pub fn manager(prefix: &Path) -> Result<Option<PathBuf>> {
    let mut candidates = vec![
        prefix.join(PROGRAM),
        prefix.join("drive_c/Program Files (x86)/SayIntentions.AI"),
    ];
    if prefix.join("drive_c/users").is_dir() {
        for user in fenix_setup::user_folders(prefix)? {
            candidates.push(user.join("AppData/Local/SayIntentions.AI"));
            candidates.push(user.join("AppData/Local/Programs/SayIntentions.AI"));
        }
    }
    let mut found = BTreeSet::new();
    for path in candidates {
        if executable_file(&path.join(UPDATER_EXE))? {
            contained(&path, prefix)?;
            found.insert(path.canonicalize()?);
        }
    }
    require(
        found.len() <= 1,
        "SayIntentions.AI wurde mehrfach in diesem Windows-Profil gefunden.",
    )?;
    Ok(found.into_iter().next())
}

/// Locate the downloaded SayIntentions.AI desktop client executable inside the install folder.
pub fn client_executable(directory: &Path, prefix: &Path) -> Result<Option<PathBuf>> {
    contained(directory, prefix)?;
    for rel in CLIENT_EXES {
        let candidate = directory.join(rel);
        if executable_file(&candidate)? {
            contained(&candidate, prefix)?;
            return Ok(Some(candidate.canonicalize()?));
        }
    }
    Ok(None)
}

/// Check whether Microsoft Edge WebView2 Runtime is present or registered in the prefix.
/// Checks the fast application directory first to avoid reading the multi-MB
/// `system.reg` on every UI status snapshot.
pub fn webview2_installed(prefix: &Path) -> bool {
    let app_dir = prefix.join("drive_c/Program Files (x86)/Microsoft/EdgeWebView/Application");
    let files_present = fs::read_dir(app_dir).ok().is_some_and(|entries| {
        entries
            .take(64)
            .flatten()
            .any(|entry| entry.path().join("msedgewebview2.exe").is_file())
    });
    if files_present {
        return true;
    }
    files::read(&prefix.join("system.reg"), 64 * 1024 * 1024)
        .map(|raw| {
            let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
            let mut inside = false;
            for line in text.lines() {
                if line.starts_with('[') {
                    inside = line.contains(WEBVIEW2_GUID);
                } else if inside && let Some(val) = line.strip_prefix("\"pv\"=\"") {
                    let version = val.trim_end_matches('"').trim();
                    if !version.is_empty() && version != "0.0.0.0" {
                        return true;
                    }
                }
            }
            false
        })
        .unwrap_or(false)
}

/// Check whether Visual C++ 2015-2022 x64 runtime is installed in the prefix.
/// Checks the fast 4 KiB PE header of `vcruntime140_1.dll` first to avoid
/// reading the multi-MB `system.reg` on every UI status snapshot.
pub fn vc_runtime_installed(prefix: &Path) -> bool {
    let dll_present = framework::windows_file_path(
        prefix,
        &["drive_c", "windows", "system32", "vcruntime140_1.dll"],
    )
    .and_then(|path| framework::is_native_pe_dll(&path, framework::PE_MACHINE_AMD64))
    .unwrap_or(false);
    if dll_present {
        return true;
    }
    files::read(&prefix.join("system.reg"), 64 * 1024 * 1024)
        .map(|raw| {
            let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
            let mut inside = false;
            for line in text.lines() {
                if line.starts_with('[') {
                    inside = line.contains(r"visual studio\\14.0\\vc\\runtimes\\x64")
                        || line.contains(r"visualstudio\\14.0\\vc\\runtimes\\x64");
                } else if inside && line.trim() == "\"installed\"=dword:00000001" {
                    return true;
                }
            }
            false
        })
        .unwrap_or(false)
}

/// List SayIntentions.AI packages currently linked in the simulator's Community folder.
pub(crate) fn community_packages(profile: &Profile) -> Vec<String> {
    let Ok((locations, _)) = profile.locations() else {
        return Vec::new();
    };
    let mut found = BTreeSet::new();
    for (folder, _) in locations {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.take(512).flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("sayintentions") || lower.starts_with("si-simobjects") {
                found.insert(name.into_owned());
            }
        }
    }
    found.into_iter().collect()
}

pub fn marker(root: &Path) -> Result<Option<Value>> {
    let path = root.join(MARKER);
    if !files::exists(&path) {
        return Ok(None);
    }
    let data = runtime::value(&path)?;
    require(
        data["format"].as_u64() == Some(1)
            && data["id"].as_str().is_some_and(|v| {
                v.len() == 32
                    && v.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            && ["preparing", "committing", "ready"].contains(&data["state"].as_str().unwrap_or("")),
        INCOMPLETE,
    )?;
    Ok(Some(data))
}

pub fn complete(root: &Path) -> bool {
    marker(root).is_ok_and(|v| v.is_none_or(|v| v["state"] == "ready"))
}

fn slot_parent(profile: &Profile) -> PathBuf {
    if profile.item.is_some() {
        profile
            .prefix
            .parent()
            .unwrap_or(&profile.root)
            .to_path_buf()
    } else {
        profile.root.join("local")
    }
}

fn slot(profile: &Profile, kind: &str, id: &str) -> Result<PathBuf> {
    require(
        id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit()),
        INCOMPLETE,
    )?;
    let name = if profile.item.is_some() {
        match kind {
            "stage" => format!(".flightdeck-sayintentions-{id}"),
            "before" => format!("pfx.before-sayintentions-{id}"),
            _ => format!("pfx.after-sayintentions-{id}"),
        }
    } else {
        match kind {
            "stage" => format!(".sayintentions-prefix-{id}"),
            "before" => format!("msfs-prefix.before-sayintentions-{id}"),
            _ => format!("msfs-prefix.after-sayintentions-{id}"),
        }
    };
    Ok(slot_parent(profile).join(name))
}

fn webview2_arguments(existing: Option<&str>) -> String {
    let mut parts: Vec<String> = existing
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    for flag in WEBVIEW2_EXTRA_FLAGS {
        if !parts.iter().any(|item| item == flag) {
            parts.push((*flag).into());
        }
    }
    parts.join(" ")
}

fn reg_last_value<'a>(
    text: &'a str,
    exact_section_lower: &str,
    name_lower: &str,
) -> Option<&'a str> {
    let prefix = format!("\"{name_lower}\"=");
    let mut inside = false;
    let mut found = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            let header = rest.split(']').next().unwrap_or("");
            inside = header == exact_section_lower;
        } else if inside && let Some(val) = trimmed.strip_prefix(&prefix) {
            found = Some(val);
        }
    }
    found
}

fn flags_complete(raw_quoted: &str) -> bool {
    let val = raw_quoted.trim_matches('"');
    val.contains("--no-sandbox")
        && val.contains("--in-process-gpu")
        && val.contains("--disable-gpu")
        && val.contains("--disable-gpu-sandbox")
        && val.contains("--disable-gpu-compositing")
        && val.contains("--disable-software-rasterizer")
        && val.contains("--disable-direct-composition")
        && val.contains("--disable-features=hidecursorwhiletyping")
}

/// Check whether the HKLM per-executable WebView2 policy and Wine per-app
/// overrides for SayIntentions.AI are present with the required flags.
/// Elevated Wine/Proton processes ignore HKCU and environment overrides for
/// WebView2, so HKLM in system.reg (64-bit and 32-bit views) is required;
/// per-app d3d9=d prevents WPF's D3D9 swapchain from overdrawing/blanking
/// the embedded WebView2 child HWND.
pub fn webview2_policy_ready(prefix: &Path) -> bool {
    let hklm_ok = files::read(&prefix.join("system.reg"), 64 * 1024 * 1024)
        .map(|raw| {
            let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
            let views = [
                r"software\\policies\\microsoft\\edge\\webview2\\additionalbrowserarguments",
                r"software\\wow6432node\\policies\\microsoft\\edge\\webview2\\additionalbrowserarguments",
            ];
            let exes = ["sayintentionsai.exe", "sayintentionsupdater3.exe"];
            views.iter().all(|section| {
                exes.iter().all(|exe| {
                    reg_last_value(&text, section, exe).is_some_and(flags_complete)
                })
            })
        })
        .unwrap_or(false);
    if !hklm_ok {
        return false;
    }
    files::read(&prefix.join("user.reg"), 64 * 1024 * 1024)
        .map(|raw| {
            let text = String::from_utf8_lossy(&raw).to_ascii_lowercase();
            let d3d9_ok = reg_last_value(
                &text,
                r"software\\wine\\appdefaults\\sayintentionsai.exe\\dlloverrides",
                "d3d9",
            ) == Some("\"\"")
                && reg_last_value(
                    &text,
                    r"software\\wine\\appdefaults\\sayintentionsupdater3.exe\\dlloverrides",
                    "d3d9",
                ) == Some("\"\"");
            let telemetry_ok = !framework::status(prefix).ready
                || reg_last_value(
                    &text,
                    r"software\\wine\\appdefaults\\si_telemetry.exe\\dlloverrides",
                    "mscoree",
                ) == Some("\"native\"");
            d3d9_ok && telemetry_ok
        })
        .unwrap_or(false)
}

/// Ensure WebView2Loader.dll sits beside SayIntentionsAI.exe when SayIntentions
/// ships it under runtimes/win-x64/native, so Wine/.NET locates it reliably.
pub fn ensure_webview2_loader(prefix: &Path, extra_exe: Option<&Path>) -> Result<bool> {
    let mut dirs = BTreeSet::new();
    if let Ok(Some(dir)) = manager(prefix) {
        dirs.insert(dir);
    }
    if let Some(dir) = extra_exe.and_then(Path::parent)
        && dir.is_dir()
        && contained(dir, prefix).is_ok()
    {
        dirs.insert(dir.canonicalize()?);
    }
    let mut copied = false;
    for dir in dirs {
        let source = dir.join("runtimes/win-x64/native/WebView2Loader.dll");
        if !source.is_file() || source.symlink_metadata()?.is_symlink() {
            continue;
        }
        contained(&source, prefix)?;
        let raw = files::read(&source, 32 * 1024 * 1024)?;
        if !framework::is_native_pe_header(&raw, framework::PE_MACHINE_AMD64) {
            continue;
        }
        let target = dir.join("WebView2Loader.dll");
        if files::exists(&target) {
            if target.symlink_metadata()?.is_symlink() {
                continue;
            }
            if files::read(&target, 32 * 1024 * 1024).is_ok_and(|cur| cur == raw) {
                continue;
            }
        }
        files::atomic(&target, &raw)?;
        copied = true;
    }
    Ok(copied)
}

/// Apply per-executable WebView2 policy and Wine AppDefaults overrides inside
/// the prefix so SayIntentions.AI renders reliably under elevated Wine/Proton
/// sessions (both standalone and MSFS exe.xml auto-start) without affecting
/// Fenix or other apps in the same prefix.
fn apply_webview2_policy(wine: &Wine<'_>, prefix: &Path, extra_exe: Option<&Path>) -> Result<()> {
    let flags = WEBVIEW2_EXTRA_FLAGS.join(" ");
    let mut names: BTreeSet<String> = ["SayIntentionsAI.exe", UPDATER_EXE, "sayintentions.exe"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    if let Some(name) = extra_exe
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.contains(['\0', '\r', '\n']))
    {
        names.insert(name.to_owned());
    }
    for exe in &names {
        for view in ["/reg:64", "/reg:32"] {
            wine.run(
                &[
                    "reg",
                    "add",
                    WEBVIEW2_POLICY_HKLM,
                    "/v",
                    exe,
                    "/t",
                    "REG_SZ",
                    "/d",
                    &flags,
                    "/f",
                    view,
                ],
                None,
                &[0],
                Duration::from_secs(60),
            )?;
        }
        wine.reg(WEBVIEW2_POLICY_HKCU, exe, &flags, "REG_SZ")?;
        // Disable D3D9 strictly for SayIntentions WPF executables so WPF's
        // D3D9 swapchain does not overdraw/blank the embedded WebView2 panel.
        let overrides_key = format!(r"HKCU\Software\Wine\AppDefaults\{exe}\DllOverrides");
        wine.reg(&overrides_key, "d3d9", "", "REG_SZ")?;
    }
    if framework::status(prefix).ready {
        wine.reg(
            r"HKCU\Software\Wine\AppDefaults\si_telemetry.exe\DllOverrides",
            "mscoree",
            "native",
            "REG_SZ",
        )?;
    }
    Ok(())
}

/// Ensure existing Steam SayIntentions auto-start prefixes have the HKLM
/// WebView2 policy and per-app overrides applied before Steam launches MSFS,
/// stopping the idle wineserver afterwards so Proton's waitforexitandrun never hangs.
pub(crate) fn ensure_autostart_policy_for_steam(
    state_dir: &Path,
    item: &crate::installations::Installation,
) {
    let addon_root = Profile::steam_root(state_dir, item);
    if !files::exists(&addon_root.join(STARTUP)) {
        return;
    }
    let prefix = item.prefix();
    if !files::exists(&prefix.join("system.reg")) {
        return;
    }
    let client = manager(&prefix)
        .ok()
        .flatten()
        .and_then(|dir| client_executable(&dir, &prefix).ok().flatten());
    let _ = ensure_webview2_loader(&prefix, client.as_deref());
    if webview2_policy_ready(&prefix) {
        return;
    }
    let profile = Profile::steam(state_dir, item.clone());
    if !profile.enabled(STARTUP) {
        return;
    }
    let cancel = AtomicBool::new(false);
    if let Ok(wine) = build_launch_wine(&profile, &cancel, false) {
        let _ = apply_webview2_policy(&wine, &prefix, client.as_deref());
        let _ = profile.stop(&[]);
    }
}

/// Ensure existing Xbox SayIntentions auto-start runtimes have the HKLM
/// WebView2 policy and per-app overrides applied before MSFS starts.
pub(crate) fn ensure_autostart_policy_for_xbox(root: &Path) {
    if !files::exists(&root.join(STARTUP)) {
        return;
    }
    let prefix = root.join("local/msfs-prefix");
    if !files::exists(&prefix.join("system.reg")) {
        return;
    }
    let client = manager(&prefix)
        .ok()
        .flatten()
        .and_then(|dir| client_executable(&dir, &prefix).ok().flatten());
    let _ = ensure_webview2_loader(&prefix, client.as_deref());
    if webview2_policy_ready(&prefix) {
        return;
    }
    let Ok(profile) = Profile::xbox(root) else {
        return;
    };
    if !profile.enabled(STARTUP) {
        return;
    }
    let cancel = AtomicBool::new(false);
    if let Ok(wine) = build_launch_wine(&profile, &cancel, false) {
        let _ = apply_webview2_policy(&wine, &prefix, client.as_deref());
        let _ = profile.stop(&[]);
    }
}

fn windows_path(path: &Path, prefix: &Path) -> Result<String> {
    let drive = prefix.join("drive_c").canonicalize()?;
    let real = path.canonicalize()?;
    let relative = real
        .strip_prefix(drive)
        .map_err(|_| Error::Invalid("Ungültiger SayIntentions-Programmpfad."))?;
    Ok(format!(
        "C:\\{}",
        relative.to_string_lossy().replace('/', "\\")
    ))
}

fn is_client_filename(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "sayintentionsai.exe" | "sayintentions.exe"
    )
}

fn is_startup_entry(element: &Element) -> bool {
    element.named("Launch.Addon")
        && element.child("Path").is_some_and(|p| {
            p.text()
                .trim()
                .trim_matches('"')
                .replace('\\', "/")
                .rsplit('/')
                .next()
                .is_some_and(is_client_filename)
        })
}

fn startup_enabled_flag(element: &Element) -> bool {
    element
        .child("Disabled")
        .is_none_or(|v| !v.text().trim().eq_ignore_ascii_case("true"))
}

/// Add, update, or disable the single SayIntentions.AI exe.xml entry while
/// leaving all other simulator add-ons untouched.
pub fn startup_document(raw: Option<&[u8]>, executable: &str, enable: bool) -> Result<Vec<u8>> {
    require(
        executable.starts_with("C:\\")
            && executable
                .rsplit('\\')
                .next()
                .is_some_and(is_client_filename)
            && !executable.contains(['\0', '\r', '\n']),
        "Ungültiger SayIntentions-Startpfad.",
    )?;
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
        tree.named("SimBase.Document") && (!enable || startup_enabled_flag(&tree)),
        "Der automatische Add-on-Start ist in exe.xml ausgeschaltet oder ungültig.",
    )?;
    let mut found = false;
    tree.items.retain(|item| {
        if let Item::Element(node) = item
            && is_startup_entry(node)
        {
            if found {
                return false;
            }
            found = true;
        }
        true
    });
    if !found && enable {
        let mut node = Element::new("Launch.Addon");
        node.set("Path", executable);
        tree.items.push(Item::Element(node));
    }
    if let Some(node) = tree.items.iter_mut().find_map(|i| match i {
        Item::Element(n) if is_startup_entry(n) => Some(n),
        _ => None,
    }) {
        if enable {
            for (key, value) in [
                ("Name", "SayIntentions.AI"),
                ("Disabled", "False"),
                ("ManualLoad", "False"),
                ("Path", executable),
            ] {
                node.set(key, value);
            }
        } else {
            node.set("Disabled", "True");
        }
    }
    tree.bytes()
}

fn actual_startup(profile: &Profile) -> bool {
    (|| -> Result<bool> {
        let path = navigraph::settings_folder_for(profile)?.join("exe.xml");
        let tree = xml::parse(&files::read(&path, 2 * 1024 * 1024)?)?;
        Ok(startup_enabled_flag(&tree)
            && tree.items.iter().any(
                |i| matches!(i, Item::Element(n) if is_startup_entry(n) && startup_enabled_flag(n)),
            ))
    })()
    .unwrap_or(false)
}

pub(crate) fn configure_for(profile: &Profile, enable: bool) -> Result<()> {
    require(complete(&profile.root), INCOMPLETE)?;
    let directory = manager(&profile.prefix)?;
    let client = directory
        .as_deref()
        .map(|dir| client_executable(dir, &profile.prefix))
        .transpose()?
        .flatten();
    require(
        !enable || client.is_some(),
        "Öffne zuerst den SayIntentions-Update-Hub, melde dich an und lade den Client herunter.",
    )?;
    let path = navigraph::settings_folder_for(profile)?.join("exe.xml");
    let raw = if files::exists(&path) {
        Some(files::read(&path, 2 * 1024 * 1024)?)
    } else {
        None
    };
    let executable = client
        .map(|p| windows_path(&p, &profile.prefix))
        .transpose()?
        .unwrap_or_else(|| r"C:\Program Files\SayIntentions.AI\SayIntentionsAI.exe".into());
    let bytes = startup_document(raw.as_deref(), &executable, enable)?;
    if let Some(raw) = raw
        && raw != bytes
    {
        files::atomic(
            &profile.root.join("private").join(format!(
                "sayintentions-exe-{}.xml",
                uuid::Uuid::new_v4().simple()
            )),
            &raw,
        )?;
    }
    files::atomic(&path, &bytes)?;
    files::atomic_json(
        &profile.root.join(STARTUP),
        &json!({"format":1,"enabled":enable,"prefix_id":fenix::identity(&profile.prefix)?}),
    )
}

fn remove_run_entries(wine: &Wine<'_>, prefix: &Path) -> Result<()> {
    let reg = prefix.join("user.reg");
    if !files::exists(&reg) {
        return Ok(());
    }
    let raw = files::read(&reg, 32 * 1024 * 1024)?;
    let text = String::from_utf8_lossy(&raw);
    let mut inside = false;
    let mut names = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line
                .to_ascii_lowercase()
                .starts_with(r"[software\\microsoft\\windows\\currentversion\\run]");
        } else if inside && let Some((key, value)) = line.split_once('=') {
            let lower = format!("{key}={value}").to_ascii_lowercase();
            if lower.contains("sayintentions")
                && let Ok(name) = serde_json::from_str::<String>(key.trim())
            {
                names.push(name);
            }
        }
    }
    for name in names {
        let _ = wine.run(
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
            Duration::from_secs(60),
        );
    }
    Ok(())
}

fn prepare_for(ctx: &Context, profile: &Profile, custom_installer: Option<&Path>) -> Result<()> {
    profile.validate(false)?;
    let root = &profile.root;
    require(complete(root), INCOMPLETE)?;
    let prefix = profile.prefix.clone();
    wine_processes::idle(&prefix)?;
    let runner = profile.runner()?;
    manager(&prefix)?;
    let cache = ctx.launcher.state_dir.join("sayintentions-downloads");
    let installer = if let Some(path) = custom_installer {
        ctx.progress("Die gewählte SayIntentions-Installer-Datei wird geprüft …");
        validate_installer(path)?
    } else {
        ctx.progress("Der offizielle SayIntentions-Update-Hub wird heruntergeladen und geprüft …");
        bootstrap::download(
            UPDATE_HUB_URL,
            UPDATE_HUB_SHA256,
            &cache.join("SayIntentionsAI_UpdateHub.exe"),
            &ctx.cancel,
            |_| {},
        )?
    };
    let need_vcredist = !vc_runtime_installed(&prefix);
    let vcredist = if need_vcredist {
        ctx.progress("Visual C++ Laufzeit (x64) wird heruntergeladen und geprüft …");
        Some(bootstrap::download(
            VCREDIST_X64_URL,
            VCREDIST_X64_SHA256,
            &cache.join("VC_redist.x64.exe"),
            &ctx.cancel,
            |_| {},
        )?)
    } else {
        None
    };
    let need_webview2 = !webview2_installed(&prefix);
    let webview2 = if need_webview2 {
        ctx.progress("Microsoft Edge WebView2 Runtime wird heruntergeladen und geprüft …");
        Some(bootstrap::download(
            WEBVIEW2_X64_URL,
            WEBVIEW2_X64_SHA256,
            &cache.join("MicrosoftEdgeWebView2RuntimeInstallerX64.exe"),
            &ctx.cancel,
            |_| {},
        )?)
    } else {
        None
    };
    let parent = slot_parent(profile);
    let reflink = tx::supports_reflink(&prefix, &parent);
    let heavy = tx::heavy_sim_paths(&prefix)?;
    let excluded: &[PathBuf] = if reflink { &[] } else { &heavy };
    let needed = tx::staging_bytes(
        &prefix,
        &parent,
        2 * 1024 * 1024 * 1024,
        excluded,
        &ctx.cancel,
    )?;
    require(
        tx::free_bytes(&prefix)? > needed,
        "Für die SayIntentions-Vorbereitung fehlt Speicherplatz für eine Profilkopie.",
    )?;
    let token = uuid::Uuid::new_v4().simple().to_string();
    let staged = slot(profile, "stage", &token)?;
    let backup = slot(profile, "before", &token)?;
    let mut state = json!({
        "format": 1,
        "id": token,
        "state": "preparing",
        "original_prefix_id": fenix::identity(&prefix)?,
        "runner": runner,
        "prior": marker(root)?,
    });
    files::atomic_json(&root.join(MARKER), &state)?;
    ctx.progress("Das Windows-Profil wird für die SayIntentions-Einrichtung kopiert …");
    tx::copy_tree_excluding(&prefix, &staged, excluded, &ctx.cancel)?;
    let staged_id = crate::owned_tree::identity(&staged)?;
    tx::relocate_prefix_links_excluding(&prefix, &staged, &heavy, &ctx.cancel)?;
    files::directory(&staged.join("dosdevices"), false)?;
    let drive = staged.join("dosdevices/c:");
    if files::exists(&drive) {
        require(
            drive.symlink_metadata()?.is_symlink(),
            "Invalid staged C: drive.",
        )?;
        fs::remove_file(&drive)?;
    }
    symlink("../drive_c", drive)?;
    let mut wine = StagedWine::for_profile(
        &prefix,
        &slot_parent(profile),
        &staged,
        &runner,
        &root
            .join("private")
            .join(format!("sayintentions-setup-{token}.log")),
        ctx,
    )?;
    wine.wine.without_fenix();
    let result = (|| {
        if profile.item.is_some() && !framework::status(&staged).ready {
            wine.check()?;
            let system =
                crate::steam_fenix::Engine::new(PathBuf::new(), json!({}), Arc::clone(&ctx.cancel));
            let shared =
                fenix_patch::core::RealWine::new(&system, &staged, &runner, &wine.wine.log);
            fenix_patch::steam::remove_shared_mono(&shared)
                .map_err(crate::steam_fenix::map_error)?;
        }
        framework_repair::prepare_with_version(
            &mut wine,
            |name, url, hash| {
                bootstrap::download(url, hash, &cache.join(name), &ctx.cancel, |_| {})
            },
            |s| ctx.progress(s),
            if profile.item.is_some() {
                "win7"
            } else {
                "winxp"
            },
        )?;
        ctx.progress(
            "WPF-Schriften und Grafikbibliotheken werden im kopierten Profil eingerichtet …",
        );
        fenix_setup::graphics_fonts(&wine)?;
        if let Some(pkg) = &vcredist {
            ctx.progress("Visual C++ Laufzeit (x64) wird im kopierten Profil installiert …");
            wine.check()?;
            wine.wine.run(
                &[
                    pkg.to_string_lossy().into_owned(),
                    "/install".into(),
                    "/quiet".into(),
                    "/norestart".into(),
                ],
                None,
                RUNTIME_INSTALLER_CODES,
                Duration::from_secs(600),
            )?;
            require(
                vc_runtime_installed(&staged),
                "Die Visual-C++-Laufzeit konnte nicht im kopierten Profil eingerichtet werden.",
            )?;
        }
        if let Some(pkg) = &webview2 {
            ctx.progress("Microsoft Edge WebView2 wird im kopierten Profil installiert …");
            wine.check()?;
            wine.wine.run(
                &[
                    pkg.to_string_lossy().into_owned(),
                    "/silent".into(),
                    "/install".into(),
                ],
                None,
                RUNTIME_INSTALLER_CODES,
                Duration::from_secs(900),
            )?;
            require(
                webview2_installed(&staged),
                "Microsoft Edge WebView2 konnte nicht im kopierten Profil eingerichtet werden.",
            )?;
        }
        ctx.progress("Der SayIntentions-Update-Hub wird im kopierten Profil installiert …");
        wine.check()?;
        wine.wine.run(
            &[
                installer.to_string_lossy().into_owned(),
                "/VERYSILENT".into(),
                "/SUPPRESSMSGBOXES".into(),
                "/NORESTART".into(),
                "/SP-".into(),
            ],
            None,
            &[0],
            Duration::from_secs(600),
        )?;
        let _ = remove_run_entries(&wine.wine, &staged);
        let _ = apply_webview2_policy(&wine.wine, &staged, None);
        let _ = ensure_webview2_loader(&staged, None);
        wine.stop()?;
        require(
            manager(&staged)?.is_some(),
            "SayIntentions.AI Update Hub wurde im kopierten Profil nicht gefunden.",
        )?;
        Ok(())
    })();
    if let Err(error) = result {
        if wine.stop().is_ok() && !tx::has_heavy_paths(&staged, excluded) {
            let _ = crate::owned_tree::remove(&staged, staged_id);
            if state["prior"].is_null() {
                let _ = fs::remove_file(root.join(MARKER));
            } else {
                let _ = files::atomic_json(&root.join(MARKER), &state["prior"]);
            }
        }
        return Err(error);
    }
    tx::interrupted(&ctx.cancel)?;
    require(
        fenix::identity(&prefix)? == state["original_prefix_id"] && profile.runner()? == runner,
        "Die Runtime hat sich während der SayIntentions-Einrichtung geändert.",
    )?;
    profile.current(&ctx.launcher)?;
    wine_processes::idle(&prefix)?;
    wine_processes::idle(&staged)?;
    ctx.begin_commit(
        "publish_runtime",
        "Das geprüfte SayIntentions-Profil wird aktiviert …",
    )?;
    state["state"] = json!("committing");
    state["staged_prefix_id"] = fenix::identity(&staged)?;
    if !excluded.is_empty() {
        state["heavy_paths"] = json!(tx::encode_heavy_paths(excluded)?);
    }
    files::atomic_json(&root.join(MARKER), &state)?;
    tx::move_heavy_paths(&prefix, &staged, excluded)?;
    tx::publish(&prefix, &backup)?;
    tx::publish(&staged, &prefix)?;
    profile.rebind_startups(state["original_prefix_id"].clone())?;
    state["state"] = json!("ready");
    if let Some(obj) = state.as_object_mut() {
        obj.remove("prior");
    }
    files::atomic_json(&root.join(MARKER), &state)
}

pub fn recover(ctx: &Context) -> Result<()> {
    recover_for(ctx, &Profile::selected(&ctx.launcher)?)
}

fn recover_for(ctx: &Context, profile: &Profile) -> Result<()> {
    profile.validate(true)?;
    let root = &profile.root;
    let prefix = &profile.prefix;
    let Some(state) = marker(root)? else {
        return Err(Error::Invalid(
            "Keine unterbrochene SayIntentions-Einrichtung vorhanden.",
        ));
    };
    require(
        state["state"] != "ready",
        "Keine unterbrochene SayIntentions-Einrichtung vorhanden.",
    )?;
    let id = string(&state, "id")?;
    let staged = slot(profile, "stage", id)?;
    let backup = slot(profile, "before", id)?;
    let after = slot(profile, "after", &uuid::Uuid::new_v4().simple().to_string())?;
    if files::exists(prefix) {
        wine_processes::idle(prefix)?;
    }
    if files::exists(&staged) {
        files::directory(&staged, false)?;
        require(
            !prefix.exists() || fenix::identity(&staged)? != fenix::identity(prefix)?,
            "Die SayIntentions-Zwischenablage ist ungültig.",
        )?;
        let runner = if profile.item.is_some() {
            PathBuf::from(string(&state, "runner")?).canonicalize()?
        } else {
            profile.runner()?
        };
        wine_processes::stop_prefix(&staged, &runner, PROCESSES)?;
    }
    if files::exists(&backup) {
        files::directory(&backup, false)?;
        require(
            fenix::identity(&backup)? == state["original_prefix_id"],
            "Die SayIntentions-Sicherung hat sich geändert; Wiederherstellung abgebrochen.",
        )?;
        if files::exists(prefix) {
            files::directory(prefix, false)?;
            require(
                fenix::identity(prefix)? == state["staged_prefix_id"],
                "Die SayIntentions-Sicherung hat sich geändert; Wiederherstellung abgebrochen.",
            )?;
        }
    } else {
        require(
            fenix::identity(prefix)? == state["original_prefix_id"],
            "Die SayIntentions-Sicherung hat sich geändert; Wiederherstellung abgebrochen.",
        )?;
    }
    ctx.begin_commit(
        "publish_runtime",
        "Das vorherige Windows-Profil wird wiederhergestellt …",
    )?;
    let heavy = tx::decode_heavy_paths(&state["heavy_paths"])?;
    if !heavy.is_empty() {
        tx::recover_heavy_paths(prefix, &staged, &backup, &heavy)?;
    }
    if files::exists(&backup) {
        if files::exists(prefix) {
            tx::publish(prefix, &after)?;
        }
        tx::publish(&backup, prefix)?;
        profile.rebind_startups(state["staged_prefix_id"].clone())?;
    }
    if files::exists(&staged) {
        require(
            !tx::has_heavy_paths(&staged, &heavy),
            "Das temporäre Profil enthält noch Simulator-Paketdaten und wurde nicht gelöscht.",
        )?;
        crate::owned_tree::remove(&staged, crate::owned_tree::identity(&staged)?)?;
    }
    if state["prior"].is_null() {
        fs::remove_file(root.join(MARKER))?;
        files::directory(&root.join("private"), false)?.sync_all()?;
    } else {
        files::atomic_json(&root.join(MARKER), &state["prior"])?;
    }
    Ok(())
}

fn build_launch_wine<'a>(
    profile: &Profile,
    cancel: &'a AtomicBool,
    live_session: bool,
) -> Result<Wine<'a>> {
    let mut wine = profile.wine_with_cancel(cancel, "sayintentions.log")?;
    let log_dir = profile.root.join("private/sayintentions-logs");
    files::private_dir(&log_dir)?;
    let existing_wv2 = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").ok();
    let mut env = BTreeMap::from([
        (
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS".into(),
            webview2_arguments(existing_wv2.as_deref()),
        ),
        (
            "UPDATEHUB_LOG_FOLDER".into(),
            format!("Z:{}", log_dir.to_string_lossy().replace('/', "\\")),
        ),
    ]);
    if let Some(item) = &profile.item {
        let crate::installations::Source::Steam { root, .. } = &item.source else {
            return Err(Error::Invalid("Ungültige Steam-Installation."));
        };
        env.insert(
            "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
            root.to_string_lossy().into_owned(),
        );
        env.insert(
            "STEAM_COMPAT_DATA_PATH".into(),
            profile
                .prefix
                .parent()
                .ok_or(Error::Invalid("Ungültiges Steam-Profil."))?
                .to_string_lossy()
                .into_owned(),
        );
        env.insert(
            "STEAM_COMPAT_INSTALL_PATH".into(),
            item.game_path().to_string_lossy().into_owned(),
        );
        env.insert("SteamAppId".into(), item.appid().to_owned());
        env.insert("SteamGameId".into(), item.appid().to_owned());
    }
    if live_session {
        // Match the active simulator's wineserver sync mode so launching into
        // an already-running Steam/Xbox Proton session never mismatches fsync/ntsync.
        wine.match_live_session();
    }
    wine.set_environment(env);
    Ok(wine)
}

/// Launch SayIntentions.AI directly into an already-running MSFS Proton/Wine
/// session without acquiring Steam's pfx.lock or blocking Flightdeck jobs.
fn open_client_live(profile: &Profile) -> Result<()> {
    static LIVE_LAUNCH: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = LIVE_LAUNCH
        .get_or_init(|| Mutex::new(()))
        .try_lock()
        .map_err(|_| Error::Invalid("SayIntentions.AI wird bereits gestartet."))?;
    profile.prepare()?;
    profile.validate(false)?;
    require(complete(&profile.root), INCOMPLETE)?;
    let directory =
        manager(&profile.prefix)?.ok_or(Error::Invalid("Bereite SayIntentions.AI zuerst vor."))?;
    let client = client_executable(&directory, &profile.prefix)?.ok_or(Error::Invalid(
        "Öffne zuerst den SayIntentions-Update-Hub, melde dich an und lade den Client herunter.",
    ))?;
    let processes = wine_processes::Processes::new(&profile.prefix)?;
    require(
        !processes.any(Some(PROCESSES)),
        "SayIntentions.AI läuft bereits in diesem Profil.",
    )?;
    let cancel = AtomicBool::new(false);
    let wine = build_launch_wine(profile, &cancel, true)?;
    let _ = ensure_webview2_loader(&profile.prefix, Some(&client));
    if !webview2_policy_ready(&profile.prefix) {
        let _ = apply_webview2_policy(&wine, &profile.prefix, Some(&client));
    }
    let mut cmd = wine.command()?;
    cmd.arg(&client).current_dir(&directory);
    let mut child = process::spawn(&mut cmd, None)?;
    wine_processes::invalidate_snapshot(&profile.prefix);
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn open_for(ctx: &Context, profile: &Profile, client_only: bool) -> Result<()> {
    profile.validate(false)?;
    require(complete(&profile.root), INCOMPLETE)?;
    let directory =
        manager(&profile.prefix)?.ok_or(Error::Invalid("Bereite SayIntentions.AI zuerst vor."))?;
    let (target, extra_args): (PathBuf, Vec<&str>) = if client_only {
        let client = client_executable(&directory, &profile.prefix)?.ok_or(Error::Invalid(
            "Öffne zuerst den SayIntentions-Update-Hub, melde dich an und lade den Client herunter.",
        ))?;
        (client, Vec::new())
    } else {
        (
            directory.join(UPDATER_EXE),
            vec!["/noadmin", "/nobackground"],
        )
    };
    let wine = build_launch_wine(profile, &ctx.cancel, false)?;
    let _ = ensure_webview2_loader(&profile.prefix, Some(&target));
    if !webview2_policy_ready(&profile.prefix) {
        let _ = apply_webview2_policy(&wine, &profile.prefix, Some(&target));
    }
    ctx.progress(if client_only {
        "SayIntentions.AI läuft. Schließe die App vor einem Steam-Start vollständig, oder aktiviere den Autostart mit MSFS."
    } else {
        "Melde dich im SayIntentions-Update-Hub an und lade den Client herunter. Schließe die App danach vollständig."
    });
    let mut cmd = wine.command()?;
    cmd.arg(&target).args(&extra_args).current_dir(&directory);
    let mut child = process::spawn(&mut cmd, None)?;
    let mut quiet = None;
    let result = (|| {
        loop {
            if ctx.pause.load(Ordering::Relaxed) || ctx.cancel.load(Ordering::Relaxed) {
                let _ = process::terminate(&mut child);
                profile.stop(PROCESSES)?;
                return ctx.interrupted();
            }
            let code = child.try_wait()?;
            let running = wine_processes::Processes::new(&profile.prefix)?.any(Some(PROCESSES));
            if let Some(code) = code
                && !running
            {
                let since = quiet.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() >= Duration::from_millis(1500) {
                    let _ = remove_run_entries(&wine, &profile.prefix);
                    profile.stop(PROCESSES)?;
                    return require(
                        code.success(),
                        "SayIntentions.AI wurde unerwartet beendet. Details stehen im SayIntentions-Protokoll.",
                    );
                }
            } else {
                quiet = None;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })();
    if result.is_err() {
        let _ = process::terminate(&mut child);
        let _ = profile.stop(PROCESSES);
    }
    result
}

pub fn pick(app: &Arc<Launcher>) -> Result<Value> {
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
            "--title=SayIntentions.AI Update Hub",
            "--file-filter=Windows Installer | *.exe",
        ]);
    } else {
        command.arg("--getopenfilename").arg(files::home());
    }
    Ok(
        if let Some(path) = crate::dialog::select(&mut command, Duration::from_secs(120))? {
            json!({"ok":true,"path":path,"cancelled":false})
        } else {
            json!({"ok":true,"cancelled":true})
        },
    )
}

pub fn snapshot(app: &Launcher) -> Value {
    let (selected, context, (busy, playing, closing, job)) =
        addon_apps::snapshot_context(app, "sayintentions");
    let mut value = json!({
        "state": "unavailable",
        "message": "",
        "prepared": false,
        "hub_installed": false,
        "client_installed": false,
        "dotnet_ready": false,
        "vc_runtime_ready": false,
        "webview2_ready": false,
        "settings_found": false,
        "startup": false,
        "community_packages": [],
        "can_recover": false,
        "idle": false,
        "game_running": false,
        "verified_in_simulator": false,
        "runtime_path": context,
        "job": job,
        "busy": busy || playing,
        "running": false,
        "can_change": false,
        "can_open_client": false,
        "can_stop": false,
    });
    if let Ok(profile) = &selected {
        let root = &profile.root;
        value["profile_token"] = json!(profile.revision);
        value["source"] = json!(if profile.item.is_some() {
            "steam"
        } else {
            "xbox"
        });
        value["installation_id"] = json!(profile.item.as_ref().map(|i| &i.id));
        value["game"] = json!(profile.game.id());
        let result = (|| -> Result<()> {
            profile.validate(true)?;
            let state = marker(root)?;
            let prefix = profile.prefix.clone();
            let mut client_installed = false;
            if state.is_some_and(|v| v["state"] != "ready") {
                value["state"] = json!("interrupted");
                value["can_recover"] = json!(true);
                value["message"] = json!(INCOMPLETE);
            } else {
                let directory = manager(&prefix)?;
                let hub_installed = directory.is_some();
                client_installed = directory
                    .as_deref()
                    .map(|dir| client_executable(dir, &prefix))
                    .transpose()?
                    .flatten()
                    .is_some();
                let dotnet_ready = framework::status(&prefix).ready;
                let vc_ready = vc_runtime_installed(&prefix);
                let wv2_ready = webview2_installed(&prefix);
                let prepared = hub_installed && dotnet_ready && vc_ready && wv2_ready;
                let settings_found = navigraph::settings_folder_for(profile).is_ok();
                let startup = profile.enabled(STARTUP) && actual_startup(profile);
                let packages = community_packages(profile);
                value["state"] = json!("available");
                value["hub_installed"] = json!(hub_installed);
                value["client_installed"] = json!(client_installed);
                value["dotnet_ready"] = json!(dotnet_ready);
                value["vc_runtime_ready"] = json!(vc_ready);
                value["webview2_ready"] = json!(wv2_ready);
                value["settings_found"] = json!(settings_found);
                value["startup"] = json!(startup);
                value["prepared"] = json!(prepared);
                value["community_packages"] = json!(packages);
                value["message"] = json!(if !prepared {
                    "Flightdeck richtet .NET 4.8, Visual C++, WebView2 und den SayIntentions-Update-Hub in einer isolierten Profilkopie ein. Dein aktives MSFS-Profil bleibt bei Fehlern unverändert."
                } else if !client_installed {
                    "Öffne den SayIntentions-Update-Hub, melde dich im Browser an und lade den Client herunter. Mikrofon- und Simulatorbetrieb unter Linux sind experimentell."
                } else if startup {
                    "SayIntentions.AI startet automatisch mit MSFS im selben Profil. Du kannst es auch während einer laufenden MSFS-Sitzung öffnen oder schließen."
                } else {
                    "Aktiviere den Autostart mit MSFS oder starte zuerst MSFS und öffne SayIntentions.AI danach. Ein vor Steam geöffnetes SayIntentions.AI blockiert sonst Protons Spielstart."
                });
            }
            let processes = if prefix.exists() {
                Some(wine_processes::snapshot(&prefix)?)
            } else {
                None
            };
            let idle = processes.as_ref().is_none_or(|p| !p.any(None));
            let running = processes.as_ref().is_some_and(|p| p.any(Some(PROCESSES)));
            let game_running = processes
                .as_ref()
                .is_some_and(|p| p.any(Some(wine_processes::GAMES)));
            let interactive = job["state"] == "running"
                && matches!(job["operation"].as_str(), Some("open" | "open-client"))
                && job["stopping"] != true;
            value["idle"] = json!(idle);
            value["running"] = json!(running);
            value["game_running"] = json!(game_running);
            value["can_change"] = json!(idle && !busy && !playing && !closing);
            value["can_open_client"] = json!(
                value["state"] == "available"
                    && client_installed
                    && !running
                    && !busy
                    && !closing
                    && (idle || game_running)
            );
            value["can_stop"] =
                json!(interactive || (running && !busy && !closing && (!playing || game_running)));
            Ok(())
        })();
        if let Err(error) = result {
            value["state"] = json!("unavailable");
            value["message"] = json!(error.to_string());
        }
    }
    value
}

pub fn start(app: &Arc<Launcher>, operation: &str, data: &Value) -> Result<Value> {
    let profile = Profile::selected(app)?;
    if let Some(requested) = data["runtime_path"].as_str() {
        require(
            requested == profile.context,
            "Die ausgewählte Installation hat sich geändert. Bitte den Status neu laden.",
        )?;
    }
    if let Some(token) = data["profile_token"].as_str() {
        require(
            token == profile.revision,
            "Die Installation oder Proton-Auswahl hat sich geändert. Add-on-Status neu laden.",
        )?;
    }
    if operation == "stop" {
        require(
            snapshot(app)["can_stop"] == true,
            "SayIntentions.AI kann derzeit nicht beendet werden.",
        )?;
        {
            let mut s = app.lock();
            Launcher::open(&s)?;
            if s.active.as_ref().is_some_and(|v| v.kind == "sayintentions")
                && s.jobs.get("sayintentions").is_some_and(|v| {
                    v["state"] == "running"
                        && matches!(v["operation"].as_str(), Some("open" | "open-client"))
                })
            {
                if let Some(active) = &s.active {
                    active.pause.store(true, Ordering::Relaxed);
                }
                if let Some(job) = s.jobs.get_mut("sayintentions") {
                    job["stopping"] = json!(true);
                    return Ok(json!({"ok":true,"job_id":job["id"]}));
                }
            }
        }
        let game_running = profile.prefix.exists()
            && wine_processes::Processes::new(&profile.prefix)?.any(Some(wine_processes::GAMES));
        if game_running {
            {
                let s = app.lock();
                Launcher::open(&s)?;
                require(
                    s.active.is_none(),
                    "Bitte die laufende Einrichtung zuerst abschließen oder abbrechen.",
                )?;
            }
            wine_processes::stop_named_live(&profile.prefix, PROCESSES, Duration::from_secs(5))?;
            return Ok(json!({"ok":true,"sayintentions":snapshot(app)}));
        }
        return app.start_job("sayintentions", "stop", profile.item.is_none(), move |ctx| {
            profile.current(&ctx.launcher)?;
            let _locks = profile.lease()?;
            profile.stop(PROCESSES)?;
            Ok(json!({"state":"complete","message":"SayIntentions.AI wurde geschlossen.","stopping":false}))
        });
    }
    if operation == "open-client" {
        let game_running = profile.prefix.exists()
            && wine_processes::Processes::new(&profile.prefix)?.any(Some(wine_processes::GAMES));
        if game_running {
            {
                let s = app.lock();
                Launcher::open(&s)?;
                require(
                    s.active.is_none(),
                    "Bitte die laufende Einrichtung zuerst abschließen oder abbrechen.",
                )?;
            }
            profile.current(app)?;
            open_client_live(&profile)?;
            return Ok(json!({"ok":true,"sayintentions":snapshot(app)}));
        }
    }
    let custom_installer = data["installer_path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let op = operation.to_string();
    let job_op = op.clone();
    let needs_runtime = profile.item.is_none();
    match op.as_str() {
        "prepare" | "recover" | "open" | "open-client" | "startup-enable" | "startup-disable" => {}
        _ => {
            return Err(Error::Invalid("Unbekannter SayIntentions-Vorgang."));
        }
    }
    app.start_job("sayintentions", &job_op, needs_runtime, move |ctx| {
        profile.current(&ctx.launcher)?;
        let _locks = profile.lease()?;
        let message = match op.as_str() {
            "prepare" => {
                prepare_for(ctx, &profile, custom_installer.as_deref())?;
                "SayIntentions-Vorbereitung abgeschlossen."
            }
            "recover" => {
                recover_for(ctx, &profile)?;
                "Das vorherige Windows-Profil wurde wiederhergestellt."
            }
            "open" => {
                open_for(ctx, &profile, false)?;
                "SayIntentions-Update-Hub wurde geschlossen."
            }
            "open-client" => {
                open_for(ctx, &profile, true)?;
                "SayIntentions.AI wurde geschlossen."
            }
            "startup-enable" => {
                profile.validate(false)?;
                wine_processes::idle(&profile.prefix)?;
                configure_for(&profile, true)?;
                let client = manager(&profile.prefix)?
                    .as_deref()
                    .map(|dir| client_executable(dir, &profile.prefix))
                    .transpose()?
                    .flatten();
                let wine = profile.wine(ctx, "sayintentions-startup.log")?;
                let _ = ensure_webview2_loader(&profile.prefix, client.as_deref());
                let _ = apply_webview2_policy(&wine, &profile.prefix, client.as_deref());
                let _ = profile.stop(&[]);
                "SayIntentions.AI startet jetzt automatisch mit MSFS."
            }
            "startup-disable" => {
                profile.validate(false)?;
                wine_processes::idle(&profile.prefix)?;
                configure_for(&profile, false)?;
                "Der automatische Start von SayIntentions.AI mit MSFS ist ausgeschaltet."
            }
            _ => unreachable!(),
        };
        let context = Launcher::context(&ctx.launcher.lock());
        ctx.update(json!({"runtime_path":context}));
        Ok(json!({"state":"complete","message":message,"stopping":false}))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn pe_bytes(machine: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 512];
        bytes[0..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&128u32.to_le_bytes());
        bytes[128..132].copy_from_slice(b"PE\0\0");
        bytes[132..134].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    #[test]
    fn detects_webview2_and_vc_runtime_from_registry_and_files() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path();
        fs::create_dir_all(prefix.join("drive_c/windows/system32")).unwrap();
        assert!(!webview2_installed(prefix));
        assert!(!vc_runtime_installed(prefix));

        fs::write(
            prefix.join("system.reg"),
            "[SOFTWARE\\\\WOW6432Node\\\\Microsoft\\\\EdgeUpdate\\\\Clients\\\\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}]\n\"pv\"=\"132.0.2957.127\"\n\n[SOFTWARE\\\\Microsoft\\\\VisualStudio\\\\14.0\\\\VC\\\\Runtimes\\\\X64]\n\"Installed\"=dword:00000001\n",
        )
        .unwrap();
        assert!(webview2_installed(prefix));
        assert!(vc_runtime_installed(prefix));

        fs::remove_file(prefix.join("system.reg")).unwrap();
        let wv_dir =
            prefix.join("drive_c/Program Files (x86)/Microsoft/EdgeWebView/Application/132.0.0.0");
        fs::create_dir_all(&wv_dir).unwrap();
        fs::write(wv_dir.join("msedgewebview2.exe"), b"stub").unwrap();
        fs::write(
            prefix.join("drive_c/windows/system32/vcruntime140_1.dll"),
            pe_bytes(framework::PE_MACHINE_AMD64),
        )
        .unwrap();
        assert!(webview2_installed(prefix));
        assert!(vc_runtime_installed(prefix));
    }

    #[test]
    fn detects_manager_client_and_rejects_escaped_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path().join("pfx");
        let outside = temp.path().join("outside");
        let prog = prefix.join(PROGRAM);
        fs::create_dir_all(&prog).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(
            prog.join(UPDATER_EXE),
            pe_bytes(framework::PE_MACHINE_AMD64),
        )
        .unwrap();
        assert_eq!(
            manager(&prefix).unwrap(),
            Some(prog.canonicalize().unwrap())
        );
        assert_eq!(client_executable(&prog, &prefix).unwrap(), None);

        fs::write(
            prog.join("SayIntentionsAI.exe"),
            pe_bytes(framework::PE_MACHINE_AMD64),
        )
        .unwrap();
        assert_eq!(
            client_executable(&prog, &prefix).unwrap(),
            Some(prog.join("SayIntentionsAI.exe").canonicalize().unwrap())
        );

        let escaped = prefix.join("drive_c/Program Files (x86)/SayIntentions.AI");
        fs::create_dir_all(escaped.parent().unwrap()).unwrap();
        fs::write(
            outside.join(UPDATER_EXE),
            pe_bytes(framework::PE_MACHINE_AMD64),
        )
        .unwrap();
        symlink(&outside, &escaped).unwrap();
        assert!(manager(&prefix).is_err());
    }

    #[test]
    fn validates_custom_installer_and_webview2_flags() {
        let temp = tempfile::tempdir().unwrap();
        let valid = temp.path().join("SayIntentionsAI_UpdateHub.exe");
        fs::write(&valid, pe_bytes(framework::PE_MACHINE_AMD64)).unwrap();
        assert_eq!(
            validate_installer(&valid).unwrap(),
            valid.canonicalize().unwrap()
        );

        let invalid = temp.path().join("not-a-pe.exe");
        fs::write(&invalid, vec![b'A'; 512]).unwrap();
        assert!(validate_installer(&invalid).is_err());

        let flags = webview2_arguments(Some("--custom-flag --no-sandbox"));
        assert!(flags.contains("--custom-flag"));
        assert_eq!(flags.matches("--no-sandbox").count(), 1);
        assert!(flags.contains("--in-process-gpu"));
        assert!(flags.contains("--disable-gpu"));
        assert!(flags.contains("--disable-gpu-sandbox"));
        assert!(flags.contains("--disable-gpu-compositing"));
        assert!(flags.contains("--disable-software-rasterizer"));
        assert!(flags.contains("--disable-direct-composition"));
        assert!(flags.contains("--disable-features=HideCursorWhileTyping"));
    }

    #[test]
    fn webview2_policy_requires_hklm_in_process_gpu_and_per_app_d3d9_override() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path();
        assert!(!webview2_policy_ready(prefix));

        // HKCU-only policy in user.reg is ignored by elevated Wine/Proton apps.
        fs::write(
            prefix.join("user.reg"),
            "[Software\\\\Policies\\\\Microsoft\\\\Edge\\\\WebView2\\\\AdditionalBrowserArguments]\n\"SayIntentionsAI.exe\"=\"--no-sandbox --in-process-gpu --disable-gpu --disable-gpu-sandbox --disable-gpu-compositing --disable-software-rasterizer --disable-direct-composition\"\n",
        )
        .unwrap();
        assert!(!webview2_policy_ready(prefix));

        // 0.3.22 HKLM policy missing --in-process-gpu / --disable-software-rasterizer must trigger upgrade.
        fs::write(
            prefix.join("system.reg"),
            "[Software\\\\Policies\\\\Microsoft\\\\Edge\\\\WebView2\\\\AdditionalBrowserArguments]\n\"SayIntentionsAI.exe\"=\"--no-sandbox --disable-gpu --disable-gpu-sandbox --disable-gpu-compositing --disable-direct-composition --disable-features=HideCursorWhileTyping\"\n",
        )
        .unwrap();
        assert!(!webview2_policy_ready(prefix));

        let full = "--no-sandbox --in-process-gpu --disable-gpu --disable-gpu-sandbox --disable-gpu-compositing --disable-software-rasterizer --disable-direct-composition --disable-features=HideCursorWhileTyping";
        // Complete HKLM 64-bit only (missing Wow6432Node) must still trigger upgrade.
        fs::write(
            prefix.join("system.reg"),
            format!("[Software\\\\Policies\\\\Microsoft\\\\Edge\\\\WebView2\\\\AdditionalBrowserArguments]\n\"SayIntentionsAI.exe\"=\"{full}\"\n\"SayIntentionsUpdater3.exe\"=\"{full}\"\n"),
        )
        .unwrap();
        assert!(!webview2_policy_ready(prefix));

        // Both 64-bit and Wow6432Node HKLM views present, without per-app d3d9=d override -> still not ready.
        fs::write(
            prefix.join("system.reg"),
            format!(
                "[Software\\\\Policies\\\\Microsoft\\\\Edge\\\\WebView2\\\\AdditionalBrowserArguments]\n\"SayIntentionsAI.exe\"=\"{full}\"\n\"SayIntentionsUpdater3.exe\"=\"{full}\"\n\n[Software\\\\Wow6432Node\\\\Policies\\\\Microsoft\\\\Edge\\\\WebView2\\\\AdditionalBrowserArguments]\n\"SayIntentionsAI.exe\"=\"{full}\"\n\"SayIntentionsUpdater3.exe\"=\"{full}\"\n"
            ),
        )
        .unwrap();
        assert!(!webview2_policy_ready(prefix));

        // Complete HKLM policy + per-app d3d9="" overrides for client and updater is ready.
        fs::write(
            prefix.join("user.reg"),
            "[Software\\\\Wine\\\\AppDefaults\\\\SayIntentionsAI.exe\\\\DllOverrides] 1700000000\n\"d3d9\"=\"\"\n\n[Software\\\\Wine\\\\AppDefaults\\\\SayIntentionsUpdater3.exe\\\\DllOverrides] 1700000000\n\"d3d9\"=\"\"\n",
        )
        .unwrap();
        assert!(webview2_policy_ready(prefix));

        // Later override reverting d3d9 in append-order user.reg must not falsely pass.
        fs::write(
            prefix.join("user.reg"),
            "[Software\\\\Wine\\\\AppDefaults\\\\SayIntentionsAI.exe\\\\DllOverrides] 1700000000\n\"d3d9\"=\"\"\n\n[Software\\\\Wine\\\\AppDefaults\\\\SayIntentionsAI.exe\\\\DllOverrides] 1700000001\n\"d3d9\"=\"builtin\"\n\n[Software\\\\Wine\\\\AppDefaults\\\\SayIntentionsUpdater3.exe\\\\DllOverrides] 1700000000\n\"d3d9\"=\"\"\n",
        )
        .unwrap();
        assert!(!webview2_policy_ready(prefix));
    }

    #[test]
    fn ensure_webview2_loader_copies_valid_pe_and_skips_symlinks() {
        let temp = tempfile::tempdir().unwrap();
        let prefix = temp.path().join("pfx");
        let app_dir = prefix.join(PROGRAM).join("SayIntentionsAI");
        let native_dir = app_dir.join("runtimes/win-x64/native");
        fs::create_dir_all(&native_dir).unwrap();
        let client = app_dir.join("SayIntentionsAI.exe");
        let loader_src = native_dir.join("WebView2Loader.dll");
        let pe = pe_bytes(framework::PE_MACHINE_AMD64);
        fs::write(&client, &pe).unwrap();
        fs::write(&loader_src, &pe).unwrap();

        assert!(ensure_webview2_loader(&prefix, Some(&client)).unwrap());
        assert_eq!(fs::read(app_dir.join("WebView2Loader.dll")).unwrap(), pe);
        // Second call is an idempotent no-op.
        assert!(!ensure_webview2_loader(&prefix, Some(&client)).unwrap());

        // Never overwrite through a symlink target.
        let outside = temp.path().join("outside.dll");
        fs::write(&outside, b"untouched").unwrap();
        fs::remove_file(app_dir.join("WebView2Loader.dll")).unwrap();
        symlink(&outside, app_dir.join("WebView2Loader.dll")).unwrap();
        assert!(!ensure_webview2_loader(&prefix, Some(&client)).unwrap());
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
    }
}
