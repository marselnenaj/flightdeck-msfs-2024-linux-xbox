// SPDX-License-Identifier: MIT
//! Proton selection preserving the current aircraft/profile and durable recovery.
use crate::{
    Error, Result,
    backend::{Context, Launcher, string},
    bootstrap,
    error::require,
    fenix, fenix_bundle as bundle, fenix_setup, files, framework, process, runtime,
    transaction as tx,
    wine::StagedWine,
    wine_processes,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};
const SETTINGS: &str = "private/proton-selection.json";
const JOURNAL: &str = "private/proton-switch.json";
const BACKUP: &str = r"^local/proton-tests/[0-9a-f]{32}/(?:previous-prefix|next-prefix)$";
const RUNNER: &str =
    r"^local/(?:proton-tests/[0-9a-f]{32}|fenix-patch-[0-9T]+-[0-9a-f]{8})/runner$";
pub const BRIDGE: [&str; 3] = [
    "xgameruntime.dll",
    "xgameruntime_original.dll",
    "xodus_store_test.dll",
];
pub const JSON_LIBRARIES: [&str; 2] = ["windows.web.dll", "wintypes.dll"];
const JSON_BINDINGS: [(&str, &str); 4] = [
    ("Windows.Data.Json.JsonValue", "fd-json.dll"),
    ("Windows.Data.Json.JsonObject", "fd-json.dll"),
    ("Windows.Data.Json.JsonArray", "fd-json.dll"),
    ("Windows.Foundation.Collections.PropertySet", "fd-types.dll"),
];

/// Wine 11 searches builtins by the PE export-directory name, even when the
/// file has a different basename. Rename that name too, or Wine substitutes
/// its stock JSON stubs for our private copy. Both names fit in the original
/// null-terminated slot; code, imports and section layout stay untouched.
fn private_json_library(data: &[u8], source: &str, target: &str) -> Option<Vec<u8>> {
    fn word(data: &[u8], at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(
            data.get(at..at.checked_add(2)?)?.try_into().ok()?,
        ))
    }
    fn dword(data: &[u8], at: usize) -> Option<usize> {
        Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
    }
    if target.len() > source.len()
        || !target.is_ascii()
        || target.as_bytes().contains(&0)
        || !crate::neural_assets::exports(data, b"DllGetActivationFactory")
    {
        return None;
    }
    // exports() already validated the AMD64 PE header and section count.
    let pe = dword(data, 60)?;
    let sections = pe + 24 + word(data, pe + 20)? as usize;
    let offset = |rva: usize| -> Option<usize> {
        for i in 0..word(data, pe + 6)? as usize {
            let section = sections + i * 40;
            let start = dword(data, section + 12)?;
            let size = dword(data, section + 16)?;
            if rva >= start && rva - start < size {
                let at = dword(data, section + 20)?.checked_add(rva - start)?;
                return (at < data.len()).then_some(at);
            }
        }
        None
    };
    let exports = offset(dword(data, pe + 24 + 112)?)?;
    let name = offset(dword(data, exports + 12)?)?;
    let end = name.checked_add(source.len())?;
    if data.get(name..end)? != source.as_bytes() || data.get(end) != Some(&0) {
        return None;
    }
    let mut renamed = data.to_vec();
    renamed.get_mut(name..=end)?.fill(0);
    renamed
        .get_mut(name..name + target.len())?
        .copy_from_slice(target.as_bytes());
    Some(renamed)
}

fn json_library(runner: &Path, name: &str) -> Result<PathBuf> {
    for directory in ["lib/wine", "lib64/wine", "lib/x86_64-linux-gnu/wine"] {
        let path = runner
            .join("files")
            .join(directory)
            .join("x86_64-windows")
            .join(name);
        if path.is_file() {
            return Ok(path);
        }
    }
    Err(Error::Invalid(
        "Die Store-Komponenten passen nicht zur Installation. Aktualisiere Flightdeck zuerst.",
    ))
}

fn json_bindings_ready(prefix: &Path) -> Result<bool> {
    let bytes = files::read(&prefix.join("system.reg"), 64 * 1024 * 1024)?;
    let text = String::from_utf8_lossy(&bytes);
    let mut section = None;
    let mut ready = BTreeSet::new();
    for line in text.lines() {
        if let Some(key) = line.strip_prefix('[').and_then(|s| s.split(']').next()) {
            section = JSON_BINDINGS.iter().position(|(class, _)| {
                key.eq_ignore_ascii_case(&format!(
                    r"Software\\Microsoft\\WindowsRuntime\\ActivatableClassId\\{class}"
                ))
            });
            if let Some(index) = section {
                ready.remove(&index);
            }
        } else if let Some(index) = section
            && line
                .split('=')
                .next()
                .is_some_and(|key| key.eq_ignore_ascii_case("\"DllPath\""))
        {
            if line.eq_ignore_ascii_case(&format!(
                "\"DllPath\"=\"C:\\\\windows\\\\system32\\\\{}\"",
                JSON_BINDINGS[index].1
            )) {
                ready.insert(index);
            } else {
                ready.remove(&index);
            }
        }
    }
    Ok(ready.len() == JSON_BINDINGS.len())
}

