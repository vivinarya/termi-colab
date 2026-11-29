#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use crate::assistant::guardrails::{ApprovalGate, ProposedExternalAction, TurnBudget};
use crate::assistant::{AgentProfile, AgentWorkspaceManifest, discover_agent_workspaces};
use crate::colab::parser::{
    GpuMetrics, SessionInfo, UsageTelemetry, VmStats, detect_orphan_sessions,
};
use crate::config::{AppConfig, GpuTier, resolve_colab_binary};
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppCommand {
    RefreshTelemetry,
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
    ErrorMessage(String),
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub config: AppConfig,
    pub active_view: ActiveView,
    pub input_mode: InputMode,
    pub input_buffer: String,
    pub gpu_options: [GpuTier; 5],
    pub selected_gpu_idx: usize,
    pub high_mem: bool,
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
    pub show_splash: bool,
    pub logs: Vec<String>,
    pub log_filter: String,
    pub log_scroll: usize,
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
        Self {
            config,
            active_view: ActiveView::Workstation,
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
            high_mem,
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
            show_splash: false,
            logs: Vec::new(),
            log_filter: String::new(),
            log_scroll: 0,
            status_banner: "Ready".to_owned(),
            watchdog,
            should_quit: false,
        }
    }

    pub fn with_splash(config: AppConfig) -> Self {
        let mut state = Self::new(config);
        state.show_splash = true;
        state
    }

    pub fn selected_gpu(&self) -> GpuTier {
        self.gpu_options[self.selected_gpu_idx]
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
        let redacted = redact_secrets(line);
        self.logs.push(redacted);
        if self.logs.len() > MAX_LOG_LINES {
            let drain = self.logs.len() - MAX_LOG_LINES;
            self.logs.drain(0..drain);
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

        if value.is_empty() && mode != InputMode::FilterLogs {
            return Vec::new();
        }

        match mode {
            InputMode::Normal => Vec::new(),
            InputMode::FilterLogs => {
                self.log_filter = value;
                self.log_scroll = 0;
                Vec::new()
            }
            InputMode::RunScriptPath => self
                .active_session
                .clone()
                .map(|session| {
                    vec![AppCommand::RunScript {
                        session,
                        path: value,
                    }]
                })
                .unwrap_or_default(),
            InputMode::UploadLocalPath => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                let remote = {
                    let filename = std::path::Path::new(&value)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("upload.bin");
                    format!("/content/{filename}")
                };
                vec![AppCommand::UploadFile {
                    session,
                    local: value,
                    remote,
                }]
            }
            InputMode::DownloadRemotePath => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                let local = value
                    .rsplit('/')
                    .next()
                    .unwrap_or("download.bin")
                    .to_owned();
                vec![AppCommand::DownloadFile {
                    session,
                    remote: value,
                    local,
                }]
            }
            InputMode::CustomTunnelPort => {
                let Some(session) = self.active_session.clone() else {
                    return Vec::new();
                };
                match value.parse::<u16>() {
                    Ok(port) => vec![AppCommand::ToggleTunnel { session, port }],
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
                    endpoint_url: ws.endpoint_url.clone(),
                    model: ws.model.clone(),
                    agent_id: agent.id.clone(),
                    system_prompt: agent.resolve_system_prompt(),
                    user_prompt: value,
                }]
            }
            InputMode::CreateWorkflow => self.parse_create_workflow_input(&value),
            InputMode::CreateAgent => self.parse_create_agent_input(&value),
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
            KeyCode::Char('q') => self.trigger_quit(),
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_down();
                Vec::new()
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_up();
                Vec::new()
            }
            KeyCode::Char('g') => {
                self.log_scroll = 0;
                Vec::new()
            }
            KeyCode::Char('G') => {
                self.log_scroll = self.filtered_logs().len().saturating_sub(1);
                Vec::new()
            }
            KeyCode::Char('/') => {
                self.input_mode = InputMode::FilterLogs;
                self.input_buffer = self.log_filter.clone();
                Vec::new()
            }
            KeyCode::Char('r') => vec![AppCommand::RefreshTelemetry],
            KeyCode::Char('h') => {
                self.high_mem = !self.high_mem;
                Vec::new()
            }
            _ => self.handle_view_action(key.code),
        }
    }

    fn handle_view_action(&mut self, code: KeyCode) -> Vec<AppCommand> {
        match (self.active_view, code) {
            (ActiveView::Workstation, KeyCode::Char('p')) => vec![AppCommand::ProvisionSession {
                gpu: self.selected_gpu(),
                high_mem: self.high_mem,
            }],
            (ActiveView::Workstation, KeyCode::Char('x')) => self
                .active_session
                .clone()
                .map(|session| {
                    vec![
                        AppCommand::CloseAllTunnels,
                        AppCommand::StopSession { session },
                    ]
                })
                .unwrap_or_default(),
            (ActiveView::Workstation, KeyCode::Char('s')) => self
                .active_session
                .clone()
                .map(|session| vec![AppCommand::OpenInteractiveSsh { session }])
                .unwrap_or_default(),
            (ActiveView::Workstation, KeyCode::Char('m')) => self
                .active_session
                .clone()
                .map(|session| vec![AppCommand::MountDrive { session }])
                .unwrap_or_default(),
            (ActiveView::Workstation, KeyCode::Char('e')) => {
                self.input_mode = InputMode::RunScriptPath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('u')) => {
                self.input_mode = InputMode::UploadLocalPath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('d')) => {
                self.input_mode = InputMode::DownloadRemotePath;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('t')) => {
                self.input_mode = InputMode::CustomTunnelPort;
                Vec::new()
            }
            (ActiveView::Workstation, KeyCode::Char('f')) => {
                if let (Some(session), Some(&port)) = (
                    self.active_session.clone(),
                    self.config.default_port_forwards.first(),
                ) {
                    vec![AppCommand::ToggleTunnel { session, port }]
                } else {
                    Vec::new()
                }
            }
            (ActiveView::Metrics, KeyCode::Char('K')) => self
                .sessions
                .get(self.selected_session_idx)
                .map(|s| {
                    vec![AppCommand::KillOrphanSession {
                        session: s.name.clone(),
                    }]
                })
                .unwrap_or_default(),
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
            (ActiveView::Workflows, KeyCode::Enter) => self
                .selected_workflow()
                .cloned()
                .map(|manifest| {
                    vec![AppCommand::LaunchWorkflow {
                        manifest,
                        selected_options: self.workflow_option_indices.clone(),
                    }]
                })
                .unwrap_or_default(),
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
            (ActiveView::Settings, KeyCode::Right | KeyCode::Char(' ')) => {
                self.cycle_setting(true);
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('h') | KeyCode::Left) => {
                self.cycle_setting(false);
                Vec::new()
            }
            (ActiveView::Settings, KeyCode::Char('l')) => vec![AppCommand::GoogleAuthLogin],
            (ActiveView::Settings, KeyCode::Char('I')) => vec![AppCommand::InstallColabCli],
            (ActiveView::Settings, KeyCode::Char('w')) => {
                vec![AppCommand::SaveUserConfig(self.config.clone())]
            }
            _ => Vec::new(),
        }
    }

    fn cycle_setting(&mut self, forward: bool) {
        const ACCENTS: [&str; 6] = [
            "#1793D1", "#7DCFFF", "#F4978E", "#73DACA", "#BB9AF7", "#F7768E",
        ];
        const TIMEOUTS: [u64; 5] = [5, 10, 15, 30, 60];
        match self.selected_setting_idx {
            0 => {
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
            1 => {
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
            2 => {
                self.config.high_mem = !self.config.high_mem;
            }
            _ => {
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
            ActiveView::Workstation => {
                if self.selected_gpu_idx + 1 < self.gpu_options.len() {
                    self.selected_gpu_idx += 1;
                }
            }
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
            ActiveView::Settings if self.selected_setting_idx < 3 => {
                self.selected_setting_idx += 1;
            }
            _ => {}
        }
    }

    fn move_up(&mut self) {
        match self.active_view {
            ActiveView::Workstation => {
                self.selected_gpu_idx = self.selected_gpu_idx.saturating_sub(1);
            }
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
                self.usage = Some(usage);
            }
            AppEvent::SessionsUpdated(sessions) => {
                if self.selected_session_idx >= sessions.len() {
                    self.selected_session_idx = sessions.len().saturating_sub(1);
                }
                self.sessions = sessions;
            }
            AppEvent::GpuMetricsUpdated(metrics) => {
                self.gpu_metrics = Some(metrics);
            }
            AppEvent::VmStatsUpdated(vm) => {
                self.vm_stats = Some(vm);
            }
            AppEvent::SessionProvisioned(session) => {
                self.active_session = Some(session.clone());
                self.watchdog.attach_session(session.clone(), now);
                self.status_banner = format!("Connected: {session}");
            }
            AppEvent::SessionStopped(session) => {
                if self.active_session.as_deref() == Some(session.as_str()) {
                    self.active_session = None;
                    self.gpu_metrics = None;
                    self.vm_stats = None;
                    self.active_tunnel_ports.clear();
                    self.watchdog.detach_session();
                }
                self.status_banner = format!("Stopped: {session}");
            }
            AppEvent::TunnelsUpdated(ports) => {
                self.active_tunnel_ports = ports;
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
                self.push_log(&line);
            }
            AppEvent::ErrorMessage(msg) => {
                let redacted = redact_secrets(&msg);
                self.status_banner = redacted.clone();
                self.push_log(&format!("[ERROR] {redacted}"));
            }
        }
    }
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

        state.handle_key(key(KeyCode::Right), now);
        assert_eq!(state.config.theme_accent, "#7DCFFF");

        let save_cmds = state.handle_key(key(KeyCode::Char('w')), now);
        assert!(matches!(
            save_cmds.first(),
            Some(AppCommand::SaveUserConfig(_))
        ));

        let login_cmds = state.handle_key(key(KeyCode::Char('l')), now);
        assert_eq!(login_cmds, vec![AppCommand::GoogleAuthLogin]);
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
}
