// SPDX-License-Identifier: MIT
//! HTTP/UI snapshot, file picker and background operation entry points for Fenix.
use super::{
    app::{RendererChoice, configure_with, readouts, windows_app},
    *,
};
pub fn snapshot(app: &Launcher) -> Value {
    let (root, busy, owned, closing, job, update_status, candidate, can_check_updates) = {
        let mut s = app.lock();
        Launcher::poll(&mut s);
        (
            s.runtime.clone(),
            s.active.is_some() || Launcher::external(&s),
            s.process.is_some(),
            s.closing,
            s.jobs
                .get("fenix")
                .cloned()
                .filter(|j| {
                    j["runtime_path"].as_str() == s.runtime.as_ref().and_then(|p| p.to_str())
                })
                .unwrap_or(Value::Null),
            s.fenix_updates.status.clone(),
            s.fenix_updates.candidate.clone(),
            !s.closing && s.fenix_updates.worker.is_none(),
        )
    };
    let mut value = json!({"state":"unavailable","version":bundle::manifest(None).ok().map(|v|v["version"].clone()),"configured":false,"installed":false,"fenix_installed":false,"can_restore":false,"can_retry":false,"manager_installed":false,"idle":false,"message":"Zuerst MSFS 2024 in Flightdeck einrichten.","job":job,"last_attempt":null,"runtime_path":root,"busy":busy||owned,"fenix_running":false,"can_stop":false,"can_change":false,"project":"https://github.com/marselnenaj/fenix-a320-linux-patch"});
    value["patch_update"] = update_status;
    value["can_check_updates"] = json!(can_check_updates);
    if !candidate.is_null() {
        value["version"] = candidate["bundle"]["version"].clone();
    }
    if let Some(root) = root {
        // Jobs are intentionally transient. Keep only the selected runtime's
        // validated, structured evidence visible after a service restart too.
        value["last_attempt"] = crate::fenix_diagnostics::load(&root);
        // A terminal in-memory job can belong to an older invocation. Compare
        // parsed timestamps here, without making the UI parse backend dates.
        let job_time = job["completed_at"]
            .as_str()
            .or_else(|| job["started_at"].as_str())
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok());
        let attempt_time = value["last_attempt"]["completed_at"]
            .as_str()
            .or_else(|| value["last_attempt"]["started_at"].as_str())
            .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok());
        value["last_attempt_superseded"] = json!(
            job_time
                .zip(attempt_time)
                .is_some_and(|(job, attempt)| job >= attempt)
        );
        let result = (|| -> Result<()> {
            validate(&root, true)?;
            let prefix = root.join("local/msfs-prefix");
            value["fenix_installed"] =
                json!(prefix.join(setup::PROGRAM).join("Fenix.exe").is_file());
            value["manager_installed"] = json!(setup::manager(&prefix).is_ok());
            // Fenix writes this file at sign-in; persistancy.xml can follow later.
            value["settings_ready"] = json!(
                value["fenix_installed"] == true
                    && prefix.join(setup::CONFIG).join("fenixConfig.xml").is_file()
            );
            if files::exists(&root.join(MARKER)) {
                let state = runtime::value(&root.join(MARKER))?;
                value["state"] = state["state"].clone();
                value["installed"] = json!(state["state"] == "installed");
                value["configured"] = json!(state["configured"] == true);
                value["autostart"] = if state["configured"] == true {
                    json!(crate::fenix_autostart::status(
                        &prefix,
                        crate::fenix_autostart::FOLDER_2024
                    ))
                } else {
                    Value::Null
                };
                value["autostart_record"] = crate::fenix_autostart::load(&root.join("private"));
                value["readouts"] = json!(readouts(&state));
                value["readouts_preference_retained"] =
                    state["readouts_preference_retained"].clone();
                value["display_renderer"] = if state["configured"] == true {
                    json!(setup::DisplayRenderer::from_state(&state).as_str())
                } else {
                    Value::Null
                };
                value["display_renderer_override"] = state["display_renderer_override"].clone();
                value["gpu_supported"] = json!(
                    state["state"] == "installed"
                        && crate::fenix_update::installed_manifest(
                            &state,
                            state["variant"].as_str()
                        )
                        .and_then(|lock| setup::DisplayRenderer::from_manifest(&lock))
                        .is_ok_and(|renderer| renderer == setup::DisplayRenderer::Gpu)
                );
                value["can_restore"] = json!(state["migrated"] != true);
                value["can_retry"] = json!(retryable(&root, &state));
                value["installed_version"] = if state["state"] == "installed" {
                    state["version"].clone()
                } else {
                    Value::Null
                };
                let mut target = bundle::manifest(None)?;
                if !candidate.is_null()
                    && crate::fenix_update::version(string(&candidate["bundle"], "version")?)?
                        > crate::fenix_update::version(string(&target, "version")?)?
                    && (crate::fenix_update::version(string(&state, "version")?)?.1 != u32::MAX
                        || crate::fenix_update::version(string(&candidate["bundle"], "version")?)?
                            .1
                            == u32::MAX)
                {
                    target = candidate["bundle"].clone();
                }
                if crate::fenix_update::version(string(&state, "version")?)?
                    > crate::fenix_update::version(string(&target, "version")?)?
                {
                    value["version"] = state["version"].clone();
                } else {
                    value["version"] = target["version"].clone();
                }
                let target = bundle::select_variant(target, state["variant"].as_str())?;
                value["update_available"] = json!(
                    state["state"] == "installed"
                        && crate::fenix_update::version(string(&target, "version")?)?
                            > crate::fenix_update::version(string(&state, "version")?)?
                        && target["previous_releases"]
                            .get(string(&state, "version")?)
                            .is_some()
                );
            } else if root.join(crate::fenix_legacy::MARKER).exists() {
                value["state"] = json!("legacy");
                value["migration_required"] = json!(true);
                value["automatic_adoption_paused"] =
                    json!(!crate::fenix_legacy::automatic_allowed(&root));
                value["message"] = json!(
                    "The local Fenix patch is not managed yet. Flightdeck can verify and update a known installation while retaining its aircraft, settings and previous profile."
                );
            } else {
                host_check()?;
                if !owned {
                    bundle::runner_variant(&root.join("runner"), false)?;
                }
                value["state"] = json!("available");
            }
            let (idle, fenix_running, game_running) = if owned {
                (false, false, true)
            } else {
                match wine_processes::snapshot(&prefix) {
                    Ok(procs) => (
                        !procs.any(None),
                        procs.any(Some(wine_processes::FENIX)),
                        procs.any(Some(wine_processes::GAMES)),
                    ),
                    Err(_) => (false, false, false),
                }
            };
            let interactive = job["state"] == "running"
                && job["app_exited"] != true
                && ["installer", "open", "manager", "repair"]
                    .contains(&job["operation"].as_str().unwrap_or(""));
            value["idle"] = json!(idle);
            value["fenix_running"] = json!(fenix_running);
            value["can_stop"] = json!(
                (fenix_running || interactive && job["operation"] == "repair")
                    && !game_running
                    && !owned
                    && !closing
                    && job["stopping"] != true
                    && (interactive || !busy)
            );
            value["can_change"] = json!(!busy && !owned && !closing && idle);
            value["can_repair_installer"] = json!(
                value["can_change"] == true
                    && (value["installed"] == true || value["state"] == "legacy")
                    && crate::fenix_installer::installed_version(&prefix).is_ok()
            );
            if value["state"] != "legacy" {
                value["message"] = json!("");
            }
            Ok(())
        })();
        if let Err(error) = result {
            value["message"] = json!(error.to_string());
        }
    }
    value["available_version"] = value["version"].clone();
    value
}
pub fn start(app: &Arc<Launcher>, operation: &str, data: &Value) -> Result<Value> {
    require(
        [
            "install",
            "migrate",
            "configure",
            "renderer",
            "restore",
            "installer",
            "open",
            "manager",
            "repair",
            "stop",
        ]
        .contains(&operation),
        "Unbekannter Fenix-Vorgang.",
    )?;
    if operation == "stop" {
        let mut s = app.lock();
        Launcher::open(&s)?;
        if s.active.as_ref().is_some_and(|a| a.kind == "fenix")
            && s.jobs.get("fenix").is_some_and(|j| {
                j["state"] == "running"
                    && ["installer", "open", "manager", "repair"]
                        .contains(&j["operation"].as_str().unwrap_or(""))
            })
        {
            if let Some(active) = &s.active {
                if s.jobs
                    .get("fenix")
                    .is_some_and(|job| job["operation"] == "repair")
                {
                    active.cancel.store(true, Ordering::Release);
                } else {
                    active.pause.store(true, Ordering::Relaxed);
                }
            }
            let job = s
                .jobs
                .get_mut("fenix")
                .ok_or(Error::Invalid("Fenix läuft nicht."))?;
            job["stopping"] = json!(true);
            return Ok(json!({"ok":true,"job_id":job["id"]}));
        }
    }
    let choice = if operation == "renderer" {
        RendererChoice::parse(data)?
    } else {
        RendererChoice::Keep
    };
    let data = data.clone();
    let operation = operation.to_string();
    app.start_job("fenix",&operation.clone(),true,move|ctx|{
        if operation=="migrate" {
            validate(ctx.root()?,false)?;
            wine_processes::idle(&ctx.root()?.join("local/msfs-prefix"))?;
            crate::fenix_legacy::inspect(ctx.root()?,&crate::fenix_update::selected(ctx)?["bundle"])?;
        }
        if ["configure","renderer","installer","open","manager"].contains(&operation.as_str()){crate::fenix_update::ensure(ctx)?;}
        match operation.as_str(){"install"|"migrate"=>{let payload=bundle::obtain(&ctx.launcher.state_dir.join("fenix-bundles"),data["bundle_path"].as_str(),ctx)?;install(ctx,&payload)?;},"restore"=>restore(ctx)?,"configure"=>configure(ctx)?,"renderer"=>configure_with(ctx,choice)?,"stop"=>{validate(ctx.root()?,true)?;wine_processes::stop(ctx.root()?,wine_processes::FENIX)?;},_=>windows_app(ctx,&operation,&data)?,}
        Ok(json!({"state":"complete","stopping":false,"message":match operation.as_str(){"install"=>"Fenix-Patch eingerichtet. Die nächsten Schritte stehen oben.","migrate"=>"Fenix-Einrichtung übernommen und Patch aktualisiert. Der vorherige Stand bleibt wiederherstellbar.","configure"=>"Anzeigen und automatischer Fenix-Start sind eingerichtet.","renderer" if choice==RendererChoice::Cpu=>"Fenix zeichnet seine Anzeigen jetzt auf der CPU. Die Wahl bleibt bei Updates erhalten.","renderer"=>"Fenix nutzt wieder den empfohlenen Renderer.","restore"=>"Das Profil vor dem Patch wurde wiederhergestellt.","installer"=>"Installer beendet. Prüfe die nächsten Schritte oben; die Fenix-Einrichtung ist noch nicht automatisch abgeschlossen.","repair"=>"Der Fenix-Einrichtungsschritt wurde erfolgreich repariert. Öffne die Fenix-App, um die Flugzeuginstallation fortzusetzen.",_=>"Fenix wurde beendet."}}))
    })
}