/// Stock Proton exposes JSON factories while Parse or GetObject is E_NOTIMPL.
/// Bind only JSON and its PropertySet to private, uniquely named copies of the
/// matching Flightdeck libraries. Keep the selected runner's system DLLs and
/// all other WinRT classes intact.
fn install_json_runtime(
    root: &Path,
    prefix: &Path,
    runner: &Path,
    base: &Path,
    cancel: &AtomicBool,
) -> Result<Value> {
    managed(root, prefix)?;
    let base = base.canonicalize()?;
    let system = tx::prefix_system32(prefix)?;
    managed(root, &system)?;
    let mut copies = Vec::new();
    let mut hashes = serde_json::Map::new();
    for (name, target) in JSON_LIBRARIES
        .into_iter()
        .zip(["fd-json.dll", "fd-types.dll"])
    {
        let source = json_library(&base, name)?.canonicalize()?;
        require(
            source.starts_with(&base),
            "Invalid managed Proton directory.",
        )?;
        let source = files::read_public(&source, 16 * 1024 * 1024)?;
        let bytes = private_json_library(&source, name, target).ok_or(Error::Invalid(
            "Die Store-Komponenten passen nicht zur Installation. Aktualisiere Flightdeck zuerst.",
        ))?;
        let hash = files::sha256(&bytes);
        let destination = system.join(target);
        if !files::exists(&destination) || tx::digest(&destination)? != hash {
            copies.push((bytes, destination));
        }
        hashes.insert(
            name.into(),
            json!({"source_sha256":files::sha256(&source),"private_sha256":hash}),
        );
    }
    let marker = prefix.join(".flightdeck-json.json");
    let expected = json!({"schema":2,"runner":runner.strip_prefix(root).map_err(|_|Error::Invalid("Invalid managed Proton directory."))?,"files":hashes});
    if copies.is_empty()
        && files::exists(&marker)
        && runtime::value(&marker)? == expected
        && json_bindings_ready(prefix)?
    {
        return Ok(hashes.into());
    }
    wine_processes::idle(prefix)?;
    for (bytes, destination) in copies {
        tx::interrupted(cancel)?;
        files::atomic(&destination, &bytes)?;
    }
    let work = tx::new_directory(prefix, ".flightdeck-json-")?;
    let result = (|| {
        let mut reg = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
        for (class, module) in JSON_BINDINGS {
            reg.push_str(&format!("[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\WindowsRuntime\\ActivatableClassId\\{class}]\r\n\"DllPath\"=\"C:\\\\windows\\\\system32\\\\{module}\"\r\n\r\n"));
        }
        let path = work.join("bindings.reg");
        let bytes: Vec<u8> = std::iter::once(0xfeff_u16)
            .chain(reg.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        files::atomic(&path, &bytes)?;
        let mut command = bootstrap::wine_command(runner, prefix);
        command.env("WINEDLLOVERRIDES", "winemenubuilder.exe,mscoree,mshtml=d");
        for category in ["CONFIG", "DATA", "CACHE", "STATE"] {
            let path = work.join(category.to_lowercase());
            files::private_dir(&path)?;
            command.env(format!("XDG_{category}_HOME"), path);
        }
        let path = format!(
            "Z:{}",
            path.to_str()
                .ok_or(Error::Invalid("Invalid managed Proton directory."))?
                .replace('/', "\\")
        );
        bootstrap::command(command.args(["reg", "import", &path, "/reg:64"]), cancel)
    })();
    let stopped = bootstrap::stop_wine(runner, prefix);
    let _ = fs::remove_dir_all(work);
    result.and(stopped)?;
    files::atomic_json(&marker, &expected)?;
    Ok(hashes.into())
}

/// Upgrade an already-selected private profile before its next game process.
/// Interrupted copies and registrations are completed by the next launch.
pub fn prepare_game_runtime(root: &Path) -> Result<()> {
    let Some(selected) = selection(root)? else {
        return Ok(());
    };
    check(root)?;
    install_json_runtime(
        root,
        &root.join("local/msfs-prefix"),
        &root.join(string(&selected, "runner")?),
        Path::new(string(&selected, "base_runner")?),
        &AtomicBool::new(false),
    )?;
    Ok(())
}
fn matches(pattern: &str, value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|v| regex::Regex::new(pattern).is_ok_and(|r| r.is_match(v)))
}
pub fn managed(root: &Path, path: &Path) -> Result<()> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| Error::Invalid("Invalid managed Proton directory."))?;
    let mut parent = files::directory(root, false)?;
    for part in relative.components() {
        require(
            matches!(part, std::path::Component::Normal(_)),
            "Invalid managed Proton directory.",
        )?;
        parent = files::open_at(&parent, part.as_os_str(), true, false)?;
    }
    Ok(())
}
pub fn validate_selection(value: &Value) -> Result<()> {
    require(
        value.is_object()
            && [Some(1), Some(2)].contains(&value["schema"].as_u64())
            && matches(RUNNER, &value["runner"])
            && matches(BACKUP, &value["base_prefix"])
            && value["base_runner"]
                .as_str()
                .is_some_and(|v| Path::new(v).is_absolute())
            && value["version"].as_str().is_some_and(|v| v.len() <= 256)
            && value["base_hashes"].as_object().is_some_and(|v| {
                v.len() == 3
                    && BRIDGE.iter().all(|name| {
                        v.get(*name)
                            .and_then(Value::as_str)
                            .is_some_and(files::hex_digest)
                    })
            }),
        "Invalid Proton selection.",
    )
}
pub fn selection(root: &Path) -> Result<Option<Value>> {
    if !files::exists(&root.join(SETTINGS)) {
        return Ok(None);
    }
    let value = runtime::value(&root.join(SETTINGS))?;
    validate_selection(&value)?;
    Ok(Some(value))
}
pub fn check(root: &Path) -> Result<()> {
    require(
        !files::exists(&root.join(JOURNAL)),
        "Proton-Wechsel unterbrochen. Unter Proton-Version zu Flightdeck zurückkehren.",
    )?;
    if let Some(selected) = selection(root)? {
        require(
            root.join("runner").canonicalize()? == root.join(string(&selected, "runner")?)
                && root
                    .join(string(&selected, "runner")?)
                    .join("files/bin/wine")
                    .is_file(),
            "Die Proton-Auswahl ist ungültig. Stelle unter Proton-Version die Flightdeck-Umgebung wieder her.",
        )?;
    }
    Ok(())
}
pub fn diagnostic(root: Option<&Path>) -> Value {
    let result = (|| -> Result<Value> {
        let Some(root) = root else {
            return Ok(json!({"mode":"flightdeck","version":"unknown","loader":"native"}));
        };
        let selected = selection(root)?;
        let version = selected
            .as_ref()
            .and_then(|v| v["version"].as_str())
            .map(str::to_string)
            .unwrap_or_else(|| version(&root.join("runner")));
        let version = if regex::Regex::new(
            r"^(?:experimental|GE-Proton|cachyos|xodus|nexus|Proton|proton|\d)[A-Za-z0-9_. +()-]{0,127}$",
        )
        .is_ok_and(|r| r.is_match(&version))
        {
            version
        } else {
            "custom".into()
        };
        Ok(
            json!({"mode":if selected.is_some(){"proton"}else{"flightdeck"},"version":version,"loader":if selected.is_some(){"portable"}else{"native"}}),
        )
    })();
    result.unwrap_or(json!({"mode":"unavailable","version":"unknown","loader":"unknown"}))
}
fn version(root: &Path) -> String {
    bundle::version(root).unwrap_or_else(|_| {
        root.file_name()
            .map(|v| v.to_string_lossy().chars().take(256).collect())
            .unwrap_or_default()
    })
}
pub fn inspect(raw: &str) -> Result<Value> {
    require(
        !raw.trim().is_empty() && raw.len() <= 4096,
        "Wähle einen installierten Proton-Ordner.",
    )?;
    let root = files::expand(raw).canonicalize()?;
    let mut folder = root.join("files");
    if !folder.is_dir() {
        folder = root.join("dist");
    }
    let mut names = vec!["bin/wine".into(), "bin/wineserver".into()];
    if folder.join("bin/wine64").is_file() {
        names.push("bin/wine64".into());
    }
    for arch in ["x86_64-windows", "i386-windows"] {
        for (library, dlls) in [
            ("dxvk", &["dxgi", "d3d11", "d3d10core"][..]),
            ("vkd3d-proton", &["d3d12", "d3d12core"][..]),
        ] {
            for name in dlls {
                names.push(format!("lib/wine/{library}/{arch}/{name}.dll"));
            }
        }
    }
    let mut hashes = BTreeMap::new();
    for name in names {
        let target = folder.join(&name).canonicalize()?;
        let info = target.metadata()?;
        require(
            target.starts_with(&root) && info.is_file() && info.len() <= 256 * 1024 * 1024,
            "Der Proton-Ordner enthält keine vollständige Wine- und Grafikumgebung.",
        )?;
        require(
            !name.starts_with("bin/") || info.mode() & 0o111 != 0,
            "Wine ist in diesem Proton-Ordner nicht ausführbar.",
        )?;
        hashes.insert(name, tx::digest(&target)?);
    }
    Ok(json!({"path":root,"files":folder,"version":version(&root),"hashes":hashes}))
}
fn is_runner_dir(root: &Path) -> bool {
    let folder = if root.join("files").is_dir() {
        root.join("files")
    } else {
        root.join("dist")
    };
    [
        "bin/wine",
        "bin/wineserver",
        "lib/wine/vkd3d-proton/x86_64-windows/d3d12.dll",
    ]
    .iter()
    .all(|p| folder.join(p).is_file())
}

