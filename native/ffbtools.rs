// SPDX-License-Identifier: MIT
//! Official portable FliteSim FFBTools in the selected simulator's existing profile.
//! It drives CLS yokes through hidapi and reads the flight model through SimConnect,
//! so it must share the simulator's prefix. Firmware and device permissions are never changed here.
use crate::{
    Error, Result,
    addon_apps::{self, Profile},
    backend::{Context, Launcher, string},
    bootstrap,
    dll_patch::{DllPatch, payload_bytes},
    error::require,
    fenix, files,
    games::Game,
    mobiflight, navigraph, owned_tree, runtime, transaction as tx, wine_processes, winebus,
};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
};

const PROGRAM: &str = "drive_c/Flightdeck FFBTools";
const EXE: &str = "FFBTools.exe";
const WINDOWS_EXE: &str = r"C:\Flightdeck FFBTools\FFBTools.exe";
const RECEIPT: &str = ".flightdeck-ffbtools.json";
const INVALID: &str = "Ungültiges oder unerwartetes FFBTools-Programmpaket.";
pub const STARTUP: &str = "private/ffbtools-startup.json";
pub const PROCESSES: &[&str] = &["ffbtools.exe"];
/// The USB IDs FFBTools 3.4.7 itself looks for. 0483 is STMicroelectronics'
/// shared vendor ID, so neither the allowlist nor the rule may cover all of it.
pub(crate) const DEVICES: winebus::Devices = winebus::Devices {
    ids: &[
        "0483:572C", // CLS-YOKE-60
        "0483:5732", // TQ-Cessna-TPM
        "0483:5733", // TQ-Piper-Twin-TPM
        "0483:5734", // CLS-RUDDER-370
        "0483:5735", // FC-50-BATD
        "0483:5736", // FC-100-AATD
        "0483:5737", // FC-20
        "0483:5738", // CLS-YOKE-120
        "0483:5739", // CLS-YOKE-60-PRO
        "0483:573A", // CLS-YOKE-120-PRO
        "0483:573B", // TQ-Piper-TPM
        "0483:573C", // TQ-Piper-TM
        "0483:573D", // TQ-Cessna-TM-Vernier
        "0483:573E", // TQ-Cessna-TPM-Vernier
    ],
    label: "ffbtools",
    unsupported: "Der ausgewählte Runner unterstützt den geprüften FliteSim-HID-Zugriff noch nicht. Runner und Geräte-Einstellungen bleiben unverändert.",
    environment_disabled: "PROTON_DISABLE_HIDRAW deaktiviert FliteSim ausdrücklich. Diese Auswahl bleibt erhalten.",
    unsaved: "Die FliteSim-Geräteliste konnte nicht vollständig gespeichert werden. Die Registry-Sicherung bleibt erhalten.",
};
pub const UDEV_RULE: &str = "# FliteSim HID access for the active local desktop session.\nSUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"0483\", ATTRS{idProduct}==\"572c|573[2-9a-e]\", TAG+=\"uaccess\"\n";
/// For the user to run; Flightdeck never changes device permissions itself.
/// The trigger applies the rule to a yoke that is already connected.
pub const UDEV_COMMAND: &str = r#"echo 'SUBSYSTEM=="hidraw", ATTRS{idVendor}=="0483", ATTRS{idProduct}=="572c|573[2-9a-e]", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/70-flightdeck-flitesim.rules >/dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change"#;

/// FFBTools' hidapi 0.14.0 rebuilt for Wine: it finds the yoke's control
/// interface and no longer hangs on a read started by a finished thread.
pub const HIDAPI: DllPatch = DllPatch {
    file: "hidapi.dll",
    asset: "ffbtools/hidapi.dll",
    original: "ebeb835e2b4530ed68843f19d6a2604c51772e3c26e7f542fde194075f82d9b4",
    patched: "94cdebf821bf4ae31eac91f8bb5e41a44f9ebab399579e7d645c62a71b01de2d",
    bytes: 59904,
    missing_payload: "Die geprüfte FFBTools-HID-Komponente fehlt in dieser Flightdeck-Version.",
    invalid_payload: "Die FFBTools-HID-Komponente hat eine ungültige Prüfsumme.",
    unsupported: "Diese hidapi-Version wird vom geprüften FFBTools-HID-Fix noch nicht unterstützt. Die DLL bleibt unverändert.",
    damaged_backup: "Die FFBTools-HID-Sicherung ist beschädigt.",
    changed: "Die FFBTools-Dateien wurden während der Vorbereitung verändert.",
};
const BACKUP: &str = "private/ffbtools-hid-backup";

