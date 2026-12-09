// SPDX-License-Identifier: MIT
//! Native .NET bootstrap/repair policy, shared with the tested staging workflow.
use crate::{Error, Result, error::require, files, framework};
use sevenz_rust2::{ArchiveReader, Password};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
pub const PACKAGES: [(&str, &str, &str); 2] = [
    (
        "dotNetFx40_Full_x86_x64.exe",
        "https://download.microsoft.com/download/9/5/A/95A9616B-7A37-4AF6-BC36-D6EA96C8DAAE/dotNetFx40_Full_x86_x64.exe",
        "65e064258f2e418816b304f646ff9e87af101e4c9552ab064bb74d281c38659f",
    ),
    (
        "NDP48-x86-x64-AllOS-ENU.exe",
        "https://download.microsoft.com/download/f/3/a/f3a6af84-da23-40a5-8d1c-49cc10c8e76f/NDP48-x86-x64-AllOS-ENU.exe",
        "0a3a390c47e639d0f7fc65b21195fee6b7f65b066f80f70c60fab191d14b7e40",
    ),
];
pub const MSCOREE_X64_SHA256: &str =
    "93077039e6606decda91ea85e785227e0aeecf01356f257c35fce1446b0a0c91";
pub const MSCOREE_X86_SHA256: &str =
    "24d1919b63ed444f5c6629626c239ec78a5bb7a3f29b154feea03a6fb8f26148";
const MSCOREE_X64_MEMBER: &str = "_003_mscoree_dll_amd64";
const MSCOREE_X86_MEMBER: &str = "_003_mscoree_dll_x86";
const SEVEN_Z_SIGNATURE: &[u8; 6] = b"7z\xbc\xaf\x27\x1c";
const MAX_DOTNET40_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SFX_STUB_BYTES: usize = 1024 * 1024;
const MAX_MSCOREE_BYTES: u32 = 4 * 1024 * 1024;
const INVALID_DOTNET40: &str = "The Microsoft .NET Framework 4.0 package is invalid; native mscoree.dll could not be extracted.";
pub const INSTALLER_OVERRIDES: &str = "fusion=b;winemenubuilder.exe=d";
// Keep Microsoft .NET preferred, while allowing Wine's IL-only assembly loader
// when a prefix still contains a builtin mscoree.dll.
pub const MSCOREE_OVERRIDE: &str = fenix_patch::clr_loader::MSCOREE_OVERRIDE;
// Wine exposes the low byte of Windows ERROR_SUCCESS_REBOOT_REQUIRED (3010).
pub const INSTALLER_EXIT_CODES: &[i32] = &[0, 194];
pub trait SetupWine {
    fn prefix(&self) -> &Path;
    fn run(&mut self, args: &[String], installer: bool, timeout: Duration) -> Result<()>;
    fn reg(&mut self, key: &str, name: &str, value: &str, kind: &str) -> Result<()>;
    fn stop(&mut self) -> Result<()>;
    fn list(&mut self) -> Result<String>;
}
fn settings(wine: &mut impl SetupWine) -> Result<()> {
    wine.reg(
        r"HKCU\Software\Wine\DllOverrides",
        "mscoree",
        MSCOREE_OVERRIDE,
        "REG_SZ",
    )?;
    for key in [
        r"HKLM\Software\Microsoft\.NETFramework",
        r"HKLM\Software\Wow6432Node\Microsoft\.NETFramework",
    ] {
        wine.reg(key, "OnlyUseLatestCLR", "1", "REG_DWORD")?;
    }
    Ok(())
}
fn windows(wine: &mut impl SetupWine, version: &str) -> Result<()> {
    wine.reg(r"HKCU\Software\Wine", "Version", version, "REG_SZ")
}
struct OffsetReader {
    file: fs::File,
    base: u64,
    len: u64,
    pos: u64,
}
impl OffsetReader {
    fn new(mut file: fs::File, base: u64, len: u64) -> io::Result<Self> {
        file.seek(SeekFrom::Start(base))?;
        Ok(Self {
            file,
            base,
            len,
            pos: 0,
        })
    }
}
impl Read for OffsetReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let remaining = self.len.saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        let max = buf
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let n = self.file.read(&mut buf[..max])?;
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}
impl Seek for OffsetReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next = match style {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
            SeekFrom::End(delta) => i128::from(self.len) + i128::from(delta),
        };
        if next < 0 || next > i128::from(self.len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek out of archive bounds",
            ));
        }
        let next = next as u64;
        self.file.seek(SeekFrom::Start(self.base + next))?;
        self.pos = next;
        Ok(next)
    }
}

