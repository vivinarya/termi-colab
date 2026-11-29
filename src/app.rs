#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use crate::assistant::guardrails::{ApprovalGate, ProposedExternalAction, TurnBudget};
use crate::assistant::{AgentProfile, AgentWorkspaceManifest, discover_agent_workspaces};
use crate::colab::parser::{
    GpuMetrics, SessionInfo, UsageTelemetry, VmStats, detect_orphan_sessions,
};
use crate::config::{AppConfig, GpuTier, RuntimeSecrets, resolve_colab_binary};
use crate::security::redact_secrets;
use crate::watchdog::IdleWatchdog;
use crate::workflows::progress::{ProgressTracker, WorkflowProgressEvent, parse_progress_line};
use crate::workflows::{WorkflowManifest, discover_workflows};

const MAX_LOG_LINES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveView {
    #[default]
    Workstation,
    Workflows,
    Assistant,
    Metrics,
    Settings,
}

impl ActiveView {
    pub const fn next(self) -> Self {
        match self {
            Self::Workstation => Self::Workflows,
            Self::Workflows => Self::Assistant,
            Self::Assistant => Self::Metrics,
            Self::Metrics => Self::Settings,
            Self::Settings => Self::Workstation,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum InputMode {
    #[default]
    Normal,
    FilterLogs,
    RunScriptPath,
    UploadLocalPath,
    DownloadRemotePath,
    CustomTunnelPort,
    AgentPrompt,
    CreateWorkflow,
    CreateAgent,
    EditProfileName,
    EditOpenAiKey,
    EditOpenAiEndpoint,
    EditHfToken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    RefreshTelemetry {
        silent: bool,
    },
    ProvisionSession {
        gpu: GpuTier,
        high_mem: bool,
    },
    StopSession {
        session: String,
    },
    OpenInteractiveSsh {
        session: String,
    },
    KillOrphanSession {
        session: String,
    },
    ToggleTunnel {
        session: String,
        port: u16,
    },
    CloseAllTunnels,
    MountDrive {
        session: String,
    },
    RunScript {
        session: String,
        path: String,
    },
    UploadFile {
        session: String,
        local: String,
        remote: String,
    },
    DownloadFile {
        session: String,
        remote: String,
        local: String,
    },
    LaunchWorkflow {
        manifest: WorkflowManifest,
        selected_options: Vec<usize>,
    },
    SendAgentPrompt {
        endpoint_url: String,
        model: String,
        agent_id: String,
        system_prompt: String,
        user_prompt: String,
    },
    GoogleAuthLogin,
    InstallColabCli,
    SaveUserConfig(AppConfig),
    SaveOpenAiKey(Option<String>),
    SaveHfToken(Option<String>),
    CreateCustomWorkflow(WorkflowManifest),
    CreateCustomAgent {
        profile: AgentProfile,
        model: String,
        endpoint_url: String,
    },
    DeleteCustomAgent {
        agent_id: String,
    },
}

#[derive(Debug, Clone)]
pub enum AppEvent {
    UsageUpdated(UsageTelemetry),
    SessionsUpdated(Vec<SessionInfo>),
    GpuMetricsUpdated(GpuMetrics),
    VmStatsUpdated(VmStats),
    SessionProvisioned(String),
    SessionStopped(String),
    TunnelsUpdated(Vec<u16>),
    WorkflowProgress(WorkflowProgressEvent),
    WorkflowsReloaded(Vec<WorkflowManifest>),
    AgentsReloaded(Vec<AgentWorkspaceManifest>),
    AgentToken(String),
    AgentStreamDone,
    AgentProposedAction(ProposedExternalAction),
    LogLine(String),
    LogProgressLine(String),
    ErrorMessage(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkstationFocus {
    #[default]
    Gpu,
    Ports,
    Logs,
}

impl WorkstationFocus {
    pub const fn next(self) -> Self {
        match self {
            Self::Gpu => Self::Ports,
            Self::Ports => Self::Logs,
            Self::Logs => Self::Gpu,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Gpu => Self::Logs,
            Self::Ports => Self::Gpu,
            Self::Logs => Self::Ports,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub active_view: ActiveView,
    pub workstation_focus: WorkstationFocus,
    pub input_mode: InputMode,
    pub input_buffer: String,
    pub gpu_options: [GpuTier; 5],
    pub selected_gpu_idx: usize,
    pub selected_port_idx: usize,
    pub high_mem: bool,
    pub provisioning_in_flight: bool,
    pub active_session: Option<String>,
    pub usage: Option<UsageTelemetry>,
    pub baseline_cu: Option<f64>,
    pub gpu_metrics: Option<GpuMetrics>,
    pub vm_stats: Option<VmStats>,
    pub sessions: Vec<SessionInfo>,
    pub selected_session_idx: usize,
    pub active_tunnel_ports: Vec<u16>,
    pub workflows: Vec<WorkflowManifest>,
    pub selected_workflow_idx: usize,
    pub selected_option_group_idx: usize,
    pub workflow_option_indices: Vec<usize>,
    pub workflow_progress: ProgressTracker,
    pub agent_workspaces: Vec<AgentWorkspaceManifest>,
    pub selected_agent_idx: usize,
    pub agent_turn_budget: TurnBudget,
    pub agent_transcript: Vec<String>,
    pub approval_gate: ApprovalGate,
    pub selected_setting_idx: usize,
    pub colab_cli_display: String,
    pub openai_key_display: String,
    pub hf_token_display: String,
    pub show_splash: bool,
    pub show_help: bool,
    pub logs: Vec<String>,
    pub log_filter: String,
    pub log_scroll: usize,
    pub log_follow: bool,
    last_log_was_cr: bool,
    pub status_banner: String,
    pub watchdog: IdleWatchdog,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(config: AppConfig) -> Self {
        let watchdog = IdleWatchdog::new(config.idle_timeout_mins);
        let high_mem = config.high_mem;
        let selected_gpu_idx = match config.default_gpu {
            GpuTier::Cpu => 0,
            GpuTier::T4 => 1,
            GpuTier::L4 => 2,
            GpuTier::A100 => 3,
            GpuTier::G4 => 4,
        };
        let workflows = discover_workflows(&config.workspace_dirs);
        let workflow_option_indices = workflows
            .first()
            .map(WorkflowManifest::default_selected_options)
            .unwrap_or_default();
        let agent_workspaces =
            discover_agent_workspaces(&config.workspace_dirs, &config.allowed_https_hosts);
        let max_turns = agent_workspaces.first().map_or(6, |ws| ws.max_turns);
        let colab_cli_display = resolve_colab_binary(config.colab_bin.as_deref())
            .display()
            .to_string();
        let secrets = RuntimeSecrets::load_with_env();
        let openai_key_display = RuntimeSecrets::mask_secret(secrets.openai_api_key());
        let hf_token_display = RuntimeSecrets::mask_secret(secrets.hf_token());
        Self {
            config,
            active_view: ActiveView::Workstation,
            workstation_focus: WorkstationFocus::Gpu,
            input_mode: InputMode::Normal,
            input_buffer: String::new(),
            gpu_options: [
                GpuTier::Cpu,
                GpuTier::T4,
                GpuTier::L4,
                GpuTier::A100,
                GpuTier::G4,
            ],
            selected_gpu_idx,
            selected_port_idx: 0,
            high_mem,
            provisioning_in_flight: false,
            active_session: None,
            usage: None,
            baseline_cu: None,
            gpu_metrics: None,
            vm_stats: None,
            sessions: Vec::new(),
            selected_session_idx: 0,
            active_tunnel_ports: Vec::new(),
            workflows,
            selected_workflow_idx: 0,
            selected_option_group_idx: 0,
            workflow_option_indices,
            workflow_progress: ProgressTracker::default(),
            agent_workspaces,
            selected_agent_idx: 0,
            agent_turn_budget: TurnBudget::new(max_turns),
            agent_transcript: Vec::new(),
            approval_gate: ApprovalGate::Idle,
            selected_setting_idx: 0,
            colab_cli_display,
            openai_key_display,
            hf_token_display,
            show_splash: false,
            show_help: false,
            logs: Vec::new(),
            log_filter: String::new(),
            log_scroll: 0,
            log_follow: true,
            last_log_was_cr: false,
            status_banner: "Ready".to_owned(),
            watchdog,
            should_quit: false,
        }
    }

    pub fn with_splash(config: AppConfig) -> Self {
        let show = config.show_splash_on_start;
        let mut state = Self::new(config);
        state.show_splash = show;
        state
    }

    pub fn selected_gpu(&self) -> GpuTier {
        self.gpu_options[self.selected_gpu_idx]
    }

    pub fn all_ports(&self) -> Vec<u16> {
        let mut ports = self.config.default_port_forwards.clone();
        for &port in &self.active_tunnel_ports {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
        ports
    }

    pub fn active_session_name(&self) -> Option<&str> {
        self.active_session.as_deref()
    }

    pub fn selected_workflow(&self) -> Option<&WorkflowManifest> {
        self.workflows.get(self.selected_workflow_idx)
    }

    pub fn orphan_count(&self) -> usize {
        detect_orphan_sessions(&self.sessions, self.active_session_name()).len()
    }

    pub fn push_log(&mut self, line: &str) {
        self.last_log_was_cr = false;
        let redacted = redact_secrets(line);
        self.logs.push(redacted);
        if self.logs.len() > MAX_LOG_LINES {
            let drain = self.logs.len() - MAX_LOG_LINES;
            self.logs.drain(0..drain);
        }
    }

    pub fn push_log_progress(&mut self, line: &str) {
        let redacted = redact_secrets(line);
        if self.last_log_was_cr
            && let Some(last) = self.logs.last_mut()
        {
            *last = redacted;
        } else {
            self.logs.push(redacted);
            if self.logs.len() > MAX_LOG_LINES {
                let drain = self.logs.len() - MAX_LOG_LINES;
                self.logs.drain(0..drain);
            }
            self.last_log_was_cr = true;
        }
    }

    pub fn filtered_logs(&self) -> Vec<&str> {
        if self.log_filter.is_empty() {
            self.logs.iter().map(String::as_str).collect()
        } else {
            let needle = self.log_filter.to_ascii_lowercase();
            self.logs
                .iter()
                .filter(|line| line.to_ascii_lowercase().contains(&needle))
                .map(String::as_str)
                .collect()
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, now: Instant) -> Vec<AppCommand> {
        if key.kind != KeyEventKind::Press {
            return Vec::new();
        }
        self.watchdog.record_activity(now);
        if self.show_splash {
            self.show_splash = false;
            return match key.code {
                KeyCode::F(1)
                | KeyCode::Char('1')
                | KeyCode::F(2)
                | KeyCode::Char('2')
                | KeyCode::F(3)
                | KeyCode::Char('3')
                | KeyCode::F(4)
                | KeyCode::Char('4')
                | KeyCode::F(5)
                | KeyCode::Char('5')
                | KeyCode::Char('q') => self.handle_normal_key(key),
                _ => Vec::new(),
            };
        }
        if self.show_help {
            return match key.code {
                KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Char(' ') => {
                    self.show_help = false;
                    Vec::new()
                }
                KeyCode::Char('q') => self.trigger_quit(),
                _ => Vec::new(),
            };
        }
        if self.input_mode != InputMode::Normal {
            return self.handle_input_key(key);
        }
        self.handle_normal_key(key)
    }

    fn handle_input_key(&mut self, key: KeyEvent) -> Vec<AppCommand> {
        match key.code {
            KeyCode::Esc => {
                self.input_mode = InputMode::Normal;
                self.input_buffer.clear();
                Vec::new()
            }
            KeyCode::Backspace => {
                self.input_buffer.pop();
                Vec::new()
            }
            KeyCode::Char(c) => {
                self.input_buffer.push(c);
                Vec::new()
            }
            KeyCode::Enter => self.submit_input_buffer(),
            _ => Vec::new(),
        }
    }

    fn submit_input_buffer(&mut self) -> Vec<AppCommand> {
        let value = self.input_buffer.trim().to_owned();
        let mode = std::mem::take(&mut self.input_mode);
        self.input_buffer.clear();

        if value.is_empty()
            && !matches!(
                mode,
                InputMode::FilterLogs
                    | InputMode::EditOpenAiKey
                    | InputMode::EditOpenAiEndpoint
                    | InputMode::EditHfToken
            )
        {
            return Vec::new();
        }

        match mode {
            InputMode::Normal => Vec::new(),
            InputMode::FilterLogs => {
                self.log_filter = value;
                self.log_scroll = 0;
                Vec::new()
            }
            InputMode::RunScriptPath => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                let clean = strip_quotes(&value).to_owned();
                self.status_banner = format!("Running {clean}...");
                self.push_log(&format!("Running script '{clean}' on '{session}'..."));
                vec![AppCommand::RunScript {
                    session,
                    path: clean,
                }]
            }
            InputMode::UploadLocalPath => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                let clean = strip_quotes(&value).to_owned();
                let filename = clean
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("upload.bin");
                let remote = format!("/content/{filename}");
                self.status_banner = format!("Uploading -> {remote}...");
                self.push_log(&format!("Uploading '{clean}' -> '{remote}'..."));
                vec![AppCommand::UploadFile {
                    session,
                    local: clean,
                    remote,
                }]
            }
            InputMode::DownloadRemotePath => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                let clean = strip_quotes(&value);
                let remote = if clean.starts_with('/') {
                    clean.to_owned()
                } else {
                    format!("/content/{clean}")
                };
                let local = remote
                    .rsplit('/')
                    .next()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("download.bin")
                    .to_owned();
                self.status_banner = format!("Downloading {remote}...");
                self.push_log(&format!("Downloading '{remote}' -> '{local}'..."));
                vec![AppCommand::DownloadFile {
                    session,
                    remote,
                    local,
                }]
            }
            InputMode::CustomTunnelPort => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                match value.parse::<u16>() {
                    Ok(port) => {
                        self.status_banner = format!("Forwarding 127.0.0.1:{port}...");
                        self.push_log(&format!(
                            "Forwarding custom port 127.0.0.1:{port} -> VM:{port}..."
                        ));
                        vec![AppCommand::ToggleTunnel { session, port }]
                    }
                    Err(_) => {
                        self.status_banner = format!("Invalid port: {value}");
                        Vec::new()
                    }
                }
            }
            InputMode::AgentPrompt => {
                let Some(ws) = self.agent_workspaces.first() else {
                    return Vec::new();
                };
                let Some(agent) = ws.agents.get(self.selected_agent_idx) else {
                    return Vec::new();
                };
                if let Err(e) = self.agent_turn_budget.consume() {
                    self.status_banner = e.to_string();
                    return Vec::new();
                }
                self.agent_transcript.push(format!("[you]: {value}"));
                self.agent_transcript.push(format!("[{}]: ", agent.id));
                vec![AppCommand::SendAgentPrompt {
                    endpoint_url: self
                        .config
                        .openai_base_url
                        .clone()
                        .unwrap_or_else(|| ws.endpoint_url.clone()),
                    model: ws.model.clone(),
                    agent_id: agent.id.clone(),
                    system_prompt: agent.resolve_system_prompt(),
                    user_prompt: value,
                }]
            }
            InputMode::CreateWorkflow => self.parse_create_workflow_input(&value),
            InputMode::CreateAgent => self.parse_create_agent_input(&value),
            InputMode::EditProfileName => {
                let clean: String = value
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
                    .take(32)
                    .collect();
                let clean = clean.trim().to_owned();
                if clean.is_empty() {
                    self.status_banner =
                        "Invalid profile name (use ASCII letters, numbers, -, _, .)".to_owned();
                    return Vec::new();
                }
                self.config.profile_name = clean;
                self.status_banner = format!("Saved profile '{}'", self.config.profile_name);
                vec![AppCommand::SaveUserConfig(self.config.clone())]
            }
            InputMode::EditOpenAiKey => {
                let opt = if value.is_empty() { None } else { Some(value) };
                self.openai_key_display = RuntimeSecrets::mask_secret(opt.as_deref());
                self.status_banner = if opt.is_some() {
                    "Saved OpenAI API key to secrets.toml".to_owned()
                } else {
                    "Cleared OpenAI API key".to_owned()
                };
                vec![AppCommand::SaveOpenAiKey(opt)]
            }
            InputMode::EditHfToken => {
                let opt = if value.is_empty() { None } else { Some(value) };
                self.hf_token_display = RuntimeSecrets::mask_secret(opt.as_deref());
                self.status_banner = if opt.is_some() {
                    "Saved HuggingFace token to secrets.toml".to_owned()
                } else {
                    "Cleared HuggingFace token".to_owned()
                };
                vec![AppCommand::SaveHfToken(opt)]
            }
            InputMode::EditOpenAiEndpoint => {
                if value.is_empty() {
                    self.config.openai_base_url = None;
                    self.status_banner = "Cleared OpenAI endpoint override".to_owned();
                    return vec![AppCommand::SaveUserConfig(self.config.clone())];
                }
                match url::Url::parse(&value) {
                    Ok(parsed) if matches!(parsed.scheme(), "http" | "https") => {
                        if parsed.scheme() == "https"
                            && let Some(host) = parsed.host_str()
                        {
                            let host_l = host.to_ascii_lowercase();
                            if !self
                                .config
                                .allowed_https_hosts
                                .iter()
                                .any(|h| h.eq_ignore_ascii_case(&host_l))
                            {
                                self.config.allowed_https_hosts.push(host_l);
                            }
                        }
                        self.config.openai_base_url = Some(value);
                        self.status_banner = "Saved OpenAI endpoint override".to_owned();
                        vec![AppCommand::SaveUserConfig(self.config.clone())]
                    }
                    _ => {
                        self.status_banner =
                            "Invalid URL (expected http://... or https://...)".to_owned();
                        Vec::new()
                    }
                }
            }
        }
    }

    fn parse_create_workflow_input(&mut self, value: &str) -> Vec<AppCommand> {
        let parts: Vec<&str> = value.split('|').map(str::trim).collect();
        if parts.len() < 3 {
            self.status_banner = "Expected: id|gpu|local_script|auto_stop(y/n)".to_owned();
            return Vec::new();
        }
        let gpu = match parts[1].to_ascii_lowercase().as_str() {
            "cpu" => GpuTier::Cpu,
            "l4" => GpuTier::L4,
            "a100" => GpuTier::A100,
            "g4" => GpuTier::G4,
            _ => GpuTier::T4,
        };
        let auto_stop = parts
            .get(3)
            .is_none_or(|v| !v.eq_ignore_ascii_case("n") && !v.eq_ignore_ascii_case("false"));
        let id = parts[0].to_owned();
        let filename = std::path::Path::new(parts[2])
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workflow.py");
        vec![AppCommand::CreateCustomWorkflow(WorkflowManifest {
            id: id.clone(),
            name: id,
            description: "User custom workflow".to_owned(),
            gpu,
            high_mem: false,
            mount_drive: false,
            auto_stop_on_complete: auto_stop,
            local_script: std::path::PathBuf::from(parts[2]),
            remote_script: format!("/content/{filename}"),
            runner_args_template: Vec::new(),
            servers: Vec::new(),
            options: Vec::new(),
        })]
    }

    fn parse_create_agent_input(&mut self, value: &str) -> Vec<AppCommand> {
        let parts: Vec<&str> = value.split('|').map(str::trim).collect();
        if parts.len() < 2 {
            self.status_banner = "Expected: id|doc_path_or_prompt|approval(y/n)".to_owned();
            return Vec::new();
        }
        let id = parts[0].to_owned();
        let spec = parts[1];
        let approval = parts
            .get(2)
            .is_some_and(|v| v.eq_ignore_ascii_case("y") || v.eq_ignore_ascii_case("true"));
        let looks_like_doc = spec.ends_with(".md")
            || spec.ends_with(".txt")
            || spec.contains('/')
            || spec.contains('\\');
        let (system_prompt, prompt_doc) = if looks_like_doc {
            (String::new(), Some(std::path::PathBuf::from(spec)))
        } else {
            (spec.to_owned(), None)
        };
        let profile = AgentProfile {
            id: id.clone(),
            name: id,
            system_prompt,
            prompt_doc,
            requires_manual_approval: approval,
        };
        vec![AppCommand::CreateCustomAgent {
            profile,
            model: "Qwen/Qwen2.5-Coder-14B-Instruct-AWQ".to_owned(),
            endpoint_url: "http://127.0.0.1:8000/v1/chat/completions".to_owned(),
        }]
    }

    fn handle_normal_key(&mut self, key: KeyEvent) -> Vec<AppCommand> {
        match key.code {
            KeyCode::F(1) | KeyCode::Char('1') => {
                self.active_view = ActiveView::Workstation;
                Vec::new()
            }
            KeyCode::F(2) | KeyCode::Char('2') => {
                self.active_view = ActiveView::Workflows;
                Vec::new()
            }
            KeyCode::F(3) | KeyCode::Char('3') => {
                self.active_view = ActiveView::Assistant;
                Vec::new()
            }
            KeyCode::F(4) | KeyCode::Char('4') => {
                self.active_view = ActiveView::Metrics;
                Vec::new()
            }
            KeyCode::F(5) | KeyCode::Char('5') => {
                self.active_view = ActiveView::Settings;
                Vec::new()
            }
            KeyCode::Tab => {
                self.active_view = self.active_view.next();
                Vec::new()
            }
            KeyCode::Char('0') => {
                self.show_splash = true;
                Vec::new()
            }
            KeyCode::Char('?') => {
                self.show_help = !self.show_help;
                Vec::new()
            }
            KeyCode::Char('q') => self.trigger_quit(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_down();
                Vec::new()
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_up();
                Vec::new()
            }
            KeyCode::PageUp => {
                self.log_follow = false;
                self.log_scroll = self.log_scroll.saturating_sub(10);
                Vec::new()
            }
            KeyCode::PageDown => {
                self.log_scroll = self.log_scroll.saturating_add(10);
                Vec::new()
            }
            KeyCode::Char('g') => {
                self.log_follow = false;
                self.log_scroll = 0;
                Vec::new()
            }
            KeyCode::Char('G') => {
                self.log_follow = true;
                self.log_scroll = self.filtered_logs().len().saturating_sub(1);
                Vec::new()
            }
            KeyCode::Char('/') => {
                self.input_mode = InputMode::FilterLogs;
                self.input_buffer = self.log_filter.clone();
                Vec::new()
            }
            KeyCode::Char('r') => {
                self.workflows = discover_workflows(&self.config.workspace_dirs);
                if self.workflows.is_empty() {
                    self.selected_workflow_idx = 0;
                    self.workflow_option_indices.clear();
                } else {
                    self.selected_workflow_idx =
                        self.selected_workflow_idx.min(self.workflows.len() - 1);
                    let default_opts =
                        self.workflows[self.selected_workflow_idx].default_selected_options();
                    if self.workflow_option_indices.len() != default_opts.len() {
                        self.workflow_option_indices = default_opts;
                    }
                }
                self.agent_workspaces = discover_agent_workspaces(
                    &self.config.workspace_dirs,
                    &self.config.allowed_https_hosts,
                );
                if self.agent_workspaces.is_empty() {
                    self.selected_agent_idx = 0;
                } else {
                    self.selected_agent_idx =
                        self.selected_agent_idx.min(self.agent_workspaces.len() - 1);
                }
                self.status_banner = "Refreshing telemetry & workspaces...".to_owned();
                self.push_log("Refreshing Colab telemetry & workspaces...");
                vec![AppCommand::RefreshTelemetry { silent: false }]
            }
            _ => self.handle_view_action(key.code),
        }
    }

    fn handle_view_action(&mut self, code: KeyCode) -> Vec<AppCommand> {
        match (self.active_view, code) {
            (ActiveView::Workstation, KeyCode::Char('h')) => {
                self.high_mem = !self.high_mem;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('p')) => {
                if self.active_session.is_some() || self.provisioning_in_flight {
                    self.status_banner =
                        "Already running an instance — wait or press [x] in [F1] to stop"
                            .to_owned();
                    self.push_log(
                        "Already running an instance — wait for it to finish or press [x] in [F1] to stop it first.",
                    );
                    return Vec::new();
                }
                let gpu = self.selected_gpu();
                let high_mem = self.high_mem;
                self.provisioning_in_flight = true;
                self.status_banner = format!("Provisioning {gpu:?}...");
                self.push_log(&format!(
                    "Provisioning Colab {gpu:?} VM (high-mem: {}) — this may take 15-45s...",
                    if high_mem { "ON" } else { "OFF" }
                ));
                vec![AppCommand::ProvisionSession { gpu, high_mem }]
            }
            (ActiveView::Workstation, KeyCode::Char('x')) => {
                if let Some(session) = self.active_session.clone() {
                    self.status_banner = format!("Stopping {session}...");
                    self.push_log(&format!("Stopping session '{session}'..."));
                    vec![
                        AppCommand::CloseAllTunnels,
                        AppCommand::StopSession { session },
                    ]
                } else {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    Vec::new()
                }
            }
            (ActiveView::Workstation, KeyCode::Char('s')) => {
                if let Some(session) = self.active_session.clone() {
                    vec![AppCommand::OpenInteractiveSsh { session }]
                } else {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    Vec::new()
                }
            }
            (ActiveView::Workstation, KeyCode::Char('m')) => {
                if let Some(session) = self.active_session.clone() {
                    self.status_banner = "Mounting Google Drive...".to_owned();
                    self.push_log("Mounting Google Drive...");
                    vec![AppCommand::MountDrive { session }]
                } else {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    Vec::new()
                }
            }
            (ActiveView::Workstation, KeyCode::Char('e')) => {
                if self.active_session.is_none() {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    return Vec::new();
                }
                self.input_mode = InputMode::RunScriptPath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('u')) => {
                if self.active_session.is_none() {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    return Vec::new();
                }
                self.input_mode = InputMode::UploadLocalPath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('d')) => {
                if self.active_session.is_none() {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    return Vec::new();
                }
                self.input_mode = InputMode::DownloadRemotePath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('t')) => {
                if self.active_session.is_none() {
                    self.status_banner = "No active VM — press [p] to provision first".to_owned();
                    self.push_log("No active VM — press [p] to provision first.");
                    return Vec::new();
                }
                self.input_mode = InputMode::CustomTunnelPort;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Right | KeyCode::Char(']')) => {
                self.workstation_focus = self.workstation_focus.next();
                self.status_banner = match self.workstation_focus {
                    WorkstationFocus::Gpu => {
                        "Focus: GPU Tiers ([j/k] select, [p] provision)".to_owned()
                    }
                    WorkstationFocus::Ports => {
                        "Focus: SSH Ports ([j/k] select, [f]/[Enter] toggle)".to_owned()
                    }
                    WorkstationFocus::Logs => {
                        "Focus: Live Output ([j/k] scroll, [g/G] top/tail)".to_owned()
                    }
                };
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Left | KeyCode::Char('[')) => {
                self.workstation_focus = self.workstation_focus.prev();
                self.status_banner = match self.workstation_focus {
                    WorkstationFocus::Gpu => {
                        "Focus: GPU Tiers ([j/k] select, [p] provision)".to_owned()
                    }
                    WorkstationFocus::Ports => {
                        "Focus: SSH Ports ([j/k] select, [f]/[Enter] toggle)".to_owned()
                    }
                    WorkstationFocus::Logs => {
                        "Focus: Live Output ([j/k] scroll, [g/G] top/tail)".to_owned()
                    }
                };
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('f')) => self.toggle_selected_port(),
            (ActiveView::Workstation, KeyCode::Enter)
                if self.workstation_focus == WorkstationFocus::Ports =>
            {
                self.toggle_selected_port()
            }
            (ActiveView::Metrics, KeyCode::Char('K') | KeyCode::Char('x')) => {
                if let Some(s) = self.sessions.get(self.selected_session_idx) {
                    let name = s.name.clone();
                    self.status_banner = format!("Stopping '{name}'...");
                    self.push_log(&format!("Stopping session '{name}'..."));
                    let mut cmds = Vec::new();
                    if self.active_session.as_deref() == Some(name.as_str()) {
                        cmds.push(AppCommand::CloseAllTunnels);
                    }
                    cmds.push(AppCommand::KillOrphanSession { session: name });
                    cmds
                } else {
                    self.status_banner = "No active sessions to stop".to_owned();
                    Vec::new()
                }
            }
            (ActiveView::Workflows, KeyCode::Char('n')) => {
                if let Some(wf) = self.selected_workflow()
                    && self.selected_option_group_idx + 1 < wf.options.len()
                {
                    self.selected_option_group_idx += 1;
                }
                Vec::new()
            }
            (ActiveView::Workflows, KeyCode::Char('N')) => {
                self.selected_option_group_idx = self.selected_option_group_idx.saturating_sub(1);
                Vec::new()
            }
            (ActiveView::Workflows, KeyCode::Char('l') | KeyCode::Right) => {
                self.cycle_workflow_option(true);
                Vec::new()
            }
            (ActiveView::Workflows, KeyCode::Char('h') | KeyCode::Left) => {
                self.cycle_workflow_option(false);
                Vec::new()
            }
            (ActiveView::Workflows, KeyCode::Enter) => {
                if self.active_session.is_some() || self.provisioning_in_flight {
                    self.status_banner =
                        "Already running an instance — wait or press [x] in [F1] to stop"
                            .to_owned();
                    self.push_log(
                        "Already running an instance — wait for it to finish or press [x] in [F1] to stop it first.",
                    );
                    return Vec::new();
                }
                self.selected_workflow()
                    .cloned()
                    .map(|manifest| {
                        self.provisioning_in_flight = true;
                        self.status_banner = format!("Launching {}...", manifest.name);
                        self.push_log(&format!("Launching workflow '{}'...", manifest.name));
                        vec![AppCommand::LaunchWorkflow {
                            manifest,
                            selected_options: self.workflow_option_indices.clone(),
                        }]
                    })
                    .unwrap_or_default()
            }
            (ActiveView::Workflows, KeyCode::Char('a')) => {
                self.input_mode = InputMode::CreateWorkflow;
                Vec::new()
            }
            (ActiveView::Workflows, KeyCode::Char('x')) => self
                .active_session
                .clone()
                .map(|session| {
                    vec![
                        AppCommand::CloseAllTunnels,
                        AppCommand::StopSession { session },
                    ]
                })
                .unwrap_or_default(),
            (ActiveView::Assistant, KeyCode::Char('a')) => {
                self.input_mode = InputMode::CreateAgent;
                Vec::new()
            }
            (ActiveView::Assistant, KeyCode::Char('D')) => self
                .agent_workspaces
                .first()
                .and_then(|ws| ws.agents.get(self.selected_agent_idx))
                .map(|a| {
                    vec![AppCommand::DeleteCustomAgent {
                        agent_id: a.id.clone(),
                    }]
                })
                .unwrap_or_default(),
            (ActiveView::Assistant, KeyCode::Char('i')) => {
                self.input_mode = InputMode::AgentPrompt;
                Vec::new()
            }
            (ActiveView::Assistant, KeyCode::Char('b')) => self
                .agent_workspaces
                .first()
                .map(|ws| {
                    vec![AppCommand::ProvisionSession {
                        gpu: ws.gpu,
                        high_mem: false,
                    }]
                })
                .unwrap_or_default(),
            (ActiveView::Assistant, KeyCode::Char('y')) => {
                if let Some(action) = self.approval_gate.approve() {
                    self.agent_transcript.push(format!(
                        "[APPROVED]: {} -> {}",
                        action.target, action.summary
                    ));
                }
                Vec::new()
            }
            (ActiveView::Assistant, KeyCode::Char('n')) => {
                self.approval_gate.reject();
                self.agent_transcript
                    .push("[REJECTED]: Outgoing action cancelled.".to_owned());
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('n')) => {
                self.input_mode = InputMode::EditProfileName;
                self.input_buffer = self.config.profile_name.clone();
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Enter) if self.selected_setting_idx == 0 => {
                self.input_mode = InputMode::EditProfileName;
                self.input_buffer = self.config.profile_name.clone();
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Right | KeyCode::Char(' ')) => {
                self.cycle_setting(true);
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('h') | KeyCode::Left) => {
                self.cycle_setting(false);
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('l')) => vec![AppCommand::GoogleAuthLogin],
            (ActiveView::Settings, KeyCode::Char('i') | KeyCode::Char('I')) => {
                self.status_banner = "Installing/updating google-colab-cli via uv...".to_owned();
                self.push_log("Installing/updating google-colab-cli via uv...");
                vec![AppCommand::InstallColabCli]
            }
            (ActiveView::Settings, KeyCode::Char('a')) => {
                self.input_mode = InputMode::EditOpenAiKey;
                self.input_buffer.clear();
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('u')) => {
                self.input_mode = InputMode::EditOpenAiEndpoint;
                self.input_buffer = self.config.openai_base_url.clone().unwrap_or_default();
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('t')) => {
                self.input_mode = InputMode::EditHfToken;
                self.input_buffer.clear();
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('w') | KeyCode::Char('s')) => {
                self.status_banner = format!("Saved profile '{}'", self.config.profile_name);
                vec![AppCommand::SaveUserConfig(self.config.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn toggle_selected_port(&mut self) -> Vec<AppCommand> {
        let Some(session) = self.active_session.clone() else {
            self.status_banner = "No active VM — press [p] to provision first".to_owned();
            self.push_log("No active VM — press [p] to provision first.");
            return Vec::new();
        };
        let Some(port) = self.all_ports().get(self.selected_port_idx).copied() else {
            self.status_banner = "No port selected — press [t] for custom port".to_owned();
            return Vec::new();
        };
        self.status_banner = format!("Toggling 127.0.0.1:{port}...");
        self.push_log(&format!(
            "Toggling SSH port forward 127.0.0.1:{port} -> VM:{port}..."
        ));
        vec![AppCommand::ToggleTunnel { session, port }]
    }

    fn cycle_setting(&mut self, forward: bool) {
        const ACCENTS: [&str; 7] = [
            "#1793D1", "#7DCFFF", "#F4978E", "#F2C57C", "#73DACA", "#BB9AF7", "#F7768E",
        ];
        const TIMEOUTS: [u64; 10] = [0, 5, 10, 15, 30, 60, 120, 180, 240, 360];
        match self.selected_setting_idx {
            0 => {
                self.status_banner = "Press [n] or [Enter] to rename User Profile".to_owned();
            }
            1 => {
                let cur = ACCENTS
                    .iter()
                    .position(|a| a.eq_ignore_ascii_case(&self.config.theme_accent))
                    .unwrap_or(0);
                let next = if forward {
                    (cur + 1) % ACCENTS.len()
                } else if cur == 0 {
                    ACCENTS.len() - 1
                } else {
                    cur - 1
                };
                self.config.theme_accent = ACCENTS[next].to_owned();
            }
            2 => {
                let cur = self
                    .gpu_options
                    .iter()
                    .position(|g| *g == self.config.default_gpu)
                    .unwrap_or(1);
                let next = if forward {
                    (cur + 1) % self.gpu_options.len()
                } else if cur == 0 {
                    self.gpu_options.len() - 1
                } else {
                    cur - 1
                };
                self.config.default_gpu = self.gpu_options[next];
            }
            3 => {
                self.config.high_mem = !self.config.high_mem;
            }
            4 => {
                let cur = TIMEOUTS
                    .iter()
                    .position(|t| *t == self.config.idle_timeout_mins)
                    .unwrap_or(2);
                let next = if forward {
                    (cur + 1) % TIMEOUTS.len()
                } else if cur == 0 {
                    TIMEOUTS.len() - 1
                } else {
                    cur - 1
                };
                self.config.idle_timeout_mins = TIMEOUTS[next];
                self.watchdog
                    .set_timeout_mins(self.config.idle_timeout_mins);
            }
            _ => {
                self.config.show_splash_on_start = !self.config.show_splash_on_start;
            }
        }
    }

    fn cycle_workflow_option(&mut self, forward: bool) {
        let Some(wf) = self.workflows.get(self.selected_workflow_idx) else {
            return;
        };
        let Some(group) = wf.options.get(self.selected_option_group_idx) else {
            return;
        };
        if group.values.is_empty() {
            return;
        }
        if let Some(slot) = self
            .workflow_option_indices
            .get_mut(self.selected_option_group_idx)
        {
            if forward {
                *slot = (*slot + 1) % group.values.len();
            } else if *slot == 0 {
                *slot = group.values.len() - 1;
            } else {
                *slot -= 1;
            }
        }
    }

    fn move_down(&mut self) {
        match self.active_view {
            ActiveView::Workstation => match self.workstation_focus {
                WorkstationFocus::Gpu => {
                    if self.selected_gpu_idx + 1 < self.gpu_options.len() {
                        self.selected_gpu_idx += 1;
                    }
                }
                WorkstationFocus::Ports => {
                    let count = self.all_ports().len();
                    if self.selected_port_idx + 1 < count {
                        self.selected_port_idx += 1;
                    }
                }
                WorkstationFocus::Logs => {
                    if !self.log_follow {
                        self.log_scroll = self.log_scroll.saturating_add(1);
                    }
                }
            },
            ActiveView::Workflows if self.selected_workflow_idx + 1 < self.workflows.len() => {
                self.selected_workflow_idx += 1;
                self.selected_option_group_idx = 0;
                self.workflow_option_indices = self
                    .workflows
                    .get(self.selected_workflow_idx)
                    .map(WorkflowManifest::default_selected_options)
                    .unwrap_or_default();
            }
            ActiveView::Metrics if self.selected_session_idx + 1 < self.sessions.len() => {
                self.selected_session_idx += 1;
            }
            ActiveView::Assistant => {
                if let Some(ws) = self.agent_workspaces.first()
                    && self.selected_agent_idx + 1 < ws.agents.len()
                {
                    self.selected_agent_idx += 1;
                }
            }
            ActiveView::Settings if self.selected_setting_idx < 5 => {
                self.selected_setting_idx += 1;
            }
            _ => {}
        }
    }

    fn move_up(&mut self) {
        match self.active_view {
            ActiveView::Workstation => match self.workstation_focus {
                WorkstationFocus::Gpu => {
                    self.selected_gpu_idx = self.selected_gpu_idx.saturating_sub(1);
                }
                WorkstationFocus::Ports => {
                    self.selected_port_idx = self.selected_port_idx.saturating_sub(1);
                }
                WorkstationFocus::Logs => {
                    self.log_follow = false;
                    self.log_scroll = self.log_scroll.saturating_sub(1);
                }
            },
            ActiveView::Workflows => {
                if self.selected_workflow_idx > 0 {
                    self.selected_workflow_idx -= 1;
                    self.selected_option_group_idx = 0;
                    self.workflow_option_indices = self
                        .workflows
                        .get(self.selected_workflow_idx)
                        .map(WorkflowManifest::default_selected_options)
                        .unwrap_or_default();
                }
            }
            ActiveView::Assistant => {
                self.selected_agent_idx = self.selected_agent_idx.saturating_sub(1);
            }
            ActiveView::Metrics => {
                self.selected_session_idx = self.selected_session_idx.saturating_sub(1);
            }
            ActiveView::Settings => {
                self.selected_setting_idx = self.selected_setting_idx.saturating_sub(1);
            }
        }
    }

    pub fn trigger_quit(&mut self) -> Vec<AppCommand> {
        self.should_quit = true;
        let mut cmds = vec![AppCommand::CloseAllTunnels];
        if let Some(session) = self.active_session.clone() {
            cmds.push(AppCommand::StopSession { session });
        }
        cmds
    }

    pub fn apply_event(&mut self, event: AppEvent, now: Instant) {
        match event {
            AppEvent::UsageUpdated(usage) => {
                if self.baseline_cu.is_none() {
                    self.baseline_cu = Some(usage.balance_cu);
                }
                if self.status_banner.starts_with("Refreshing telemetry") {
                    self.status_banner = format!("Refreshed ({:.2} CU)", usage.balance_cu);
                }
                self.usage = Some(usage);
            }
            AppEvent::SessionsUpdated(sessions) => {
                if self.selected_session_idx >= sessions.len() {
                    self.selected_session_idx = sessions.len().saturating_sub(1);
                }
                self.sessions = sessions;
            }
            AppEvent::GpuMetricsUpdated(metrics) => {
                if self.active_session.is_some() {
                    self.gpu_metrics = Some(metrics);
                }
            }
            AppEvent::VmStatsUpdated(vm) => {
                if self.active_session.is_some() {
                    self.vm_stats = Some(vm);
                }
            }
            AppEvent::SessionProvisioned(session) => {
                self.provisioning_in_flight = false;
                self.active_session = Some(session.clone());
                self.watchdog.attach_session(session.clone(), now);
                self.status_banner = format!("Connected: {session}");
                self.push_log(&format!("Connected to Colab session '{session}'."));
            }
            AppEvent::SessionStopped(session) => {
                self.provisioning_in_flight = false;
                if self.active_session.as_deref() == Some(session.as_str()) {
                    self.active_session = None;
                    self.gpu_metrics = None;
                    self.vm_stats = None;
                    self.active_tunnel_ports.clear();
                    self.watchdog.detach_session();
                }
                self.sessions.retain(|s| s.name != session);
                self.selected_session_idx = self
                    .selected_session_idx
                    .min(self.sessions.len().saturating_sub(1));
                self.status_banner = format!("Stopped: {session}");
                self.push_log(&format!("Stopped Colab session '{session}'."));
            }
            AppEvent::TunnelsUpdated(ports) => {
                self.active_tunnel_ports = ports;
                let total = self.all_ports().len();
                self.selected_port_idx = self.selected_port_idx.min(total.saturating_sub(1));
            }
            AppEvent::WorkflowProgress(ev) => {
                self.watchdog.record_activity(now);
                self.workflow_progress.update(ev);
            }
            AppEvent::WorkflowsReloaded(list) => {
                self.workflows = list;
                self.selected_workflow_idx = 0;
                self.selected_option_group_idx = 0;
                self.workflow_option_indices = self
                    .workflows
                    .first()
                    .map(WorkflowManifest::default_selected_options)
                    .unwrap_or_default();
            }
            AppEvent::AgentsReloaded(list) => {
                self.agent_workspaces = list;
                self.selected_agent_idx = 0;
            }
            AppEvent::AgentToken(tok) => {
                self.watchdog.record_activity(now);
                if let Some(last) = self.agent_transcript.last_mut() {
                    last.push_str(&redact_secrets(&tok));
                } else {
                    self.agent_transcript.push(redact_secrets(&tok));
                }
            }
            AppEvent::AgentStreamDone => {
                self.watchdog.record_activity(now);
            }
            AppEvent::AgentProposedAction(action) => {
                self.watchdog.record_activity(now);
                self.approval_gate.request(action);
            }
            AppEvent::LogLine(line) => {
                self.watchdog.record_activity(now);
                if let Some(ev) = parse_progress_line(&line) {
                    self.workflow_progress.update(ev);
                }
                if self.status_banner.starts_with("Installing")
                    && line.starts_with("google-colab-cli")
                {
                    self.status_banner = line.clone();
                }
                self.push_log(&line);
            }
            AppEvent::LogProgressLine(line) => {
                self.watchdog.record_activity(now);
                self.push_log_progress(&line);
            }
            AppEvent::ErrorMessage(msg) => {
                self.provisioning_in_flight = false;
                let redacted = redact_secrets(&msg);
                self.status_banner = banner_summary(&redacted);
                self.push_log(&format!("[ERROR] {redacted}"));
            }
        }
    }
}

fn banner_summary(msg: &str) -> String {
    let mut parts = Vec::new();
    for line in msg.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let is_border = trimmed.chars().all(|c| {
            matches!(
                c,
                '+' | '-'
                    | '='
                    | '─'
                    | '┌'
                    | '┐'
                    | '└'
                    | '┘'
                    | '╭'
                    | '╮'
                    | '╰'
                    | '╯'
                    | '│'
                    | '|'
            )
        });
        if is_border {
            continue;
        }
        let cleaned = trimmed.trim_matches(|c| matches!(c, '│' | '|')).trim();
        if !cleaned.is_empty() {
            parts.push(cleaned);
        }
    }
    let joined = if parts.is_empty() {
        msg.trim().to_owned()
    } else {
        parts.join(" ")
    };
    let mut out: String = joined.chars().take(72).collect();
    if joined.chars().count() > 72 {
        out.push_str("...");
    }
    out
}

fn strip_quotes(raw: &str) -> &str {
    raw.trim().trim_matches(|c| c == '"' || c == '\'')
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn view_switching_supports_f_keys_numbers_and_tab() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.handle_key(key(KeyCode::F(4)), now);
        assert_eq!(state.active_view, ActiveView::Metrics);

        state.handle_key(key(KeyCode::Char('1')), now);
        assert_eq!(state.active_view, ActiveView::Workstation);

        state.handle_key(key(KeyCode::Tab), now);
        assert_eq!(state.active_view, ActiveView::Workflows);
    }

    #[test]
    fn vim_navigation_updates_gpu_selection_and_log_scroll() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        let initial = state.selected_gpu_idx;
        state.handle_key(key(KeyCode::Char('j')), now);
        assert_eq!(state.selected_gpu_idx, initial + 1);

        state.push_log("line 1");
        state.push_log("line 2");
        state.handle_key(key(KeyCode::Char('G')), now);
        assert_eq!(state.log_scroll, 1);
        state.handle_key(key(KeyCode::Char('g')), now);
        assert_eq!(state.log_scroll, 0);
    }

    #[test]
    fn quit_emits_cleanup_command_and_sets_should_quit() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.active_session = Some("t4-work".to_owned());
        let cmds = state.handle_key(key(KeyCode::Char('q')), now);
        assert!(state.should_quit);
        assert!(cmds.contains(&AppCommand::CloseAllTunnels));
        assert!(cmds.contains(&AppCommand::StopSession {
            session: "t4-work".to_owned()
        }));
    }

    #[test]
    fn log_push_redacts_secrets_and_caps_buffer() {
        let mut state = AppState::new(AppConfig::default());
        state.push_log("Authorization: Bearer ya29.secret_token_1234567890abcdef");
        assert!(!state.logs[0].contains("ya29.secret_token_1234567890abcdef"));
        for i in 0..1200 {
            state.push_log(&format!("entry {i}"));
        }
        assert!(state.logs.len() <= 500);
    }

    #[test]
    fn key_release_events_do_not_double_step_selection() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        let initial = state.selected_gpu_idx;
        let release = KeyEvent {
            kind: KeyEventKind::Release,
            ..key(KeyCode::Down)
        };
        state.handle_key(release, now);
        assert_eq!(state.selected_gpu_idx, initial);
    }

    #[test]
    fn settings_view_cycles_theme_and_emits_save_and_login_commands() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.handle_key(key(KeyCode::F(5)), now);
        assert_eq!(state.active_view, ActiveView::Settings);

        state.handle_key(key(KeyCode::Down), now);
        state.handle_key(key(KeyCode::Right), now);
        assert_eq!(state.config.theme_accent, "#7DCFFF");

        let save_cmds = state.handle_key(key(KeyCode::Char('w')), now);
        assert!(matches!(
            save_cmds.first(),
            Some(AppCommand::SaveUserConfig(_))
        ));

        let save_s_cmds = state.handle_key(key(KeyCode::Char('s')), now);
        assert!(matches!(
            save_s_cmds.first(),
            Some(AppCommand::SaveUserConfig(_))
        ));

        let login_cmds = state.handle_key(key(KeyCode::Char('l')), now);
        assert_eq!(login_cmds, vec![AppCommand::GoogleAuthLogin]);
    }

    #[test]
    fn settings_profile_rename_and_splash_toggle_work() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.handle_key(key(KeyCode::F(5)), now);

        state.handle_key(key(KeyCode::Char('n')), now);
        assert_eq!(state.input_mode, InputMode::EditProfileName);
        state.input_buffer = "my-lab".to_owned();
        let cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(state.config.profile_name, "my-lab");
        assert!(matches!(cmds.first(), Some(AppCommand::SaveUserConfig(_))));

        for _ in 0..5 {
            state.handle_key(key(KeyCode::Down), now);
        }
        state.handle_key(key(KeyCode::Right), now);
        assert!(!state.config.show_splash_on_start);
    }

    #[test]
    fn provision_and_refresh_keys_emit_commands_and_log_feedback() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();

        let p_cmds = state.handle_key(key(KeyCode::Char('p')), now);
        assert_eq!(
            p_cmds,
            vec![AppCommand::ProvisionSession {
                gpu: GpuTier::T4,
                high_mem: false
            }]
        );
        assert!(state.status_banner.contains("Provisioning"));
        assert!(!state.logs.is_empty());

        let r_cmds = state.handle_key(key(KeyCode::Char('r')), now);
        assert_eq!(r_cmds, vec![AppCommand::RefreshTelemetry { silent: false }]);
        assert_eq!(state.status_banner, "Refreshing telemetry & workspaces...");
        state.apply_event(
            AppEvent::UsageUpdated(UsageTelemetry {
                balance_cu: 421.43,
                usage_rate_per_hr: 0.0,
                active_assignments: 0,
            }),
            now,
        );
        assert_eq!(state.status_banner, "Refreshed (421.43 CU)");

        state.active_session = Some("colab-t4".to_owned());
        let dup_cmds = state.handle_key(key(KeyCode::Char('p')), now);
        assert!(dup_cmds.is_empty());
        assert!(state.status_banner.contains("Already running"));
    }

    #[test]
    fn create_agent_input_parses_doc_path_and_approval_flag() {
        let mut state = AppState::new(AppConfig::default());
        let cmds = state.parse_create_agent_input("reviewer|docs/reviewer.md|y");
        match cmds.first() {
            Some(AppCommand::CreateCustomAgent { profile, .. }) => {
                assert_eq!(profile.id, "reviewer");
                assert_eq!(
                    profile.prompt_doc,
                    Some(std::path::PathBuf::from("docs/reviewer.md"))
                );
                assert!(profile.requires_manual_approval);
            }
            other => panic!("expected CreateCustomAgent, got {other:?}"),
        }
    }

    #[test]
    fn splash_reopens_on_zero_key() {
        let mut state = AppState::new(AppConfig::default());
        assert!(!state.show_splash);
        let now = Instant::now();
        state.handle_key(key(KeyCode::Char('0')), now);
        assert!(state.show_splash);
    }

    #[test]
    fn metrics_view_stops_selected_session_on_x_or_shift_k_and_removes_it() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.active_view = ActiveView::Metrics;
        state.active_session = Some("colab-t4".to_owned());
        state.sessions = vec![crate::colab::parser::SessionInfo {
            name: "colab-t4".to_owned(),
            runtime_id: "gpu-t4-1".to_owned(),
            hardware: "T4".to_owned(),
            shape: "Standard".to_owned(),
            variant: "GPU".to_owned(),
            status: crate::colab::parser::KernelState::Idle,
        }];

        let x_cmds = state.handle_key(key(KeyCode::Char('x')), now);
        assert_eq!(
            x_cmds,
            vec![
                AppCommand::CloseAllTunnels,
                AppCommand::KillOrphanSession {
                    session: "colab-t4".to_owned()
                }
            ]
        );
        let k_cmds = state.handle_key(key(KeyCode::Char('K')), now);
        assert_eq!(k_cmds, x_cmds);

        state.apply_event(AppEvent::SessionStopped("colab-t4".to_owned()), now);
        assert!(state.sessions.is_empty());
        assert!(state.active_session.is_none());
    }

    #[test]
    fn workstation_port_navigation_and_file_sync_inputs_work() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.active_session = Some("colab-t4".to_owned());

        state.handle_key(key(KeyCode::Right), now);
        assert_eq!(state.workstation_focus, WorkstationFocus::Ports);
        state.handle_key(key(KeyCode::Char('j')), now);
        assert_eq!(state.selected_port_idx, 1);

        let toggle_cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(
            toggle_cmds,
            vec![AppCommand::ToggleTunnel {
                session: "colab-t4".to_owned(),
                port: 11434
            }]
        );

        state.handle_key(key(KeyCode::Char('u')), now);
        state.input_buffer = "\"C:\\data\\run.py\"".to_owned();
        let up_cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(
            up_cmds,
            vec![AppCommand::UploadFile {
                session: "colab-t4".to_owned(),
                local: "C:\\data\\run.py".to_owned(),
                remote: "/content/run.py".to_owned()
            }]
        );

        state.handle_key(key(KeyCode::Char('d')), now);
        state.input_buffer = "out.csv".to_owned();
        let dl_cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(
            dl_cmds,
            vec![AppCommand::DownloadFile {
                session: "colab-t4".to_owned(),
                remote: "/content/out.csv".to_owned(),
                local: "out.csv".to_owned()
            }]
        );
    }