/// An idle program that stands in for the Xbox edition's missing process name;
/// see compat/ffbtools/sim-name.c.
const SIM_NAME_ASSET: &str = "ffbtools/sim-name.exe";
const SIM_NAME_SHA256: &str = "fcd216bb210f2f68063a5aa94301318e95b7445f072cf1d3501e3aeab1b6bbaa";
/// Wine's Direct3D 9 and Direct2D, which Qt loads, need these. Proton puts them in
/// system32 of its own profiles; the Xbox edition's profile does not have them.
const GRAPHICS: &[&str] = &[
    "libvkd3d-1.dll",
    "libvkd3d-shader-1.dll",
    "libvkd3d-utils-1.dll",
];

fn sim_name(program: &Path, game: Game) -> PathBuf {
    program.join("sim-name").join(game.executable())
}
fn sim_name_payload() -> Result<Vec<u8>> {
    let bytes = payload_bytes(SIM_NAME_ASSET, HIDAPI.missing_payload)?;
    require(
        files::sha256(&bytes) == SIM_NAME_SHA256,
        HIDAPI.invalid_payload,
    )?;
    Ok(bytes)
}
pub fn payload_status() -> Value {
    let mut value = HIDAPI.payload_status();
    value["bundled"] = json!(
        value["bundled"] == true
            && crate::resources::asset(SIM_NAME_ASSET)
                .is_some_and(|b| files::sha256(b) == SIM_NAME_SHA256)
    );
    value
}
fn payload_available() -> bool {
    HIDAPI.payload().is_ok() && sim_name_payload().is_ok()
}
/// The stand-in to run beside an Xbox game that starts FFBTools itself.
pub fn session_helper(root: &Path, prefix: &Path, game: Game) -> Option<PathBuf> {
    if !startup_enabled(root) {
        return None;
    }
    let program = manager(prefix).ok().flatten()?;
    let path = sim_name(&program, game);
    let file = tx::owned_file(&program, &path).ok()?;
    (files::digest(file).ok()? == SIM_NAME_SHA256).then_some(path)
}
/// The runner's copies of the graphics libraries this profile lacks.
fn missing_graphics(runner: &Path, prefix: &Path) -> Vec<(&'static str, PathBuf)> {
    GRAPHICS
        .iter()
        .filter(|name| !files::exists(&prefix.join("drive_c/windows/system32").join(name)))
        .map(|name| {
            (
                *name,
                runner.join("files/lib/vkd3d/x86_64-windows").join(name),
            )
        })
        .filter(|(_, source)| source.is_file())
        .collect()
}
fn copy_graphics(
    runner: &Path,
    prefix: &Path,
    program: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    for (name, source) in missing_graphics(runner, prefix) {
        let target = program.join(name);
        let wanted = tx::digest(&source)?;
        if !files::exists(&target) || tx::digest(&target)? != wanted {
            tx::copy_path(&source, &target, Some(&wanted), cancel)?;
        }
    }
    Ok(())
}
/// Everything FFBTools needs besides its own files, in an unpublished or installed folder.
fn adapt(ctx: &Context, profile: &Profile, program: &Path) -> Result<()> {
    HIDAPI.apply(program, &profile.root.join(BACKUP), &ctx.cancel)?;
    if profile.item.is_none() {
        let path = sim_name(program, profile.game);
        if !tx::digest(&path).is_ok_and(|hash| hash == SIM_NAME_SHA256) {
            let bytes = sim_name_payload()?;
            files::private_dir(&program.join("sim-name"))?;
            files::atomic(&path, &bytes)?;
        }
    }
    copy_graphics(&profile.runner()?, &profile.prefix, program, &ctx.cancel)
}
/// `required` covers every part that `adapt` can repair.
fn adaptation(profile: &Profile, program: &Path) -> Result<&'static str> {
    let hid = HIDAPI.state(&program.join(HIDAPI.file));
    if hid != "ready" {
        return Ok(hid);
    }
    let named = profile.item.is_some()
        || tx::digest(&sim_name(program, profile.game)).is_ok_and(|hash| hash == SIM_NAME_SHA256);
    let graphics = missing_graphics(&profile.runner()?, &profile.prefix)
        .iter()
        .all(|(name, _)| program.join(name).is_file());
    Ok(if named && graphics {
        "ready"
    } else {
        "required"
    })
}