struct CountingReader<'a, R: Read + ?Sized> {
    inner: &'a mut R,
    pos: u64,
}
impl<'a, R: Read + ?Sized> CountingReader<'a, R> {
    fn new(inner: &'a mut R) -> Self {
        Self { inner, pos: 0 }
    }
    fn read_exact_bytes(&mut self, buf: &mut [u8]) -> Result<()> {
        self.inner
            .read_exact(buf)
            .map_err(|_| Error::Invalid(INVALID_DOTNET40))?;
        self.pos = self
            .pos
            .checked_add(buf.len() as u64)
            .ok_or(Error::Invalid(INVALID_DOTNET40))?;
        Ok(())
    }
    fn skip(&mut self, mut count: u64) -> Result<()> {
        let mut scratch = [0u8; 8192];
        while count > 0 {
            let chunk = (count as usize).min(scratch.len());
            self.read_exact_bytes(&mut scratch[..chunk])?;
            count -= chunk as u64;
        }
        Ok(())
    }
    fn read_cstr(&mut self, max_len: usize) -> Result<String> {
        let mut bytes = Vec::with_capacity(64);
        let mut one = [0u8; 1];
        loop {
            self.read_exact_bytes(&mut one)?;
            if one[0] == 0 {
                break;
            }
            require(bytes.len() < max_len, INVALID_DOTNET40)?;
            bytes.push(one[0]);
        }
        String::from_utf8(bytes).map_err(|_| Error::Invalid(INVALID_DOTNET40))
    }
}