fn record_runner(choices: &mut BTreeMap<PathBuf, Value>, root: PathBuf, label: String) {
    if is_runner_dir(&root) {
        choices.insert(
            root.clone(),
            json!({
                "path": root,
                "label": label,
                "version": version(&root),
                "fenix": bundle::runner_variant(&root, false).is_ok()
            }),
        );
    }
}

pub fn discover(home: &Path) -> Vec<Value> {
    let mut roots: BTreeSet<_> = [
        ".local/share/Steam",
        ".steam/root",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ]
    .map(|v| home.join(v))
    .into_iter()
    .collect();
    if let Ok(pattern) = regex::Regex::new(r#""path"\s+"((?:[^"\\]|\\.)*)"#) {
        for root in roots.clone() {
            for name in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
                if let Ok(data) = files::read_public(&root.join(name), 1024 * 1024) {
                    for row in pattern
                        .captures_iter(&String::from_utf8_lossy(&data))
                        .take(256)
                    {
                        let path = PathBuf::from(row[1].replace(r"\\", r"\").replace("\\\"", "\""));
                        if path.is_absolute() {
                            roots.insert(path);
                        }
                    }
                }
            }
        }
    }
    let mut directories: BTreeSet<_> = roots
        .into_iter()
        .flat_map(|r| [r.join("steamapps/common"), r.join("compatibilitytools.d")])
        .collect();
    directories.insert("/usr/share/steam/compatibilitytools.d".into());
    directories.insert("/usr/local/share/steam/compatibilitytools.d".into());
    let mut choices = BTreeMap::new();
    for dir in directories {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(256).flatten() {
            let Ok(root) = entry.path().canonicalize() else {
                continue;
            };
            record_runner(
                &mut choices,
                root,
                entry.file_name().to_string_lossy().into_owned(),
            );
        }
    }
    // Also discover Nexus Launcher managed runtimes (flat or <family>/<release>).
    for dir in [
        ".local/share/nexus/runtimes",
        ".local/share/nexus-launcher/runtimes",
        ".local/share/xodus-nexus/runtimes",
        ".var/app/com.nexuslauncher.NexusLauncher/.local/share/nexus/runtimes",
        ".var/app/com.nexuslauncher.NexusLauncher/.local/share/nexus-launcher/runtimes",
    ]
    .map(|v| home.join(v))
    {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(64).flatten() {
            let Ok(root) = entry.path().canonicalize() else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_runner_dir(&root) {
                record_runner(&mut choices, root, name);
                continue;
            }
            if !root.is_dir() {
                continue;
            }
            let Ok(nested) = fs::read_dir(&root) else {
                continue;
            };
            for child in nested.take(64).flatten() {
                let Ok(child_root) = child.path().canonicalize() else {
                    continue;
                };
                if is_runner_dir(&child_root) {
                    let child_name = child.file_name();
                    let child_name = child_name.to_string_lossy();
                    record_runner(&mut choices, child_root, format!("{name}/{child_name}"));
                }
            }
        }
    }
    let mut choices: Vec<_> = choices.into_values().collect();
    choices.sort_by_key(|v| v["label"].as_str().unwrap_or("").to_lowercase());
    choices
}
pub fn bridge_hashes(root: &Path) -> Result<Value> {
    let record = runtime::value(&root.join("private/import-manifest.json"))?;
    let result = json!({"xgameruntime.dll":record["artifacts"]["files"]["runtime/xgameruntime.dll"],"xodus_store_test.dll":record["artifacts"]["files"]["builtin/x86_64-windows/xodus_store_test.dll"],"xgameruntime_original.dll":record["original_runtime_sha256"]});
    require(
        BRIDGE
            .iter()
            .all(|n| result[n].as_str().is_some_and(files::hex_digest)),
        "Die Store-Komponenten passen nicht zur Installation. Aktualisiere Flightdeck zuerst.",
    )?;
    Ok(result)
}
fn bridge(root: &Path) -> Result<(PathBuf, Value)> {
    let hashes = bridge_hashes(root)?;
    let system = tx::prefix_system32(&root.join("local/msfs-prefix"))?;
    for name in BRIDGE {
        require(
            tx::digest(&system.join(name))? == hashes[name],
            "Die Store-Komponenten passen nicht zur Installation. Aktualisiere Flightdeck zuerst.",
        )?;
    }
    Ok((system, hashes))
}
pub fn prepare(
    ctx: &Context,
    candidate: &Value,
    payload: Option<&Path>,
    restoring: bool,
) -> Result<(PathBuf, Value)> {
    let root = ctx.root()?;
    let previous = selection(root)?;
    let prefix = root.join("local/msfs-prefix");
    managed(root, &prefix)?;
    wine_processes::idle(&prefix)?;
    let original_runner = match previous.as_ref().and_then(|v| v["base_runner"].as_str()) {
        Some(path) => PathBuf::from(path),
        None => {
            let record =
                runtime::value(&root.join("private/proton-storage.json")).unwrap_or(Value::Null);
            if record["schema"] == 1
                && record["active_runner"].as_str() == runner_target(root)?.to_str()
                && let Some(path) = record["base_runner"]
                    .as_str()
                    .filter(|p| Path::new(p).is_absolute())
            {
                PathBuf::from(path)
            } else {
                root.join("runner").canonicalize()?
            }
        }
    };
    let (source, hashes) = match bridge(root) {
        Ok(value) => value,
        Err(error) => {
            if !restoring {
                return Err(error);
            }
            let previous = previous.as_ref().ok_or(error)?;
            let backup = root.join(string(previous, "base_prefix")?);
            managed(root, &backup)?;
            let system = tx::prefix_system32(&backup)?;
            let hashes = bridge_hashes(root)?;
            for name in BRIDGE {
                require(
                    tx::digest(&system.join(name))? == hashes[name],
                    "Die gesicherte Flightdeck-Umgebung wurde verändert. Sie wurde nicht überschrieben.",
                )?;
            }
            (system, hashes)
        }
    };
    let mut fenix_state = Value::Null;
    let mut variant = None;
    let marker = root.join(fenix::MARKER);
    let legacy = root.join("private/fenix-compat.json");
    if files::exists(&marker) || files::exists(&legacy) {
        require(
            payload.is_some(),
            "Das passende Fenix-Paket muss vor dem Proton-Wechsel verfügbar sein.",
        )?;
        if files::exists(&marker) {
            fenix_state = runtime::value(&marker)?;
            require(
                fenix_state["state"] == "installed",
                "Beende oder repariere zuerst die Fenix-Einrichtung.",
            )?;
            fenix::verify_installed(root, &fenix_state)?;
        } else {
            require(
                framework::status(&prefix).ready,
                "Die bestehende Fenix-Umgebung enthält kein vollständiges .NET Framework.",
            )?;
            fenix_state = json!({"format":1,"state":"installed","migrated":true,"configured":true,"proton_before":null});
        }
        let runner = Path::new(string(candidate, "path")?);
        let manifest = bundle::payload_manifest(
            payload.ok_or(Error::Invalid("Missing Fenix bundle."))?,
            None,
        )?;
        variant = bundle::runner_variant_with(runner, false, &manifest).or_else(|e| {
            if restoring {
                bundle::runner_variant_with(runner, true, &manifest)
            } else {
                Err(e)
            }
        })?;
    }
    let _ = crate::proton_storage::cleanup_for(ctx);
    let slot = crate::proton_storage::Slot::open(ctx, candidate, payload)?;
    let work = slot.work.clone();
    let runner = work.join("runner");
    if slot.reused
        && !restoring
        && root.join("runner").canonicalize().ok().as_ref() == Some(&runner)
        && let Some(previous) = previous
    {
        return Ok((prefix, previous));
    }
    let fresh = slot.profile()?;
    let mut scripts = json!({});
    let result = (|| {
        if !fenix_state.is_null() {
            let lock = bundle::manifest(None)?;
            let legacy_state = if files::exists(&legacy) {
                runtime::value(&legacy)?
            } else {
                Value::Null
            };
            for name in bundle::LAUNCH_FILES {
                let before = tx::digest(&root.join("tools").join(name))?;
                let known = bundle::accepted_script(name, &before, &lock, None)?
                    || lock["integration"][name] == before
                    || lock["previous_releases"]
                        .as_object()
                        .into_iter()
                        .flatten()
                        .any(|(_, v)| v["integration"][name] == before)
                    || legacy_state["deployed_scripts"][name] == before;
                require(
                    known,
                    "Ein Fenix-Startskript wurde angepasst. Die bestehende Installation wurde nicht verändert.",
                )?;
                tx::copy_path(
                    &root.join("tools").join(name),
                    &work.join(format!("before-{name}")),
                    Some(&before),
                    &ctx.cancel,
                )?;
                let bytes = bundle::script(name)?;
                crate::resources::ensure_helper(root)?;
                bundle::write(&work.join(name), bytes, 0o700)?;
                scripts[name] = json!({"before":before,"after":files::sha256(bytes),"source":work.join(name).strip_prefix(root).map_err(|_|Error::Invalid("Invalid Proton script path."))?});
            }
        }
        ctx.progress("Proton und Windows-Umgebung werden unabhängig kopiert …");
        if !slot.reused {
            files::private_dir(&runner)?;
            process::copy_tree(
                Path::new(string(candidate, "files")?),
                &runner.join("files"),
                &ctx.cancel,
            )?;
            bundle::write(
                &runner.join("version"),
                format!("{}\n", string(candidate, "version")?).as_bytes(),
                0o600,
            )?;
        }
        require(
            (slot.reused
                || inspect(
                    runner
                        .to_str()
                        .ok_or(Error::Invalid("Invalid Proton path."))?,
                )?["hashes"]
                    == candidate["hashes"])
                && inspect(string(candidate, "path")?)?["hashes"] == candidate["hashes"],
            "Proton wurde während der Vorbereitung aktualisiert. Bitte erneut auswählen.",
        )?;
        let heavy = tx::heavy_sim_paths(&prefix)?;
        process::copy_tree(&prefix, &fresh, &ctx.cancel)?;
        tx::relocate_prefix_links_excluding(&prefix, &fresh, &heavy, &ctx.cancel)?;
        ctx.progress("Die neue Proton-Umgebung wird eingerichtet …");
        let mut command = bootstrap::wine_command(&runner, &fresh);
        let mut media_env = std::env::vars_os().collect();
        crate::media::runner_libraries(&runner, &mut media_env)?;
        for key in ["LD_LIBRARY_PATH", "ORIG_LD_LIBRARY_PATH"] {
            if let Some(path) = media_env.get(std::ffi::OsStr::new(key)) {
                command.env(key, path);
            }
        }
        command.env("WINEDLLOVERRIDES", "winemenubuilder.exe,mscoree,mshtml=d");
        for category in ["CONFIG", "DATA", "CACHE", "STATE"] {
            let path = work.join("xdg").join(category.to_lowercase());
            files::private_dir(&path)?;
            command.env(format!("XDG_{category}_HOME"), path);
        }
        bootstrap::command(command.args(["wineboot", "-u"]), &ctx.cancel)?;
        bootstrap::wait_wine(&runner, &fresh, &ctx.cancel)?;
        bootstrap::install_graphics(&runner, &fresh, &ctx.cancel)?;
        let system = tx::prefix_system32(&fresh)?;
        for name in BRIDGE {
            tx::copy_path(
                &source.join(name),
                &system.join(name),
                Some(string(&hashes, name)?),
                &ctx.cancel,
            )?;
        }
        bootstrap::wait_wine(&runner, &fresh, &ctx.cancel)?;
        bootstrap::stop_wine(&runner, &fresh)?;
        let json_runtime =
            install_json_runtime(root, &fresh, &runner, &original_runner, &ctx.cancel)?;
        if !fenix_state.is_null() {
            ctx.progress("Fenix wird an die gewählte Proton-Version angepasst …");
            let wine = StagedWine::new(root, &fresh, &runner, &work.join("fenix-setup.log"), ctx)?;
            let prepared = fenix_setup::geometry(
                &wine,
                &root.join("private/fenix-downloads"),
                payload.ok_or(Error::Invalid("Missing Fenix bundle."))?,
                ctx,
            );
            let stopped = wine.stop();
            prepared.and(stopped)?;
            bundle::overlay(
                &fresh,
                &runner,
                payload.ok_or(Error::Invalid("Missing Fenix bundle."))?,
                variant.as_deref(),
                ctx,
            )?;
            let lock = bundle::payload_manifest(
                payload.ok_or(Error::Invalid("Missing Fenix bundle."))?,
                variant.as_deref(),
            )?;
            let renderer = fenix_setup::DisplayRenderer::for_state(&lock, &fenix_state)?;
            fenix_setup::migrate_renderer(
                &mut fenix_state,
                &fresh,
                &work.join("fenix-settings-before-switch"),
                renderer,
                &ctx.cancel,
            )?;
            fenix_state["variant"] = json!(variant);
            fenix_state["version"] = lock["version"].clone();
            let selected = crate::fenix_update::selected(ctx)?;
            require(
                selected["bundle"]
                    == bundle::payload_manifest(
                        payload.ok_or(Error::Invalid("Missing Fenix bundle."))?,
                        None,
                    )?,
                "The selected Fenix release changed. Please retry.",
            )?;
            fenix_state["bundle_manifest"] = selected["bundle"].clone();
            fenix_state["bundle_release"] = selected["release"].clone();
            fenix_state["work"] = json!(
                work.strip_prefix(root)
                    .map_err(|_| Error::Invalid("Invalid Fenix staging path."))?
            );
            if fenix_state["migrated"] == true {
                fenix_state["backup"] = fenix_state["work"].clone();
            }
        }
        let selected = json!({"schema":if fenix_state.is_null(){1}else{2},"version":candidate["version"],"source":candidate["path"],"runner":runner.strip_prefix(root).map_err(|_|Error::Invalid("Invalid Proton runner path."))?,"base_runner":original_runner,"base_prefix":fresh.strip_prefix(root).map_err(|_|Error::Invalid("Invalid Proton backup path."))?,"base_hashes":hashes,"fenix_state":fenix_state,"scripts":scripts});
        files::atomic_json(
            &work.join("provenance.json"),
            &json!({"source":candidate["path"],"version":candidate["version"],"files":candidate["hashes"],"compatibility_libraries":json_runtime,"previous_runner":runner_target(root)?}),
        )?;
        slot.seal(candidate, &ctx.cancel)?;
        ctx.interrupted()?;
        Ok((fresh.clone(), selected))
    })();
    // A failed profile stays available for local diagnosis. Never delete a tree
    // that might still be referenced by Wine after an unsuccessful shutdown.
    if result.is_err() && fresh.is_dir() {
        let _ = bootstrap::stop_wine(&runner, &fresh);
    }
    slot.record_profile(&fresh)?;
    result
}
fn runner_target(root: &Path) -> Result<PathBuf> {
    let link = fs::read_link(root.join("runner"))?;
    let path = if link.is_absolute() {
        link
    } else {
        root.join(link)
    };
    Ok(path.canonicalize().unwrap_or(path))
}
pub fn recover(root: &Path) -> Result<()> {
    let journal = root.join(JOURNAL);
    if !files::exists(&journal) {
        return Ok(());
    }
    let data = runtime::value(&journal)?;
    let runner = PathBuf::from(string(&data, "runner")?);
    require(
        data["schema"].as_u64() == Some(1)
            && matches(BACKUP, &data["backup"])
            && runner.is_absolute(),
        "Invalid Proton recovery record.",
    )?;
    if !data["selection"].is_null() {
        validate_selection(&data["selection"])?;
        require(
            runner == root.join(string(&data["selection"], "runner")?),
            "Inconsistent Proton recovery runner.",
        )?;
    }
    let fenix_state = &data["fenix_state"];
    if !fenix_state.is_null() {
        require(
            fenix_state["state"] == "installed"
                && matches(
                    RUNNER,
                    &json!(format!("{}/runner", string(fenix_state, "work")?)),
                )
                && root.join(string(fenix_state, "work")?).join("runner") == runner,
            "Invalid Fenix recovery record.",
        )?;
        crate::fenix_update::installed_manifest(fenix_state, fenix_state["variant"].as_str())?;
    }
    let relative = runner
        .strip_prefix(root)
        .map_err(|_| Error::Invalid("Invalid prepared Proton runner."))?;
    require(
        matches(RUNNER, &json!(relative)),
        "Invalid prepared Proton runner.",
    )?;
    managed(root, &runner)?;
    let empty = serde_json::Map::new();
    let scripts = if data["scripts"].is_null() {
        &empty
    } else {
        data["scripts"]
            .as_object()
            .ok_or(Error::Invalid("Invalid Proton scripts."))?
    };
    require(
        scripts
            .keys()
            .all(|v| bundle::LAUNCH_FILES.contains(&v.as_str())),
        "Invalid Proton scripts.",
    )?;
    let mut prepared = Vec::new();
    for (name, item) in scripts {
        let source = string(item, "source")?;
        require(
            matches(
                &format!(
                    r"^local/proton-tests/[0-9a-f]{{32}}/{}$",
                    regex::escape(name)
                ),
                &json!(source),
            ),
            "Invalid Proton script path.",
        )?;
        managed(
            root,
            root.join(source)
                .parent()
                .ok_or(Error::Invalid("Invalid script path."))?,
        )?;
        let bytes = files::read(&root.join(source), 1024 * 1024)?;
        require(
            files::sha256(&bytes) == item["after"]
                && [item["before"].as_str(), item["after"].as_str()]
                    .contains(&Some(tx::digest(&root.join("tools").join(name))?.as_str())),
            "Prepared or active Proton script changed.",
        )?;
        prepared.push((name, bytes));
    }
    for key in ["before", "after"] {
        require(
            data[key]
                .as_array()
                .is_some_and(|v| v.len() == 2 && v.iter().all(|v| v.as_u64().is_some())),
            "Invalid Proton prefix identity.",
        )?;
    }
    let backup = root.join(string(&data, "backup")?);
    require(
        root.join("runner").symlink_metadata()?.is_symlink()
            && [data["previous_runner"].as_str(), data["runner"].as_str()]
                .contains(&runner_target(root)?.to_str()),
        "Proton runner link changed.",
    )?;
    let mut imported = if scripts.is_empty() {
        Value::Null
    } else {
        runtime::value(&root.join("private/import-manifest.json"))?
    };
    crate::proton_exchange::exchange(root, &backup, &data["before"], &data["after"])?;
    fenix::replace_link(&root.join("runner"), &runner)?;
    if data["selection"].is_null() {
        if files::exists(&root.join(SETTINGS)) {
            fs::remove_file(root.join(SETTINGS))?;
        }
    } else {
        files::atomic_json(&root.join(SETTINGS), &data["selection"])?;
    }
    if !fenix_state.is_null() {
        files::atomic_json(&root.join(fenix::MARKER), fenix_state)?;
    }
    for (name, bytes) in prepared {
        bundle::write(&root.join("tools").join(name), &bytes, 0o700)?;
        if imported["runtime_files"].is_object() {
            imported["runtime_files"][name] = scripts[name]["after"].clone();
        }
    }
    if !scripts.is_empty() {
        files::atomic_json(&root.join("private/import-manifest.json"), &imported)?;
    }
    crate::proton_storage::retain_backup(
        root,
        &backup,
        string(&data, "previous_runner")?,
        data["base_runner"]
            .as_str()
            .or_else(|| data["selection"]["base_runner"].as_str()),
        &runner,
    )?;
    files::directory(&root.join("private"), false)?.sync_all()?;
    fs::remove_file(journal)?;
    files::directory(&root.join("private"), false)?.sync_all()?;
    Ok(())
}
pub fn switch(ctx: &Context, backup: &Path, prepared: &Value, restore: bool) -> Result<()> {
    let root = ctx.root()?;
    if backup == root.join("local/msfs-prefix") {
        require(
            selection(root)?.as_ref() == Some(prepared)
                && runner_target(root)? == root.join(string(prepared, "runner")?)
                && !files::exists(&root.join(JOURNAL)),
            "Invalid unchanged Proton selection.",
        )?;
        return Ok(());
    }
    ctx.begin_commit("publish_runtime", "Proton-Umgebung wird aktiviert …")?;
    files::atomic_json(
        &root.join(JOURNAL),
        &json!({"schema":1,"backup":backup.strip_prefix(root).map_err(|_|Error::Invalid("Invalid Proton backup."))?,"runner":root.join(string(prepared,"runner")?),"previous_runner":runner_target(root)?,"base_runner":prepared["base_runner"],"before":fenix::identity(&root.join("local/msfs-prefix"))?,"after":fenix::identity(backup)?,"selection":if restore{Value::Null}else{prepared.clone()},"fenix_state":prepared["fenix_state"],"scripts":prepared["scripts"]}),
    )?;
    recover(root)
}
/// The native wrapper delegates to the current helper. The older shell
/// launcher configured the portable loader itself. Neither needs an update
/// merely because the native implementation moved that setting into Rust.
pub fn supports_switch(root: &Path) -> Result<bool> {
    let script = files::read(&root.join("tools/launch-msfs.sh"), 65536)?;
    Ok(
        crate::resources::asset("scripts/runtime/launch-msfs.sh") == Some(script.as_slice())
            || String::from_utf8_lossy(&script).contains("FLIGHTDECK_PROTON_LOADER"),
    )
}
pub fn snapshot(app: &Launcher) -> Value {
    let (root, job) = {
        let s = app.lock();
        (
            s.runtime.clone(),
            s.jobs.get("proton").cloned().unwrap_or(Value::Null),
        )
    };
    let mut result = json!({"runtime_path":root,"selected":"Flightdeck (Xodus)","experimental":false,"can_restore":false,"error":"","fenix":false,"job":job});
    if let Some(root) = root {
        match selection(&root) {
            Ok(Some(selected)) => {
                result["selected"] = selected["version"].clone();
                result["selected_path"] = selected["source"].clone();
                result["experimental"] = json!(true);
                result["can_restore"] = json!(true);
            }
            Err(e) => {
                result["error"] = json!(e.to_string());
                result["can_restore"] = json!(true);
            }
            _ => {}
        }
        if let Err(e) = check(&root) {
            result["error"] = json!(e.to_string());
            result["can_restore"] = json!(true);
        }
        result["fenix"] = json!(
            [fenix::MARKER, "private/fenix-compat.json"]
                .iter()
                .any(|v| files::exists(&root.join(v)))
        );
    }
    result
}
pub fn start(app: &Arc<Launcher>, data: &Value) -> Result<Value> {
    let root = app.root()?;
    require(
        crate::gsx::complete(&root),
        "Die GSX-Einrichtung ist unvollständig. Unter Mods wiederherstellen.",
    )?;
    require(
        crate::sayintentions::complete(&root),
        "Die SayIntentions-Einrichtung ist unvollständig. Unter Mods wiederherstellen.",
    )?;
    require(
        Path::new(string(data, "runtime_path")?) == root,
        "Die ausgewählte Installation hat sich geändert. Bitte erneut auswählen.",
    )?;
    let mode = string(data, "mode")?;
    require(
        ["default", "proton"].contains(&mode),
        "Ungültige Proton-Auswahl.",
    )?;
    let mode = mode.to_string();
    let data = data.clone();
    let response=app.start_job("proton","select",true,move|ctx|{
        let root=ctx.root()?;require(root==Path::new(string(&data,"runtime_path")?),"Die ausgewählte Installation hat sich geändert. Bitte erneut auswählen.")?;ctx.update(json!({"state":"preparing","error":""}));wine_processes::idle(&root.join("local/msfs-prefix"))?;recover(root)?;
        if mode=="proton"&&files::exists(&root.join(fenix::MARKER)){require(runtime::value(&root.join(fenix::MARKER))?["state"]=="installed","Beende oder repariere zuerst die Fenix-Einrichtung.")?;}
        let mut candidate=if mode=="proton"{Some(inspect(string(&data,"path")?)?)}else{None};let has_fenix=[fenix::MARKER,"private/fenix-compat.json"].iter().any(|v|files::exists(&root.join(v)));let payload=if has_fenix{if let Some(c)=&candidate{bundle::runner_variant(Path::new(string(c,"path")?),false)?;}Some(bundle::obtain(&ctx.launcher.state_dir.join("fenix-bundles"),None,ctx)?)}else{None};
        if mode=="default"{if let Some(selected)=selection(root)?{
            candidate=Some(inspect(string(&selected,"base_runner")?)?);
        }}else{require(root.join("runner").symlink_metadata()?.is_symlink(),"Diese Installation unterstützt keinen Proton-Wechsel.")?;require(has_fenix||supports_switch(root)?,"Aktualisiere zuerst die Flightdeck-Runtime-Komponenten und öffne Flightdeck erneut.")?;}
        if let Some(candidate)=candidate{let(fresh,prepared)=prepare(ctx,&candidate,payload.as_deref(),mode=="default")?;switch(ctx,&fresh,&prepared,mode=="default")?;}
        let cleanup=crate::proton_storage::cleanup_for(ctx).unwrap_or_else(|error|{json!({"skipped":true,"reason":error.to_string()})});
        ctx.launcher.lock().graphics_report=Value::Null;Ok(json!({"state":"complete","message":"Proton-Auswahl bereit. Du kannst den Simulator starten.","cleanup":cleanup}))
    })?;
    Ok(json!({"ok":true,"job":response["job"],"runtime_path":root}))
}

