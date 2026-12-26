// SPDX-License-Identifier: MIT
//! Read-only .NET evidence. Repair must run in an exclusively owned staging profile.
use crate::{Error, Result, error::require, files};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct Architecture {
    pub release: u32,
    pub clr: bool,
}
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct Status {
    pub x86: Architecture,
    pub x64: Architecture,
    pub ready: bool,
}

pub const PE_MACHINE_I386: u16 = 0x014c;
pub const PE_MACHINE_AMD64: u16 = 0x8664;
const WINE_BUILTIN_MARKER: &[u8] = b"Wine builtin DLL";
const WINE_PLACEHOLDER_MARKER: &[u8] = b"Wine placeholder DLL";

pub fn windows_file_path(prefix: &Path, parts: &[&str]) -> Result<PathBuf> {
    let mut path = prefix.canonicalize()?;
    for part in parts {
        let mut matches = Vec::new();
        for (count, entry) in fs::read_dir(&path)?.enumerate() {
            require(count < 4096, ".NET-Verzeichnis enthält zu viele Dateien.")?;
            let entry = entry?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|v| v.eq_ignore_ascii_case(part))
            {
                matches.push(entry.path());
            }
        }
        require(matches.len() == 1, ".NET-Datei fehlt oder ist mehrdeutig.")?;
        path = matches.pop().ok_or(Error::Invalid(".NET-Datei fehlt."))?;
        require(
            !fs::symlink_metadata(&path)?.is_symlink(),
            ".NET-Dateipfad enthält einen symbolischen Link.",
        )?;
    }
    Ok(path)
}

pub fn framework_path(prefix: &Path, architecture: &str, name: &str) -> Result<PathBuf> {
    windows_file_path(
        prefix,
        &[
            "drive_c",
            "windows",
            "Microsoft.NET",
            architecture,
            "v4.0.30319",
            name,
        ],
    )
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

/// Verify that `header` begins a native Windows PE image for `expected_machine`
/// and does not carry Wine's builtin or placeholder DLL markers.
pub fn is_native_pe_header(header: &[u8], expected_machine: u16) -> bool {
    if header.len() < 64 || &header[0..2] != b"MZ" {
        return false;
    }
    let e_lfanew =
        u32::from_le_bytes([header[0x3c], header[0x3d], header[0x3e], header[0x3f]]) as usize;
    if !(64..=4096).contains(&e_lfanew) || e_lfanew + 6 > header.len() {
        return false;
    }
    if &header[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return false;
    }
    let machine = u16::from_le_bytes([header[e_lfanew + 4], header[e_lfanew + 5]]);
    if machine != expected_machine {
        return false;
    }
    let stub = &header[64..e_lfanew];
    !contains_bytes(stub, WINE_BUILTIN_MARKER) && !contains_bytes(stub, WINE_PLACEHOLDER_MARKER)
}

pub fn is_native_pe_dll(path: &Path, expected_machine: u16) -> Result<bool> {
    use std::io::Read;
    let mut file = files::open_at(rustix::fs::CWD, path, false, false)?;
    let len = file.metadata()?.len();
    if !(128..=16 * 1024 * 1024).contains(&len) {
        return Ok(false);
    }
    let mut header = vec![0u8; (len as usize).min(4096)];
    file.read_exact(&mut header)?;
    Ok(is_native_pe_header(&header, expected_machine))
}

/// Check whether `system32/mscoree.dll` (x64) and `syswow64/mscoree.dll` (x86)
/// are native Windows PE DLLs rather than Wine builtin/placeholder stubs.
pub fn loader_status(prefix: &Path) -> (bool, bool) {
    let check = |folder, machine| -> bool {
        windows_file_path(prefix, &["drive_c", "windows", folder, "mscoree.dll"])
            .and_then(|path| is_native_pe_dll(&path, machine))
            .unwrap_or(false)
    };
    (
        check("system32", PE_MACHINE_AMD64),
        check("syswow64", PE_MACHINE_I386),
    )
}

pub fn native_loader_ready(prefix: &Path) -> bool {
    let (x64, x86) = loader_status(prefix);
    x64 && x86
}
pub fn releases(text: &str) -> (u32, u32) {
    let keys = [
        r"software\\microsoft\\net framework setup\\ndp\\v4\\full",
        r"software\\wow6432node\\microsoft\\net framework setup\\ndp\\v4\\full",
    ];
    let mut sections: BTreeMap<&str, Vec<Vec<String>>> = BTreeMap::new();
    let mut current = None;
    for line in text.lines() {
        if let Some(header) = line.strip_prefix('[') {
            let key = header
                .split_once(']')
                .map(|(key, _)| key.to_ascii_lowercase());
            current = keys.iter().copied().find(|k| key.as_deref() == Some(*k));
            if let Some(key) = current {
                sections.entry(key).or_default().push(Vec::new());
            }
        } else if line.to_ascii_lowercase().starts_with("\"release\"=")
            && let Some(values) = current
                .and_then(|key| sections.get_mut(key))
                .and_then(|v| v.last_mut())
        {
            values.push(line.to_ascii_lowercase());
        }
    }
    let release = |key| -> u32 {
        let Some(sections) = sections.get(key) else {
            return 0;
        };
        if sections.len() != 1 || sections[0].len() != 1 {
            return 0;
        }
        let Some(value) = sections[0][0].strip_prefix("\"release\"=dword:") else {
            return 0;
        };
        let value = value.trim_end();
        if value.is_empty() || value.len() > 8 || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
            return 0;
        }
        u32::from_str_radix(value, 16).unwrap_or(0)
    };
    (release(keys[0]), release(keys[1]))
}
type RegStamp = (u64, u64, u64, i64, i64, i64, i64);
type ReleaseCache = BTreeMap<PathBuf, (RegStamp, (u32, u32))>;
static RELEASE_CACHE: OnceLock<Mutex<ReleaseCache>> = OnceLock::new();