fn le_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}
fn le_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// Stream-extract `_003_mscoree_dll_amd64` and `_003_mscoree_dll_x86` from an
/// uncompressed (`typeCompress == 0`) Microsoft Cabinet (`netfx_Core.mzz`).
pub(crate) fn extract_mscoree_from_cab(reader: &mut dyn Read) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut input = CountingReader::new(reader);
    let mut header = [0u8; 36];
    input.read_exact_bytes(&mut header)?;
    require(&header[0..4] == b"MSCF", INVALID_DOTNET40)?;
    let coff_files = u64::from(le_u32(&header, 16));
    let folder_count = usize::from(le_u16(&header, 26));
    let file_count = usize::from(le_u16(&header, 28));
    let flags = le_u16(&header, 30);
    require(
        folder_count > 0 && folder_count <= 4096 && file_count > 0 && file_count <= 16384,
        INVALID_DOTNET40,
    )?;
    // Reject split-cabinet flags (prev/next cabinet).
    require(flags & 0x0003 == 0, INVALID_DOTNET40)?;
    let (cb_cf_folder, cb_cf_data) = if flags & 0x0004 != 0 {
        let mut reserve = [0u8; 4];
        input.read_exact_bytes(&mut reserve)?;
        let cb_cf_header = u64::from(le_u16(&reserve, 0));
        input.skip(cb_cf_header)?;
        (u64::from(reserve[2]), u64::from(reserve[3]))
    } else {
        (0, 0)
    };
    let mut folders = Vec::with_capacity(folder_count);
    for _ in 0..folder_count {
        let mut entry = [0u8; 8];
        input.read_exact_bytes(&mut entry)?;
        if cb_cf_folder > 0 {
            input.skip(cb_cf_folder)?;
        }
        folders.push((
            u64::from(le_u32(&entry, 0)),
            le_u16(&entry, 4),
            le_u16(&entry, 6),
        ));
    }
    require(input.pos <= coff_files, INVALID_DOTNET40)?;
    input.skip(coff_files - input.pos)?;

    struct Target {
        folder: usize,
        start: u64,
        size: usize,
        out: Vec<u8>,
    }
    let mut x64: Option<Target> = None;
    let mut x86: Option<Target> = None;
    for _ in 0..file_count {
        let mut entry = [0u8; 16];
        input.read_exact_bytes(&mut entry)?;
        let size = le_u32(&entry, 0);
        let folder_offset = u64::from(le_u32(&entry, 4));
        let folder_index = usize::from(le_u16(&entry, 8));
        let name = input.read_cstr(256)?;
        if name == MSCOREE_X64_MEMBER || name == MSCOREE_X86_MEMBER {
            require(
                size > 0 && size <= MAX_MSCOREE_BYTES && folder_index < folders.len(),
                INVALID_DOTNET40,
            )?;
            let target = Target {
                folder: folder_index,
                start: folder_offset,
                size: size as usize,
                out: Vec::with_capacity(size as usize),
            };
            if name == MSCOREE_X64_MEMBER {
                require(x64.is_none(), INVALID_DOTNET40)?;
                x64 = Some(target);
            } else {
                require(x86.is_none(), INVALID_DOTNET40)?;
                x86 = Some(target);
            }
        }
    }
    let (mut x64, mut x86) = match (x64, x86) {
        (Some(x64), Some(x86)) => (x64, x86),
        _ => return Err(Error::Invalid(INVALID_DOTNET40)),
    };
    require(x64.folder == x86.folder, INVALID_DOTNET40)?;
    let (folder_start, block_count, compress) = folders[x64.folder];
    require(compress == 0 && input.pos <= folder_start, INVALID_DOTNET40)?;
    input.skip(folder_start - input.pos)?;

    let mut uoffset = 0u64;
    let mut block_buf = Vec::new();
    for _ in 0..block_count {
        let mut hdr = [0u8; 8];
        input.read_exact_bytes(&mut hdr)?;
        let cb_data = usize::from(le_u16(&hdr, 4));
        let cb_uncomp = usize::from(le_u16(&hdr, 6));
        require(cb_data == cb_uncomp, INVALID_DOTNET40)?;
        if cb_cf_data > 0 {
            input.skip(cb_cf_data)?;
        }
        block_buf.resize(cb_data, 0);
        input.read_exact_bytes(&mut block_buf)?;
        let block_end = uoffset
            .checked_add(cb_uncomp as u64)
            .ok_or(Error::Invalid(INVALID_DOTNET40))?;
        for target in [&mut x64, &mut x86] {
            let target_end = target.start + target.size as u64;
            let copy_start = target.start.max(uoffset);
            let copy_end = target_end.min(block_end);
            if copy_start < copy_end {
                let lo = (copy_start - uoffset) as usize;
                let hi = (copy_end - uoffset) as usize;
                target.out.extend_from_slice(&block_buf[lo..hi]);
            }
        }
        uoffset = block_end;
        if x64.out.len() == x64.size && x86.out.len() == x86.size {
            break;
        }
    }
    require(
        x64.out.len() == x64.size && x86.out.len() == x86.size,
        INVALID_DOTNET40,
    )?;
    Ok((x64.out, x86.out))
}

