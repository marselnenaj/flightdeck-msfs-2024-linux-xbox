// SPDX-License-Identifier: MIT
//! Recoverable Fenix transactions; the active prefix is published only after setup.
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
    require(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        "The binary preview requires x86_64 Linux.",
    )?;
    let output = process::output(
        Command::new("getconf").arg("GNU_LIBC_VERSION"),
        Duration::from_secs(5),
        4096,
        &AtomicBool::new(false),
    )?;
    let text = String::from_utf8_lossy(&output);
    let mut numbers = text
        .trim()
        .strip_prefix("glibc ")
        .unwrap_or("")
        .split('.')
        .filter_map(|v| v.parse::<u32>().ok());
    require(
        (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)) >= (2, 38),
        "This binary build requires glibc 2.38 or newer. Build from source on older distributions.",
    )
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
        if files::exists(&staged) && identity(&staged)? == identity(&prefix)? {
            return Ok(false);
        }
        Ok(true)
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
    let size = tx::prefix_size(&prefix, &ctx.cancel)?
        .saturating_add(tx::prefix_size(&original_runner, &ctx.cancel)?);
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
        tx::relocate_prefix_links(&prefix, &staged, &ctx.cancel)?;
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
/// The display renderer a configure run saves before applying the settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RendererChoice {
    /// Keep the saved choice.
    Keep,
    /// The renderer the installed overlay supports.
    Auto,
    /// CPU displays, kept across updates and Proton changes.
    Cpu,
}
impl RendererChoice {
    fn parse(data: &Value) -> Result<Self> {
        match data["renderer"].as_str() {
            Some("auto") => Ok(Self::Auto),
            Some("CPU") => Ok(Self::Cpu),
            _ => Err(Error::Invalid("Unbekannte Fenix-Anzeigedarstellung.")),
        }
    }
    fn save(self, state: &mut Value) {
        match self {
            Self::Keep => {}
            Self::Auto => {
                if let Some(state) = state.as_object_mut() {
                    state.remove("display_renderer_override");
                }
            }
            Self::Cpu => {
                state["display_renderer_override"] = json!(setup::DisplayRenderer::Cpu.as_str());
            }
        }
    }
}
pub fn configure(ctx: &Context) -> Result<()> {
    configure_with(ctx, RendererChoice::Keep)
}
/// Only CPU can be chosen: a saved GPU preference would stop a later switch
/// to a CPU-only overlay, and on a GPU overlay it equals the automatic choice.
fn configure_with(ctx: &Context, choice: RendererChoice) -> Result<()> {
    let root = ctx.root()?;
    validate(root, false)?;
    let prefix = root.join("local/msfs-prefix");
    wine_processes::idle(&prefix)?;
    let mut state = runtime::value(&root.join(MARKER))?;
    require(
        state["state"] == "installed",
        "Finish patch installation first.",
    )?;
    verify_installed(root, &state)?;
    let lock = crate::fenix_update::installed_manifest(&state, state["variant"].as_str())?;
    choice.save(&mut state);
    let renderer = setup::DisplayRenderer::for_state(&lock, &state)?;
    let backup = tx::new_directory(
        &bundle::contained(root, string(&state, "backup")?)?,
        "settings-",
    )?;
    setup::backup_settings(&prefix, &backup, &ctx.cancel)?;
    setup::apply_settings(&mut state, &prefix, renderer)?;
    files::atomic_json(&root.join(MARKER), &state)?;
    require(
        state["configured"] == true,
        "Start Fenix once and sign in, then close it and apply settings again. Display rendering needs its initial settings file.",
    )
}
// Before this key existed, "configured" already required the readout setting.
fn readouts(state: &Value) -> bool {
    state
        .get("readouts")
        .map_or(state["configured"] == true, |v| v == true)
}
fn invocation_log(
    wine: &Wine<'_>,
    path: &Path,
    offset: u64,
    attempt: &mut Option<crate::fenix_diagnostics::Attempt>,
) -> Result<crate::fenix_installer::Hooks> {
    crate::fenix_diagnostics::invocation_log(&wine.log, path, offset, attempt)
}