#[cfg(test)]
mod json_tests {
    use super::*;

    #[test]
    fn registrations_must_match_all_four_64_bit_classes_after_wine_updates() {
        let temp = tempfile::tempdir().expect("prefix");
        let registry = temp.path().join("system.reg");
        let current: String = JSON_BINDINGS
            .iter()
            .map(|(class, module)| format!(
                "[Software\\\\Microsoft\\\\WindowsRuntime\\\\ActivatableClassId\\\\{class}] 1\n\"DllPath\"=\"C:\\\\windows\\\\system32\\\\{module}\"\n\n"
            ))
            .collect();
        for text in [&current, &current.to_uppercase()] {
            fs::write(&registry, text).expect("registry");
            assert!(json_bindings_ready(temp.path()).expect("bindings"));
        }
        let wrong_view = current.replace("Software\\\\", "Software\\\\Wow6432Node\\\\");
        let reset = current.replace("fd-json.dll", "windows.web.dll");
        let missing = current
            .split("\n\n")
            .take(3)
            .collect::<Vec<_>>()
            .join("\n\n");
        let stale = format!("{current}{reset}");
        let extra_value = current.replace(
            "\"DllPath\"=\"C:\\\\windows\\\\system32\\\\fd-types.dll\"",
            "\"DllPath\"=\"C:\\\\windows\\\\system32\\\\fd-types.dll\"\n\"DllPath\"=\"wrong.dll\"",
        );
        for text in [wrong_view, reset, missing, stale, extra_value] {
            fs::write(&registry, text).expect("registry");
            assert!(!json_bindings_ready(temp.path()).expect("reset bindings"));
        }
    }
}