/// Extract Microsoft's verified x64 and x86 `mscoree.dll` binaries from the
/// pinned `dotNetFx40_Full_x86_x64.exe` package without invoking external tools.
pub fn extract_mscoree_from_dotnet40(package: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut file = files::open_at(rustix::fs::CWD, package, false, false)?;
    let total_len = file.metadata()?.len();
    require(
        total_len > SEVEN_Z_SIGNATURE.len() as u64 && total_len <= MAX_DOTNET40_BYTES,
        INVALID_DOTNET40,
    )?;
    let mut hasher = Sha256::new();
    let mut stub = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if stub.len() < MAX_SFX_STUB_BYTES {
            let take = (MAX_SFX_STUB_BYTES - stub.len()).min(n);
            stub.extend_from_slice(&buf[..take]);
        }
    }
    require(
        hex::encode(hasher.finalize()) == PACKAGES[0].2,
        INVALID_DOTNET40,
    )?;
    let offset = stub
        .windows(SEVEN_Z_SIGNATURE.len())
        .position(|w| w == SEVEN_Z_SIGNATURE)
        .ok_or(Error::Invalid(INVALID_DOTNET40))? as u64;
    let source = OffsetReader::new(file, offset, total_len - offset)?;
    let mut reader = ArchiveReader::new(source, Password::empty())
        .map_err(|_| Error::Invalid(INVALID_DOTNET40))?;
    reader.set_thread_count(2);
    let mut extracted: Option<(Vec<u8>, Vec<u8>)> = None;
    let mut extraction_error: Option<Error> = None;
    let _ = reader.for_each_entries(|entry, input| {
        if extracted.is_some() {
            return Ok(false);
        }
        if entry.name.eq_ignore_ascii_case("netfx_Core.mzz") {
            match extract_mscoree_from_cab(input) {
                Ok(pair) => {
                    extracted = Some(pair);
                    return Ok(false);
                }
                Err(error) => {
                    extraction_error = Some(error);
                    return Ok(false);
                }
            }
        }
        if entry.has_stream && entry.size > 0 && io::copy(input, &mut io::sink()).is_err() {
            extraction_error = Some(Error::Invalid(INVALID_DOTNET40));
            return Ok(false);
        }
        Ok(true)
    });
    if let Some(error) = extraction_error {
        return Err(error);
    }
    let (x64, x86) = extracted.ok_or(Error::Invalid(INVALID_DOTNET40))?;
    require(
        files::sha256(&x64) == MSCOREE_X64_SHA256
            && files::sha256(&x86) == MSCOREE_X86_SHA256
            && framework::is_native_pe_header(&x64, framework::PE_MACHINE_AMD64)
            && framework::is_native_pe_header(&x86, framework::PE_MACHINE_I386),
        INVALID_DOTNET40,
    )?;
    Ok((x64, x86))
}

fn write_loader_dll(prefix: &Path, folder: &str, bytes: &[u8]) -> Result<()> {
    let dir = framework::windows_file_path(prefix, &["drive_c", "windows", folder])?;
    let mut matches = Vec::new();
    for (count, entry) in fs::read_dir(&dir)?.enumerate() {
        require(count < 4096, ".NET-Verzeichnis enthält zu viele Dateien.")?;
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("mscoree.dll"))
        {
            matches.push(entry.path());
        }
    }
    require(matches.len() <= 1, ".NET-Datei fehlt oder ist mehrdeutig.")?;
    let target = matches.pop().unwrap_or_else(|| dir.join("mscoree.dll"));
    files::atomic(&target, bytes)?;
    fs::set_permissions(&target, fs::Permissions::from_mode(0o644))?;
    Ok(())
}

/// Install verified native Microsoft `mscoree.dll` binaries into `system32`
/// (x64) and `syswow64` (x86) so `mscoree=native,builtin` loads Microsoft's
/// .NET Framework CLR instead of falling back to Wine Mono.
pub fn install_native_mscoree(prefix: &Path, package: &Path) -> Result<()> {
    let (x64, x86) = extract_mscoree_from_dotnet40(package)?;
    write_loader_dll(prefix, "system32", &x64)?;
    write_loader_dll(prefix, "syswow64", &x86)?;
    Ok(())
}