pub fn pick(app: &Launcher, data: &Value) -> Result<Value> {
    let kind = string(data, "kind")?;
    require(
        ["installer", "bundle"].contains(&kind),
        "Ungültige Fenix-Dateiauswahl.",
    )?;
    {
        let s = app.lock();
        Launcher::open(&s)?;
        require(
            s.active.is_none(),
            "Bitte die laufende Einrichtung zuerst abschließen oder abbrechen.",
        )?;
    }
    let _guard = crate::setup::PICKER
        .try_lock()
        .map_err(|_| Error::Invalid("Ein Dateidialog ist bereits geöffnet."))?;
    let (name, program) = crate::setup::picker().ok_or(Error::Invalid(
        "Kein Dateidialog verfügbar. Bitte den Pfad direkt eingeben.",
    ))?;
    let mut command = Command::new(program);
    if name == "zenity" {
        command.arg("--file-selection").arg(if kind == "installer" {
            "--title=Fenix Installer"
        } else {
            "--title=Fenix Patch"
        });
        command.arg(if kind == "installer" {
            "--file-filter=Windows Installer | *.exe"
        } else {
            "--directory"
        });
    } else {
        command
            .arg(if kind == "installer" {
                "--getopenfilename"
            } else {
                "--getexistingdirectory"
            })
            .arg(files::home());
    }
    let path = crate::dialog::select(&mut command, Duration::from_secs(120))?;
    Ok(if let Some(path) = path {
        json!({"ok":true,"path":path})
    } else {
        json!({"ok":true,"cancelled":true})
    })
}
