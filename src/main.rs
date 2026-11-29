#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use tokio::sync::{Mutex, mpsc};

use colab_tui::app::{AppCommand, AppEvent, AppState};
use colab_tui::colab::files::{
    build_download_args, build_drivemount_args, build_interactive_ssh_args, build_remote_bash_args,
    build_upload_args, run_colab_command, run_colab_command_streaming_cr,
    run_colab_command_streaming_with_env,
};
use colab_tui::colab::tunnel::{TunnelManager, TunnelSpec};
use colab_tui::colab::{
    ColabRunner, RealColabRunner, build_exec_file_args, build_new_args, unique_session_name,
};
use colab_tui::config::{AppConfig, RuntimeSecrets, resolve_colab_binary};
use colab_tui::security::init_redacting_tracing;
use colab_tui::ui;
use colab_tui::watchdog::{ActiveSessionTracker, install_panic_stop_hook};

type DriveMountReq = (String, tokio::sync::oneshot::Sender<bool>);

#[derive(Clone)]
struct WorkerCtx {
    runner: Arc<RealColabRunner>,
    tunnels: Arc<Mutex<TunnelManager>>,
    colab_bin: PathBuf,
    tracker: ActiveSessionTracker,
    allowed_https_hosts: Vec<String>,
    secrets: Arc<Mutex<RuntimeSecrets>>,
    tx: mpsc::UnboundedSender<AppEvent>,
    drive_mount_tx: mpsc::UnboundedSender<DriveMountReq>,
}

