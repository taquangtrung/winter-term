//! Which tabs are busy, and so wear a spinner on their strip while they are.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use winter_model::layout::TabId;

use crate::control::AgentState;
use crate::window::App;
use crate::window::editor::buffers::BufferId;

// ========================================================================
// Constants
// ========================================================================

/// How long a tab is busy before its strip shows it. Most jobs and commands
/// finish inside this, and a spinner flashed for each would only flicker.
const SPINNER_DELAY: Duration = Duration::from_millis(400);

/// How often a waiting agent's background shells are looked for again while
/// its tab wears their badge, to take it off once the last one ends.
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
    /// The terminals of agents waiting with shells left running in the
    /// background, and those shells' commands: a badge on the strip.
    pub(in crate::window) background: HashMap<BufferId, Vec<String>>,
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

/// The shells an agent standing as `state` left running in the background:
/// those `shells` finds while it waits, read only then, as it walks the
/// processes; none while it works, its own output saying so.
fn background_shells(
    state: Option<AgentState>,
    shells: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    match state {
        Some(AgentState::Waiting) => shells(),
        _ => Vec::new(),
    }
}

/// What an agent's badge for `shells` running in the background means, as
/// its tooltip and screen readers say it.
pub(in crate::window) fn background_note(shells: &[String]) -> String {
    let count = match shells.len() {
        1 => "1 shell".to_string(),
        n => format!("{n} shells"),
    };
    format!("Waiting, {count} running: {}", shells.join(", "))
}

// ========================================================================
// App: busy tabs
// ========================================================================

impl App {
    /// Bring the busy tabs up to date with what is running at `now`: a job
    /// asked for by a tab, or a command working in its shell (one that has
    /// printed lately: an agent waiting at its own prompt is no work, and a
    /// spinner turning for it would redraw the window for nothing). A
    /// waiting agent's shells left running in the background give its tab
    /// a badge instead, still, so no frame is drawn for it. Marks the frame
    /// dirty when a spinner or a badge starts or stops, and returns when one
    /// next may on its own.
    pub(in crate::window) fn update_spinners(&mut self, now: Instant) -> Option<Instant> {
        // What is busy is a buffer or a page; its spinner turns on the tab
        // showing it.
        let owners = self.host.jobs.busy_owners();
        let mut busy: HashSet<TabId> = owners
            .into_iter()
            .filter_map(|owner| self.open_tabs.owner_tab(owner))
            .collect();
        busy.extend(
            self.open_tabs
                .pages()
                .filter(|(_, slot)| slot.page.is_busy())
                .map(|(tab, _)| *tab),
        );
        let mut quiet_at: Option<Instant> = None;
        let mut background = HashMap::new();
        for (buffer, terminal) in self.open_tabs.terminals() {
            let until = match terminal.working(now) {
                true => {
                    busy.extend(self.open_tabs.tab_of(buffer));
                    terminal.working_until()
                }
                // The agent's report that it waits starts this; its shells
                // are read again only while the tab wears their badge.
                false => {
                    let shells = background_shells(self.tabs.agents.of(buffer), || {
                        terminal.title_facts().shells
                    });
                    if shells.is_empty() {
                        continue;
                    }
                    background.insert(buffer, shells);
                    Some(now + SHELLS_AGAIN)
                }
            };
            if let Some(until) = until {
                quiet_at = Some(quiet_at.map_or(until, |at| at.min(until)));
            }
        }
        if background != self.busy.background {
            self.busy.background = background;
            self.dirty = true;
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
    fn test_only_a_waiting_agent_s_background_shells_are_read() {
        let shells = || vec!["npm run dev".to_string()];
        assert_eq!(
            background_shells(Some(AgentState::Waiting), shells),
            shells()
        );
        assert!(background_shells(Some(AgentState::Stopped), shells).is_empty());
        assert!(background_shells(None, shells).is_empty(), "no agent");
        // Working, its own output spins the tab; the processes go unread.
        let working = background_shells(Some(AgentState::Working), || panic!("read while working"));
        assert!(working.is_empty());
    }

    #[test]
    fn test_the_badge_s_note_counts_and_names_the_shells() {
        let one = ["npm run dev".to_string()];
        assert_eq!(
            background_note(&one),
            "Waiting, 1 shell running: npm run dev"
        );
        let two = ["npm run dev".to_string(), "cargo watch".to_string()];
        assert_eq!(
            background_note(&two),
            "Waiting, 2 shells running: npm run dev, cargo watch"
        );
    }
}