    #[test]
    fn help_modal_toggles_on_question_mark_and_closes_on_esc() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        assert!(!state.show_help);

        state.handle_key(key(KeyCode::Char('?')), now);
        assert!(state.show_help);

        state.handle_key(key(KeyCode::Esc), now);
        assert!(!state.show_help);
    }

    #[test]
    fn stale_gpu_metrics_ignored_without_active_session() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        state.apply_event(
            AppEvent::GpuMetricsUpdated(crate::colab::parser::GpuMetrics {
                name: "NVIDIA L4".to_owned(),
                vram_used_mib: 0,
                vram_total_mib: 23034,
                utilization_pct: 0,
                temperature_c: 45,
                power_draw_w: None,
            }),
            now,
        );
        assert!(state.gpu_metrics.is_none());
    }

    #[test]
    fn error_message_banner_skips_rich_box_borders() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        let raw = "colab command failed (exit Some(1)):\n+------------------+\n| Backend not found |\n+------------------+";
        state.apply_event(AppEvent::ErrorMessage(raw.to_owned()), now);
        assert!(!state.status_banner.contains("+--"));
        assert!(state.status_banner.contains("Backend not found"));
    }

    #[test]
    fn settings_lowercase_i_triggers_install() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Settings;
        let cmds = state.handle_key(key(KeyCode::Char('i')), Instant::now());
        assert_eq!(cmds, vec![AppCommand::InstallColabCli]);
        assert!(state.status_banner.contains("Installing/updating"));
    }

    #[test]
    fn refresh_key_reloads_workflows_from_workspace_dirs() {
        let root = std::env::temp_dir().join("colab_tui_app_refresh_wf_test");
        let _ = std::fs::remove_dir_all(&root);
        let ws_dir = root.join("workspaces");
        std::fs::create_dir_all(&ws_dir).expect("create ws_dir");

        let cfg = AppConfig {
            workspace_dirs: vec![ws_dir.clone()],
            ..AppConfig::default()
        };
        let mut state = AppState::new(cfg);
        assert!(state.workflows.is_empty());

        let sub_dir = ws_dir.join("demo");
        std::fs::create_dir_all(&sub_dir).expect("create sub_dir");
        std::fs::write(
            sub_dir.join("workflow.toml"),
            "id = \"demo-wf\"\nname = \"Demo\"\nlocal_script = \"demo.py\"\nremote_script = \"/content/demo.py\"\n",
        )
        .expect("write workflow");

        let cmds = state.handle_key(key(KeyCode::Char('r')), Instant::now());
        assert_eq!(cmds, vec![AppCommand::RefreshTelemetry { silent: false }]);
        assert_eq!(state.workflows.len(), 1);
        assert_eq!(state.workflows[0].id, "demo-wf");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn workflow_enter_blocks_duplicate_launch_when_session_active() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Workflows;
        state.workflows = vec![crate::workflows::WorkflowManifest {
            id: "demo-wf".to_owned(),
            name: "Demo".to_owned(),
            description: String::new(),
            gpu: GpuTier::Cpu,
            high_mem: false,
            mount_drive: false,
            auto_stop_on_complete: true,
            local_script: std::path::PathBuf::from("demo.py"),
            remote_script: "/content/demo.py".to_owned(),
            runner_args_template: Vec::new(),
            servers: Vec::new(),
            options: Vec::new(),
        }];
        state.active_session = Some("wf-demo-wf".to_owned());
        let cmds = state.handle_key(key(KeyCode::Enter), Instant::now());
        assert!(cmds.is_empty());
        assert!(state.status_banner.contains("Already running an instance"));

        state.active_session = None;
        state.provisioning_in_flight = false;
        let first = state.handle_key(key(KeyCode::Enter), Instant::now());
        assert_eq!(first.len(), 1);
        assert!(state.provisioning_in_flight);
        let second = state.handle_key(key(KeyCode::Enter), Instant::now());
        assert!(second.is_empty());
        assert!(state.status_banner.contains("Already running an instance"));
    }

    #[test]
    fn settings_idle_timer_cycles_to_off_and_360_minutes() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Settings;
        state.selected_setting_idx = 4;
        let now = Instant::now();

        for _ in 0..7 {
            state.handle_key(key(KeyCode::Right), now);
        }
        assert_eq!(state.config.idle_timeout_mins, 0);
        assert_eq!(
            state.watchdog.evaluate(now),
            crate::watchdog::WatchdogStatus::Disabled
        );

        state.handle_key(key(KeyCode::Left), now);
        assert_eq!(state.config.idle_timeout_mins, 360);
    }

    #[test]
    fn workstation_logs_focus_scrolling_and_cr_progress_work() {
        let mut state = AppState::new(AppConfig::default());
        let now = Instant::now();
        assert!(state.log_follow);

        state.apply_event(AppEvent::LogProgressLine("Fetching 10%".to_owned()), now);
        state.apply_event(AppEvent::LogProgressLine("Fetching 50%".to_owned()), now);
        assert_eq!(state.logs.len(), 1);
        assert_eq!(state.logs[0], "Fetching 50%");

        state.apply_event(AppEvent::LogLine("Done line".to_owned()), now);
        assert_eq!(state.logs.len(), 2);

        state.handle_key(key(KeyCode::Right), now);
        assert_eq!(state.workstation_focus, WorkstationFocus::Ports);
        state.handle_key(key(KeyCode::Right), now);
        assert_eq!(state.workstation_focus, WorkstationFocus::Logs);

        state.handle_key(key(KeyCode::PageUp), now);
        assert!(!state.log_follow);
        state.handle_key(key(KeyCode::Char('G')), now);
        assert!(state.log_follow);
        state.handle_key(key(KeyCode::Char('g')), now);
        assert!(!state.log_follow);
        assert_eq!(state.log_scroll, 0);
    }

    #[test]
    fn settings_openai_and_hf_inputs_emit_save_commands() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Settings;
        let now = Instant::now();

        state.handle_key(key(KeyCode::Char('a')), now);
        assert_eq!(state.input_mode, InputMode::EditOpenAiKey);
        for c in "sk-test1234abcd".chars() {
            state.handle_key(key(KeyCode::Char(c)), now);
        }
        let cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(
            cmds,
            vec![AppCommand::SaveOpenAiKey(Some(
                "sk-test1234abcd".to_owned()
            ))]
        );
        assert_eq!(state.openai_key_display, "Set (••••abcd)");

        state.handle_key(key(KeyCode::Char('t')), now);
        assert_eq!(state.input_mode, InputMode::EditHfToken);
        for c in "hf_secret9999".chars() {
            state.handle_key(key(KeyCode::Char(c)), now);
        }
        let cmds = state.handle_key(key(KeyCode::Enter), now);
        assert_eq!(
            cmds,
            vec![AppCommand::SaveHfToken(Some("hf_secret9999".to_owned()))]
        );
        assert_eq!(state.hf_token_display, "Set (••••9999)");

        state.handle_key(key(KeyCode::Char('u')), now);
        assert_eq!(state.input_mode, InputMode::EditOpenAiEndpoint);
        for c in "https://api.openai.com/v1/chat/completions".chars() {
            state.handle_key(key(KeyCode::Char(c)), now);
        }
        let cmds = state.handle_key(key(KeyCode::Enter), now);
        assert!(matches!(cmds.first(), Some(AppCommand::SaveUserConfig(_))));
        assert_eq!(
            state.config.openai_base_url.as_deref(),
            Some("https://api.openai.com/v1/chat/completions")
        );
        assert!(
            state
                .config
                .allowed_https_hosts
                .contains(&"api.openai.com".to_owned())
        );
    }
}
