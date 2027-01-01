// SPDX-License-Identifier: MIT
//! Rebuild FFBTools' hidapi with the reviewed Wine fixes and build the process-name
//! stand-in; no Wine profile is touched.
use crate::util::{Failure, Result, digest, read_regular, require};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(clap::Args)]
pub struct Arguments {
    /// Folder containing hidapi-source.tar.gz.
    #[arg(long)]
    pub sources: PathBuf,
    /// Fetch the missing original source archive over HTTPS.
    #[arg(long)]
    pub download: bool,
    /// New disposable build folder; never an installed application folder.
    #[arg(long)]
    pub work: PathBuf,
    /// New output folder, normally build/ffbtools.
    #[arg(long)]
    pub output: PathBuf,
    /// Ubuntu 24.04's compiler produces the pinned output; others will differ.
    #[arg(long, default_value = "x86_64-w64-mingw32-gcc-win32")]
    pub compiler: PathBuf,
}
pub fn lock(root: &Path) -> Result<Value> {
    let lock: Value = serde_json::from_slice(&read_regular(
        &root.join("compat/ffbtools.lock.json"),
        65536,
    )?)?;
    Ok(lock["hidapi"].clone())
}
fn sim_name_lock(root: &Path) -> Result<Value> {
    let lock: Value = serde_json::from_slice(&read_regular(
        &root.join("compat/ffbtools.lock.json"),
        65536,
    )?)?;
    Ok(lock["sim_name"].clone())
}
fn text<'a>(lock: &'a Value, name: &str) -> Result<&'a str> {
    lock[name]
        .as_str()
        .ok_or_else(|| Failure(format!("Missing hidapi pin: {name}")))
}
fn checked(command: &mut Command) -> Result<()> {
    require(
        command.stdin(Stdio::null()).status()?.success(),
        "FFBTools compatibility build failed",
    )
}
fn pinned(path: &Path, hash: &Value, length: Option<u64>) -> Result<Vec<u8>> {
    let bytes = read_regular(path, 4 * 1024 * 1024)?;
    require(
        hash.as_str() == Some(digest(&bytes).as_str())
            && length.is_none_or(|n| n == bytes.len() as u64),
        "FFBTools source/payload checksum or size differs",
    )?;
    Ok(bytes)
}
fn verified(path: &Path, lock: &Value) -> Result<Vec<u8>> {
    let bytes = pinned(
        path,
        &lock["patched_sha256"],
        lock["patched_bytes"].as_u64(),
    )?;
    require(
        bytes.starts_with(b"MZ"),
        "Expected the pinned Windows hidapi DLL",
    )?;
    Ok(bytes)
}
pub fn verify_bundle(root: &Path, folder: &Path) -> Result<()> {
    verified(&folder.join("hidapi.dll"), &lock(root)?)?;
    pinned(
        &folder.join("sim-name.exe"),
        &sim_name_lock(root)?["sha256"],
        None,
    )
    .map(drop)
}
pub fn build(root: &Path, args: &Arguments) -> Result<()> {
    let lock = lock(root)?;
    require(
        !args.work.exists() && !args.output.exists(),
        "FFBTools work and output folders must be new",
    )?;
    fs::create_dir_all(&args.sources)?;
    let archive = args.sources.join("hidapi-source.tar.gz");
    if !archive.exists() && args.download {
        let url = text(&lock, "archive_url")?;
        require(
            url.starts_with("https://codeload.github.com/libusb/hidapi/"),
            "Unexpected hidapi source origin",
        )?;
        let temporary = archive.with_extension("part");
        require(!temporary.exists(), "Unfinished hidapi download exists")?;
        checked(
            Command::new("curl")
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--connect-timeout",
                    "30",
                    "--max-time",
                    "120",
                    "--max-filesize",
                    "4194304",
                    "--output",
                ])
                .arg(&temporary)
                .arg(url),
        )?;
        pinned(
            &temporary,
            &lock["archive_sha256"],
            lock["archive_bytes"].as_u64(),
        )?;
        fs::rename(&temporary, &archive)?;
    }
    let source = pinned(
        &archive,
        &lock["archive_sha256"],
        lock["archive_bytes"].as_u64(),
    )?;
    let patch = root.join(text(&lock, "patch")?);
    pinned(&patch, &lock["patch_sha256"], None)?;
    let sim_name = sim_name_lock(root)?;
    let sim_name_source = pinned(
        &root.join(text(&sim_name, "source")?),
        &sim_name["source_sha256"],
        None,
    )?;
    fs::create_dir_all(&args.work)?;
    let work = args.work.canonicalize()?;
    let mut built = Vec::new();
    for name in ["a", "b"] {
        let directory = work.join(name);
        crate::media::unpack(&source, &directory)?;
        checked(
            Command::new("patch")
                .args(["--batch", "--fuzz=0", "-p1", "-i"])
                .arg(&patch)
                .current_dir(&directory),
        )?;
        pinned(
            &directory.join("windows/hid.c"),
            &lock["source_after_sha256"],
            None,
        )?;
        checked(
            Command::new(&args.compiler)
                .args([
                    "-O2",
                    "-Wall",
                    "-Wextra",
                    "-shared",
                    "-static-libgcc",
                    "-s",
                    "-Ihidapi",
                    "-Iwindows",
                    "windows/hid.c",
                    "-o",
                    "hidapi.dll",
                    "-Wl,--no-insert-timestamp",
                ])
                .env("LC_ALL", "C")
                .current_dir(&directory),
        )?;
        fs::write(directory.join("sim-name.c"), &sim_name_source)?;
        checked(
            Command::new(&args.compiler)
                .args([
                    "-Os",
                    "-Wall",
                    "-Wextra",
                    "-mwindows",
                    "-static-libgcc",
                    "-s",
                    "sim-name.c",
                    "-o",
                    "sim-name.exe",
                    "-Wl,--no-insert-timestamp",
                ])
                .env("LC_ALL", "C")
                .current_dir(&directory),
        )?;
        built.push((
            verified(&directory.join("hidapi.dll"), &lock)?,
            pinned(&directory.join("sim-name.exe"), &sim_name["sha256"], None)?,
        ));
    }
    require(built[0] == built[1], "FFBTools build is not deterministic")?;
    fs::create_dir_all(&args.output)?;
    fs::write(args.output.join("hidapi.dll"), &built[0].0)?;
    fs::write(args.output.join("sim-name.exe"), &built[0].1)?;
    for name in ["HIDAPI-LICENSE.txt", "README.md"] {
        fs::write(
            args.output.join(name),
            read_regular(&root.join("compat/ffbtools").join(name), 65536)?,
        )?;
    }
    verify_bundle(root, &args.output)
}
