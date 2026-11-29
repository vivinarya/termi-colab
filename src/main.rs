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
    build_upload_args, run_colab_command,
};
use colab_tui::colab::tunnel::{TunnelManager, TunnelSpec};
use colab_tui::colab::{ColabRunner, RealColabRunner, build_exec_file_args};
use colab_tui::config::{AppConfig, resolve_colab_binary};
use colab_tui::security::init_redacting_tracing;
use colab_tui::ui;
use colab_tui::watchdog::{ActiveSessionTracker, install_panic_stop_hook};

#[derive(Clone)]
struct WorkerCtx {
    runner: Arc<RealColabRunner>,
    tunnels: Arc<Mutex<TunnelManager>>,
    colab_bin: PathBuf,
    tracker: ActiveSessionTracker,
    allowed_https_hosts: Vec<String>,
    tx: mpsc::UnboundedSender<AppEvent>,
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
                     OPTIONS:\n  -h, --help       Print help information\n  -V, --version    Print version\n\n\
                     CONFIG SEARCH ORDER:\n  1. ./colab-tui.toml\n  2. ~/.config/colab-tui/config.toml\n  3. %APPDATA%\\colab-tui\\config.toml (Windows)",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(());
            }
            _ => {}
        }
    }

    init_redacting_tracing();
    let cfg = AppConfig::load_default()?;
    let colab_bin = resolve_colab_binary(cfg.colab_bin.as_deref());
    let tracker = ActiveSessionTracker::default();
    install_panic_stop_hook(colab_bin.clone(), tracker.clone());

    let rt = tokio::runtime::Runtime::new()?;
    let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
    let runner = Arc::new(RealColabRunner::new(colab_bin.clone()));
    let tunnels = Arc::new(Mutex::new(TunnelManager::new()));
    let ctx = WorkerCtx {
        runner: runner.clone(),
        tunnels: tunnels.clone(),
        colab_bin: colab_bin.clone(),
        tracker: tracker.clone(),
        allowed_https_hosts: cfg.allowed_https_hosts.clone(),
        tx,
    };

    let mut state = AppState::with_splash(cfg);
    let splash_started = Instant::now();
    spawn_command(rt.handle(), AppCommand::RefreshTelemetry, &ctx);

    let res: std::io::Result<()> = ratatui::run(|terminal| {
        let mut last_poll = Instant::now();
        loop {
            while let Ok(ev) = rx.try_recv() {
                state.apply_event(ev, Instant::now());
            }

            if state.show_splash && splash_started.elapsed() >= Duration::from_millis(2500) {
                state.show_splash = false;
            }

            let now = Instant::now();
            if let Some(session) = state.watchdog.should_shutdown(now).map(str::to_owned) {
                state.push_log(&format!("Idle watchdog expired; stopping '{session}'..."));
                state.should_quit = true;
                spawn_command(rt.handle(), AppCommand::CloseAllTunnels, &ctx);
                spawn_command(rt.handle(), AppCommand::StopSession { session }, &ctx);
            }

            if last_poll.elapsed() >= Duration::from_secs(15) {
                last_poll = Instant::now();
                spawn_command(rt.handle(), AppCommand::RefreshTelemetry, &ctx);
            }

            terminal.draw(|frame| ui::render(frame, &state))?;
            if state.should_quit {
                break Ok(());
            }

            if event::poll(Duration::from_millis(100))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                let cmds = if key.code == KeyCode::Char('c')
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                {
                    state.trigger_quit()
                } else {
                    state.handle_key(key, Instant::now())
                };

                for cmd in cmds {
                    match cmd {
                        AppCommand::OpenInteractiveSsh { session } => {
                            run_interactive_ssh(terminal, &colab_bin, &session, &mut state);
                        }
                        AppCommand::GoogleAuthLogin => {
                            run_interactive_oauth(terminal, &colab_bin, &mut state);
                            spawn_command(rt.handle(), AppCommand::RefreshTelemetry, &ctx);
                        }
                        other => spawn_command(rt.handle(), other, &ctx),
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

fn spawn_command(handle: &tokio::runtime::Handle, cmd: AppCommand, ctx: &WorkerCtx) {
    let WorkerCtx {
        runner,
        tunnels,
        colab_bin,
        tracker,
        allowed_https_hosts,
        tx,
    } = ctx.clone();
    handle.spawn(async move {
        match cmd {
            AppCommand::RefreshTelemetry => {
                if let Ok(u) = runner.usage().await {
                    let _ = tx.send(AppEvent::UsageUpdated(u));
                }
                if let Ok(s) = runner.sessions().await {
                    let _ = tx.send(AppEvent::SessionsUpdated(s));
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
                let name = format!(
                    "colab-{}",
                    gpu.as_colab_flag().unwrap_or("cpu").to_lowercase()
                );
                match runner.new_session(&name, gpu, high_mem).await {
                    Ok(_) => {
                        tracker.set(Some(name.clone()));
                        let _ = tx.send(AppEvent::SessionProvisioned(name));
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
                        let _ = tx.send(AppEvent::TunnelsUpdated(mgr.active_ports()));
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
            AppCommand::MountDrive { session } => match build_drivemount_args(&session, None) {
                Ok(args) => match run_colab_command(&colab_bin, args).await {
                    Ok(out) => {
                        let _ = tx.send(AppEvent::LogLine(out.stdout));
                    }
                    Err(e) => {
                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                    }
                },
                Err(e) => {
                    let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                }
            },
            AppCommand::RunScript { session, path } => {
                let res = if path.ends_with(".sh") {
                    build_remote_bash_args(&session, &path)
                } else {
                    build_exec_file_args(&session, Path::new(&path))
                };
                match res {
                    Ok(args) => match run_colab_command(&colab_bin, args).await {
                        Ok(out) => {
                            let _ = tx.send(AppEvent::LogLine(out.stdout));
                        }
                        Err(e) => {
                            let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                        }
                    },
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
                        let _ = tx.send(AppEvent::LogLine(out.stdout));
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
                        let _ = tx.send(AppEvent::LogLine(out.stdout));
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
                let session = format!("wf-{}", manifest.id);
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

                        if manifest.mount_drive
                            && let Ok(args) = build_drivemount_args(&session, None)
                        {
                            let _ = run_colab_command(&colab_bin, args).await;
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
                                    "python3".to_owned(),
                                    manifest.remote_script.clone(),
                                ];
                                ssh_args.extend(wf_args);
                                match run_colab_command(&colab_bin, ssh_args).await {
                                    Ok(out) => {
                                        for line in out.stdout.lines() {
                                            if let Some(ev) =
                                                colab_tui::workflows::progress::parse_progress_line(
                                                    line,
                                                )
                                            {
                                                let _ = tx.send(AppEvent::WorkflowProgress(ev));
                                            }
                                            let _ = tx.send(AppEvent::LogLine(line.to_owned()));
                                        }
                                    }
                                    Err(e) => {
                                        let _ = tx.send(AppEvent::ErrorMessage(e.to_string()));
                                    }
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
                if let Err(e) = colab_tui::assistant::sse::stream_chat_completion(
                    &endpoint_url,
                    &allowed_https_hosts,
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
                    .args(["tool", "install", "google-colab-cli"])
                    .kill_on_drop(true)
                    .output()
                    .await;
                match output {
                    Ok(out) if out.status.success() => {
                        let _ = tx.send(AppEvent::LogLine(
                            "Installed google-colab-cli via uv. Press [l] to sign in.".to_owned(),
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
                            "Saved preferences to {}",
                            path.display()
                        )));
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