fn lock() -> Result<Value> {
    Ok(serde_json::from_str(include_str!(
        "../compat/ffbtools.lock.json"
    ))?)
}
pub fn manager(prefix: &Path) -> Result<Option<PathBuf>> {
    let path = prefix.join(PROGRAM);
    if !files::exists(&path.join(EXE)) {
        return Ok(None);
    }
    files::directory(&path, false)?;
    tx::owned_file(&path, &path.join(EXE))?;
    Ok(Some(path))
}
fn install(ctx: &Context, profile: &Profile) -> Result<()> {
    if let Some(program) = manager(&profile.prefix)? {
        adapt(ctx, profile, &program)?;
        return configure_hid(ctx, profile);
    }
    // Fail before downloading if this build lacks its verified payload.
    HIDAPI.payload()?;
    sim_name_payload()?;
    let target = profile.prefix.join(PROGRAM);
    require(
        !files::exists(&target),
        "Der FFBTools-Zielordner enthält bereits Dateien und bleibt unverändert.",
    )?;
    require(
        tx::free_bytes(&profile.prefix)? >= 512 * 1024 * 1024,
        "Für FFBTools fehlen mindestens 512 MiB freier Speicherplatz.",
    )?;
    let spec = lock()?;
    ctx.progress("Das offizielle FFBTools-Paket wird heruntergeladen und geprüft …");
    let archive = bootstrap::download(
        string(&spec, "archive_url")?,
        string(&spec, "archive_sha256")?,
        &ctx.launcher
            .state_dir
            .join("addon-downloads/ffbtools")
            .join(format!("{}.zip", string(&spec, "version")?)),
        &ctx.cancel,
        |v| ctx.update(json!({"transfer":v})),
    )?;
    let stage = profile.prefix.join("drive_c").join(format!(
        ".flightdeck-ffbtools-stage-{}",
        uuid::Uuid::new_v4().simple()
    ));
    fs::DirBuilder::new().mode(0o700).create(&stage)?;
    let identity = owned_tree::identity(&stage)?;
    let result = (|| {
        let source = files::open_at(rustix::fs::CWD, &archive, false, false)?;
        mobiflight::extract_package(source, &stage, INVALID, &ctx.cancel)?;
        let program = stage.join(string(&spec, "folder")?);
        require(
            files::digest(tx::owned_file(&program, &program.join(EXE))?)?
                == string(&spec, "executable_sha256")?,
            INVALID,
        )?;
        adapt(ctx, profile, &program)?;
        files::atomic_json(
            &program.join(RECEIPT),
            &json!({"format":1,"archive_sha256":spec["archive_sha256"],"version":spec["version"],"prefix_id":fenix::identity(&profile.prefix)?}),
        )?;
        ctx.begin_commit(
            "publish",
            "FFBTools wird im ausgewählten Windows-Profil eingerichtet …",
        )?;
        tx::publish(&program, &target)
    })();
    // The stage only ever holds files from this attempt, including the ZIP's
    // macOS metadata that is never published.
    let removed = owned_tree::remove(&stage, identity);
    result?;
    removed?;
    configure_hid(ctx, profile)
}
/// A runner without the verified Winebus keeps the app usable; the card reports it.
fn configure_hid(ctx: &Context, profile: &Profile) -> Result<()> {
    if winebus::snapshot(profile, &DEVICES)["state"] == "required" {
        ctx.update(json!({"phase":"hid"}));
        winebus::configure(ctx, profile, &DEVICES)?;
    }
    Ok(())
}
pub fn startup_document(raw: Option<&[u8]>, enable: bool) -> Result<Vec<u8>> {
    mobiflight::companion_startup(
        raw,
        WINDOWS_EXE,
        enable,
        ("FliteSim FFBTools", EXE, "Ungültiger FFBTools-Startpfad."),
    )
}
fn configure_startup(profile: &Profile, enable: bool) -> Result<()> {
    require(
        !enable || manager(&profile.prefix)?.is_some(),
        "Installiere zuerst FFBTools in diesem Windows-Profil.",
    )?;
    let path = navigraph::settings_folder_for(profile)?.join("exe.xml");
    let raw = if files::exists(&path) {
        Some(files::read(&path, 2 * 1024 * 1024)?)
    } else {
        None
    };
    let bytes = startup_document(raw.as_deref(), enable)?;
    if let Some(raw) = raw
        && raw != bytes
    {
        files::atomic(
            &profile.root.join("private").join(format!(
                "ffbtools-exe-{}.xml",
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
pub fn startup_enabled(root: &Path) -> bool {
    runtime::value(&root.join(STARTUP)).is_ok_and(|v| v["format"] == 1 && v["enabled"] == true)
}
fn supported_device(vendor: &str, product: &str) -> bool {
    DEVICES
        .ids
        .iter()
        .any(|id| id.eq_ignore_ascii_case(&format!("{vendor}:{product}")))
}
/// Inspect permissions only; never opens the yoke.
pub fn device_access() -> Value {
    let (devices, limited) = mobiflight::hid_devices(supported_device);
    let state = if devices.iter().any(|d| d["read_write"] != true) {
        "permission_required"
    } else if !devices.is_empty() {
        "ready"
    } else if limited {
        "limited"
    } else {
        "no_device"
    };
    json!({"state":state,"devices":devices,"udev_rule":UDEV_RULE,"udev_command":UDEV_COMMAND})
}
pub fn snapshot(app: &Launcher) -> Value {
    let (selected, context, (busy, playing, closing, job)) =
        addon_apps::snapshot_context(app, "ffbtools");
    let mut value = json!({"state":"unavailable","runtime_path":context,"installed":false,"hid_fix":"missing","payload_available":payload_available(),"startup":false,"running":false,"idle":false,"can_change":false,"can_stop":false,"busy":busy||playing,"job":job,"message":"","device_access":device_access(),"verified_in_simulator":false});
    let result = (|| -> Result<()> {
        let profile = selected?;
        value["profile_token"] = json!(profile.revision);
        value["source"] = json!(if profile.item.is_some() {
            "steam"
        } else {
            "xbox"
        });
        value["game"] = json!(profile.game.id());
        profile.validate(false)?;
        let program = manager(&profile.prefix)?;
        let processes = wine_processes::snapshot(&profile.prefix)?;
        let running = processes.any(Some(PROCESSES));
        let idle = !processes.any(None);
        let spec = lock()?;
        value["state"] = json!("available");
        value["available_version"] = spec["version"].clone();
        value["version"] = if program.as_ref().is_some_and(|p| {
            mobiflight::cached_digest(&p.join(EXE)).is_ok_and(|v| spec["executable_sha256"] == v)
        }) {
            spec["version"].clone()
        } else {
            Value::Null
        };
        value["installed"] = json!(program.is_some());
        let hid = program
            .as_ref()
            .map_or(Ok("missing"), |p| adaptation(&profile, p))?;
        value["hid_fix"] = json!(hid);
        value["startup"] =
            json!(profile.enabled(STARTUP) && mobiflight::actual_startup(&profile, EXE));
        value["winebus"] = winebus::snapshot(&profile, &DEVICES);
        value["running"] = json!(running);
        value["idle"] = json!(idle);
        value["can_change"] = json!(idle && !busy && !playing && !closing);
        value["can_stop"] = json!(
            running
                && !playing
                && !processes.any(Some(wine_processes::GAMES))
                && !closing
                && (!busy
                    || (job["state"] == "running"
                        && job["operation"] == "open"
                        && job["stopping"] != true))
        );
        value["message"] = json!(match value["winebus"]["state"].as_str() {
            Some("disabled_by_user") =>
                "FliteSim-HID ist durch eine vorhandene Geräte-Einstellung deaktiviert. Flightdeck erhält diese Auswahl.",
            Some("unsupported_runner") =>
                "FliteSim-HID ist mit diesem Runner noch nicht geprüft; vorhandene Geräte-Einstellungen bleiben erhalten.",
            _ if hid == "unsupported" =>
                "Diese hidapi-Version wird nicht automatisch geändert. Flightdeck kann den Yoke-Zugriff damit nicht bestätigen.",
            _ =>
                "FFBTools verwendet das ausgewählte MSFS-Profil. Prüfe Yoke und Verbindung im Simulator.",
        });
        Ok(())
    })();
    if let Err(error) = result {
        value["message"] = json!(error.to_string());
    }
    value
}
pub fn start(app: &Arc<Launcher>, operation: &str, data: &Value) -> Result<Value> {
    require(
        [
            "install",
            "configure-hid",
            "open",
            "stop",
            "startup-enable",
            "startup-disable",
        ]
        .contains(&operation),
        "Unbekannter FFBTools-Vorgang.",
    )?;
    let profile = Profile::selected(app)?;
    require(
        profile.context == string(data, "runtime_path")?
            && data["profile_token"] == profile.revision,
        "Die Installation oder Proton-Auswahl hat sich geändert. Add-on-Status neu laden.",
    )?;
    if operation == "stop" {
        require(
            snapshot(app)["can_stop"] == true,
            "Beende MSFS und laufende Installationen, bevor du FFBTools schließt.",
        )?;
        let mut state = app.lock();
        Launcher::open(&state)?;
        // An open window belongs to a running job; let that job end it.
        if state.active.as_ref().is_some_and(|a| a.kind == "ffbtools")
            && state
                .jobs
                .get("ffbtools")
                .is_some_and(|j| j["state"] == "running" && j["operation"] == "open")
        {
            if let Some(active) = &state.active {
                active.pause.store(true, Ordering::Relaxed);
            }
            let job = state
                .jobs
                .get_mut("ffbtools")
                .ok_or(Error::Invalid("FFBTools läuft nicht."))?;
            job["stopping"] = json!(true);
            return Ok(json!({"ok":true,"job_id":job["id"]}));
        }
    } else {
        profile.validate(false)?;
    }
    let operation = operation.to_string();
    app.start_job(
        "ffbtools",
        &operation.clone(),
        profile.item.is_none(),
        move |ctx| {
            profile.current(&ctx.launcher)?;
            let _held = profile.lease()?;
            if operation != "stop" {
                profile.validate(false)?;
                wine_processes::idle(&profile.prefix)?;
            }
            let message = match operation.as_str() {
                "install" => {
                    install(ctx, &profile)?;
                    "FFBTools wurde eingerichtet. Schließe den Yoke an und prüfe ihn in FFBTools und im Simulator."
                }
                "configure-hid" => {
                    let program = manager(&profile.prefix)?.ok_or(Error::Invalid(
                        "Installiere zuerst FFBTools in diesem Windows-Profil.",
                    ))?;
                    adapt(ctx, &profile, &program)?;
                    configure_hid(ctx, &profile)?;
                    "Der HID-Zugriff für FliteSim-Geräte wurde eingerichtet. Vorhandene Einstellungen bleiben erhalten."
                }
                "startup-enable" => {
                    configure_startup(&profile, true)?;
                    "FFBTools startet mit dem ausgewählten MSFS-Profil. Die Verbindung im Simulator ist noch unbestätigt."
                }
                "startup-disable" => {
                    configure_startup(&profile, false)?;
                    "Der automatische FFBTools-Start ist ausgeschaltet."
                }
                "stop" => {
                    profile.stop(PROCESSES)?;
                    "FFBTools wurde geschlossen."
                }
                "open" => {
                    let program = manager(&profile.prefix)?.ok_or(Error::Invalid(
                        "Installiere zuerst FFBTools in diesem Windows-Profil.",
                    ))?;
                    // A changed runner brings its own copies.
                    copy_graphics(&profile.runner()?, &profile.prefix, &program, &ctx.cancel)?;
                    let wine = profile.wine(ctx, "ffbtools-wine.log")?;
                    ctx.progress("FFBTools ist geöffnet. Richte Yoke und Profile ein; schließe FFBTools danach vollständig.");
                    addon_apps::interactive(
                        ctx,
                        &profile,
                        &wine,
                        &[&program.join(EXE)],
                        PROCESSES,
                        "FFBTools wurde mit einem Fehler beendet. Siehe das lokale FFBTools-Protokoll.",
                    )?;
                    "FFBTools wurde geschlossen."
                }
                _ => unreachable!(),
            };
            Ok(json!({"state":"complete","stopping":false,"message":message}))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_flitesim_products_of_the_shared_vendor_are_matched() {
        assert!(supported_device("0483", "572C") && supported_device("0483", "573a"));
        // ST-Link, DFU mode and other STM32 devices share the vendor ID.
        for product in ["3748", "DF11", "5740", "5731", "573F"] {
            assert!(!supported_device("0483", product), "{product}");
        }
        assert!(!supported_device("4098", "572C"));
    }
    #[test]
    #[ignore = "requires FLIGHTDECK_FFBTOOLS_ARCHIVE pointing to the official ZIP"]
    fn official_archive_matches_the_pins_and_extraction_limits() {
        let path = PathBuf::from(
            std::env::var_os("FLIGHTDECK_FFBTOOLS_ARCHIVE").expect("explicit official archive"),
        );
        let spec = lock().expect("pins");
        assert_eq!(tx::digest(&path).expect("digest"), spec["archive_sha256"]);
        assert_eq!(
            path.metadata().expect("metadata").len(),
            spec["archive_bytes"].as_u64().expect("size")
        );
        let temp = tempfile::tempdir().expect("stage");
        mobiflight::extract_package(
            files::open_at(rustix::fs::CWD, &path, false, false).expect("archive"),
            temp.path(),
            INVALID,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("extraction limits");
        let program = temp.path().join(spec["folder"].as_str().expect("folder"));
        assert_eq!(
            tx::digest(&program.join(EXE)).expect("executable"),
            spec["executable_sha256"]
        );
        assert_eq!(HIDAPI.state(&program.join(HIDAPI.file)), "required");
        #[cfg(feature = "bundled-ffbtools")]
        {
            let backup = temp.path().join("backup");
            let cancel = std::sync::atomic::AtomicBool::new(false);
            HIDAPI
                .apply(&program, &backup, &cancel)
                .expect("known original patched");
            assert_eq!(HIDAPI.state(&program.join(HIDAPI.file)), "ready");
            assert_eq!(
                tx::digest(&backup.join(format!("hidapi-{}.dll", HIDAPI.original)))
                    .expect("original backup"),
                HIDAPI.original
            );
            HIDAPI
                .apply(&program, &backup, &cancel)
                .expect("idempotent");
        }
    }
    #[test]
    fn the_compiled_pins_match_the_lock() {
        let hidapi = &lock().expect("pins")["hidapi"];
        assert_eq!(hidapi["original_sha256"], HIDAPI.original);
        assert_eq!(hidapi["patched_sha256"], HIDAPI.patched);
        assert_eq!(hidapi["patched_bytes"], HIDAPI.bytes);
        assert_eq!(lock().expect("pins")["sim_name"]["sha256"], SIM_NAME_SHA256);
    }
    #[test]
    fn only_graphics_libraries_the_profile_lacks_come_from_the_runner() {
        let temp = tempfile::tempdir().expect("folders");
        let [runner, prefix, program] =
            ["runner", "prefix", "program"].map(|name| temp.path().join(name));
        let source = runner.join("files/lib/vkd3d/x86_64-windows");
        let system = prefix.join("drive_c/windows/system32");
        for directory in [&source, &system, &program] {
            files::private_dir(directory).expect("directory");
        }
        for name in GRAPHICS {
            files::atomic(&source.join(name), b"runner").expect("runner library");
        }
        files::atomic(&system.join(GRAPHICS[0]), b"profile").expect("profile library");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        copy_graphics(&runner, &prefix, &program, &cancel).expect("copied");
        assert!(!program.join(GRAPHICS[0]).exists());
        files::atomic(&source.join(GRAPHICS[1]), b"new runner").expect("runner update");
        copy_graphics(&runner, &prefix, &program, &cancel).expect("refreshed");
        assert_eq!(
            fs::read(program.join(GRAPHICS[1])).expect("library"),
            b"new runner"
        );
        // A runner without these files needs no copies and reports nothing missing.
        assert!(missing_graphics(temp.path(), &prefix).is_empty());
    }
    #[test]
    fn the_session_helper_needs_auto_start_and_the_exact_file() {
        let temp = tempfile::tempdir().expect("folders");
        let (root, prefix) = (temp.path(), temp.path().join("prefix"));
        let program = prefix.join(PROGRAM);
        let path = sim_name(&program, Game::Msfs2024);
        files::private_dir(path.parent().expect("folder")).expect("directory");
        files::atomic(&program.join(EXE), b"installed").expect("application");
        files::atomic(&path, b"MZ something else").expect("foreign helper");
        files::private_dir(&root.join("private")).expect("directory");
        let enable = |on: bool| {
            files::atomic_json(&root.join(STARTUP), &json!({"format":1,"enabled":on}))
                .expect("startup");
        };
        enable(true);
        assert_eq!(session_helper(root, &prefix, Game::Msfs2024), None);
        #[cfg(feature = "bundled-ffbtools")]
        {
            files::atomic(&path, &sim_name_payload().expect("payload")).expect("helper");
            assert_eq!(session_helper(root, &prefix, Game::Msfs2024), Some(path));
            assert_eq!(session_helper(root, &prefix, Game::Msfs2020), None);
            enable(false);
            assert_eq!(session_helper(root, &prefix, Game::Msfs2024), None);
        }
    }
}
