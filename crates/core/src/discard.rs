//! "Press again to discard unsaved changes", headless so the rules are tested.
//!
//! A warning only counts for the SAME command on the SAME document state, and only for a short while: a second press
//! long after the first (with more work done in between) must warn again instead of throwing that work away.

use std::time::{Duration, Instant};

/// How long a warning stays good.
pub const DISCARD_WINDOW: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct DiscardGuard {
    armed: Option<(String, (u64, u64), Instant)>,
}

impl DiscardGuard {
    /// Ask to discard for command `what` on the document `state` (project uid, revision). `false`: this was the warning
    /// (now armed); `true`: it repeats a fresh warning, go ahead.
    pub fn confirm(&mut self, what: &str, state: (u64, u64), now: Instant) -> bool {
        let ok = self.armed.take().is_some_and(|(w, s, t)| w == what && s == state && now.saturating_duration_since(t) <= DISCARD_WINDOW);
        if !ok {
            self.armed = Some((what.to_string(), state, now));
        }
        ok
    }

    pub fn clear(&mut self) {
        self.armed = None;
    }
}