fn main() -> Result<()> {
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-V" | "--version" => {
                println!("colab-tui {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-h" | "--help" => {
                println!(
                    "colab-tui {} — Arch-style Google Colab GPU TUI\n\n\
                     USAGE:\n  colab-tui [OPTIONS]\n\n\
                     OPTIONS:\n  -h, --help       Print help information\n  -V, --version    Print version\n  --in-place       Run in the current terminal without launching Windows Terminal Acrylic\n\n\
                     CONFIG SEARCH ORDER:\n  1. ./colab-tui.toml\n  2. ~/.config/colab-tui/config.toml\n  3. %APPDATA%\\colab-tui\\config.toml (Windows)",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            _ => {}
        }
    }

    if maybe_relaunch_in_acrylic_wt() {
        return Ok(());
    }

    init_redacting_tracing();
    let cfg = AppConfig::load_default()?;
    let colab_bin = resolve_colab_binary(cfg.colab_bin.as_deref());
    let tracker = ActiveSessionTracker::default();
    install_panic_stop_hook(colab_bin.clone(), tracker.clone());

    let rt = tokio::runtime::Runtime::new()?;
    let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
    let (drive_mount_tx, mut drive_mount_rx) = mpsc::unbounded_channel::<DriveMountReq>();
    let runner = Arc::new(RealColabRunner::new(colab_bin.clone()));
    let tunnels = Arc::new(Mutex::new(TunnelManager::new()));
    let secrets = Arc::new(Mutex::new(RuntimeSecrets::load_with_env()));
    let ctx = WorkerCtx {
        runner: runner.clone(),
        tunnels: tunnels.clone(),
        colab_bin: colab_bin.clone(),
        tracker: tracker.clone(),
        allowed_https_hosts: cfg.allowed_https_hosts.clone(),
        secrets,
        tx,
        drive_mount_tx,
    };

    let mut state = AppState::with_splash(cfg);
    spawn_command(
        rt.handle(),
        AppCommand::RefreshTelemetry { silent: true },
        &ctx,
    );

    let res: std::io::Result<()> = ratatui::run(|terminal| {
        let mut last_poll = Instant::now();
        let mut last_tick = Instant::now();
        let mut dirty = true;
        loop {
            while let Ok(ev) = rx.try_recv() {
                state.apply_event(ev, Instant::now());
                dirty = true;
            }
            while let Ok((session, reply_tx)) = drive_mount_rx.try_recv() {
                let ok = run_interactive_drivemount(terminal, &colab_bin, &session, &mut state);
                let _ = reply_tx.send(ok);
                dirty = true;
            }

            let now = Instant::now();
            if state.active_session.is_some() && last_tick.elapsed() >= Duration::from_secs(1) {
                last_tick = now;
                dirty = true;
            }

            if let Some(session) = state.watchdog.should_shutdown(now).map(str::to_owned) {
                state.push_log(&format!("Idle watchdog expired; stopping '{session}'..."));
                state.should_quit = true;
                dirty = true;
                spawn_command(rt.handle(), AppCommand::CloseAllTunnels, &ctx);
                spawn_command(rt.handle(), AppCommand::StopSession { session }, &ctx);
            }

            if last_poll.elapsed() >= Duration::from_secs(15) {
                last_poll = Instant::now();
                spawn_command(
                    rt.handle(),
                    AppCommand::RefreshTelemetry { silent: true },
                    &ctx,
                );
            }

            if dirty {
                terminal.draw(|frame| ui::render(frame, &state))?;
                dirty = false;
            }
            if state.should_quit {
                break Ok(());
            }

            if event::poll(Duration::from_millis(16))? {
                loop {
                    match event::read()? {
                        Event::Key(key) if key.kind == KeyEventKind::Press => {
                            let cmds = if key.code == KeyCode::Char('c')
                                && key.modifiers.contains(KeyModifiers::CONTROL)
                            {
                                state.trigger_quit()
                            } else {
                                state.handle_key(key, Instant::now())
                            };
                            dirty = true;

                            for cmd in cmds {
                                match cmd {
                                    AppCommand::OpenInteractiveSsh { session } => {
                                        run_interactive_ssh(
                                            terminal, &colab_bin, &session, &mut state,
                                        );
                                        dirty = true;
                                    }
                                    AppCommand::GoogleAuthLogin => {
                                        run_interactive_oauth(terminal, &colab_bin, &mut state);
                                        spawn_command(
                                            rt.handle(),
                                            AppCommand::RefreshTelemetry { silent: false },
                                            &ctx,
                                        );
                                        dirty = true;
                                    }
                                    AppCommand::MountDrive { session } => {
                                        let _ = run_interactive_drivemount(
                                            terminal, &colab_bin, &session, &mut state,
                                        );
                                        dirty = true;
                                    }
                                    other => spawn_command(rt.handle(), other, &ctx),
                                }
                            }
                        }
                        Event::Resize(_, _) => {
                            dirty = true;
                        }
                        _ => {}
                    }
                    if !event::poll(Duration::ZERO)? {
                        break;
                    }
                }
            }
        }
    });

    rt.block_on(async {
        tunnels.lock().await.close_all().await;
        if let Some(session) = tracker.get() {
            let _ = runner.stop_session(&session).await;
        }
    });

    res.map_err(Into::into)
}

fn run_interactive_ssh(
    terminal: &mut ratatui::DefaultTerminal,
    colab_bin: &Path,
    session: &str,
    state: &mut AppState,
) {
    let Ok(args) = build_interactive_ssh_args(session) else {
        state.push_log("Invalid session name for SSH.");
        return;
    };

    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen);

    let status = std::process::Command::new(colab_bin)
        .args(&args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();

    let _ = execute!(std::io::stdout(), EnterAlternateScreen);
    let _ = enable_raw_mode();
    let _ = terminal.clear();

    match status {
        Ok(s) => state.push_log(&format!("Interactive SSH exited with status: {s}")),
        Err(e) => state.push_log(&format!("Interactive SSH failed: {e}")),
    }
}

fn run_interactive_oauth(
    terminal: &mut ratatui::DefaultTerminal,
    colab_bin: &Path,
    state: &mut AppState,
) {
    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen);

    let status = std::process::Command::new(colab_bin)
        .args(["usage"])
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();

    let _ = execute!(std::io::stdout(), EnterAlternateScreen);
    let _ = enable_raw_mode();
    let _ = terminal.clear();

    match status {
        Ok(s) if s.success() => state.push_log("Google Colab OAuth verified."),
        Ok(s) => state.push_log(&format!("Google OAuth exited with status: {s}")),
        Err(e) => state.push_log(&format!("Failed to launch colab OAuth: {e}")),
    }
}