fn windows_app(ctx: &Context, operation: &str, data: &Value) -> Result<()> {
    let root = ctx.root()?;
    let mut attempt = if ["installer", "manager", "repair"].contains(&operation) {
        let runner = match bundle::runner_variant(&root.join("runner"), true) {
            Ok(None) => "flightdeck",
            Ok(Some(ref variant)) if variant == "experimental-11" => "experimental",
            Ok(Some(ref variant)) if variant.starts_with("cachyos-") => "cachyos",
            _ => "unknown",
        };
        Some(crate::fenix_diagnostics::begin(root, operation, runner)?)
    } else {
        None
    };
    let result = windows_app_run(ctx, operation, data, &mut attempt);
    if let Some(mut attempt) = attempt {
        attempt.completed_at = Some(files::now());
        attempt.status = match &result {
            Ok(()) if attempt.hook_exit_code == Some(0) && attempt.failure.is_none() => "succeeded",
            Ok(()) => "unknown",
            Err(Error::Cancelled) => "cancelled",
            Err(_) => "failed",
        }
        .into();
        if result.is_err() && !matches!(&result, Err(Error::Cancelled)) && attempt.failure.is_none()
        {
            attempt.failure = Some(
                if attempt.process_exit_code.is_some_and(|code| code != 0) {
                    "process_nonzero"
                } else if attempt.process_exit_code == Some(0) {
                    "unknown"
                } else {
                    "preparation_failed"
                }
                .into(),
            );
        }
        let recorded = crate::fenix_diagnostics::save(root, &attempt).is_ok();
        ctx.update(json!({"diagnostics_recorded":recorded}));
        if !recorded {
            eprintln!("Fenix diagnostic result could not be saved.");
        }
        result
    } else {
        result
    }
}
fn windows_app_run(
    ctx: &Context,
    operation: &str,
    data: &Value,
    attempt: &mut Option<crate::fenix_diagnostics::Attempt>,
) -> Result<()> {
    let root = ctx.root()?;
    validate(root, false)?;
    let prefix = root.join("local/msfs-prefix");
    wine_processes::idle(&prefix)?;
    let state = optional(&root.join(MARKER))?;
    if !state.is_null() {
        require(
            state["state"] == "installed",
            "Install the compatibility patch first.",
        )?;
        verify_installed(root, &state)?;
    } else {
        require(
            operation != "installer" && root.join("private/fenix-compat.json").is_file(),
            "Install the compatibility patch first.",
        )?;
    }
    let app = match operation {
        "installer" => {
            let raw = string(data, "installer_path")?;
            let path = files::expand(raw);
            require(
                path.is_absolute() && raw.len() <= 4096,
                "Bitte die offizielle Fenix-Installer-EXE auswählen.",
            )?;
            let path = path.canonicalize()?;
            let mut file = files::open_at(rustix::fs::CWD, &path, false, false)?;
            use std::io::Read;
            let mut magic = [0; 2];
            file.read_exact(&mut magic)?;
            require(
                file.metadata()?.len() <= 1024 * 1024 * 1024
                    && path
                        .extension()
                        .is_some_and(|v| v.eq_ignore_ascii_case("exe"))
                    && magic == *b"MZ",
                "Select the official Fenix Installer .exe from your Fenix account.",
            )?;
            path
        }
        "manager" | "repair" => setup::manager(&prefix)?,
        _ => prefix.join(setup::PROGRAM).join("Fenix.exe"),
    };
    files::open_at(rustix::fs::CWD, &app, false, false)?;
    if operation != "repair" {
        crate::framework_maintenance::ensure(ctx)?;
    }
    let wine = Wine::new(
        &prefix,
        &root.join("runner"),
        &root.join("private/fenix-app.log"),
        &ctx.cancel,
    )?;
    crate::fenix_installer::prepare(&wine)?;
    crate::fenix_desktop::ensure(&wine, &root.join("private/fenix-downloads"), ctx)?;
    if operation == "repair" {
        let version = crate::fenix_installer::installed_version(&prefix).inspect_err(|_| {
            if let Some(attempt) = attempt {
                attempt.failure = Some("invalid_metadata".into());
            }
        })?;
        if let Some(attempt) = attempt {
            attempt.package_version = Some(version);
            attempt.hook = Some("install".into());
        }
        ctx.progress("Die Fenix-App wird repariert. Der offizielle Einrichtungsschritt wird erneut ausgeführt …");
        let offset = wine.log.metadata()?.len();
        let result = crate::fenix_installer::repair(&wine);
        if let Some(attempt) = attempt {
            match &result {
                Ok(code) => {
                    attempt.process_exit_code = code.code();
                    attempt.hook_exit_code = code.code();
                    if !code.success() {
                        attempt.failure = Some("hook_nonzero".into());
                    }
                }
                Err(Error::Invalid("Der Vorgang hat nicht rechtzeitig geantwortet.")) => {
                    attempt.failure = Some("hook_timeout".into())
                }
                _ => (),
            }
        }
        let log = invocation_log(&wine, &root.join("private/fenix-app.log"), offset, attempt);
        let cleaned = wine_processes::stop(root, wine_processes::FENIX);
        let code = result?;
        log?.check()?;
        require(
            code.success(),
            "Der Fenix-Einrichtungsschritt ist weiterhin fehlgeschlagen. Bitte den neuen Diagnosebericht teilen.",
        )?;
        return cleaned;
    }
    if operation == "manager"
        && let Some(attempt) = attempt
    {
        attempt.package_version = crate::fenix_installer::installed_version(&prefix).ok();
    }
    setup::ui_fonts(&wine)?;
    wine.reg(
        r"HKCU\Software\Wine\Explorer",
        "ShowSystray",
        "0",
        "REG_DWORD",
    )?;
    ctx.progress(if ["installer", "manager"].contains(&operation) {
        "The official Fenix Installer is open. Sign in and install the A320 for your simulator. Wait until the aircraft installation has finished, then close the official installer to continue."
    } else {
        "Fenix is open. Sign in and activate your aircraft, then close the application to continue."
    });
    let mut c = wine.command()?;
    c.arg(&app).current_dir(
        app.parent()
            .ok_or(Error::Invalid("Invalid Fenix executable path."))?,
    );
    let log_offset = wine.log.metadata()?.len();
    let mut child = process::spawn(&mut c, None).inspect_err(|_| {
        if let Some(attempt) = attempt {
            attempt.failure = Some("spawn_failed".into());
        }
    })?;
    let mut handoff = crate::fenix_installer::Handoff::default();
    let result = (|| {
        loop {
            if ctx.pause.load(Ordering::Relaxed) || ctx.cancel.load(Ordering::Relaxed) {
                ctx.update(json!({"stopping":true,"message":"Fenix wird beendet …"}));
                wine_processes::stop(root, wine_processes::FENIX)?;
                process::terminate(&mut child)?;
                return ctx.interrupted();
            }
            if let Some(code) = child.try_wait()? {
                if let Some(attempt) = attempt {
                    attempt.process_exit_code = code.code();
                }
                if !code.success() {
                    let _ = invocation_log(
                        &wine,
                        &root.join("private/fenix-app.log"),
                        log_offset,
                        attempt,
                    );
                }
                require(
                    code.success(),
                    "Fenix wurde unerwartet beendet. Details stehen im lokalen Fenix-Protokoll.",
                )?;
                if ["installer", "manager"].contains(&operation) {
                    let running = wine_processes::Processes::new(&prefix)?.applications_running();
                    if !handoff.complete(std::time::Instant::now(), true, running) {
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                    invocation_log(
                        &wine,
                        &root.join("private/fenix-app.log"),
                        log_offset,
                        attempt,
                    )?
                    .check()?;
                }
                ctx.update(json!({"app_exited":true}));
                wine_processes::stop(root, wine_processes::FENIX)?;
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    })();
    if result.is_err() {
        let _ = wine_processes::stop(root, wine_processes::FENIX);
        let _ = process::terminate(&mut child);
    }
    result
}
pub fn snapshot(app: &Launcher) -> Value {
    let (root, busy, owned, closing, job, update_status, candidate, can_check_updates) = {
        let mut s = app.lock();
        Launcher::poll(&mut s);
        (
            s.runtime.clone(),
            s.active.is_some() || Launcher::external(&s),
            s.process.is_some(),
            s.closing,
            s.jobs
                .get("fenix")
                .cloned()
                .filter(|j| {
                    j["runtime_path"].as_str() == s.runtime.as_ref().and_then(|p| p.to_str())
                })
                .unwrap_or(Value::Null),
            s.fenix_updates.status.clone(),
            s.fenix_updates.candidate.clone(),
            !s.closing && s.fenix_updates.worker.is_none(),
        )
    };
    let mut value = json!({"state":"unavailable","version":bundle::manifest(None).ok().map(|v|v["version"].clone()),"configured":false,"installed":false,"fenix_installed":false,"can_restore":false,"can_retry":false,"manager_installed":false,"idle":false,"message":"Zuerst MSFS 2024 in Flightdeck einrichten.","job":job,"last_attempt":null,"runtime_path":root,"busy":busy||owned,"fenix_running":false,"can_stop":false,"can_change":false,"project":"https://github.com/marselnenaj/fenix-a320-linux-patch"});
    value["patch_update"] = update_status;
    value["can_check_updates"] = json!(can_check_updates);
    if !candidate.is_null() {
        value["version"] = candidate["bundle"]["version"].clone();
    }
    if let Some(root) = root {
        // Jobs are intentionally transient. Keep only the selected runtime's
        // validated, structured evidence visible after a service restart too.
        value["last_attempt"] = crate::fenix_diagnostics::load(&root);
        // A terminal in-memory job can belong to an older invocation. Compare
        // parsed timestamps here, without making the UI parse backend dates.
        let job_time = job["completed_at"]
            .as_str()
            .or_else(|| job["started_at"].as_str())
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok());
        let attempt_time = value["last_attempt"]["completed_at"]
            .as_str()
            .or_else(|| value["last_attempt"]["started_at"].as_str())
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok());
        value["last_attempt_superseded"] = json!(
            job_time
                .zip(attempt_time)
                .is_some_and(|(job, attempt)| job >= attempt)
        );
        let result = (|| -> Result<()> {
            validate(&root, true)?;
            let prefix = root.join("local/msfs-prefix");
            value["fenix_installed"] =
                json!(prefix.join(setup::PROGRAM).join("Fenix.exe").is_file());
            value["manager_installed"] = json!(setup::manager(&prefix).is_ok());
            // Fenix writes this file at sign-in; persistancy.xml can follow later.
            value["settings_ready"] = json!(
                value["fenix_installed"] == true
                    && prefix.join(setup::CONFIG).join("fenixConfig.xml").is_file()
            );
            if files::exists(&root.join(MARKER)) {
                let state = runtime::value(&root.join(MARKER))?;
                value["state"] = state["state"].clone();
                value["installed"] = json!(state["state"] == "installed");
                value["configured"] = json!(state["configured"] == true);
                value["autostart"] = if state["configured"] == true {
                    json!(crate::fenix_autostart::status(
                        &prefix,
                        crate::fenix_autostart::FOLDER_2024
                    ))
                } else {
                    Value::Null
                };
                value["autostart_record"] = crate::fenix_autostart::load(&root.join("private"));
                value["readouts"] = json!(readouts(&state));
                value["readouts_preference_retained"] =
                    state["readouts_preference_retained"].clone();
                value["display_renderer"] = if state["configured"] == true {
                    json!(setup::DisplayRenderer::from_state(&state).as_str())
                } else {
                    Value::Null
                };
                value["display_renderer_override"] = state["display_renderer_override"].clone();
                value["gpu_supported"] = json!(
                    state["state"] == "installed"
                        && crate::fenix_update::installed_manifest(
                            &state,
                            state["variant"].as_str()
                        )
                        .and_then(|lock| setup::DisplayRenderer::from_manifest(&lock))
                        .is_ok_and(|renderer| renderer == setup::DisplayRenderer::Gpu)
                );
                value["can_restore"] = json!(state["migrated"] != true);
                value["can_retry"] = json!(retryable(&root, &state));
                value["installed_version"] = if state["state"] == "installed" {
                    state["version"].clone()
                } else {
                    Value::Null
                };
                let mut target = bundle::manifest(None)?;
                if !candidate.is_null()
                    && crate::fenix_update::version(string(&candidate["bundle"], "version")?)?
                        > crate::fenix_update::version(string(&target, "version")?)?
                    && (crate::fenix_update::version(string(&state, "version")?)?.1 != u32::MAX
                        || crate::fenix_update::version(string(&candidate["bundle"], "version")?)?
                            .1
                            == u32::MAX)
                {
                    target = candidate["bundle"].clone();
                }
                if crate::fenix_update::version(string(&state, "version")?)?
                    > crate::fenix_update::version(string(&target, "version")?)?
                {
                    value["version"] = state["version"].clone();
                } else {
                    value["version"] = target["version"].clone();
                }
                let target = bundle::select_variant(target, state["variant"].as_str())?;
                value["update_available"] = json!(
                    state["state"] == "installed"
                        && crate::fenix_update::version(string(&target, "version")?)?
                            > crate::fenix_update::version(string(&state, "version")?)?
                        && target["previous_releases"]
                            .get(string(&state, "version")?)
                            .is_some()
                );
            } else if root.join(crate::fenix_legacy::MARKER).exists() {
                value["state"] = json!("legacy");
                value["migration_required"] = json!(true);
                value["automatic_adoption_paused"] =
                    json!(!crate::fenix_legacy::automatic_allowed(&root));
                value["message"] = json!(
                    "The local Fenix patch is not managed yet. Flightdeck can verify and update a known installation while retaining its aircraft, settings and previous profile."
                );
            } else {
                host_check()?;
                bundle::runner_variant(&root.join("runner"), false)?;
                value["state"] = json!("available");
            }
            let idle = wine_processes::idle(&prefix).is_ok();
            let (fenix_running, game_running) = wine_processes::status(&prefix);
            let interactive = job["state"] == "running"
                && job["app_exited"] != true
                && ["installer", "open", "manager", "repair"]
                    .contains(&job["operation"].as_str().unwrap_or(""));
            value["idle"] = json!(idle);
            value["fenix_running"] = json!(fenix_running);
            value["can_stop"] = json!(
                (fenix_running || interactive && job["operation"] == "repair")
                    && !game_running
                    && !owned
                    && !closing
                    && job["stopping"] != true
                    && (interactive || !busy)
            );
            value["can_change"] = json!(!busy && !owned && !closing && idle);
            value["can_repair_installer"] = json!(
                value["can_change"] == true
                    && (value["installed"] == true || value["state"] == "legacy")
                    && crate::fenix_installer::installed_version(&prefix).is_ok()
            );
            if value["state"] != "legacy" {
                value["message"] = json!("");
            }
            Ok(())
        })();
        if let Err(error) = result {
            value["message"] = json!(error.to_string());
        }
    }
    value["available_version"] = value["version"].clone();
    value
}
pub fn start(app: &Arc<Launcher>, operation: &str, data: &Value) -> Result<Value> {
    require(
        [
            "install",
            "migrate",
            "configure",
            "renderer",
            "restore",
            "installer",
            "open",
            "manager",
            "repair",
            "stop",
        ]
        .contains(&operation),
        "Unbekannter Fenix-Vorgang.",
    )?;
    if operation == "stop" {
        let mut s = app.lock();
        Launcher::open(&s)?;
        if s.active.as_ref().is_some_and(|a| a.kind == "fenix")
            && s.jobs.get("fenix").is_some_and(|j| {
                j["state"] == "running"
                    && ["installer", "open", "manager", "repair"]
                        .contains(&j["operation"].as_str().unwrap_or(""))
            })
        {
            if let Some(active) = &s.active {
                if s.jobs
                    .get("fenix")
                    .is_some_and(|job| job["operation"] == "repair")
                {
                    active.cancel.store(true, Ordering::Release);
                } else {
                    active.pause.store(true, Ordering::Relaxed);
                }
            }
            let job = s
                .jobs
                .get_mut("fenix")
                .ok_or(Error::Invalid("Fenix läuft nicht."))?;
            job["stopping"] = json!(true);
            return Ok(json!({"ok":true,"job_id":job["id"]}));
        }
    }
    let choice = if operation == "renderer" {
        RendererChoice::parse(data)?
    } else {
        RendererChoice::Keep
    };
    let data = data.clone();
    let operation = operation.to_string();
    app.start_job("fenix",&operation.clone(),true,move|ctx|{
        if operation=="migrate" {
            validate(ctx.root()?,false)?;
            wine_processes::idle(&ctx.root()?.join("local/msfs-prefix"))?;
            crate::fenix_legacy::inspect(ctx.root()?,&crate::fenix_update::selected(ctx)?["bundle"])?;
        }
        if ["configure","renderer","installer","open","manager"].contains(&operation.as_str()){crate::fenix_update::ensure(ctx)?;}
        match operation.as_str(){"install"|"migrate"=>{let payload=bundle::obtain(&ctx.launcher.state_dir.join("fenix-bundles"),data["bundle_path"].as_str(),ctx)?;install(ctx,&payload)?;},"restore"=>restore(ctx)?,"configure"=>configure(ctx)?,"renderer"=>configure_with(ctx,choice)?,"stop"=>{validate(ctx.root()?,true)?;wine_processes::stop(ctx.root()?,wine_processes::FENIX)?;},_=>windows_app(ctx,&operation,&data)?,}
        Ok(json!({"state":"complete","stopping":false,"message":match operation.as_str(){"install"=>"Fenix-Patch eingerichtet. Die nächsten Schritte stehen oben.","migrate"=>"Fenix-Einrichtung übernommen und Patch aktualisiert. Der vorherige Stand bleibt wiederherstellbar.","configure"=>"Anzeigen und automatischer Fenix-Start sind eingerichtet.","renderer" if choice==RendererChoice::Cpu=>"Fenix zeichnet seine Anzeigen jetzt auf der CPU. Die Wahl bleibt bei Updates erhalten.","renderer"=>"Fenix nutzt wieder den empfohlenen Renderer.","restore"=>"Das Profil vor dem Patch wurde wiederhergestellt.","installer"=>"Installer beendet. Prüfe die nächsten Schritte oben; die Fenix-Einrichtung ist noch nicht automatisch abgeschlossen.","repair"=>"Der Fenix-Einrichtungsschritt wurde erfolgreich repariert. Öffne die Fenix-App, um die Flugzeuginstallation fortzusetzen.",_=>"Fenix wurde beendet."}}))
    })
}

pub fn pick(app: &Launcher, data: &Value) -> Result<Value> {
    let kind = string(data, "kind")?;
    require(
        ["installer", "bundle"].contains(&kind),
        "Ungültige Fenix-Dateiauswahl.",
    )?;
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
        command.arg("--file-selection").arg(if kind == "installer" {
            "--title=Fenix Installer"
        } else {
            "--title=Fenix Patch"
        });
        command.arg(if kind == "installer" {
            "--file-filter=Windows Installer | *.exe"
        } else {
            "--directory"
        });
    } else {
        command
            .arg(if kind == "installer" {
                "--getopenfilename"
            } else {
                "--getexistingdirectory"
            })
            .arg(files::home());
    }
    let path = crate::dialog::select(&mut command, Duration::from_secs(120))?;
    Ok(if let Some(path) = path {
        json!({"ok":true,"path":path})
    } else {
        json!({"ok":true,"cancelled":true})
    })
}

