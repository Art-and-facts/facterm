//! Debounced saving: write a document once it has stopped changing.

use std::time::{Duration, Instant};

/// Tracks a serialized document and says when to write it: after it differs
/// from what was last saved and has not changed for `quiet`.
pub struct Debounce {
    saved: String,
    pending: Option<(String, Instant)>,
    quiet: Duration,
}

impl Debounce {
    pub fn new(saved: String, quiet: Duration) -> Debounce {
        Debounce {
            saved,
            pending: None,
            quiet,
        }
    }

    /// Feed the current content; returns it when it should be written now.
    pub fn observe(&mut self, current: String, now: Instant) -> Option<String> {
        if current == self.saved {
            self.pending = None;
            return None;
        }
        match &self.pending {
            Some((p, since)) if *p == current => {
                if now.duration_since(*since) >= self.quiet {
                    self.pending = None;
                    self.saved = current.clone();
                    Some(current)
                } else {
                    None
                }
            }
            _ => {
                self.pending = Some((current, now));
                None
            }
        }
    }

    /// Content to write right away (e.g. on exit), if it differs from the last save.
    pub fn flush(&mut self, current: String) -> Option<String> {
        self.pending = None;
        if current == self.saved {
            return None;
        }
        self.saved = current.clone();
        Some(current)
    }

    /// Whether a change is waiting for its quiet period.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn saves_after_quiet_period_only() {
        let t0 = Instant::now();
        let mut d = Debounce::new("a".into(), Duration::from_millis(300));
        assert_eq!(d.observe("b".into(), t0), None);
        assert_eq!(d.observe("c".into(), t0 + Duration::from_millis(200)), None);
        assert_eq!(d.observe("c".into(), t0 + Duration::from_millis(450)), None);
        assert_eq!(
            d.observe("c".into(), t0 + Duration::from_millis(501)),
            Some("c".into())
        );
        assert_eq!(d.observe("c".into(), t0 + Duration::from_millis(900)), None);
    }

    #[test]
    fn unchanged_content_never_saves() {
        let t0 = Instant::now();
        let mut d = Debounce::new("same".into(), Duration::from_millis(300));
        for ms in [0, 400, 800, 2000] {
            assert_eq!(
                d.observe("same".into(), t0 + Duration::from_millis(ms)),
                None
            );
        }
    }

    #[test]
    fn flush_returns_pending_change_immediately() {
        let t0 = Instant::now();
        let mut d = Debounce::new("a".into(), Duration::from_millis(300));
        d.observe("b".into(), t0);
        assert_eq!(d.flush("b".into()), Some("b".into()));
        assert_eq!(d.flush("b".into()), None);
    }

    #[test]
    fn reverting_to_saved_cancels_pending() {
        let t0 = Instant::now();
        let mut d = Debounce::new("a".into(), Duration::from_millis(300));
        d.observe("b".into(), t0);
        assert_eq!(d.observe("a".into(), t0 + Duration::from_millis(400)), None);
        assert_eq!(d.observe("a".into(), t0 + Duration::from_millis(800)), None);
    }
}