fn run_interactive_drivemount(
    terminal: &mut ratatui::DefaultTerminal,
    colab_bin: &Path,
    session: &str,
    state: &mut AppState,
) -> bool {
    let Ok(args) = build_drivemount_args(session, None) else {
        state.push_log("Invalid session name for Google Drive mount.");
        state.status_banner = "Invalid session name for Drive mount".to_owned();
        return false;
    };

    let _ = disable_raw_mode();
    let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
    println!(
        "\n[termi-colab] Mounting Google Drive for '{session}'...\n\
         If a browser window opens, grant Drive access and then press Enter here to return.\n"
    );

    let status = std::process::Command::new(colab_bin)
        .args(&args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status();

    let _ = execute!(std::io::stdout(), EnterAlternateScreen);
    let _ = enable_raw_mode();
    let _ = terminal.clear();

    match status {
        Ok(s) if s.success() => {
            state.push_log(&format!(
                "Google Drive mounted at /content/drive for '{session}'."
            ));
            state.status_banner = format!("Drive mounted ({session})");
            true
        }
        Ok(s) => {
            state.push_log(&format!("[ERROR] Google Drive mount exited with {s}"));
            state.status_banner = format!("Drive mount failed ({s})");
            false
        }
        Err(e) => {
            state.push_log(&format!("[ERROR] Failed to launch colab drivemount: {e}"));
            state.status_banner = format!("Drive mount failed: {e}");
            false
        }
    }
}

fn spawn_command(handle: &tokio::runtime::Handle, cmd: AppCommand, ctx: &WorkerCtx) {
    let WorkerCtx {
        runner,
        tunnels,
        colab_bin,
        tracker,
        allowed_https_hosts,
        secrets,
        tx,
        drive_mount_tx,
    } = ctx.clone();
    handle.spawn(async move {
        match cmd {
            AppCommand::RefreshTelemetry { silent } => {
                let mut cu_summary = None;
                match runner.usage().await {
                    Ok(u) => {
                        cu_summary = Some((u.balance_cu, u.usage_rate_per_hr));
                        let _ = tx.send(AppEvent::UsageUpdated(u));
                    }
                    Err(e) if !silent => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                    Err(_) => {}
                }
                let mut sess_count = 0usize;
                match runner.sessions().await {
                    Ok(s) => {
                        sess_count = s.len();
                        let _ = tx.send(AppEvent::SessionsUpdated(s));
                    }
                    Err(e) if !silent => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                    Err(_) => {}
                }
                if !silent && let Some((bal, rate)) = cu_summary {
                    let _ = tx.send(AppEvent::LogLine(format!(
                        "Telemetry refreshed: {bal:.2} CU ({rate:.2}/hr), {sess_count} active session(s)."
                    )));
                }
                if let Some(session) = tracker.get() {
                    if let Ok(g) = runner.gpu_metrics(&session).await {
                        let _ = tx.send(AppEvent::GpuMetricsUpdated(g));
                    }
                    if let Ok(vm) = runner.vm_stats(&session).await {
                        let _ = tx.send(AppEvent::VmStatsUpdated(vm));
                    }
                }
            }
            AppCommand::ProvisionSession { gpu, high_mem } => {
                let base = format!(
                    "colab-{}",
                    gpu.as_colab_flag().unwrap_or("cpu").to_lowercase()
                );
                let name = unique_session_name(&base);
                match build_new_args(&name, gpu, high_mem) {
                    Ok(args) => {
                        let tx_line = tx.clone();
                        let tx_hb = tx.clone();
                        let hb = tokio::spawn(async move {
                            for secs in [10u64, 20, 30, 40, 50] {
                                tokio::time::sleep(Duration::from_secs(10)).await;
                                let _ = tx_hb.send(AppEvent::LogLine(format!(
                                    "Waiting on Google Colab for {gpu:?} ({secs}s)..."
                                )));
                            }
                        });
                        let fast_env = [
                            ("COLAB_CLI_REQUEST_TIMEOUT", "30"),
                            ("COLAB_CLI_ASSIGN_RETRIES", "1"),
                            ("COLAB_CLI_RETRY_BACKOFF", "5"),
                        ];
                        let prov_res = tokio::time::timeout(
                            Duration::from_secs(60),
                            run_colab_command_streaming_with_env(
                                &colab_bin,
                                args,
                                &fast_env,
                                move |line| {
                                    if !line.trim().is_empty() {
                                        let _ = tx_line.send(AppEvent::LogLine(line));
                                    }
                                },
                            ),
                        )
                        .await;
                        hb.abort();

                        match prov_res {
                            Ok(Ok(())) => {
                                tracker.set(Some(name.clone()));
                                let _ = tx.send(AppEvent::SessionProvisioned(name.clone()));
                                if let Ok(u) = runner.usage().await {
                                    let _ = tx.send(AppEvent::UsageUpdated(u));
                                }
                                if let Ok(s) = runner.sessions().await {
                                    let _ = tx.send(AppEvent::SessionsUpdated(s));
                                }
                                if let Ok(g) = runner.gpu_metrics(&name).await {
                                    let _ = tx.send(AppEvent::GpuMetricsUpdated(g));
                                }
                                if let Ok(vm) = runner.vm_stats(&name).await {
                                    let _ = tx.send(AppEvent::VmStatsUpdated(vm));
                                }
                            }
                            Ok(Err(e)) => {
                                let msg = e.to_string();
                                let lower = msg.to_ascii_lowercase();
                                let _ = tx.send(AppEvent::ErrorMessage(msg));
                                if matches!(gpu, colab_tui::config::GpuTier::G4)
                                    && (lower.contains("allocation refused")
                                        || lower.contains("precondition"))
                                {
                                    let _ = tx.send(AppEvent::LogLine(
                                        "Tip: Stop any other active browser/TUI GPU session first (check [F4] Metrics for [ORPHAN] GPUs) or retry G4 if regional capacity is full.".to_owned(),
                                    ));
                                } else if matches!(gpu, colab_tui::config::GpuTier::A100) {
                                    let _ = tx.send(AppEvent::LogLine(
                                        "Tip: A100 40GB/80GB can time out or refuse when regional Colab capacity is full; try L4 (22.5 GB) or retry off-peak.".to_owned(),
                                    ));
                                }
                            }
                            Err(_) => {
                                let _ = tx.send(AppEvent::ErrorMessage(format!(
                                    "{gpu:?} unavailable (timed out after 60s) — Google Colab currently has no free {gpu:?} capacity in your region."
                                )));
                                let _ = tx.send(AppEvent::LogLine(
                                    "Tip: Try L4 (22.5 GB) or T4 (15 GB) now, or retry A100/G4 during off-peak hours.".to_owned(),
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::StopSession { session } | AppCommand::KillOrphanSession { session } => {
                match runner.stop_session(&session).await {
                    Ok(_) => {
                        if tracker.get().as_deref() == Some(session.as_str()) {
                            tracker.set(None);
                        }
                        let _ = tx.send(AppEvent::SessionStopped(session));
                        if let Ok(u) = runner.usage().await {
                            let _ = tx.send(AppEvent::UsageUpdated(u));
                        }
                        if let Ok(s) = runner.sessions().await {
                            let _ = tx.send(AppEvent::SessionsUpdated(s));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::ToggleTunnel { session, port } => {
                let mut mgr = tunnels.lock().await;
                let res = if mgr.is_open(port) {
                    mgr.close(port).await
                } else {
                    mgr.open(
                        &colab_bin,
                        TunnelSpec {
                            session,
                            local_port: port,
                            remote_port: port,
                        },
                    )
                    .await
                };
                match res {
                    Ok(()) => {
                        let status = if mgr.is_open(port) { "OPEN" } else { "closed" };
                        let _ = tx.send(AppEvent::TunnelsUpdated(mgr.active_ports()));
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "SSH tunnel 127.0.0.1:{port} -> VM:{port} is now {status}."
                        )));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::CloseAllTunnels => {
                let mut mgr = tunnels.lock().await;
                mgr.close_all().await;
                let _ = tx.send(AppEvent::TunnelsUpdated(mgr.active_ports()));
            }
            AppCommand::MountDrive { .. } => {}
            AppCommand::RunScript { session, path } => {
                let res = if path.ends_with(".sh") {
                    build_remote_bash_args(&session, &path)
                } else {
                    build_exec_file_args(&session, Path::new(&path))
                };
                match res {
                    Ok(args) => {
                        let tx_line = tx.clone();
                        if let Err(e) = run_colab_command_streaming_cr(
                            &colab_bin,
                            args,
                            &[],
                            move |line, is_cr| {
                                let ev = if is_cr {
                                    AppEvent::LogProgressLine(line)
                                } else {
                                    AppEvent::LogLine(line)
                                };
                                let _ = tx_line.send(ev);
                            },
                        )
                        .await
                        {
                            let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::UploadFile {
                session,
                local,
                remote,
            } => match build_upload_args(&session, Path::new(&local), &remote) {
                Ok(args) => match run_colab_command(&colab_bin, args).await {
                    Ok(out) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Uploaded '{local}' -> '{remote}'."
                        )));
                        if !out.stdout.trim().is_empty() {
                            let _ = tx.send(AppEvent::LogLine(out.stdout));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                },
                Err(e) => {
                    let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                }
            },
            AppCommand::DownloadFile {
                session,
                remote,
                local,
            } => match build_download_args(&session, &remote, Path::new(&local)) {
                Ok(args) => match run_colab_command(&colab_bin, args).await {
                    Ok(out) => {
                        let dest = std::env::current_dir()
                            .map(|d| d.join(&local))
                            .unwrap_or_else(|_| PathBuf::from(&local));
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Downloaded '{remote}' -> '{}'.",
                            dest.display()
                        )));
                        if !out.stdout.trim().is_empty() {
                            let _ = tx.send(AppEvent::LogLine(out.stdout));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                },
                Err(e) => {
                    let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                }
            },
            AppCommand::LaunchWorkflow {
                manifest,
                selected_options,
            } => {
                let session = unique_session_name(&format!("wf-{}", manifest.id));
                let _ = tx.send(AppEvent::LogLine(format!(
                    "Provisioning {:?} session '{session}' for workflow '{}'...",
                    manifest.gpu, manifest.name
                )));
                match runner
                    .new_session(&session, manifest.gpu, manifest.high_mem)
                    .await
                {
                    Ok(_) => {
                        tracker.set(Some(session.clone()));
                        let _ = tx.send(AppEvent::SessionProvisioned(session.clone()));

                        if manifest.mount_drive {
                            let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
                            if drive_mount_tx.send((session.clone(), reply_tx)).is_err()
                                || reply_rx.await != Ok(true)
                            {
                                let _ = tx.send(AppEvent::ErrorMessage(
                                    "Google Drive mount failed or was cancelled; stopping workflow."
                                        .to_owned(),
                                ));
                                if manifest.auto_stop_on_complete {
                                    tunnels.lock().await.close_all().await;
                                    let _ = runner.stop_session(&session).await;
                                    tracker.set(None);
                                    let _ = tx.send(AppEvent::SessionStopped(session));
                                }
                                return;
                            }
                        }

                        if let Ok(up_args) = build_upload_args(
                            &session,
                            &manifest.local_script,
                            &manifest.remote_script,
                        ) && let Err(e) = run_colab_command(&colab_bin, up_args).await
                        {
                            let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                        }

                        let runner_args =
                            colab_tui::workflows::build_runner_args(&manifest, &selected_options);
                        match runner_args {
                            Ok(wf_args) => {
                                let mut ssh_args = vec![
                                    "ssh".to_owned(),
                                    "-s".to_owned(),
                                    session.clone(),
                                    "--".to_owned(),
                                ];
                                if let Some(hf) = secrets.lock().await.hf_token().map(str::to_owned)
                                {
                                    ssh_args.push("env".to_owned());
                                    ssh_args.push(format!("HF_TOKEN={hf}"));
                                }
                                ssh_args.push("python3".to_owned());
                                ssh_args.push(manifest.remote_script.clone());
                                ssh_args.extend(wf_args);
                                let tx_line = tx.clone();
                                if let Err(e) = run_colab_command_streaming_cr(
                                    &colab_bin,
                                    ssh_args,
                                    &[],
                                    move |line, is_cr| {
                                        if !is_cr
                                            && let Some(ev) =
                                                colab_tui::workflows::progress::parse_progress_line(
                                                    &line,
                                                )
                                        {
                                            let _ = tx_line.send(AppEvent::WorkflowProgress(ev));
                                        }
                                        let ev = if is_cr {
                                            AppEvent::LogProgressLine(line)
                                        } else {
                                            AppEvent::LogLine(line)
                                        };
                                        let _ = tx_line.send(ev);
                                    },
                                )
                                .await
                                {
                                    let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                            }
                        }

                        if manifest.auto_stop_on_complete {
                            tunnels.lock().await.close_all().await;
                            let _ = runner.stop_session(&session).await;
                            tracker.set(None);
                            let _ = tx.send(AppEvent::SessionStopped(session));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::SendAgentPrompt {
                endpoint_url,
                model,
                agent_id: _,
                system_prompt,
                user_prompt,
            } => {
                let (sse_tx, mut sse_rx) = mpsc::unbounded_channel();
                let forward_tx = tx.clone();
                tokio::spawn(async move {
                    while let Some(ev) = sse_rx.recv().await {
                        match ev {
                            colab_tui::assistant::sse::SseEvent::Token(t) => {
                                let _ = forward_tx.send(AppEvent::AgentToken(t));
                            }
                            colab_tui::assistant::sse::SseEvent::Done => {
                                let _ = forward_tx.send(AppEvent::AgentStreamDone);
                            }
                        }
                    }
                });
                let messages = vec![
                    colab_tui::assistant::sse::ChatMessage {
                        role: "system".to_owned(),
                        content: system_prompt,
                    },
                    colab_tui::assistant::sse::ChatMessage {
                        role: "user".to_owned(),
                        content: user_prompt,
                    },
                ];
                let api_key = secrets.lock().await.openai_api_key().map(str::to_owned);
                if let Err(e) = colab_tui::assistant::sse::stream_chat_completion(
                    &endpoint_url,
                    &allowed_https_hosts,
                    api_key.as_deref(),
                    &model,
                    &messages,
                    sse_tx,
                )
                .await
                {
                    let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                }
            }
            AppCommand::InstallColabCli => {
                let output = tokio::process::Command::new("uv")
                    .args(["tool", "install", "--upgrade", "google-colab-cli"])
                    .kill_on_drop(true)
                    .output()
                    .await;
                match output {
                    Ok(out) if out.status.success() => {
                        let _ = tx.send(AppEvent::LogLine(
                            "google-colab-cli installed/up to date via uv.".to_owned(),
                        ));
                    }
                    Ok(out) => {
                        let _ = tx.send(AppEvent::ErrorMessage(
                            String::from_utf8_lossy(&out.stderr).into_owned(),
                        ));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(format!("Failed to run uv: {e}")));
                    }
                }
            }
            AppCommand::SaveUserConfig(cfg) => {
                let path = AppConfig::user_config_path();
                match cfg.save_to_path(&path) {
                    Ok(()) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Saved user profile '{}' to {}",
                            cfg.profile_name,
                            path.display()
                        )));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::SaveOpenAiKey(val) => {
                let path = RuntimeSecrets::user_secrets_path();
                let mut guard = secrets.lock().await;
                guard.set_openai_api_key(val.clone());
                match guard.save_to_path(&path) {
                    Ok(()) => {
                        let msg = if val.is_some() {
                            format!("Saved OpenAI API key to {}", path.display())
                        } else {
                            format!("Cleared OpenAI API key in {}", path.display())
                        };
                        let _ = tx.send(AppEvent::LogLine(msg));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::SaveHfToken(val) => {
                let path = RuntimeSecrets::user_secrets_path();
                let mut guard = secrets.lock().await;
                guard.set_hf_token(val.clone());
                match guard.save_to_path(&path) {
                    Ok(()) => {
                        let msg = if val.is_some() {
                            format!("Saved HuggingFace token to {}", path.display())
                        } else {
                            format!("Cleared HuggingFace token in {}", path.display())
                        };
                        let _ = tx.send(AppEvent::LogLine(msg));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::CreateCustomWorkflow(manifest) => {
                let cfg = AppConfig::load_default().unwrap_or_default();
                let root = cfg.primary_workspace_dir();
                match colab_tui::workflows::save_custom_workflow(&root, &manifest) {
                    Ok(saved) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Saved workflow to {}",
                            saved.display()
                        )));
                        let reloaded =
                            colab_tui::workflows::discover_workflows(&cfg.workspace_dirs);
                        let _ = tx.send(AppEvent::WorkflowsReloaded(reloaded));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::CreateCustomAgent {
                profile,
                model,
                endpoint_url,
            } => {
                let cfg = AppConfig::load_default().unwrap_or_default();
                let root = cfg.primary_workspace_dir();
                match colab_tui::assistant::save_custom_agent(
                    &root,
                    profile,
                    &model,
                    &endpoint_url,
                    &allowed_https_hosts,
                ) {
                    Ok(saved) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Saved custom agent to {}",
                            saved.display()
                        )));
                        let reloaded = colab_tui::assistant::discover_agent_workspaces(
                            &cfg.workspace_dirs,
                            &allowed_https_hosts,
                        );
                        let _ = tx.send(AppEvent::AgentsReloaded(reloaded));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::DeleteCustomAgent { agent_id } => {
                let cfg = AppConfig::load_default().unwrap_or_default();
                let root = cfg.primary_workspace_dir();
                match colab_tui::assistant::delete_custom_agent(&root, &agent_id) {
                    Ok(true) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Deleted custom agent '{agent_id}'"
                        )));
                        let reloaded = colab_tui::assistant::discover_agent_workspaces(
                            &cfg.workspace_dirs,
                            &allowed_https_hosts,
                        );
                        let _ = tx.send(AppEvent::AgentsReloaded(reloaded));
                    }
                    Ok(false) => {
                        let _ = tx.send(AppEvent::LogLine(format!(
                            "Agent '{agent_id}' is not in custom_agents.toml"
                        )));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                }
            }
            AppCommand::OpenInteractiveSsh { .. } | AppCommand::GoogleAuthLogin => {}
        }
    });
}

#[cfg(windows)]
fn maybe_relaunch_in_acrylic_wt() -> bool {
    if std::env::args().any(|a| a == "--in-place")
        || std::env::var_os("CI").is_some()
        || std::env::var_os("TERM_PROGRAM").is_some()
    {
        return false;
    }
    let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let fragment = PathBuf::from(local_app_data)
        .join("Microsoft")
        .join("Windows Terminal")
        .join("Fragments")
        .join("colab-tui")
        .join("termi-colab.json");
    if !fragment.exists() {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    std::process::Command::new("wt.exe")
        .args(["-w", "new", "-p", "termi-colab", "--title", "termi-colab"])
        .arg(exe)
        .arg("--in-place")
        .spawn()
        .is_ok()
}

#[cfg(not(windows))]
fn maybe_relaunch_in_acrylic_wt() -> bool {
    false
}