#[cfg(test)]
mod invocation_log_tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn direct_repair_exit_82_needs_current_log_evidence_for_managed_classification() {
        let root = tempfile::tempdir().expect("fixture");
        let prefix = root.path().join("prefix");
        let runner = root.path().join("runner");
        files::private_dir(&root.path().join("private")).expect("private evidence directory");
        fs::create_dir_all(prefix.join("drive_c/windows/system32")).expect("prefix");
        fs::create_dir(&runner).expect("runner");
        let path = root.path().join("hook.log");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut wine = Wine::new(&prefix, &runner, &path, &cancel).expect("log-only Wine fixture");
        writeln!(
            wine.log,
            "Unhandled exception. System.DllNotFoundException: old private path"
        )
        .expect("old log");
        let offset = wine.log.metadata().expect("metadata").len();
        writeln!(wine.log, "No exception information in this invocation").expect("current log");
        let begin = || {
            let mut value = crate::fenix_diagnostics::begin(root.path(), "repair", "flightdeck")
                .expect("attempt");
            value.failure = Some("hook_nonzero".into());
            value.hook_exit_code = Some(82);
            value.process_exit_code = Some(82);
            Some(value)
        };
        let mut attempt = begin();
        invocation_log(&wine, &path, offset, &mut attempt).expect("current log only");
        let evidence = attempt.expect("attempt");
        assert_eq!(evidence.failure.as_deref(), Some("hook_nonzero"));
        assert!(evidence.evidence_complete);
        assert!(evidence.managed_exception_types.is_empty());
        assert!(evidence.clr_exception_code.is_none());