fn probe(wine: &mut impl SetupWine) -> Result<bool> {
    if !framework::status(wine.prefix()).ready || !framework::native_loader_ready(wine.prefix()) {
        return Ok(false);
    }
    for architecture in ["Framework", "Framework64"] {
        let Ok(compiler) = framework::framework_path(wine.prefix(), architecture, "csc.exe") else {
            return Ok(false);
        };
        match wine.run(
            &[
                compiler.to_string_lossy().into_owned(),
                "/nologo".into(),
                "/help".into(),
            ],
            false,
            Duration::from_secs(120),
        ) {
            Ok(()) => {}
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(_) => return Ok(false),
        }
    }
    Ok(true)
}
fn restart(wine: &mut impl SetupWine) -> Result<()> {
    wine.run(
        &["wineboot".into(), "-r".into()],
        false,
        Duration::from_secs(180),
    )?;
    wine.stop()
}
fn newer(wine: &impl SetupWine) -> bool {
    let state = framework::status(wine.prefix());
    [state.x86, state.x64]
        .iter()
        .any(|v| v.release >= 533320 && v.clr)
}
fn installer(wine: &mut impl SetupWine, package: &Path, args: &[&str]) -> Result<()> {
    let mut command = vec![package.to_string_lossy().into_owned()];
    command.extend(args.iter().map(|v| (*v).into()));
    wine.run(&command, true, Duration::from_secs(1800))
}
fn install40(wine: &mut impl SetupWine, package: &Path, first_version: &str) -> Result<()> {
    windows(wine, first_version)?;
    installer(wine, package, &["/q", "/c:install.exe /q /norestart"])?;
    restart(wine)
}
const NEWER: &str =
    "A newer .NET Framework is installed; the pinned 4.8 package cannot repair it safely.";
