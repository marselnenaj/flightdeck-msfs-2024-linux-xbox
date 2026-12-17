// SPDX-License-Identifier: MIT
//! Fenix Windows application execution and display-renderer configuration.
use super::*;
/// The display renderer a configure run saves before applying the settings.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RendererChoice {
    /// Keep the saved choice.
    Keep,
    /// The renderer the installed overlay supports.
    Auto,
    /// CPU displays, kept across updates and Proton changes.
    Cpu,
}
impl RendererChoice {
    pub(super) fn parse(data: &Value) -> Result<Self> {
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
pub(super) fn configure_with(ctx: &Context, choice: RendererChoice) -> Result<()> {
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
pub(super) fn readouts(state: &Value) -> bool {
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

pub(super) fn windows_app(ctx: &Context, operation: &str, data: &Value) -> Result<()> {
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