        writeln!(wine.log, "Unhandled exception. System.ArgumentException: PRIVATE_STARTUP_HOOK\n ---> System.IO.FileNotFoundException: PRIVATE_PATH").expect("exception headers");
        let mut attempt = begin();
        invocation_log(&wine, &path, offset, &mut attempt).expect("exception evidence");
        let mut evidence = attempt.expect("attempt");
        assert_eq!(evidence.failure.as_deref(), Some("managed_exception"));
        assert_eq!(
            evidence.managed_exception_types,
            [
                "System.ArgumentException",
                "System.IO.FileNotFoundException"
            ]
        );
        evidence.status = "failed".into();
        evidence.completed_at = Some(files::now());
        crate::fenix_diagnostics::save(root.path(), &evidence).expect("persisted evidence");
        let saved = crate::fenix_diagnostics::load(root.path());
        assert_eq!(saved["failure"], "managed_exception");
        assert_eq!(saved["evidence_complete"], true);
        assert!(!saved.to_string().contains("PRIVATE_"));

        // A successful direct repair may have handled an exception. Keep the
        // observed symbols without turning that successful exit into failure.
        let mut attempt = begin();
        if let Some(value) = &mut attempt {
            value.failure = None;
            value.hook_exit_code = Some(0);
            value.process_exit_code = Some(0);
        }
        invocation_log(&wine, &path, offset, &mut attempt).expect("handled exception evidence");
        let mut evidence = attempt.expect("attempt");
        assert!(evidence.failure.is_none());
        assert!(!evidence.managed_exception_types.is_empty());
        evidence.status = "succeeded".into();
        evidence.completed_at = Some(files::now());
        crate::fenix_diagnostics::save(root.path(), &evidence).expect("successful direct repair");
        assert_eq!(
            crate::fenix_diagnostics::load(root.path())["status"],
            "succeeded"
        );

