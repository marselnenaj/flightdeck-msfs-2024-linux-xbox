// SPDX-License-Identifier: MIT
//! Managed persistent shader cache directories and bounded size limits for MSFS.
use crate::{Error, Result, error::require, files, runtime};
use std::{collections::BTreeMap, path::Path};

pub const SETTINGS: &str = "private/shader-cache.json";
pub const DEFAULT_LIMIT_GIB: f64 = 16.0;
pub const MIN_LIMIT_GIB: f64 = 0.25;
pub const MAX_LIMIT_GIB: f64 = 1024.0;

const SUBDIRS: [&str; 5] = ["mesa", "nvidia", "dxvk", "vkd3d", "steam"];

fn valid_limit(value: f64) -> Option<f64> {
    (value.is_finite() && (MIN_LIMIT_GIB..=MAX_LIMIT_GIB).contains(&value)).then_some(value)
}

/// Resolve the configured shader-cache budget in GiB.
///
/// Precedence:
/// 1. `FLIGHTDECK_SHADER_CACHE_GIB` environment override (`0` / `off` disables managed cache).
/// 2. `private/shader-cache.json` (`{"schema": 1, "limit_gib": 16.0}`).
/// 3. `DEFAULT_LIMIT_GIB` (`16.0` GiB).
pub fn limit_gib(root: &Path, env: &BTreeMap<String, String>) -> Result<Option<f64>> {
    if let Some(raw) = env.get("FLIGHTDECK_SHADER_CACHE_GIB") {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("off")
            || trimmed.eq_ignore_ascii_case("false")
            || trimmed == "0"
        {
            return Ok(None);
        }
        if !trimmed.is_empty() {
            let parsed =
                trimmed
                    .parse::<f64>()
                    .ok()
                    .and_then(valid_limit)
                    .ok_or(Error::Invalid(
                        "FLIGHTDECK_SHADER_CACHE_GIB must be between 0.25 and 1024 GiB (or 0/off).",
                    ))?;
            return Ok(Some(parsed));
        }
    }
    let path = root.join(SETTINGS);
    if !files::exists(&path) {
        return Ok(Some(DEFAULT_LIMIT_GIB));
    }
    let value = runtime::value(&path)?;
    let gib = value["limit_gib"].as_f64().and_then(valid_limit);
    require(
        value["schema"] == 1 && gib.is_some(),
        "Invalid shader cache settings.",
    )?;
    Ok(gib)
}

pub fn mesa_max_size(gib: f64) -> String {
    let mib = (gib * 1024.0).round().max(1.0) as u64;
    if mib.is_multiple_of(1024) {
        format!("{}G", mib / 1024)
    } else {
        format!("{mib}M")
    }
}

pub fn nvidia_max_bytes(gib: f64) -> String {
    let mib = (gib * 1024.0).round().max(1.0) as u64;
    mib.saturating_mul(1024 * 1024).to_string()
}

fn set_if_unset(env: &mut BTreeMap<String, String>, key: &str, value: String) {
    if env.get(key).is_none_or(|v| v.trim().is_empty()) {
        env.insert(key.into(), value);
    }
}

