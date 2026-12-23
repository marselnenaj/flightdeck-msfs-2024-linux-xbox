// SPDX-License-Identifier: MIT
//! All subprocess creation passes through one lock, including descriptor lending.
use crate::{Error, Result, error::require};
use rustix::{
    io::{FdFlags, fcntl_getfd, fcntl_setfd},
    process::{Pid, Signal, kill_process},
};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
static SPAWN: Mutex<()> = Mutex::new(());
pub fn spawn(command: &mut Command, lease: Option<&File>) -> Result<Child> {
    spawn_files(command, &lease.into_iter().collect::<Vec<_>>())
}
pub fn spawn_files(command: &mut Command, files: &[&File]) -> Result<Child> {
    let _guard = SPAWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = Vec::new();
    for file in files {
        let result = (|| {
            let flags = fcntl_getfd(*file)?;
            fcntl_setfd(*file, flags & !FdFlags::CLOEXEC)?;
            Ok::<_, rustix::io::Errno>(flags)
        })();
        match result {
            Ok(flags) => changed.push((*file, flags)),
            Err(error) => {
                for (file, flags) in changed {
                    let _ = fcntl_setfd(file, flags);
                }
                return Err(error.into());
            }
        }
    }
    let mut result = command.spawn();
    let mut restore_error = None;
    for (file, flags) in changed {
        if let Err(error) = fcntl_setfd(file, flags) {
            restore_error = Some(error);
        }
    }
    if let Some(error) = restore_error {
        if let Ok(child) = result.as_mut() {
            let _ = terminate(child);
        }
        return Err(error.into());
    }
    Ok(result?)
}
pub fn terminate(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    if let Some(pid) = Pid::from_raw(child.id() as i32) {
        let _ = kill_process(pid, Signal::TERM);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    child.kill()?;
    child.wait()?;
    Ok(())
}
/// Terminate only a child group created with `process_group(0)` by this job.
pub fn terminate_group(child: &mut Child) -> Result<()> {
    if let Some(pid) = Pid::from_raw(child.id() as i32) {
        let _ = rustix::process::kill_process_group(pid, Signal::TERM);
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            let exited = child.try_wait()?.is_some();
            if exited
                && matches!(
                    rustix::process::test_kill_process_group(pid),
                    Err(rustix::io::Errno::SRCH)
                )
            {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = rustix::process::kill_process_group(pid, Signal::KILL);
    }
    child.wait()?;
    Ok(())
}
pub fn wait(child: &mut Child, timeout: Duration, cancel: &AtomicBool) -> Result<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(code) = child.try_wait()? {
            return Ok(code);
        }
        if cancel.load(Ordering::Relaxed) || Instant::now() >= deadline {
            terminate(child)?;
            return Err(if cancel.load(Ordering::Relaxed) {
                Error::Cancelled
            } else {
                Error::Invalid("Der Vorgang hat nicht rechtzeitig geantwortet.")
            });
        }
        thread::sleep(Duration::from_millis(40));
    }
}
pub fn run(command: &mut Command, timeout: Duration, cancel: &AtomicBool) -> Result<ExitStatus> {
    let mut child = spawn(command, None)?;
    wait(&mut child, timeout, cancel)
}
pub fn output(
    command: &mut Command,
    timeout: Duration,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    let (status, bytes) = output_status(command, timeout, limit, cancel)?;
    require(
        status.success(),
        "Der Hilfsprozess konnte den Vorgang nicht abschließen.",
    )?;
    Ok(bytes)
}
pub fn output_status(
    command: &mut Command,
    timeout: Duration,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<(ExitStatus, Vec<u8>)> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = spawn(command, None)?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or(Error::Invalid("Der Prozess hat keinen Ausgabekanal."))?;
    rustix::fs::fcntl_setfl(
        &stdout,
        rustix::fs::fcntl_getfl(&stdout)? | rustix::fs::OFlags::NONBLOCK,
    )?;
    let deadline = Instant::now() + timeout;
    let mut data = Vec::new();
    let result = (|| {
        let mut buffer = [0_u8; 16384];
        let mut exited: Option<ExitStatus> = None;
        loop {
            loop {
                match stdout.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        require(data.len() + n <= limit, "Die Prozessausgabe ist zu groß.")?;
                        data.extend_from_slice(&buffer[..n]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            if let Some(code) = exited {
                return Ok((code, data));
            }
            exited = child.try_wait()?;
            if exited.is_some() {
                continue;
            } // Drain bytes written just before exit.
            if cancel.load(Ordering::Relaxed) {
                return Err(Error::Cancelled);
            }
            require(
                Instant::now() < deadline,
                "Der Vorgang hat nicht rechtzeitig geantwortet.",
            )?;
            thread::sleep(Duration::from_millis(15));
        }
    })();
    if result.is_err() {
        let _ = terminate_group(&mut child);
    }
    result
}
/// A log that several runs append to starts anew beyond this size. The one
/// before it is kept once, as `<name>.1`.
pub const LOG_MAXIMUM: u64 = 8 * 1024 * 1024;
pub fn log(path: &Path) -> Result<File> {
    let parent_path = path
        .parent()
        .ok_or(Error::Invalid("Die Protokolldatei ist ungültig."))?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && !n.contains('/') && *n != "." && *n != "..")
        .ok_or(Error::Invalid("Die Protokolldatei ist ungültig."))?;
    let parent = crate::files::directory(parent_path, false)?;
    if let Ok(stat) = rustix::fs::statat(&parent, name, rustix::fs::AtFlags::SYMLINK_NOFOLLOW)
        && (stat.st_mode & 0o170000) == 0o100000
        && stat.st_uid == crate::files::uid()
        && stat.st_nlink == 1
        && stat.st_size as u64 > LOG_MAXIMUM
    {
        let previous = format!("{name}.1");
        let _ = rustix::fs::renameat(&parent, name, &parent, &previous);
    }
    let file = File::from(rustix::fs::openat(
        &parent,
        name,
        rustix::fs::OFlags::WRONLY
            | rustix::fs::OFlags::CREATE
            | rustix::fs::OFlags::APPEND
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::from_raw_mode(0o600),
    )?);
    let info = file.metadata()?;
    require(
        info.is_file() && info.uid() == crate::files::uid() && info.nlink() == 1,
        "Die Protokolldatei ist ungültig.",
    )?;
    if info.mode() & 0o077 != 0 {
        rustix::fs::fchmod(&file, rustix::fs::Mode::from_raw_mode(0o600))?;
    }
    Ok(file)
}
pub fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file() && p.metadata().is_ok_and(|m| m.mode() & 0o111 != 0))
}
pub fn open_uri(uri: &str) -> Result<()> {
    let parsed =
        reqwest::Url::parse(uri).map_err(|_| Error::Invalid("Ungültiger Link zum Öffnen."))?;
    require(
        matches!(parsed.scheme(), "http" | "https" | "file") && !uri.chars().any(char::is_control),
        "Ungültiger Link zum Öffnen.",
    )?;
    let program = which("xdg-open").ok_or(Error::Invalid("Kein Linux-Ordneröffner verfügbar. Bitte xdg-utils installieren und Flightdeck in der grafischen Sitzung öffnen."))?;
    let mut child = spawn(
        Command::new(program)
            .arg(uri)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0),
        None,
    )?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