        let offset = wine.log.metadata().expect("metadata").len();
        wine.log
            .write_all(&[b'x'; 4097])
            .expect("oversized new line");
        let mut attempt = begin();
        assert!(invocation_log(&wine, &path, offset, &mut attempt).is_err());
        let evidence = attempt.expect("attempt");
        assert_eq!(evidence.failure.as_deref(), Some("log_too_large"));
        assert!(!evidence.evidence_complete);
        assert!(evidence.managed_exception_types.is_empty());
    }

    #[test]
    fn a_chosen_cpu_renderer_is_saved_and_auto_returns_to_the_overlay() {
        let gpu = json!({"display_renderer":"GPU","dxvk":{"x":"y"},"files":setup::GPU_FILES.iter().map(|name| (name.to_string(), json!("0"))).collect::<serde_json::Map<_, _>>()});
        let mut state = json!({"configured":true,"display_renderer":"GPU"});
        assert!(RendererChoice::parse(&json!({"renderer":"GPU"})).is_err());
        assert!(RendererChoice::parse(&json!({})).is_err());
        RendererChoice::parse(&json!({"renderer":"CPU"}))
            .expect("choice")
            .save(&mut state);
        assert_eq!(state["display_renderer_override"], "CPU");
        assert_eq!(
            setup::DisplayRenderer::for_state(&gpu, &state).expect("renderer"),
            setup::DisplayRenderer::Cpu
        );
        RendererChoice::Keep.save(&mut state);
        assert_eq!(state["display_renderer_override"], "CPU");
        RendererChoice::parse(&json!({"renderer":"auto"}))
            .expect("choice")
            .save(&mut state);
        assert!(state.get("display_renderer_override").is_none());
        assert_eq!(
            setup::DisplayRenderer::for_state(&gpu, &state).expect("renderer"),
            setup::DisplayRenderer::Gpu
        );
    }
}
