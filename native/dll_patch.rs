// SPDX-License-Identifier: MIT
//! Replace one exact vendor DLL with its pinned, prebuilt compatibility build.
use crate::{Error, Result, error::require, files, resources, transaction as tx};
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::AtomicBool};

pub struct DllPatch {
    pub file: &'static str,
    /// The embedded asset, and its path below `build/` in a source checkout.
    pub asset: &'static str,
    pub original: &'static str,
    pub patched: &'static str,
    pub bytes: usize,
    pub missing_payload: &'static str,
    pub invalid_payload: &'static str,
    pub unsupported: &'static str,
    pub damaged_backup: &'static str,
    pub changed: &'static str,
}

/// An embedded payload the caller still has to verify against its pin.
pub(crate) fn payload_bytes(asset: &str, missing: &'static str) -> Result<Vec<u8>> {
    if let Some(bytes) = resources::asset(asset) {
        return Ok(bytes.to_vec());
    }
    // Developer builds may use the maintainer's generated, equally pinned payload.
    let root = resources::source_root().ok_or(Error::Invalid(missing))?;
    files::read(&root.join("build").join(asset), 256 * 1024)
}

impl DllPatch {
    pub fn state(&self, path: &Path) -> &'static str {
        match tx::digest(path).as_deref() {
            Ok(hash) if hash == self.patched => "ready",
            Ok(hash) if hash == self.original => "required",
            Ok(_) => "unsupported",
            Err(_) => "missing",
        }
    }
    pub fn verified_payload(&self, bytes: &[u8]) -> bool {
        bytes.len() == self.bytes
            && files::sha256(bytes) == self.patched
            && bytes.starts_with(b"MZ")
    }
    pub fn payload_status(&self) -> Value {
        let bytes = resources::asset(self.asset);
        json!({"schema":1,"bundled":bytes.is_some_and(|b| self.verified_payload(b)),"sha256":bytes.map(files::sha256),"expected_sha256":self.patched})
    }
    pub fn payload(&self) -> Result<Vec<u8>> {
        let bytes = payload_bytes(self.asset, self.missing_payload)?;
        require(self.verified_payload(&bytes), self.invalid_payload)?;
        Ok(bytes)
    }
    pub fn apply(&self, directory: &Path, backup_root: &Path, cancel: &AtomicBool) -> Result<()> {
        let path = directory.join(self.file);
        if self.state(&path) == "ready" {
            return Ok(());
        }
        require(self.state(&path) == "required", self.unsupported)?;
        let bytes = self.payload()?;
        tx::interrupted(cancel)?;
        files::private_dir(backup_root)?;
        let stem = self.file.trim_end_matches(".dll");
        let backup = backup_root.join(format!("{stem}-{}.dll", self.original));
        if files::exists(&backup) {
            require(tx::digest(&backup)? == self.original, self.damaged_backup)?;
        } else {
            tx::copy(
                tx::owned_file(directory, &path)?,
                &backup,
                Some(self.original),
                cancel,
            )?;
        }
        require(tx::digest(&path)? == self.original, self.changed)?;
        files::atomic(&path, &bytes)
    }
}