pub fn copy_tree(source: &Path, destination: &Path, cancel: &AtomicBool) -> Result<()> {
    require(
        !crate::files::exists(destination),
        "Der Zielordner existiert bereits. Bitte einen neuen Ordner wählen.",
    )?;
    require(
        run(
            Command::new("cp")
                // These are new, private clones owned by the invoking user.
                // Archive mode also restores POSIX ACLs, ownership and xattrs;
                // fixed-permission filesystems can reject those after copying
                // every byte. Normal recursive copying keeps executable bits
                // (subject to umask); preserve link topology and times as well.
                .args([
                    "-R",
                    "-P",
                    "--preserve=links,timestamps",
                    "--reflink=auto",
                    "--",
                ])
                .arg(source)
                .arg(destination)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null()),
            Duration::from_secs(86400),
            cancel,
        )?
        .success(),
        "Die Profilkopie konnte nicht vollständig erstellt werden.",
    )
}
pub fn copy_tree_entries(
    sources: &[PathBuf],
    destination_dir: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    if sources.is_empty() {
        return Ok(());
    }
    for chunk in sources.chunks(256) {
        crate::transaction::interrupted(cancel)?;
        let mut command = Command::new("cp");
        command
            .args([
                "-R",
                "-P",
                "--preserve=links,timestamps",
                "--reflink=auto",
                "-t",
            ])
            .arg(destination_dir)
            .arg("--");
        for source in chunk {
            command.arg(source);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        require(
            run(&mut command, Duration::from_secs(86400), cancel)?.success(),
            "Die Profilkopie konnte nicht vollständig erstellt werden.",
        )?;
    }
    Ok(())
}
pub fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
pub fn raw_fd(file: &File) -> String {
    file.as_raw_fd().to_string()
}