fn cached_releases(system_reg: &Path) -> (u32, u32) {
    let Ok(meta) = fs::symlink_metadata(system_reg) else {
        return (0, 0);
    };
    if meta.is_symlink() || !meta.is_file() {
        return (0, 0);
    }
    let stamp: RegStamp = (
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    );
    let key = system_reg
        .canonicalize()
        .unwrap_or_else(|_| system_reg.to_path_buf());
    if let Ok(cache) = RELEASE_CACHE.get_or_init(Default::default).lock()
        && let Some((saved, parsed)) = cache.get(&key)
        && *saved == stamp
    {
        return *parsed;
    }
    // Never cache transient I/O errors as (0, 0), or a busy write would poison
    // .NET readiness until system.reg is modified again.
    let Ok(data) = files::read(system_reg, 64 * 1024 * 1024) else {
        return (0, 0);
    };
    let parsed = releases(&String::from_utf8_lossy(&data));
    if let Ok(mut cache) = RELEASE_CACHE.get_or_init(Default::default).lock() {
        if cache.len() >= 16 {
            cache.clear();
        }
        cache.insert(key, (stamp, parsed));
    }
    parsed
}

pub fn status(prefix: &Path) -> Status {
    let (x64, x86) = cached_releases(&prefix.join("system.reg"));
    let clr = |architecture| -> bool {
        use std::io::Read;
        let result = (|| -> Result<bool> {
            let path = framework_path(prefix, architecture, "clr.dll")?;
            let mut file = files::open_at(rustix::fs::CWD, &path, false, false)?;
            require(
                file.metadata()?.len() <= 128 * 1024 * 1024,
                ".NET-Datei ist zu groß.",
            )?;
            let mut magic = [0; 2];
            file.read_exact(&mut magic)?;
            Ok(magic == *b"MZ")
        })();
        result.unwrap_or(false)
    };
    let x64 = Architecture {
        release: x64,
        clr: clr("Framework64"),
    };
    let x86 = Architecture {
        release: x86,
        clr: clr("Framework"),
    };
    let ready = [&x64, &x86].iter().all(|a| a.release >= 528040 && a.clr);
    Status { x86, x64, ready }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registry_views_case_and_duplicates() {
        let one = "[SOFTWARE\\\\Microsoft\\\\NET Framework Setup\\\\NDP\\\\v4\\\\Full] 123\n\"Release\"=dword:00080eb1\n";
        let two = one.replace("SOFTWARE\\\\", "Software\\\\Wow6432Node\\\\");
        assert_eq!(releases(&format!("{one}{two}")), (528049, 528049));
        assert_eq!(releases(&format!("{one}{one}{two}")), (0, 528049));
        assert_eq!(
            releases(&one.replace("dword:00080eb1", "\"528049\"")),
            (0, 0)
        );
        assert_eq!(releases(&one.replace("Full]", "Full\\\\1033]")), (0, 0));
    }

    fn pe_fixture(machine: u16, marker: Option<&[u8]>) -> Vec<u8> {
        let mut bytes = vec![0u8; 256];
        bytes[0..2].copy_from_slice(b"MZ");
        let lfanew = 128u32;
        bytes[0x3c..0x40].copy_from_slice(&lfanew.to_le_bytes());
        if let Some(marker) = marker {
            bytes[64..64 + marker.len()].copy_from_slice(marker);
        }
        bytes[128..132].copy_from_slice(b"PE\0\0");
        bytes[132..134].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    #[test]
    fn native_loader_rejects_wine_builtins_placeholders_wrong_arch_and_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let sys32 = dir.path().join("drive_c/Windows/System32");
        let wow64 = dir.path().join("drive_c/Windows/SysWOW64");
        fs::create_dir_all(&sys32).expect("sys32");
        fs::create_dir_all(&wow64).expect("wow64");

        // Missing files -> not ready
        assert!(!native_loader_ready(dir.path()));

        // Valid native PE DLLs (case-insensitive names) -> ready
        fs::write(
            sys32.join("MSCOREE.DLL"),
            pe_fixture(PE_MACHINE_AMD64, None),
        )
        .expect("x64");
        fs::write(wow64.join("mscoree.dll"), pe_fixture(PE_MACHINE_I386, None)).expect("x86");
        assert!(native_loader_ready(dir.path()));

        // Wine builtin marker in system32 -> rejected
        fs::write(
            sys32.join("MSCOREE.DLL"),
            pe_fixture(PE_MACHINE_AMD64, Some(WINE_BUILTIN_MARKER)),
        )
        .expect("builtin");
        assert_eq!(loader_status(dir.path()), (false, true));
        assert!(!native_loader_ready(dir.path()));

        // Wine placeholder marker in syswow64 -> rejected
        fs::write(
            sys32.join("MSCOREE.DLL"),
            pe_fixture(PE_MACHINE_AMD64, None),
        )
        .expect("x64");
        fs::write(
            wow64.join("mscoree.dll"),
            pe_fixture(PE_MACHINE_I386, Some(WINE_PLACEHOLDER_MARKER)),
        )
        .expect("placeholder");
        assert_eq!(loader_status(dir.path()), (true, false));

        // Swapped architecture -> rejected
        fs::write(
            wow64.join("mscoree.dll"),
            pe_fixture(PE_MACHINE_AMD64, None),
        )
        .expect("wrong");
        assert_eq!(loader_status(dir.path()), (true, false));

        // Symlink -> rejected
        let external = dir.path().join("external.dll");
        fs::write(&external, pe_fixture(PE_MACHINE_I386, None)).expect("external");
        fs::remove_file(wow64.join("mscoree.dll")).expect("rm");
        std::os::unix::fs::symlink(&external, wow64.join("mscoree.dll")).expect("symlink");
        assert_eq!(loader_status(dir.path()), (true, false));
    }

    #[test]
    fn release_cache_invalidates_when_system_reg_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let reg = dir.path().join("system.reg");
        assert_eq!(cached_releases(&reg), (0, 0));
        let v1 = "[SOFTWARE\\\\Microsoft\\\\NET Framework Setup\\\\NDP\\\\v4\\\\Full] 1\n\"Release\"=dword:00080eb1\n";
        fs::write(&reg, v1).expect("v1");
        assert_eq!(cached_releases(&reg), (528049, 0));
        let v2 = format!(
            "{v1}[Software\\\\Wow6432Node\\\\Microsoft\\\\NET Framework Setup\\\\NDP\\\\v4\\\\Full] 2\n\"Release\"=dword:00080eb2\n"
        );
        fs::write(&reg, v2).expect("v2");
        assert_eq!(cached_releases(&reg), (528049, 528050));
    }
}