pub fn prepare(
    wine: &mut impl SetupWine,
    obtain: impl FnMut(&str, &str, &str) -> Result<PathBuf>,
    progress: impl FnMut(&str),
) -> Result<()> {
    prepare_with_version(wine, obtain, progress, "winxp")
}
pub fn prepare_with_version<W, F, P>(
    wine: &mut W,
    mut obtain: F,
    mut progress: P,
    first_version: &str,
) -> Result<()>
where
    W: SetupWine,
    F: FnMut(&str, &str, &str) -> Result<PathBuf>,
    P: FnMut(&str),
{
    require(
        ["winxp", "win7"].contains(&first_version),
        "Invalid .NET preparation version.",
    )?;
    let mut cached_pkg40: Option<PathBuf> = None;
    let ensure_native_loader = |wine: &mut W,
                                obtain: &mut F,
                                progress: &mut P,
                                cached: &mut Option<PathBuf>|
     -> Result<()> {
        if !framework::status(wine.prefix()).ready || framework::native_loader_ready(wine.prefix())
        {
            return Ok(());
        }
        let pkg40 = match cached {
            Some(path) => path.clone(),
            None => {
                let (name, url, hash) = PACKAGES[0];
                progress("Downloading Microsoft .NET Framework 4.0 …");
                let path = obtain(name, url, hash)?;
                *cached = Some(path.clone());
                path
            }
        };
        progress("Restoring Microsoft .NET loader (mscoree.dll) …");
        install_native_mscoree(wine.prefix(), &pkg40)
    };
    if framework::status(wine.prefix()).ready {
        ensure_native_loader(wine, &mut obtain, &mut progress, &mut cached_pkg40)?;
        settings(wine)?;
    }
    if probe(wine)? {
        progress("Microsoft .NET Framework 4.8 is already installed.");
        return Ok(());
    }
    progress("Checking and completing pending Microsoft .NET setup …");
    // A failed CLR probe can leave an unreachable staging wineserver behind.
    // Stop/wait before asking Wine to reboot through that same connection.
    wine.stop()?;
    restart(wine)?;
    if framework::status(wine.prefix()).ready {
        ensure_native_loader(wine, &mut obtain, &mut progress, &mut cached_pkg40)?;
        settings(wine)?;
    }
    if probe(wine)? {
        progress("Microsoft .NET Framework 4.8 is ready.");
        return Ok(());
    }
    let mut removed = false;
    for line in wine.list()?.lines() {
        if let Some((guid, title)) = line.split_once('|')
            && title.starts_with("Wine Mono")
            && guid.len() == 38
            && guid.starts_with('{')
            && guid.ends_with('}')
            && uuid::Uuid::parse_str(&guid[1..37]).is_ok()
        {
            wine.run(
                &[
                    "uninstaller".into(),
                    "--silent".into(),
                    "--remove".into(),
                    guid.into(),
                ],
                false,
                Duration::from_secs(1800),
            )?;
            removed = true;
        }
    }
    if removed {
        wine.stop()?;
    }
    require(!newer(wine), NEWER)?;
    let mut packages = Vec::new();
    for (index, (name, url, hash)) in PACKAGES.into_iter().enumerate() {
        if index == 0
            && let Some(path) = cached_pkg40.take()
        {
            packages.push(path);
            continue;
        }
        progress(if name.starts_with("dotNet") {
            "Downloading Microsoft .NET Framework 4.0 …"
        } else {
            "Downloading Microsoft .NET Framework 4.8 …"
        });
        packages.push(obtain(name, url, hash)?);
    }
    progress("Installing Microsoft .NET Framework. This can take several minutes …");
    let result = (|| {
        let initial = framework::status(wine.prefix());
        if !initial.x86.clr && !initial.x64.clr {
            install40(wine, &packages[0], first_version)?;
        }
        settings(wine)?;
        windows(wine, "win7")?;
        for attempt in 0..2 {
            let state = framework::status(wine.prefix());
            let repair = state.x86.release >= 528040 || state.x64.release >= 528040;
            if attempt > 0 || repair {
                progress("Repairing Microsoft .NET Framework 4.8 automatically …");
            }
            let attempt_result = (|| {
                if attempt > 0 {
                    require(!newer(wine), NEWER)?;
                    progress(
                        "Reinstalling Microsoft .NET in the copied profile to complete the repair …",
                    );
                    if repair {
                        installer(wine, &packages[1], &["/uninstall", "/q", "/norestart"])?;
                        restart(wine)?;
                    }
                    install40(wine, &packages[0], first_version)?;
                    settings(wine)?;
                    windows(wine, "win7")?;
                }
                installer(
                    wine,
                    &packages[1],
                    if repair && attempt == 0 {
                        &["/repair", "/q", "/norestart"]
                    } else {
                        &["/q", "/norestart"]
                    },
                )
            })();
            if matches!(attempt_result, Err(Error::Cancelled)) {
                return Err(Error::Cancelled);
            }
            if attempt_result.is_err() {
                wine.stop()?;
            }
            settings(wine)?;
            restart(wine)?;
            if framework::status(wine.prefix()).ready
                && !framework::native_loader_ready(wine.prefix())
            {
                progress("Restoring Microsoft .NET loader (mscoree.dll) …");
                install_native_mscoree(wine.prefix(), &packages[0])?;
            }
            if probe(wine)? {
                progress(
                    "Microsoft .NET Framework 4.8 was verified for 32-bit and 64-bit applications.",
                );
                return Ok(());
            }
        }
        Err(Error::Invalid(
            "Microsoft .NET Framework 4.8 could not be repaired automatically. The original profile is unchanged. See the private Fenix setup log.",
        ))
    })();
    // Cancellation must still flush and stop the owned staging server. The real
    // Wine adapter ignores cancellation only for cleanup, not installation.
    let reset = windows(wine, "win10");
    let stopped = wine.stop();
    result.and(reset).and(stopped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_uncompressed_cab(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut payload = Vec::new();
        let mut entries = Vec::new();
        for &(name, data) in files {
            entries.push((name, payload.len() as u32, data.len() as u32));
            payload.extend_from_slice(data);
        }
        // Split payload into 64-byte CFDATA blocks to exercise multi-block boundaries.
        let mut cfdata = Vec::new();
        let mut block_count = 0u16;
        for chunk in payload.chunks(64) {
            cfdata.extend_from_slice(&0u32.to_le_bytes());
            cfdata.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            cfdata.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
            cfdata.extend_from_slice(chunk);
            block_count += 1;
        }
        let mut cffiles = Vec::new();
        for (name, offset, size) in entries {
            cffiles.extend_from_slice(&size.to_le_bytes());
            cffiles.extend_from_slice(&offset.to_le_bytes());
            cffiles.extend_from_slice(&0u16.to_le_bytes());
            cffiles.extend_from_slice(&0u16.to_le_bytes());
            cffiles.extend_from_slice(&0u16.to_le_bytes());
            cffiles.extend_from_slice(&0u16.to_le_bytes());
            cffiles.extend_from_slice(name.as_bytes());
            cffiles.push(0);
        }
        let reserve_header = [0u8; 20];
        let coff_files = (36 + 4 + reserve_header.len() + 8) as u32;
        let coff_cab_start = coff_files + cffiles.len() as u32;
        let cb_cabinet = coff_cab_start + cfdata.len() as u32;
        let mut cab = Vec::new();
        cab.extend_from_slice(b"MSCF");
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&cb_cabinet.to_le_bytes());
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&coff_files.to_le_bytes());
        cab.extend_from_slice(&0u32.to_le_bytes());
        cab.extend_from_slice(&[3, 1]);
        cab.extend_from_slice(&1u16.to_le_bytes());
        cab.extend_from_slice(&(files.len() as u16).to_le_bytes());
        cab.extend_from_slice(&0x0004u16.to_le_bytes());
        cab.extend_from_slice(&0u16.to_le_bytes());
        cab.extend_from_slice(&0u16.to_le_bytes());
        cab.extend_from_slice(&(reserve_header.len() as u16).to_le_bytes());
        cab.extend_from_slice(&[0u8, 0u8]);
        cab.extend_from_slice(&reserve_header);
        cab.extend_from_slice(&coff_cab_start.to_le_bytes());
        cab.extend_from_slice(&block_count.to_le_bytes());
        cab.extend_from_slice(&0u16.to_le_bytes());
        cab.extend_from_slice(&cffiles);
        cab.extend_from_slice(&cfdata);
        cab
    }

    #[test]
    fn cab_extractor_reads_both_mscoree_members_across_blocks() {
        let prefix_blob = vec![0xAAu8; 100];
        let x64_blob: Vec<u8> = (0..180u8).collect();
        let x86_blob: Vec<u8> = (0..140u8).rev().collect();
        let suffix_blob = vec![0x55u8; 200];
        let cab = synthetic_uncompressed_cab(&[
            ("_001_other", &prefix_blob),
            (MSCOREE_X64_MEMBER, &x64_blob),
            (MSCOREE_X86_MEMBER, &x86_blob),
            ("_004_after", &suffix_blob),
        ]);
        let mut cursor = io::Cursor::new(cab);
        let (x64, x86) = extract_mscoree_from_cab(&mut cursor).expect("extract");
        assert_eq!(x64, x64_blob);
        assert_eq!(x86, x86_blob);
    }

    #[test]
    fn cab_extractor_rejects_compressed_or_incomplete_cabinets() {
        let mut cab = synthetic_uncompressed_cab(&[
            (MSCOREE_X64_MEMBER, b"x64"),
            (MSCOREE_X86_MEMBER, b"x86"),
        ]);
        // Set typeCompress = 1 (MSZIP) in CFFOLDER at offset 36 + 4 + 20 + 6 = 66
        cab[66] = 1;
        let mut cursor = io::Cursor::new(cab);
        assert!(extract_mscoree_from_cab(&mut cursor).is_err());
    }
}
