// SPDX-License-Identifier: MIT
//! Durable copies and directory publication for owned installation transactions.
use crate::{Error, Result, error::require, files, game_package, process};
use rustix::fs::{self as rfs, AtFlags, CWD, Mode, OFlags, RenameFlags};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

pub fn interrupted(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
pub fn digest(path: &Path) -> Result<String> {
    files::digest(files::open_at(CWD, path, false, false)?)
}
pub fn owned_file(root: &Path, path: &Path) -> Result<File> {
    let relative = path
        .strip_prefix(root)
        .map_err(|_| Error::Invalid("Der Runtime-Pfad ist ungültig."))?;
    files::beneath(
        &files::directory(root, false)?,
        relative
            .to_str()
            .ok_or(Error::Invalid("Der Runtime-Pfad ist ungültig."))?,
    )
}
pub fn publish(source: &Path, destination: &Path) -> Result<()> {
    rfs::renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE)?;
    files::directory(
        destination
            .parent()
            .ok_or(Error::Invalid("Ungültiger Zielpfad."))?,
        false,
    )?
    .sync_all()?;
    Ok(())
}
pub fn exchange(first: &Path, second: &Path) -> Result<()> {
    rfs::renameat_with(CWD, first, CWD, second, RenameFlags::EXCHANGE)?;
    for path in [first, second] {
        files::directory(
            path.parent()
                .ok_or(Error::Invalid("Ungültiger Zielpfad."))?,
            false,
        )?
        .sync_all()?;
    }
    Ok(())
}
/// Copy from an already checked descriptor. Never follow the destination entry.
pub fn copy(
    mut source: File,
    target: &Path,
    expected: Option<&str>,
    cancel: &AtomicBool,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    let metadata = source.metadata()?;
    require(metadata.is_file(), "Die Quelle ist keine reguläre Datei.")?;
    let parent_path = target
        .parent()
        .ok_or(Error::Invalid("Ungültiger Zielpfad."))?;
    files::private_dir(parent_path)?;
    let parent = files::directory(parent_path, false)?;
    let name = target
        .file_name()
        .ok_or(Error::Invalid("Ungültiger Zielpfad."))?;
    let temp = format!(".flightdeck-copy-{}", uuid::Uuid::new_v4().simple());
    let result = (|| {
        let mut output = File::from(rfs::openat(
            &parent,
            &temp,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )?);
        let mut hash = Sha256::new();
        let mut buffer = [0_u8; 128 * 1024];
        loop {
            interrupted(cancel)?;
            let count = source.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            output.write_all(&buffer[..count])?;
        }
        if let Some(expected) = expected {
            require(
                hex::encode(hash.finalize()) == expected,
                "Eine Komponente wurde während der Kopie verändert.",
            )?;
        }
        rfs::fchmod(&output, Mode::from_raw_mode(metadata.mode() & 0o700))?;
        output.sync_all()?;
        rfs::renameat(&parent, &temp, &parent, name)?;
        parent.sync_all()?;
        Ok(())
    })();
    let _ = rfs::unlinkat(&parent, &temp, AtFlags::empty());
    result
}
pub fn copy_path(
    source: &Path,
    target: &Path,
    expected: Option<&str>,
    cancel: &AtomicBool,
) -> Result<()> {
    copy(
        files::open_at(CWD, source, false, false)?,
        target,
        expected,
        cancel,
    )
}
pub fn new_directory(parent: &Path, prefix: &str) -> Result<PathBuf> {
    if !files::exists(parent) {
        files::private_dir(parent)?;
    }
    let path = parent.join(format!("{prefix}{}", uuid::Uuid::new_v4().simple()));
    let directory = files::directory(parent, false)?;
    rfs::mkdirat(
        &directory,
        path.file_name()
            .ok_or(Error::Invalid("Ungültiger Zielpfad."))?,
        Mode::from_raw_mode(0o700),
    )?;
    directory.sync_all()?;
    Ok(path)
}
pub fn resolve_new(path: &Path) -> Result<PathBuf> {
    require(
        path.is_absolute() && !files::exists(path),
        "Der Zielordner existiert bereits. Bitte einen neuen Ordner wählen.",
    )?;
    let mut suffix = Vec::new();
    let mut existing = path;
    while !files::exists(existing) {
        suffix.push(
            existing
                .file_name()
                .ok_or(Error::Invalid("Ungültiger Zielpfad."))?
                .to_os_string(),
        );
        existing = existing
            .parent()
            .ok_or(Error::Invalid("Ungültiger Zielpfad."))?;
    }
    let mut result = existing.canonicalize()?;
    for part in suffix.iter().rev() {
        result.push(part);
    }
    require(
        result
            .components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_))),
        "Ungültiger Zielpfad.",
    )?;
    Ok(result)
}
pub fn prefix_system32(prefix: &Path) -> Result<PathBuf> {
    let root = files::directory(prefix, false)?;
    let drive = files::open_at(&root, "drive_c", true, false)?;
    let windows = files::open_at(&drive, "windows", true, false)?;
    files::open_at(&windows, "system32", true, false)?;
    Ok(prefix.join("drive_c/windows/system32"))
}
pub fn walk(root: &Path, cancel: &AtomicBool) -> Result<Vec<PathBuf>> {
    walk_excluding(root, &[], cancel)
}
pub fn walk_excluding(
    root: &Path,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>> {
    files::directory(root, false)?;
    let skip: BTreeSet<&Path> = excluded.iter().map(PathBuf::as_path).collect();
    let mut folders = vec![root.to_path_buf()];
    let mut entries = Vec::new();
    while let Some(folder) = folders.pop() {
        interrupted(cancel)?;
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if !skip.is_empty()
                && let Ok(rel) = path.strip_prefix(root)
                && skip.contains(rel)
            {
                continue;
            }
            let kind = entry.file_type()?;
            require(
                entries.len() < 1_000_000,
                "Der Profilordner enthält zu viele Dateien.",
            )?;
            if kind.is_dir() {
                folders.push(path.clone());
            }
            entries.push(path);
        }
    }
    Ok(entries)
}
pub fn prefix_size(root: &Path, cancel: &AtomicBool) -> Result<u64> {
    prefix_size_excluding(root, &[], cancel)
}
pub fn prefix_size_excluding(
    root: &Path,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<u64> {
    let mut total = 0_u64;
    for path in walk_excluding(root, excluded, cancel)? {
        let m = fs::symlink_metadata(path)?;
        if m.is_file() {
            total = total
                .checked_add(m.len())
                .ok_or(Error::Invalid("Die Profilkopie ist zu groß."))?;
        }
    }
    Ok(total)
}
/// Probe whether `source` and `dest_dir` share a filesystem that supports
/// Copy-on-Write reflinks (`cp --reflink=always`, e.g. Btrfs or XFS).
pub fn supports_reflink(source: &Path, dest_dir: &Path) -> bool {
    let Ok(source_meta) = fs::metadata(source) else {
        return false;
    };
    let mut existing = dest_dir;
    while !existing.exists() {
        let Some(parent) = existing.parent() else {
            return false;
        };
        existing = parent;
    }
    let Ok(canonical_dest) = existing.canonicalize() else {
        return false;
    };
    let Ok(dest_meta) = fs::metadata(&canonical_dest) else {
        return false;
    };
    if !dest_meta.is_dir() || source_meta.dev() != dest_meta.dev() {
        return false;
    }
    let Ok(parent_fd) = files::directory(&canonical_dest, false) else {
        return false;
    };
    let token = uuid::Uuid::new_v4().simple().to_string();
    let src_name = format!(".flightdeck-reflink-src-{token}");
    let dst_name = format!(".flightdeck-reflink-dst-{token}");
    let src_path = canonical_dest.join(&src_name);
    let dst_path = canonical_dest.join(&dst_name);
    let supported = (|| -> Option<bool> {
        let mut file = File::from(
            rfs::openat(
                &parent_fd,
                &src_name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::from_raw_mode(0o600),
            )
            .ok()?,
        );
        // Write a full 4 KiB block so copy-on-write extent cloning is actually exercised.
        file.write_all(&[0_u8; 4096]).ok()?;
        drop(file);
        let status = Command::new("cp")
            .args(["--reflink=always", "--"])
            .arg(&src_path)
            .arg(&dst_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .ok()?;
        Some(status.success() && dst_path.is_file())
    })()
    .unwrap_or(false);
    let _ = rfs::unlinkat(&parent_fd, &dst_name, AtFlags::empty());
    let _ = rfs::unlinkat(&parent_fd, &src_name, AtFlags::empty());
    supported
}
/// Bytes of free disk space required to stage a prefix copy under `staging_parent`.
/// On CoW filesystems (Btrfs/XFS reflinks), cloning `prefix` uses ~0 extra bytes so
/// only `extra` headroom is required; on non-reflink filesystems (ext4, etc.), the
/// size of `prefix` excluding `excluded` heavy simulator data plus `extra` is required.
pub fn staging_bytes(
    prefix: &Path,
    staging_parent: &Path,
    extra: u64,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<u64> {
    if supports_reflink(prefix, staging_parent) {
        return Ok(extra);
    }
    Ok(prefix_size_excluding(prefix, excluded, cancel)?.saturating_add(extra))
}
fn resolve_no_symlink_ci(root: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut current = root.to_path_buf();
    let mut relative = PathBuf::new();
    for (idx, part) in parts.iter().enumerate() {
        let direct = current.join(part);
        let matched = if let Ok(meta) = fs::symlink_metadata(&direct) {
            if meta.is_symlink() {
                return None;
            }
            Some((std::ffi::OsString::from(part), meta))
        } else {
            let Ok(entries) = fs::read_dir(&current) else {
                return None;
            };
            let mut found = None;
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name.to_string_lossy().eq_ignore_ascii_case(part) {
                    let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                        continue;
                    };
                    if meta.is_symlink() {
                        return None;
                    }
                    found = Some((name, meta));
                    break;
                }
            }
            found
        };
        let (name, meta) = matched?;
        if idx + 1 < parts.len() && !meta.is_dir() {
            return None;
        }
        current.push(&name);
        relative.push(&name);
    }
    Some(relative)
}
fn parse_usercfg_packages(prefix: &Path, usercfg_rel: &Path) -> Option<PathBuf> {
    let path = prefix.join(usercfg_rel);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let raw = files::read_public(&path, 1024 * 1024).ok()?;
    let text = game_package::text(&raw).ok()?;
    let pattern = regex::Regex::new(r#"(?m)^\s*InstalledPackagesPath\s+"([^"\r\n]+)"\s*$"#).ok()?;
    let mut matches = pattern.captures_iter(&text);
    let capture = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let configured = capture.get(1)?.as_str().trim();
    let bytes = configured.as_bytes();
    if bytes.len() <= 3
        || !bytes[0].eq_ignore_ascii_case(&b'c')
        || bytes[1] != b':'
        || !b"/\\".contains(&bytes[2])
    {
        return None;
    }
    let parts: Vec<&str> = configured[3..]
        .trim_end_matches(['\\', '/'])
        .split(['\\', '/'])
        .collect();
    if parts.is_empty()
        || parts
            .iter()
            .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return None;
    }
    let first = parts[0].to_ascii_lowercase();
    if matches!(
        first.as_str(),
        "windows" | "program files" | "program files (x86)" | "programdata"
    ) {
        return None;
    }
    if first == "users" && parts.len() < 4 {
        return None;
    }
    let mut full_parts = Vec::with_capacity(parts.len() + 1);
    full_parts.push("drive_c");
    full_parts.extend(parts);
    let rel = resolve_no_symlink_ci(prefix, &full_parts)?;
    let resolved_meta = fs::symlink_metadata(prefix.join(&rel)).ok()?;
    if !resolved_meta.is_dir() || resolved_meta.is_symlink() {
        return None;
    }
    Some(rel)
}
/// Locate heavy simulator data (`Packages`, `StreamedPackages`, `RollingCache.ccc`,
/// and in-prefix `InstalledPackagesPath` folders) inside a Wine/Proton prefix.
/// Symlinks are never included because they are already copied in O(1) without data.
pub fn heavy_sim_paths(prefix: &Path) -> Result<Vec<PathBuf>> {
    files::directory(prefix, false)?;
    let Some(users_rel) = resolve_no_symlink_ci(prefix, &["drive_c", "users"]) else {
        return Ok(Vec::new());
    };
    let users_abs = prefix.join(&users_rel);
    if !fs::symlink_metadata(&users_abs)?.is_dir() {
        return Ok(Vec::new());
    }
    const BASES: &[&[&str]] = &[
        &["AppData", "Roaming", "Microsoft Flight Simulator"],
        &["AppData", "Roaming", "Microsoft Flight Simulator 2024"],
        &[
            "AppData",
            "Local",
            "Packages",
            "Microsoft.FlightSimulator_8wekyb3d8bbwe",
            "LocalCache",
        ],
        &[
            "AppData",
            "Local",
            "Packages",
            "Microsoft.Limitless_8wekyb3d8bbwe",
            "LocalCache",
        ],
    ];
    const HEAVY_ITEMS: &[&str] = &["Packages", "StreamedPackages", "RollingCache.ccc"];
    let mut found = BTreeSet::new();
    let entries = fs::read_dir(&users_abs)?;
    for entry in entries {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_symlink() || !meta.is_dir() {
            continue;
        }
        let user_name = entry.file_name();
        let Some(user_str) = user_name.to_str() else {
            continue;
        };
        if matches!(
            user_str.to_ascii_lowercase().as_str(),
            "public" | "default" | "default user" | "all users"
        ) {
            continue;
        }
        for base in BASES {
            let mut base_parts = Vec::with_capacity(base.len() + 3);
            base_parts.push("drive_c");
            base_parts.push("users");
            base_parts.push(user_str);
            base_parts.extend_from_slice(base);
            let Some(base_rel) = resolve_no_symlink_ci(prefix, &base_parts) else {
                continue;
            };
            for item in HEAVY_ITEMS {
                let mut item_parts = base_parts.clone();
                item_parts.push(item);
                if let Some(rel) = resolve_no_symlink_ci(prefix, &item_parts) {
                    let item_meta = fs::symlink_metadata(prefix.join(&rel))?;
                    if (item_meta.is_dir() || item_meta.is_file())
                        && !item_meta.is_symlink()
                        && rel.to_str().is_some()
                    {
                        found.insert(rel);
                    }
                }
            }
            if let Some(cfg_rel) = resolve_no_symlink_ci(&prefix.join(&base_rel), &["UserCfg.opt"])
                && let Some(custom_rel) = parse_usercfg_packages(prefix, &base_rel.join(cfg_rel))
                && custom_rel.to_str().is_some()
            {
                found.insert(custom_rel);
            }
        }
    }
    // Prune descendants when an ancestor is already excluded so moves never overlap.
    let ordered: Vec<PathBuf> = found.into_iter().collect();
    let mut pruned: Vec<PathBuf> = Vec::with_capacity(ordered.len());
    for candidate in ordered {
        if !pruned.iter().any(|parent| candidate.starts_with(parent)) {
            pruned.push(candidate);
        }
    }
    Ok(pruned)
}
pub fn encode_heavy_paths(paths: &[PathBuf]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        validate_heavy_rel(path)?;
        let text = path
            .to_str()
            .ok_or(Error::Invalid("Ungültiger Simulator-Paketpfad."))?;
        out.push(text.to_string());
    }
    Ok(out)
}
pub fn decode_heavy_paths(value: &Value) -> Result<Vec<PathBuf>> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value.as_array().ok_or(Error::Invalid(
        "Ungültige Simulator-Paketliste im Sicherungsprotokoll.",
    ))?;
    require(
        items.len() <= 64,
        "Ungültige Simulator-Paketliste im Sicherungsprotokoll.",
    )?;
    let mut paths = Vec::with_capacity(items.len());
    for item in items {
        let raw = item.as_str().ok_or(Error::Invalid(
            "Ungültiger Simulator-Paketpfad im Sicherungsprotokoll.",
        ))?;
        require(
            !raw.is_empty() && raw.len() <= 4096,
            "Ungültiger Simulator-Paketpfad im Sicherungsprotokoll.",
        )?;
        let path = PathBuf::from(raw);
        validate_heavy_rel(&path)?;
        require(
            !paths.iter().any(|existing: &PathBuf| {
                existing.starts_with(&path) || path.starts_with(existing)
            }),
            "Überlappender Simulator-Paketpfad im Sicherungsprotokoll.",
        )?;
        paths.push(path);
    }
    Ok(paths)
}
fn validate_heavy_rel(path: &Path) -> Result<()> {
    let mut components = path.components();
    let Some(Component::Normal(first)) = components.next() else {
        return Err(Error::Invalid("Ungültiger Simulator-Paketpfad."));
    };
    require(
        first.to_string_lossy().eq_ignore_ascii_case("drive_c"),
        "Ungültiger Simulator-Paketpfad.",
    )?;
    let mut count = 1usize;
    for component in components {
        require(
            matches!(component, Component::Normal(_)),
            "Ungültiger Simulator-Paketpfad.",
        )?;
        count += 1;
    }
    require(count >= 2, "Ungültiger Simulator-Paketpfad.")
}
pub fn has_heavy_paths(root: &Path, heavy: &[PathBuf]) -> bool {
    files::exists(root) && heavy.iter().any(|rel| files::exists(&root.join(rel)))
}
fn ensure_no_symlink_parents(root: &Path, rel: &Path) -> Result<PathBuf> {
    files::directory(root, false)?;
    let mut current = root.to_path_buf();
    let Some(parent) = rel.parent() else {
        return Ok(current);
    };
    for component in parent.components() {
        let Component::Normal(part) = component else {
            return Err(Error::Invalid("Ungültiger Simulator-Paketpfad."));
        };
        let next = current.join(part);
        if files::exists(&next) {
            let meta = fs::symlink_metadata(&next)?;
            require(
                meta.is_dir() && !meta.is_symlink(),
                "Ungültiger Simulator-Paketpfad.",
            )?;
        } else {
            let parent_fd = files::directory(&current, false)?;
            rfs::mkdirat(&parent_fd, part, Mode::from_raw_mode(0o700))?;
            parent_fd.sync_all()?;
        }
        current = next;
    }
    Ok(current)
}
fn move_one_heavy(from: &Path, to: &Path, rel: &Path) -> Result<()> {
    validate_heavy_rel(rel)?;
    let src = from.join(rel);
    let src_meta = fs::symlink_metadata(&src)?;
    require(
        !src_meta.is_symlink() && (src_meta.is_dir() || src_meta.is_file()),
        "Ungültiger Simulator-Paketpfad.",
    )?;
    let dst_parent = ensure_no_symlink_parents(to, rel)?;
    let dst = to.join(rel);
    if files::exists(&dst) {
        let dst_meta = fs::symlink_metadata(&dst)?;
        if dst_meta.is_dir() && !dst_meta.is_symlink() {
            // Only remove an empty placeholder directory created during staging.
            fs::remove_dir(&dst)?;
        }
    }
    rfs::renameat_with(CWD, &src, CWD, &dst, RenameFlags::NOREPLACE)?;
    files::directory(&dst_parent, false)?.sync_all()?;
    if let Some(src_parent) = src.parent() {
        files::directory(src_parent, false)?.sync_all()?;
    }
    Ok(())
}
/// Atomically hand off excluded heavy simulator paths from `from` to `to` via O(1) rename.
/// On partial failure, already-moved paths are rolled back best-effort to `from`.
pub fn move_heavy_paths(from: &Path, to: &Path, heavy: &[PathBuf]) -> Result<()> {
    let mut moved: Vec<&PathBuf> = Vec::with_capacity(heavy.len());
    for rel in heavy {
        if !files::exists(&from.join(rel)) {
            continue;
        }
        if let Err(error) = move_one_heavy(from, to, rel) {
            for done in moved.into_iter().rev() {
                let _ = move_one_heavy(to, from, done);
            }
            return Err(error);
        }
        moved.push(rel);
    }
    Ok(())
}
/// Restore heavy simulator paths into the original profile (`backup` if present,
/// otherwise `prefix`) after an interrupted commit. Fails closed if any heavy path
/// remains inside `staged`.
pub fn recover_heavy_paths(
    prefix: &Path,
    staged: &Path,
    backup: &Path,
    heavy: &[PathBuf],
) -> Result<()> {
    if heavy.is_empty() {
        return Ok(());
    }
    let backup_exists = files::exists(backup);
    let target = if backup_exists { backup } else { prefix };
    for rel in heavy {
        validate_heavy_rel(rel)?;
        if files::exists(&target.join(rel)) {
            continue;
        }
        if files::exists(&staged.join(rel)) {
            move_one_heavy(staged, target, rel)?;
        } else if backup_exists && files::exists(&prefix.join(rel)) {
            move_one_heavy(prefix, target, rel)?;
        }
    }
    require(
        !has_heavy_paths(staged, heavy),
        "Das temporäre Profil enthält noch Simulator-Paketdaten; Wiederherstellung abgebrochen.",
    )
}
/// Copy `source` to `destination` while skipping `excluded` relative paths.
/// Ancestor directories are walked and recreated; all non-ancestor siblings are
/// copied in batched `cp -R -P --preserve=links,timestamps --reflink=auto` calls.
pub fn copy_tree_excluding(
    source: &Path,
    destination: &Path,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<()> {
    if excluded.is_empty() {
        return process::copy_tree(source, destination, cancel);
    }
    require(
        !files::exists(destination),
        "Der Zielordner existiert bereits. Bitte einen neuen Ordner wählen.",
    )?;
    let mut skip = BTreeSet::new();
    let mut ancestors = BTreeSet::new();
    for rel in excluded {
        validate_heavy_rel(rel)?;
        skip.insert(rel.clone());
        let mut parent = rel.parent();
        while let Some(ancestor) = parent {
            if ancestor.as_os_str().is_empty() {
                break;
            }
            ancestors.insert(ancestor.to_path_buf());
            parent = ancestor.parent();
        }
    }
    copy_dir_filtered(
        source,
        destination,
        Path::new(""),
        &skip,
        &ancestors,
        cancel,
    )
}
fn copy_dir_filtered(
    src_dir: &Path,
    dst_dir: &Path,
    rel_dir: &Path,
    skip: &BTreeSet<PathBuf>,
    ancestors: &BTreeSet<PathBuf>,
    cancel: &AtomicBool,
) -> Result<()> {
    interrupted(cancel)?;
    let src_meta = fs::symlink_metadata(src_dir)?;
    require(
        src_meta.is_dir() && !src_meta.is_symlink(),
        "Ungültiger Profilordner.",
    )?;
    fs::create_dir(dst_dir)?;
    let mut direct_children = Vec::new();
    let mut recurse_children = Vec::new();
    for entry in fs::read_dir(src_dir)? {
        interrupted(cancel)?;
        let entry = entry?;
        let name = entry.file_name();
        let rel = if rel_dir.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            rel_dir.join(&name)
        };
        if skip.contains(&rel) {
            continue;
        }
        if ancestors.contains(&rel) {
            recurse_children.push((entry.path(), dst_dir.join(&name), rel));
        } else {
            direct_children.push(entry.path());
        }
    }
    process::copy_tree_entries(&direct_children, dst_dir, cancel)?;
    for (src_child, dst_child, rel_child) in recurse_children {
        copy_dir_filtered(&src_child, &dst_child, &rel_child, skip, ancestors, cancel)?;
    }
    let _ = fs::set_permissions(dst_dir, fs::Permissions::from_mode(src_meta.mode() & 0o777));
    if let Ok(modified) = src_meta.modified()
        && let Ok(dir_file) = files::directory(dst_dir, false)
    {
        let _ = dir_file.set_modified(modified);
    }
    Ok(())
}
/// Relative internal links keep copied profiles valid after the final rename.
pub fn relocate_prefix_links(source: &Path, destination: &Path, cancel: &AtomicBool) -> Result<()> {
    relocate_prefix_links_excluding(source, destination, &[], cancel)
}
pub fn relocate_prefix_links_excluding(
    source: &Path,
    destination: &Path,
    excluded: &[PathBuf],
    cancel: &AtomicBool,
) -> Result<()> {
    for link in walk_excluding(destination, excluded, cancel)? {
        if !fs::symlink_metadata(&link)?.is_symlink() {
            continue;
        }
        let target = fs::read_link(&link)?;
        if let Ok(relative) = target.strip_prefix(source) {
            let parent = link
                .parent()
                .ok_or(Error::Invalid("Ungültiger Profilpfad."))?
                .strip_prefix(destination)
                .map_err(|_| Error::Invalid("Ungültiger Profilpfad."))?;
            let target_parts: Vec<_> = relative.components().collect();
            let parent_parts: Vec<_> = parent.components().collect();
            let common = target_parts
                .iter()
                .zip(&parent_parts)
                .take_while(|(a, b)| a == b)
                .count();
            let mut new_target = PathBuf::new();
            for _ in common..parent_parts.len() {
                new_target.push("..");
            }
            for part in &target_parts[common..] {
                new_target.push(part.as_os_str());
            }
            if new_target.as_os_str().is_empty() {
                new_target.push(".");
            }
            fs::remove_file(&link)?;
            std::os::unix::fs::symlink(new_target, link)?;
        }
    }
    Ok(())
}
pub fn free_bytes(path: &Path) -> Result<u64> {
    let mut path = path;
    while !path.exists() {
        path = path
            .parent()
            .ok_or(Error::Invalid("Ungültiger Zielpfad."))?;
    }
    let stats = rfs::statvfs(path)?;
    Ok(stats.f_bavail.saturating_mul(stats.f_frsize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::symlink;

    fn make_prefix_fixture(root: &Path) -> PathBuf {
        let prefix = root.join("pfx");
        let msfs =
            prefix.join("drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024");
        fs::create_dir_all(msfs.join("Packages/Official")).expect("packages");
        fs::create_dir_all(msfs.join("StreamedPackages")).expect("streamed");
        fs::create_dir_all(prefix.join("drive_c/windows/system32")).expect("system32");
        fs::create_dir_all(prefix.join("dosdevices")).expect("dosdevices");
        fs::write(prefix.join("system.reg"), b"reg-data").expect("reg");
        fs::write(
            msfs.join("UserCfg.opt"),
            b"InstalledPackagesPath \"C:\\CustomSimData\"\n",
        )
        .expect("usercfg");
        fs::create_dir_all(prefix.join("drive_c/CustomSimData/Community")).expect("custom");
        fs::write(
            prefix.join("drive_c/CustomSimData/Community/scenery.bin"),
            vec![7u8; 4096],
        )
        .expect("custom file");
        fs::write(msfs.join("Packages/Official/base.pak"), vec![1u8; 8192]).expect("pak");
        fs::write(msfs.join("StreamedPackages/chunk.bin"), vec![2u8; 2048]).expect("streamed");
        fs::write(msfs.join("RollingCache.ccc"), vec![3u8; 16384]).expect("cache");
        symlink(prefix.join("drive_c"), prefix.join("dosdevices/c:")).expect("c drive");
        prefix
    }

    #[test]
    fn heavy_sim_paths_excludes_packages_cache_custom_and_ignores_symlinks() {
        let temp = tempfile::tempdir().expect("tempdir");
        let prefix = make_prefix_fixture(temp.path());
        // Symlinked Packages folder in another profile must NOT be listed as heavy.
        let external = temp.path().join("external-packages");
        fs::create_dir_all(&external).expect("external");
        let msfs2020 =
            prefix.join("drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator");
        fs::create_dir_all(&msfs2020).expect("msfs2020");
        symlink(&external, msfs2020.join("Packages")).expect("symlinked packages");

        let heavy = heavy_sim_paths(&prefix).expect("heavy paths");
        assert!(heavy.contains(&PathBuf::from(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/Packages"
        )));
        assert!(heavy.contains(&PathBuf::from(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/StreamedPackages"
        )));
        assert!(heavy.contains(&PathBuf::from(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/RollingCache.ccc"
        )));
        assert!(heavy.contains(&PathBuf::from("drive_c/CustomSimData")));
        assert!(!heavy.contains(&PathBuf::from(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator/Packages"
        )));

        let cancel = AtomicBool::new(false);
        let full = prefix_size(&prefix, &cancel).expect("full size");
        let trimmed = prefix_size_excluding(&prefix, &heavy, &cancel).expect("trimmed size");
        assert!(full - trimmed >= 8192 + 2048 + 16384 + 4096);
    }

    #[test]
    fn copy_tree_excluding_and_heavy_handoff_and_crash_recovery() {
        let temp = tempfile::tempdir().expect("tempdir");
        let prefix = make_prefix_fixture(temp.path());
        let staged = temp.path().join("staged");
        let backup = temp.path().join("before");
        let cancel = AtomicBool::new(false);
        let heavy = heavy_sim_paths(&prefix).expect("heavy");

        copy_tree_excluding(&prefix, &staged, &heavy, &cancel).expect("filtered copy");
        relocate_prefix_links_excluding(&prefix, &staged, &heavy, &cancel).expect("relocate");
        assert!(staged.join("system.reg").is_file());
        assert!(staged.join("drive_c/windows/system32").is_dir());
        assert!(!has_heavy_paths(&staged, &heavy));
        assert!(has_heavy_paths(&prefix, &heavy));
        assert_eq!(
            fs::read_link(staged.join("dosdevices/c:")).expect("link"),
            PathBuf::from("../drive_c")
        );

        // Simulate installer creating an empty placeholder Packages folder in staged.
        fs::create_dir_all(staged.join(
            "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/Packages",
        ))
        .expect("placeholder");

        // Move heavy paths into staged (Crash Point C: moved to staged, backup not yet created).
        move_heavy_paths(&prefix, &staged, &heavy).expect("move heavy");
        assert!(has_heavy_paths(&staged, &heavy));
        assert!(!has_heavy_paths(&prefix, &heavy));
        assert_eq!(
            fs::read(staged.join(
                "drive_c/users/steamuser/AppData/Roaming/Microsoft Flight Simulator 2024/Packages/Official/base.pak"
            ))
            .expect("moved pak")
            .len(),
            8192
        );

        // Recover from Crash Point C (restores heavy back to prefix).
        recover_heavy_paths(&prefix, &staged, &backup, &heavy).expect("recover C");
        assert!(has_heavy_paths(&prefix, &heavy));
        assert!(!has_heavy_paths(&staged, &heavy));

        // Now simulate Crash Point D: moved to staged, prefix published to backup, staged not yet published.
        move_heavy_paths(&prefix, &staged, &heavy).expect("move heavy D");
        publish(&prefix, &backup).expect("publish backup");
        recover_heavy_paths(&prefix, &staged, &backup, &heavy).expect("recover D");
        assert!(has_heavy_paths(&backup, &heavy));
        assert!(!has_heavy_paths(&staged, &heavy));
        publish(&backup, &prefix).expect("restore backup");

        // Now simulate Crash Point E: staged already published to prefix, backup lacks heavy.
        move_heavy_paths(&prefix, &staged, &heavy).expect("move heavy E");
        publish(&prefix, &backup).expect("publish backup E");
        publish(&staged, &prefix).expect("publish staged E");
        recover_heavy_paths(&prefix, &staged, &backup, &heavy).expect("recover E");
        assert!(has_heavy_paths(&backup, &heavy));
        assert!(!has_heavy_paths(&prefix, &heavy));
    }

    #[test]
    fn decode_heavy_paths_rejects_traversal_and_outside_drive_c() {
        assert!(decode_heavy_paths(&Value::Null).expect("null").is_empty());
        assert!(decode_heavy_paths(&json!(["../escape"])).is_err());
        assert!(decode_heavy_paths(&json!(["/etc/passwd"])).is_err());
        assert!(decode_heavy_paths(&json!(["dosdevices/c:"])).is_err());
        assert!(decode_heavy_paths(&json!(["drive_c"])).is_err());
        assert!(decode_heavy_paths(&json!(["drive_c/a", "drive_c/a/b"])).is_err());
        let ok = decode_heavy_paths(&json!(["drive_c/CustomSimData"])).expect("valid");
        assert_eq!(ok, vec![PathBuf::from("drive_c/CustomSimData")]);
    }
}
