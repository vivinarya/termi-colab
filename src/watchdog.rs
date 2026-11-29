#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::security::validate_session_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchdogStatus {
    Disabled,
    NoSession,
    Active { remaining_secs: u64 },
    Warning { remaining_secs: u64 },
    Expired { session: String },
}

#[derive(Debug, Clone)]
pub struct IdleWatchdog {
    timeout: Duration,
    warning_threshold: Duration,
    last_activity: Instant,
    active_session: Option<String>,
}

impl IdleWatchdog {
    pub fn new(timeout_mins: u64) -> Self {
        Self::with_now(
            Duration::from_secs(timeout_mins.saturating_mul(60)),
            Instant::now(),
        )
    }

    pub fn with_now(timeout: Duration, now: Instant) -> Self {
        Self {
            timeout,
            warning_threshold: Duration::from_secs(120),
            last_activity: now,
            active_session: None,
        }
    }

    pub fn attach_session(&mut self, session: String, now: Instant) {
        self.active_session = Some(session);
        self.last_activity = now;
    }

    pub fn detach_session(&mut self) {
        self.active_session = None;
    }

    pub fn record_activity(&mut self, now: Instant) {
        self.last_activity = now;
    }

    pub fn set_timeout_mins(&mut self, timeout_mins: u64) {
        self.timeout = Duration::from_secs(timeout_mins.saturating_mul(60));
    }

    pub fn evaluate(&self, now: Instant) -> WatchdogStatus {
        if self.timeout.is_zero() {
            return WatchdogStatus::Disabled;
        }
        let Some(session) = &self.active_session else {
            return WatchdogStatus::NoSession;
        };

        let elapsed = now.saturating_duration_since(self.last_activity);
        if elapsed >= self.timeout {
            return WatchdogStatus::Expired {
                session: session.clone(),
            };
        }

        let remaining = self.timeout.saturating_sub(elapsed);
        let remaining_secs = remaining.as_secs();
        if remaining <= self.warning_threshold {
            WatchdogStatus::Warning { remaining_secs }
        } else {
            WatchdogStatus::Active { remaining_secs }
        }
    }

    pub fn should_shutdown(&self, now: Instant) -> Option<&str> {
        if self.timeout.is_zero() {
            return None;
        }
        let session = self.active_session.as_deref()?;
        if now.saturating_duration_since(self.last_activity) >= self.timeout {
            Some(session)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ActiveSessionTracker {
    inner: Arc<Mutex<Option<String>>>,
}

impl ActiveSessionTracker {
    pub fn set(&self, session: Option<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            *guard = session;
        }
    }

    pub fn get(&self) -> Option<String> {
        self.inner.lock().ok().and_then(|g| g.clone())
    }
}

/// Installs a panic hook that synchronously stops any active Colab session
/// before delegating to the default panic handler.
pub fn install_panic_stop_hook(colab_bin: PathBuf, tracker: ActiveSessionTracker) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(session) = tracker.get()
            && validate_session_name(&session).is_ok()
        {
            let _ = std::process::Command::new(&colab_bin)
                .args(["stop", "-s", &session])
                .output();
        }
        prev(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_counts_down_and_enters_warning_within_two_minutes() {
        let start = Instant::now();
        let mut wd = IdleWatchdog::with_now(Duration::from_secs(900), start);
        wd.attach_session("t4-work".to_owned(), start);

        assert_eq!(
            wd.evaluate(start + Duration::from_secs(300)),
            WatchdogStatus::Active {
                remaining_secs: 600
            }
        );
        assert_eq!(
            wd.evaluate(start + Duration::from_secs(800)),
            WatchdogStatus::Warning {
                remaining_secs: 100
            }
        );
    }

    #[test]
    fn watchdog_resets_timer_on_activity() {
        let start = Instant::now();
        let mut wd = IdleWatchdog::with_now(Duration::from_secs(900), start);
        wd.attach_session("t4-work".to_owned(), start);
        wd.record_activity(start + Duration::from_secs(850));

        assert_eq!(
            wd.evaluate(start + Duration::from_secs(900)),
            WatchdogStatus::Active {
                remaining_secs: 850
            }
        );
    }

    #[test]
    fn watchdog_triggers_shutdown_only_when_session_attached_and_expired() {
        let start = Instant::now();
        let mut wd = IdleWatchdog::with_now(Duration::from_secs(900), start);
        wd.attach_session("t4-work".to_owned(), start);

        assert_eq!(wd.should_shutdown(start + Duration::from_secs(899)), None);
        assert_eq!(
            wd.should_shutdown(start + Duration::from_secs(900)),
            Some("t4-work")
        );
        assert_eq!(
            wd.evaluate(start + Duration::from_secs(900)),
            WatchdogStatus::Expired {
                session: "t4-work".to_owned()
            }
        );
    }

    #[test]
    fn watchdog_never_expires_without_active_session() {
        let start = Instant::now();
        let wd = IdleWatchdog::with_now(Duration::from_secs(900), start);
        assert_eq!(
            wd.evaluate(start + Duration::from_secs(5000)),
            WatchdogStatus::NoSession
        );
        assert_eq!(wd.should_shutdown(start + Duration::from_secs(5000)), None);
    }

    #[test]
    fn watchdog_disabled_when_timeout_is_zero() {
        let start = Instant::now();
        let mut wd = IdleWatchdog::with_now(Duration::from_secs(900), start);
        wd.attach_session("l4-work".to_owned(), start);
        wd.set_timeout_mins(0);

        assert_eq!(
            wd.evaluate(start + Duration::from_secs(36_000)),
            WatchdogStatus::Disabled
        );
        assert_eq!(
            wd.should_shutdown(start + Duration::from_secs(36_000)),
            None
        );
    }
}