/// Ensure private shader-cache directories exist under `<root>/local/shader-cache`
/// and populate unset Mesa, NVIDIA, DXVK, VKD3D-Proton and Steam shader-cache
/// environment variables without overwriting explicit user overrides.
pub fn apply(root: &Path, env: &mut BTreeMap<String, String>) -> Result<Option<f64>> {
    let Some(gib) = limit_gib(root, env)? else {
        return Ok(None);
    };
    let base = root.join("local/shader-cache");
    files::private_dir(&base)?;
    for sub in SUBDIRS {
        files::private_dir(&base.join(sub))?;
    }
    set_if_unset(
        env,
        "MESA_SHADER_CACHE_DIR",
        base.join("mesa").to_string_lossy().into_owned(),
    );
    set_if_unset(env, "MESA_SHADER_CACHE_MAX_SIZE", mesa_max_size(gib));
    set_if_unset(env, "__GL_SHADER_DISK_CACHE", "1".into());
    set_if_unset(env, "__GL_SHADER_DISK_CACHE_SKIP_CLEANUP", "1".into());
    set_if_unset(
        env,
        "__GL_SHADER_DISK_CACHE_PATH",
        base.join("nvidia").to_string_lossy().into_owned(),
    );
    set_if_unset(env, "__GL_SHADER_DISK_CACHE_SIZE", nvidia_max_bytes(gib));
    set_if_unset(
        env,
        "DXVK_STATE_CACHE_PATH",
        base.join("dxvk").to_string_lossy().into_owned(),
    );
    set_if_unset(
        env,
        "VKD3D_SHADER_CACHE_PATH",
        base.join("vkd3d").to_string_lossy().into_owned(),
    );
    set_if_unset(
        env,
        "STEAM_COMPAT_SHADER_PATH",
        base.join("steam").to_string_lossy().into_owned(),
    );
    Ok(Some(gib))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_whole_and_fractional_limits() {
        assert_eq!(mesa_max_size(16.0), "16G");
        assert_eq!(mesa_max_size(0.5), "512M");
        assert_eq!(mesa_max_size(0.25), "256M");
        assert_eq!(
            nvidia_max_bytes(16.0),
            (16_u64 * 1024 * 1024 * 1024).to_string()
        );
        assert_eq!(nvidia_max_bytes(0.5), (512_u64 * 1024 * 1024).to_string());
    }

    #[test]
    fn creates_private_directories_and_preserves_user_overrides() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        files::private_dir(&root.join("private")).unwrap();
        let mut env = BTreeMap::from([
            ("MESA_SHADER_CACHE_MAX_SIZE".into(), "32G".into()),
            ("DXVK_STATE_CACHE_PATH".into(), "/custom/dxvk".into()),
            ("__GL_SHADER_DISK_CACHE_PATH".into(), "".into()),
        ]);
        let limit = apply(root, &mut env).unwrap();
        assert_eq!(limit, Some(DEFAULT_LIMIT_GIB));
        assert_eq!(env["MESA_SHADER_CACHE_MAX_SIZE"], "32G");
        assert_eq!(env["DXVK_STATE_CACHE_PATH"], "/custom/dxvk");
        assert_eq!(
            env["MESA_SHADER_CACHE_DIR"],
            root.join("local/shader-cache/mesa").to_string_lossy()
        );
        assert_eq!(env["__GL_SHADER_DISK_CACHE"], "1");
        assert_eq!(
            env["__GL_SHADER_DISK_CACHE_PATH"],
            root.join("local/shader-cache/nvidia").to_string_lossy()
        );
        assert_eq!(
            env["__GL_SHADER_DISK_CACHE_SIZE"],
            (16_u64 * 1024 * 1024 * 1024).to_string()
        );
        assert_eq!(
            env["VKD3D_SHADER_CACHE_PATH"],
            root.join("local/shader-cache/vkd3d").to_string_lossy()
        );
        assert_eq!(
            env["STEAM_COMPAT_SHADER_PATH"],
            root.join("local/shader-cache/steam").to_string_lossy()
        );
        for sub in SUBDIRS {
            assert!(root.join("local/shader-cache").join(sub).is_dir());
        }
    }

    #[test]
    fn honors_settings_file_env_override_and_opt_out() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        files::private_dir(&root.join("private")).unwrap();
        files::atomic_json(
            &root.join(SETTINGS),
            &json!({"schema": 1, "limit_gib": 24.0}),
        )
        .unwrap();
        let mut env = BTreeMap::new();
        assert_eq!(apply(root, &mut env).unwrap(), Some(24.0));
        assert_eq!(env["MESA_SHADER_CACHE_MAX_SIZE"], "24G");

        let mut overridden = BTreeMap::from([("FLIGHTDECK_SHADER_CACHE_GIB".into(), "0.5".into())]);
        assert_eq!(apply(root, &mut overridden).unwrap(), Some(0.5));
        assert_eq!(overridden["MESA_SHADER_CACHE_MAX_SIZE"], "512M");

        let mut disabled = BTreeMap::from([("FLIGHTDECK_SHADER_CACHE_GIB".into(), "off".into())]);
        assert_eq!(apply(root, &mut disabled).unwrap(), None);
        assert!(!disabled.contains_key("MESA_SHADER_CACHE_DIR"));

        let mut invalid = BTreeMap::from([("FLIGHTDECK_SHADER_CACHE_GIB".into(), "2048".into())]);
        assert!(apply(root, &mut invalid).is_err());
    }

    #[test]
    fn rejects_symlinked_shader_cache_directory() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("runtime");
        let outside = temp.path().join("outside");
        files::private_dir(&root.join("local")).unwrap();
        files::private_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("local/shader-cache")).unwrap();
        let mut env = BTreeMap::new();
        assert!(apply(&root, &mut env).is_err());
    }
}
