// SPDX-License-Identifier: MIT
//! One pinned, prebuilt compatibility DLL; no compiler or arbitrary IL patching at runtime.
use crate::{Result, dll_patch::DllPatch};
use std::{path::Path, sync::atomic::AtomicBool};

pub const ORIGINAL: &str = "79f2bc8ddff102e6dbede84b2c211a3aea2ed675bf762fa0f02ecb65f61ee812";
pub const PATCHED: &str = "5942bf310242e880fcfafb3dfcdda86d2a9a0bc6080c962dcd82a3221c4ed9aa";
const PATCH: DllPatch = DllPatch {
    file: "HidSharp.dll",
    asset: "mobiflight/HidSharp.dll",
    original: ORIGINAL,
    patched: PATCHED,
    bytes: 238080,
    missing_payload: "Die geprüfte MobiFlight-HID-Komponente fehlt in dieser Flightdeck-Version.",
    invalid_payload: "Die MobiFlight-HID-Komponente hat eine ungültige Prüfsumme.",
    unsupported: "Diese HidSharp-Version wird vom geprüften MobiFlight-HID-Fix noch nicht unterstützt. Die DLL bleibt unverändert.",
    damaged_backup: "Die MobiFlight-HID-Sicherung ist beschädigt.",
    changed: "Die MobiFlight-Dateien wurden während der Vorbereitung verändert.",
};

pub fn state(path: &Path) -> &'static str {
    PATCH.state(path)
}
pub fn verified_payload(bytes: &[u8]) -> bool {
    PATCH.verified_payload(bytes)
}
pub fn payload_status() -> serde_json::Value {
    PATCH.payload_status()
}
pub fn payload() -> Result<Vec<u8>> {
    PATCH.payload()
}
pub fn apply(directory: &Path, backup_root: &Path, cancel: &AtomicBool) -> Result<()> {
    PATCH.apply(directory, backup_root, cancel)
}
