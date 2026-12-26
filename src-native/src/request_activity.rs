//! Admission and completion are serialized with stop; response bodies own leases.
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};
#[derive(Default)]
pub(super) struct Activity {
    state: Mutex<State>,
    sequence: Arc<AtomicU64>,
}
#[derive(Default)]
struct State {
    closing: bool,
    requests: usize,
    tools: super::tool_wait::Pending,
}
pub(super) struct Lease(Arc<Activity>);
impl Activity {
    pub fn with_sequence(sequence: Arc<AtomicU64>) -> Self {
        Self {
            state: Mutex::new(State::default()),
            sequence,
        }
    }
    fn note_activity(&self) {
        self.sequence.fetch_add(1, Ordering::Relaxed);
    }
    pub fn enter(self: &Arc<Self>) -> Result<Lease, String> {
        let mut state = self.state.lock().map_err(|_| "请求状态不可用")?;
        if state.closing {
            return Err("Gateway 正在停止，请恢复直连后重试".into());
        }
        state.requests += 1;
        self.note_activity();
        Ok(Lease(self.clone()))
    }
    pub fn begin_stop(&self) -> Result<(), String> {
        let mut state = self.state.lock().map_err(|_| "请求状态不可用")?;
        state.closing = true;
        Ok(())
    }
    #[cfg(test)]
    pub fn reopen(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closing = false;
        }
    }
    pub fn count(&self) -> usize {
        self.state.lock().map(|s| s.requests).unwrap_or(0)
    }
    pub fn waiting_tools(&self) -> usize {
        self.state
            .lock()
            .map(|mut s| {
                s.tools.prune_stale();
                s.tools.count()
            })
            .unwrap_or(0)
    }
    pub fn busy(&self) -> bool {
        self.state
            .lock()
            .map(|mut s| {
                s.tools.prune_stale();
                s.requests > 0 || s.tools.count() > 0
            })
            .unwrap_or(true)
    }
    pub fn tools(&self, update: impl FnOnce(&mut super::tool_wait::Pending)) {
        if let Ok(mut state) = self.state.lock() {
            update(&mut state.tools);
            self.note_activity();
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.requests = state.requests.saturating_sub(1);
            self.0.note_activity();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_stop_closes_admission_even_with_active_requests() {
        let activity = Arc::new(Activity::default());
        let first = activity.enter().unwrap();
        activity.begin_stop().unwrap();
        assert!(activity.enter().is_err());
        drop(first);
        activity.begin_stop().unwrap();
        assert!(activity.enter().is_err());
        activity.reopen();
        assert!(activity.enter().is_ok());
    }
    #[test]
    fn forced_stop_blocks_new_work_until_restore_failure_reopens() {
        let activity = Arc::new(Activity::default());
        let lease = activity.enter().unwrap();
        activity.begin_stop().unwrap();
        assert!(activity.enter().is_err());
        activity.reopen();
        assert_eq!(activity.count(), 1);
        drop(lease);
        assert_eq!(activity.count(), 0);
    }
    #[test]
    fn activity_sequence_advances_across_requests_and_tracks_busy_state() {
        let sequence = Arc::new(AtomicU64::new(0));
        let activity = Arc::new(Activity::with_sequence(sequence.clone()));
        assert!(!activity.busy());
        assert_eq!(sequence.load(Ordering::Relaxed), 0);
        let lease = activity.enter().unwrap();
        assert!(activity.busy());
        assert_eq!(sequence.load(Ordering::Relaxed), 1);
        drop(lease);
        assert!(!activity.busy());
        assert_eq!(sequence.load(Ordering::Relaxed), 2);
    }
}
