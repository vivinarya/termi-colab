#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct WorkflowProgressEvent {
    pub episode: u64,
    pub total: u64,
    pub mean_latency_s: Option<f64>,
    pub p95_latency_s: Option<f64>,
    pub cvar95_latency_s: Option<f64>,
    pub em: Option<f64>,
    pub f1: Option<f64>,
    pub gold_contained: Option<f64>,
    pub verbose_pct: Option<f64>,
    pub paired_delta_s: Option<f64>,
    pub paired_ci95_s: Option<f64>,
    pub crowding_k: Option<u32>,
    pub kv_cache_pct: Option<f64>,
    pub checkpoint: Option<String>,
    #[serde(default)]
    pub completed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ProgressTracker {
    pub latest: Option<WorkflowProgressEvent>,
}

impl ProgressTracker {
    pub fn update(&mut self, event: WorkflowProgressEvent) {
        self.latest = Some(event);
    }

    pub fn completion_ratio(&self) -> f64 {
        let Some(ev) = &self.latest else {
            return 0.0;
        };
        if ev.total == 0 {
            0.0
        } else {
            (ev.episode as f64 / ev.total as f64).clamp(0.0, 1.0)
        }
    }

    pub fn should_auto_stop(&self, auto_stop_enabled: bool) -> bool {
        auto_stop_enabled && self.latest.as_ref().is_some_and(|ev| ev.completed)
    }
}

/// Attempts to parse a single stdout line as a JSONL `WorkflowProgressEvent`.
pub fn parse_progress_line(line: &str) -> Option<WorkflowProgressEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    serde_json::from_str::<WorkflowProgressEvent>(trimmed).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_progress_line_extracts_jsonl_telemetry() {
        let line = r#"{"episode":100,"total":400,"mean_latency_s":1.82,"p95_latency_s":3.41,"cvar95_latency_s":4.10,"em":0.46,"f1":0.58,"gold_contained":0.56,"verbose_pct":12.5,"paired_delta_s":-0.34,"paired_ci95_s":0.08,"crowding_k":12,"kv_cache_pct":41.2,"checkpoint":"/content/drive/MyDrive/ckpt_100.jsonl","completed":false}"#;
        let ev = parse_progress_line(line).expect("json progress should parse");
        assert_eq!(ev.episode, 100);
        assert_eq!(ev.total, 400);
        assert!((ev.p95_latency_s.expect("p95") - 3.41).abs() < 1e-6);
        assert!((ev.cvar95_latency_s.expect("cvar95") - 4.10).abs() < 1e-6);
        assert_eq!(ev.crowding_k, Some(12));
        assert!(!ev.completed);
        assert!(parse_progress_line("plain log line").is_none());
    }

    #[test]
    fn tracker_signals_auto_stop_on_completion() {
        let mut tracker = ProgressTracker::default();
        tracker.update(WorkflowProgressEvent {
            episode: 100,
            total: 400,
            completed: false,
            ..WorkflowProgressEvent::default()
        });
        assert!(!tracker.should_auto_stop(true));
        assert!((tracker.completion_ratio() - 0.25).abs() < 1e-6);

        tracker.update(WorkflowProgressEvent {
            episode: 400,
            total: 400,
            completed: true,
            ..WorkflowProgressEvent::default()
        });
        assert!(tracker.should_auto_stop(true));
        assert!(!tracker.should_auto_stop(false));
    }
}
