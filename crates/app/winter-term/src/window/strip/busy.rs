//! Which tabs are busy, and so wear a spinner on their strip while they are.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use winter_model::layout::TabId;

use crate::control::AgentState;
use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// How long a tab is busy before its strip shows it. Most jobs and commands
/// finish inside this, and a spinner flashed for each would only flicker.
const SPINNER_DELAY: Duration = Duration::from_millis(400);

/// How often a waiting agent's background shells are looked for again while
/// its tab spins for them, to stop once the last one ends.
const SHELLS_AGAIN: Duration = Duration::from_secs(1);

// ========================================================================
// Data Structures
// ========================================================================

/// Which tabs are busy and for how long.
#[derive(Default)]
pub(in crate::window) struct Busy {
    /// When each tab that is doing something last started: a job running for
    /// it, or a command in its shell. Drives the strip's spinner.
    pub(in crate::window) since: HashMap<TabId, Instant>,
    /// The tabs busy long enough to show a spinner, which misty's strips
    /// turn.
    pub(in crate::window) spinning: HashSet<TabId>,
}

// ========================================================================
// Functions
// ========================================================================

/// The tabs that have been busy for at least [`SPINNER_DELAY`] at `now`.
fn long_busy(busy_since: &HashMap<TabId, Instant>, now: Instant) -> HashSet<TabId> {
    busy_since
        .iter()
        .filter(|(_, since)| now.saturating_duration_since(**since) >= SPINNER_DELAY)
        .map(|(tab, _)| *tab)
        .collect()
}

/// Whether an agent standing as `state` has work going in the background:
/// it waits, and `shells` (read only then, as it walks the processes) finds
/// shells it left running. While it works its own output says so.
fn waits_on_shells(state: Option<AgentState>, shells: impl FnOnce() -> Vec<String>) -> bool {
    state == Some(AgentState::Waiting) && !shells().is_empty()
}

// ========================================================================
// App: busy tabs
// ========================================================================

impl App {
    /// Bring the busy tabs up to date with what is running at `now`: a job
    /// asked for by a tab, a command working in its shell (one that has
    /// printed lately: an agent waiting at its own prompt is no work, and a
    /// spinner turning for it would redraw the window for nothing), or a
    /// waiting agent's shells left running in the background. Marks the
    /// frame dirty when a spinner starts or stops, and returns when one next
    /// starts or stops on its own.
    pub(in crate::window) fn update_spinners(&mut self, now: Instant) -> Option<Instant> {
        let mut busy = self.host.jobs.busy_tabs();
        busy.extend(
            self.open_tabs
                .pages()
                .filter(|(_, slot)| slot.page.is_busy())
                .map(|(tab, _)| *tab),
        );
        let mut quiet_at: Option<Instant> = None;
        for (tab, terminal) in self.open_tabs.terminals() {
            let until = match terminal.working(now) {
                true => terminal.working_until(),
                // The agent's report that it waits starts this; its shells
                // are read again only while the tab spins for them.
                false if waits_on_shells(self.tabs.agents.of(*tab), || {
                    terminal.title_facts().shells
                }) =>
                {
                    Some(now + SHELLS_AGAIN)
                }
                false => continue,
            };
            busy.insert(*tab);
            if let Some(until) = until {
                quiet_at = Some(quiet_at.map_or(until, |at| at.min(until)));
            }
        }
        self.busy.since.retain(|tab, _| busy.contains(tab));
        for tab in busy {
            self.busy.since.entry(tab).or_insert(now);
        }
        let spinning = long_busy(&self.busy.since, now);
        if spinning != self.busy.spinning {
            self.dirty = true;
        }
        self.busy.spinning = spinning;
        let starts_at = self
            .busy
            .since
            .iter()
            .filter(|(tab, _)| !self.busy.spinning.contains(tab))
            .map(|(_, since)| *since + SPINNER_DELAY)
            .min();
        [starts_at, quiet_at].into_iter().flatten().min()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_tab_busy_only_briefly_does_not_spin() {
        // A refresh that answers at once is not worth a flicker in the strip.
        let now = Instant::now();
        let busy = HashMap::from([
            (TabId(1), now - Duration::from_millis(100)),
            (TabId(2), now - Duration::from_millis(900)),
        ]);
        assert_eq!(long_busy(&busy, now), HashSet::from([TabId(2)]));
    }

    #[test]
    fn test_a_waiting_agent_spins_only_while_its_background_shells_run() {
        let shells = || vec!["npm run dev".to_string()];
        assert!(waits_on_shells(Some(AgentState::Waiting), shells));
        assert!(!waits_on_shells(Some(AgentState::Waiting), Vec::new));
        assert!(!waits_on_shells(Some(AgentState::Stopped), shells));
        assert!(!waits_on_shells(None, shells), "no agent");
        // Working, its own output spins the tab; the processes go unread.
        assert!(!waits_on_shells(Some(AgentState::Working), || {
            panic!("read while working")
        }));
    }
}
