// SPDX-License-Identifier: MIT
//! Recoverable Fenix transactions; the active prefix is published only after setup.
mod api;
mod app;
use crate::{
    Error, Result,
    backend::{Context, Launcher, string},
    bootstrap,
    error::require,
    fenix_bundle as bundle, fenix_setup as setup, files, framework_repair,
    games::Game,
    process, runtime, transaction as tx,
    wine::{StagedWine, Wine},
    wine_processes,
};
pub use api::{pick, snapshot, start};
pub use app::configure;
use app::readouts;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub const MARKER: &str = "private/fenix-linux-patch.json";
pub fn validate(root: &Path, recovery: bool) -> Result<()> {
    require(
        Game::for_runtime(root)? == Game::Msfs2024,
        "This preview supports MSFS 2024 only.",
    )?;
    for name in ["private", "tools", "local"] {
        files::directory(&bundle::contained(root, name)?, false)?;
    }
    require(
        root.join("runner").symlink_metadata()?.is_symlink(),
        "Expected Flightdeck's runner symlink; the original runner will be retained.",
    )?;
    if !recovery {
        require(
            crate::gsx::complete(root),
            "Die GSX-Einrichtung ist unvollständig. Unter Mods wiederherstellen.",
        )?;
        require(
            crate::sayintentions::complete(root),
            "Die SayIntentions-Einrichtung ist unvollständig. Unter Mods wiederherstellen.",
        )?;
        tx::prefix_system32(&root.join("local/msfs-prefix"))?;
        files::open_at(
            rustix::fs::CWD,
            root.join("local/msfs-prefix/system.reg"),
            false,
            false,
        )?;
    }
    require(
        !files::exists(&root.join("private/proton-switch.json")),
        "Recover the interrupted Proton switch before changing Fenix.",
    )
}
pub fn host_check() -> Result<()> {
    static CHECK: std::sync::OnceLock<std::result::Result<(), &'static str>> =
        std::sync::OnceLock::new();
    match *CHECK.get_or_init(|| {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return Err("The binary preview requires x86_64 Linux.");
        }
        let Ok(output) = process::output(
            Command::new("getconf").arg("GNU_LIBC_VERSION"),
            Duration::from_secs(5),
            4096,
            &AtomicBool::new(false),
        ) else {
            return Err(
                "This binary build requires glibc 2.38 or newer. Build from source on older distributions.",
            );
        };
        let text = String::from_utf8_lossy(&output);
        let mut numbers = text
            .trim()
            .strip_prefix("glibc ")
            .unwrap_or("")
            .split('.')
            .filter_map(|v| v.parse::<u32>().ok());
        if (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) >= (2, 38) {
            Ok(())
        } else {
            Err(
                "This binary build requires glibc 2.38 or newer. Build from source on older distributions.",
            )
        }
    }) {
        Ok(()) => Ok(()),
        Err(msg) => Err(Error::Invalid(msg)),
    }
}
pub fn identity(path: &Path) -> Result<Value> {
    let m = files::directory(path, false)?.metadata()?;
    Ok(json!([m.dev(), m.ino()]))
}
pub fn replace_link(path: &Path, target: &Path) -> Result<()> {
    let parent = path
        .parent()
        .ok_or(Error::Invalid("Invalid runner link."))?;
    let temp = parent.join(format!(".fenix-link-{}", uuid::Uuid::new_v4().simple()));
    symlink(target, &temp)?;
    let result = fs::rename(&temp, path);
    let _ = fs::remove_file(temp);
    result?;
    files::directory(parent, false)?.sync_all()?;
    Ok(())
}
fn matches(pattern: &str, value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|v| regex::Regex::new(pattern).is_ok_and(|r| r.is_match(v)))
}
pub fn retryable(root: &Path, state: &Value) -> bool {
    (|| -> Result<bool> {
        if state["state"] != "preparing" || state["migrated"] == true {
            return Ok(false);
        }
        if state.get("upgrade_backup").is_some() {
            return retry_upgrade(root, state).map(|_| true);
        }
        for (key, pattern) in [
            ("work", r"^local/fenix-patch-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$"),
            (
                "backup",
                r"^private/fenix-patch-backup-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$",
            ),
            (
                "previous_prefix",
                r"^local/msfs-prefix.before-fenix-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$",
            ),
        ] {
            if !matches(pattern, &state[key]) {
                return Ok(false);
            }
        }
        let prefix = root.join("local/msfs-prefix");
        if identity(&prefix)? != state["original_prefix_id"]
            || fs::read_link(root.join("runner"))? != Path::new(string(state, "previous_runner")?)
            || files::exists(&root.join(string(state, "previous_prefix")?))
        {
            return Ok(false);
        }
        let work = bundle::contained(root, string(state, "work")?)?;
        let backup = bundle::contained(root, string(state, "backup")?)?;
        for path in [&work, &backup] {
            files::directory(path, false)?;
        }
        for name in bundle::LAUNCH_FILES {
            if tx::digest(&root.join("tools").join(name))? != tx::digest(&backup.join(name))? {
                return Ok(false);
            }
        }
        let staged = work.join("prefix");
        Ok(!(files::exists(&staged) && identity(&staged)? == identity(&prefix)?))
    })()
    .unwrap_or(false)
}
// Preparation never publishes the copied prefix or launch scripts. Recover an
// update by reinstating its verified installed marker, not the pre-Fenix profile.
fn retry_upgrade(root: &Path, state: &Value) -> Result<Value> {
    let work_name = string(state, "work")?;
    require(
        matches(
            r"^local/fenix-patch-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$",
            &state["work"],
        ),
        "Invalid Fenix update staging path.",
    )?;
    let stamp = work_name.trim_start_matches("local/fenix-patch-");
    require(
        state["upgrade_backup"] == format!("private/fenix-patch-backup-{stamp}")
            && state["upgrade_previous_prefix"]
                == format!("local/msfs-prefix.before-fenix-update-{stamp}")
            && !files::exists(&root.join(string(state, "upgrade_previous_prefix")?)),
        "The Fenix update has already started publishing its profile.",
    )?;
    let work = bundle::contained(root, work_name)?;
    let backup = bundle::contained(root, string(state, "upgrade_backup")?)?;
    files::directory(&work, false)?;
    files::directory(&backup, false)?;
    let previous = runtime::value(&backup.join("previous-patch.json"))?;
    require(
        previous["state"] == "installed"
            && previous["work"] != state["work"]
            && previous["variant"] == state["variant"]
            && crate::fenix_update::version(string(&previous, "version")?)?
                < crate::fenix_update::version(string(state, "version")?)?,
        "Invalid previous Fenix installation.",
    )?;
    for key in [
        "backup",
        "previous_prefix",
        "previous_runner",
        "original_prefix_id",
    ] {
        require(
            previous.get(key).is_some() && previous[key] == state[key],
            "The previous Fenix restore point changed.",
        )?;
    }
    let runner = bundle::contained(root, string(&previous, "work")?)?.join("runner");
    require(
        root.join("runner").canonicalize()? == runner,
        "The active Fenix runner changed.",
    )?;
    let prefix_id = identity(&root.join("local/msfs-prefix"))?;
    if files::exists(&work.join("prefix")) {
        require(
            identity(&work.join("prefix"))? != prefix_id,
            "The staging profile is active.",
        )?;
    }
    for name in bundle::LAUNCH_FILES {
        require(
            tx::digest(&root.join("tools").join(name))? == tx::digest(&backup.join(name))?,
            "The active Fenix launch scripts changed.",
        )?;
    }
    Ok(previous)
}
fn retry(root: &Path, state: &Value, ctx: &Context) -> Result<()> {
    require(
        retryable(root, state),
        "A previous patch transaction exists. Restore it before reinstalling.",
    )?;
    ctx.progress(
        "Retrying interrupted Fenix preparation; the current profile and settings are retained …",
    );
    let work = bundle::contained(root, string(state, "work")?)?;
    let upgrading = state.get("upgrade_backup").is_some();
    let backup = bundle::contained(
        root,
        string(
            state,
            if upgrading {
                "upgrade_backup"
            } else {
                "backup"
            },
        )?,
    )?;
    if work.join("prefix").exists() {
        let staged_prefix = work.join("prefix");
        if tx::prefix_system32(&staged_prefix).is_ok() {
            let staged = StagedWine::new(
                root,
                &staged_prefix,
                &root.join("runner"),
                &backup.join("retry.log"),
                ctx,
            )?;
            staged.stop()?;
        }
        wine_processes::idle(&staged_prefix)?;
    }
    require(
        retryable(root, state),
        "The original profile changed; automatic retry was stopped.",
    )?;
    if upgrading {
        let previous = retry_upgrade(root, state)?;
        verify_installed(root, &previous)?;
        files::atomic_json(&backup.join("interrupted.json"), state)?;
        files::atomic_json(&root.join(MARKER), &previous)?;
    } else {
        files::atomic_json(&backup.join("interrupted.json"), state)?;
        fs::remove_file(root.join(MARKER))?;
    }
    files::directory(&root.join("private"), false)?.sync_all()?;
    Ok(())
}
/// Reinstate the verified state of an interrupted or failed preparation, as the
/// explicit Retry action does. Nothing of a preparation was published yet.
pub fn recover_preparation(ctx: &Context) -> Result<bool> {
    let root = ctx.root()?;
    let marker = root.join(MARKER);
    if !files::exists(&marker) {
        return Ok(false);
    }
    let state = runtime::value(&marker)?;
    if !retryable(root, &state) {
        return Ok(false);
    }
    let work = bundle::contained(root, string(&state, "work")?)?;
    abandon(root, &state, &work, ctx);
    Ok(!files::exists(&marker) || runtime::value(&marker)?["state"] != "preparing")
}
pub fn verify_installed(root: &Path, state: &Value) -> Result<()> {
    let current = crate::fenix_update::installed_manifest(state, state["variant"].as_str())?;
    let lock = if state["version"] == current["version"] {
        &current
    } else {
        current["previous_releases"]
            .get(string(state, "version")?)
            .ok_or(Error::Invalid(
                "This installed patch version is not supported by the current installer.",
            ))?
    };
    let runner = root.join("runner").canonicalize()?;
    let expected = bundle::contained(root, string(state, "work")?)?.join("runner");
    require(
        runner == expected,
        "The active runner changed since patch installation.",
    )?;
    let mut hashes = current["runner_files"]
        .as_object()
        .ok_or(Error::Invalid("Invalid Fenix runner manifest."))?
        .clone();
    hashes.extend(
        lock["files"]
            .as_object()
            .ok_or(Error::Invalid("Invalid Fenix payload manifest."))?
            .clone(),
    );
    for (name, hash) in hashes {
        require(
            tx::digest(&bundle::contained(&runner, &name)?)? == hash,
            "Installed Fenix patch file changed.",
        )?;
    }
    for (name, hash) in lock["prefix_files"].as_object().into_iter().flatten() {
        if name == &format!("drive_c/windows/system32/{}", bundle::LEGACY_DISPLAY_HELPER) {
            continue;
        }
        require(
            tx::digest(&bundle::contained(&root.join("local/msfs-prefix"), name)?)? == *hash,
            "Installed Fenix dependency changed.",
        )?;
    }
    Ok(())
}
fn optional(path: &Path) -> Result<Value> {
    if files::exists(path) {
        runtime::value(path)
    } else {
        Ok(Value::Null)
    }
}
pub fn install(ctx: &Context, payload: &Path) -> Result<()> {
    let root = ctx.root()?;
    host_check()?;
    validate(root, false)?;
    wine_processes::idle(&root.join("local/msfs-prefix"))?;
    bundle::verify_payload(payload)?;
    let current = bundle::payload_manifest(payload, None)?;
    let marker = root.join(MARKER);
    let mut upgrade = None;
    if files::exists(&marker) {
        let state = runtime::value(&marker)?;
        if retryable(root, &state) {
            retry(root, &state, ctx)?;
        }
    }
    if files::exists(&marker) {
        let state = runtime::value(&marker)?;
        if state["state"] == "installed" && state["version"] == current["version"] {
            verify_installed(root, &state)?;
            crate::resources::ensure_helper(root)?;
            crate::framework_maintenance::ensure(ctx)?;
            ctx.progress("This patch version is already installed.");
            return Ok(());
        } else if state["state"] == "installed"
            && state["version"]
                .as_str()
                .is_some_and(|v| current["previous_releases"].get(v).is_some())
        {
            verify_installed(root, &state)?;
            upgrade = Some(state);
        } else {
            return Err(Error::Invalid(
                "A previous patch transaction exists. Restore it before reinstalling.",
            ));
        }
    }
    let original_runner = root.join("runner").canonicalize()?;
    let legacy = if upgrade.is_none()
        && !files::exists(&marker)
        && files::exists(&root.join(crate::fenix_legacy::MARKER))
    {
        Some(crate::fenix_legacy::inspect(root, &current)?)
    } else {
        None
    };
    let variant = if let Some(upgrade) = &upgrade {
        upgrade["variant"].as_str().map(str::to_string)
    } else if let Some(legacy) = &legacy {
        legacy.variant.clone()
    } else {
        bundle::runner_variant(&original_runner, false)?
    };
    let lock = bundle::payload_manifest(payload, variant.as_deref())?;
    let renderer = match &upgrade {
        Some(previous) => setup::DisplayRenderer::for_state(&lock, previous)?,
        None => match &legacy {
            Some(plan) => plan.renderer,
            None => setup::DisplayRenderer::from_manifest(&lock)?,
        },
    };
    for name in bundle::LAUNCH_FILES {
        require(
            legacy.is_some()
                || bundle::accepted_script(
                    name,
                    &tx::digest(&root.join("tools").join(name))?,
                    &lock,
                    upgrade.as_ref().and_then(|v| v["version"].as_str()),
                )?,
            "Custom Flightdeck launch script detected; it will not be overwritten.",
        )?;
        bundle::script(name)?;
    }
    let prefix = root.join("local/msfs-prefix");
    let local_dir = root.join("local");
    let heavy = tx::heavy_sim_paths(&prefix)?;
    let size = tx::staging_bytes(&prefix, &local_dir, 0, &[], &ctx.cancel)?.saturating_add(
        tx::staging_bytes(&original_runner, &local_dir, 0, &[], &ctx.cancel)?,
    );
    require(
        tx::free_bytes(root)? > size.saturating_add(1024 * 1024 * 1024),
        "Not enough free space for the independent Wine profile and runner copies.",
    )?;
    let stamp = format!(
        "{}-{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let backup = root
        .join("private")
        .join(format!("fenix-patch-backup-{stamp}"));
    let work = root.join("local").join(format!("fenix-patch-{stamp}"));
    files::private_dir(&backup)?;
    files::private_dir(&work)?;
    let mut state = json!({"format":1,"version":lock["version"],"state":"preparing","work":work.strip_prefix(root).map_err(|_|Error::Invalid("Invalid staging path."))?,"backup":backup.strip_prefix(root).map_err(|_|Error::Invalid("Invalid backup path."))?,"previous_runner":fs::read_link(root.join("runner"))?,"previous_prefix":format!("local/msfs-prefix.before-fenix-{stamp}"),"configured":false,"original_prefix_id":identity(&prefix)?,"variant":variant,"proton_before":optional(&root.join("private/proton-selection.json"))?});
    let selected = crate::fenix_update::selected(ctx)?;
    require(
        selected["bundle"] == current,
        "The selected Fenix release changed. Please retry.",
    )?;
    state["bundle_manifest"] = current;
    state["bundle_release"] = selected["release"].clone();
    if let Some(legacy) = &legacy {
        tx::copy_path(
            &root.join(crate::fenix_legacy::MARKER),
            &backup.join("legacy-patch.json"),
            None,
            &ctx.cancel,
        )?;
        state["adopted_legacy"] = json!(true);
        if legacy.renderer_saved {
            state["display_renderer_override"] = json!(legacy.renderer.as_str());
        }
        state["readouts_preference_retained"] = json!(legacy.readouts_saved);
    }
    if let Some(previous) = &upgrade {
        files::atomic_json(&backup.join("previous-patch.json"), previous)?;
        for key in [
            "backup",
            "previous_runner",
            "previous_prefix",
            "original_prefix_id",
            "configured",
            "proton_before",
            "display_renderer",
            "display_renderer_override",
            "readouts_preference_retained",
        ] {
            state[key] = previous[key].clone();
        }
        state["readouts"] = json!(readouts(previous));
        state["upgrade_backup"] = json!(
            backup
                .strip_prefix(root)
                .map_err(|_| Error::Invalid("Invalid backup path."))?
        );
        state["upgrade_previous_prefix"] =
            json!(format!("local/msfs-prefix.before-fenix-update-{stamp}"));
    }
    for name in bundle::LAUNCH_FILES {
        tx::copy_path(
            &root.join("tools").join(name),
            &backup.join(name),
            None,
            &ctx.cancel,
        )?;
    }
    if root.join("private/import-manifest.json").is_file() {
        tx::copy_path(
            &root.join("private/import-manifest.json"),
            &backup.join("import-manifest.json"),
            None,
            &ctx.cancel,
        )?;
    }
    files::atomic_json(&marker, &state)?;
    let staged = work.join("prefix");
    let runner = work.join("runner");
    let pending = state.clone();
    let prepared = (|| -> Result<()> {
        ctx.update(json!({"phase":"copy_profile","transfer":null}));
        ctx.progress(if upgrade.is_some() {
            "Updating the Fenix patch; installed aircraft and settings are retained …"
        } else {
            "Copying Wine profile and runner; the original profile remains available …"
        });
        process::copy_tree(&prefix, &staged, &ctx.cancel)?;
        tx::relocate_prefix_links_excluding(&prefix, &staged, &heavy, &ctx.cancel)?;
        let drive = bundle::contained(&staged, "dosdevices/c:").or_else(|_| {
            let path = staged.join("dosdevices/c:");
            files::directory(&staged.join("dosdevices"), false)?;
            Ok::<_, Error>(path)
        })?;
        require(
            !files::exists(&drive) || drive.symlink_metadata()?.is_symlink(),
            "The staged C: drive is not a Wine link.",
        )?;
        if files::exists(&drive) {
            fs::remove_file(&drive)?;
        }
        symlink("../drive_c", &drive)?;
        process::copy_tree(&original_runner, &runner, &ctx.cancel)?;
        ctx.update(json!({"phase":"prepare_windows","transfer":null}));
        ctx.progress("Checking Windows dependencies in the copied Fenix profile …");
        let mut wine = StagedWine::new(root, &staged, &runner, &backup.join("setup.log"), ctx)?;
        let setup_result = (|| {
            framework_repair::prepare(
                &mut wine,
                |name, url, hash| {
                    bootstrap::download(
                        url,
                        hash,
                        &root.join("private/fenix-downloads").join(name),
                        &ctx.cancel,
                        |_| {},
                    )
                },
                |message| ctx.progress(message),
            )?;
            crate::fenix_installer::prepare(&wine.wine)?;
            if upgrade.is_none() && legacy.is_none() {
                ctx.progress("Preparing fonts, graphics dependencies and Fenix settings …");
                setup::graphics_fonts(&wine)?;
            }
            setup::geometry(&wine, &root.join("private/fenix-downloads"), payload, ctx)?;
            crate::fenix_desktop::ensure(&wine.wine, &root.join("private/fenix-downloads"), ctx)
        })();
        let stopped = wine.stop();
        setup_result.and(stopped)?;
        bundle::overlay(&staged, &runner, payload, variant.as_deref(), ctx)?;
        if let Some(legacy) = &legacy {
            setup::configure_autostart(&staged)?;
            state["configured"] = json!(legacy.configured);
            state["readouts"] = json!(legacy.readouts);
            state["display_renderer"] = json!(legacy.renderer.as_str());
            legacy.revalidate(root, &state["bundle_manifest"])?;
        } else if upgrade.is_none() {
            setup::apply_settings(&mut state, &staged, renderer)?;
        } else if state["configured"] == true
            && setup::migrate_renderer(
                &mut state,
                &staged,
                &backup.join("settings-before-update"),
                renderer,
                &ctx.cancel,
            )?
        {
            // Unconfigured profiles have no applied display settings to migrate;
            // the later Configure step writes them for the current renderer.
            ctx.progress("Updating the display renderer for this Proton build …");
        }
        wine_processes::idle(&prefix)?;
        Ok(())
    })();
    if let Err(error) = prepared {
        abandon(root, &pending, &work, ctx);
        return Err(error);
    }
    ctx.begin_commit(
        "publish_runtime",
        "Die geprüfte Fenix-Umgebung wird aktiviert …",
    )?;
    state["state"] = json!("committing");
    files::atomic_json(&marker, &state)?;
    let previous = state["upgrade_previous_prefix"]
        .as_str()
        .unwrap_or(string(&state, "previous_prefix")?);
    tx::publish(&prefix, &bundle::contained(root, previous)?)?;
    tx::publish(&staged, &prefix)?;
    replace_link(&root.join("runner"), &runner)?;
    for name in bundle::LAUNCH_FILES {
        crate::resources::ensure_helper(root)?;
        bundle::write(&root.join("tools").join(name), bundle::script(name)?, 0o700)?;
    }
    update_script_manifest(root)?;
    let mut selected = optional(&root.join("private/proton-selection.json"))?;
    if !selected.is_null() {
        selected["schema"] = json!(2);
        selected["runner"] = json!(
            runner
                .strip_prefix(root)
                .map_err(|_| Error::Invalid("Invalid runner path."))?
        );
        files::atomic_json(&root.join("private/proton-selection.json"), &selected)?;
    }
    state["state"] = json!("installed");
    files::atomic_json(&marker, &state)?;
    if legacy.is_some() {
        crate::fenix_legacy::resume_automatic(root)?;
    }
    if upgrade.is_some() {
        prune_superseded(root);
    }
    Ok(())
}
/// Preparation never publishes its staged profile, runner or scripts. A failed
/// attempt therefore reinstates the verified previous state at once: an
/// update keeps the installed patch usable, a new setup returns to "available".
/// The unpublished staging copy is removed so repeated attempts cannot fill the disk.
fn abandon(root: &Path, pending: &Value, work: &Path, ctx: &Context) {
    if retry(root, pending, ctx).is_err() {
        // Keep the journal for an explicit retry or restore from the UI.
        return;
    }
    let current = optional(&root.join(MARKER)).unwrap_or(Value::Null);
    if current["work"] != pending["work"]
        && let Ok(id) = crate::owned_tree::identity(work)
        && crate::owned_tree::remove(work, id).is_err()
    {
        eprintln!("The unused Fenix staging copy could not be removed.");
    }
}
/// Remove what completed patch updates left behind: the previous patch runners,
/// staging copies of failed attempts and the profile copies taken before each
/// update. Restore never uses them, as it returns to the profile and runner
/// from before the first patch, and each costs a full runner or profile.
/// Profile copies are removed only for completed updates, found through the
/// installed states in the update backups. A copy left by an interrupted commit
/// holds the newer profile and is kept. The Fenix 0.1.6 installer does the same.
pub fn prune_superseded(root: &Path) {
    let Ok(state) = optional(&root.join(MARKER)) else {
        return;
    };
    if state["state"] != "installed" {
        return;
    }
    let mut copies = Vec::new();
    let mut current = state.clone();
    for _ in 0..256 {
        let Some(backup) = current["upgrade_backup"].as_str() else {
            break;
        };
        if let Some(copy) = current["upgrade_previous_prefix"].as_str() {
            copies.push(copy.to_string());
        }
        let Ok(backup) = bundle::contained(root, backup) else {
            break;
        };
        let previous = optional(&backup.join("previous-patch.json")).unwrap_or_default();
        if previous["state"] != "installed" {
            break;
        }
        current = previous;
    }
    let selection = optional(&root.join("private/proton-selection.json")).unwrap_or_default();
    let runners: Vec<PathBuf> = [
        Some(root.join("runner")),
        state["previous_runner"]
            .as_str()
            .map(|path| root.join(path)),
        selection["runner"].as_str().map(|path| root.join(path)),
    ]
    .into_iter()
    .flatten()
    .filter_map(|path| path.canonicalize().ok())
    .collect();
    let Ok(entries) = fs::read_dir(root.join("local")) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let relative = format!("local/{name}");
        let work = matches(
            r"^local/fenix-patch-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$",
            &json!(relative),
        ) && state["work"] != relative.as_str();
        let copy = copies.contains(&relative)
            && matches(
                r"^local/msfs-prefix\.before-fenix-update-[0-9]{8}T[0-9]{6}-[0-9a-f]{8}$",
                &json!(relative),
            );
        if !work && !copy {
            continue;
        }
        let path = entry.path();
        // Still the active, selected or restore runner.
        if path
            .canonicalize()
            .is_ok_and(|canonical| runners.iter().any(|runner| runner.starts_with(&canonical)))
        {
            continue;
        }
        let removed = (|| -> Result<()> {
            require(
                entry.file_type()?.is_dir(),
                "Unexpected Fenix patch folder.",
            )?;
            wine_processes::idle(&path)?;
            wine_processes::idle(&path.join("prefix"))?;
            require(
                !wine_processes::path_in_use(&path)?,
                "This Fenix patch folder is in use.",
            )?;
            crate::owned_tree::remove(&path, crate::owned_tree::identity(&path)?)
        })();
        if let Err(error) = removed {
            eprintln!("Unused Fenix patch data was kept: {name}: {error}");
        }
    }
}
pub fn update_script_manifest(root: &Path) -> Result<()> {
    let imported = root.join("private/import-manifest.json");
    if files::exists(&imported) {
        let mut data = runtime::value(&imported)?;
        if data["runtime_files"].is_object() {
            for name in bundle::LAUNCH_FILES {
                data["runtime_files"][name] = json!(tx::digest(&root.join("tools").join(name))?);
            }
        }
        files::atomic_json(&imported, &data)?;
    }
    Ok(())
}
pub fn restore(ctx: &Context) -> Result<()> {
    let root = ctx.root()?;
    validate(root, true)?;
    let prefix = root.join("local/msfs-prefix");
    wine_processes::idle(&prefix)?;
    let marker = root.join(MARKER);
    let mut state = runtime::value(&marker)?;
    require(
        state["migrated"] != true,
        "This migrated profile has no managed pre-patch restore point.",
    )?;
    require(
        state["state"] != "restored",
        "This patch is already restored.",
    )?;
    let backup = bundle::contained(root, string(&state, "backup")?)?;
    let previous = bundle::contained(root, string(&state, "previous_prefix")?)?;
    let work = bundle::contained(root, string(&state, "work")?)?;
    files::directory(&backup, false)?;
    wine_processes::idle(&work.join("prefix"))?;
    let scripts: Vec<_> = bundle::LAUNCH_FILES
        .iter()
        .map(|name| files::read(&backup.join(name), 1024 * 1024).map(|bytes| (*name, bytes)))
        .collect::<Result<_>>()?;
    let imported = if backup.join("import-manifest.json").exists() {
        Some(files::read(
            &backup.join("import-manifest.json"),
            1024 * 1024,
        )?)
    } else {
        None
    };
    require(
        identity(if previous.exists() {
            &previous
        } else {
            &prefix
        })? == state["original_prefix_id"],
        "The original profile backup is missing; nothing was removed.",
    )?;
    let runner = PathBuf::from(string(&state, "previous_runner")?);
    let selected = state["proton_before"].clone();
    ctx.begin_commit(
        "publish_runtime",
        "Das Profil vor dem Fenix-Patch wird wiederhergestellt …",
    )?;
    state["state"] = json!("restoring");
    files::atomic_json(&marker, &state)?;
    if previous.exists() {
        if prefix.exists() {
            let retained = root.join("local").join(format!(
                "msfs-prefix.fenix-retained-{}",
                uuid::Uuid::new_v4().simple()
            ));
            tx::publish(&prefix, &retained)?;
            state["retained_prefix"] = json!(
                retained
                    .strip_prefix(root)
                    .map_err(|_| Error::Invalid("Invalid retained profile path."))?
            );
            files::atomic_json(&marker, &state)?;
        }
        tx::publish(&previous, &prefix)?;
    }
    replace_link(&root.join("runner"), &runner)?;
    for (name, bytes) in scripts {
        bundle::write(&root.join("tools").join(name), &bytes, 0o700)?;
    }
    if let Some(bytes) = imported {
        files::atomic(&root.join("private/import-manifest.json"), &bytes)?;
    }
    let proton = root.join("private/proton-selection.json");
    if selected.is_null() {
        if files::exists(&proton) {
            fs::remove_file(&proton)?;
        }
    } else {
        files::atomic_json(&proton, &selected)?;
    }
    state["state"] = json!("restored");
    files::atomic_json(&backup.join("restored.json"), &state)?;
    if files::exists(&root.join(crate::fenix_legacy::MARKER)) {
        crate::fenix_legacy::pause_automatic(root)?;
    }
    fs::remove_file(marker)?;
    files::directory(&root.join("private"), false)?.sync_all()?;
    Ok(())
}
