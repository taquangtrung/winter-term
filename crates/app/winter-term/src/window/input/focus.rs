//! Which tab has the keyboard, and telling the programs that asked (DECSET
//! 1004) when they gain or lose it: on a pane switch as on a window switch,
//! as tmux does, so an editor in a pane left behind hears that it was left.
//! The tab that takes it also flashes its cursor's line, fading out, so the
//! eye finds where typing goes now; so does the focused tab when the window
//! itself gains the keyboard.

use std::time::{Duration, Instant};

use misty::{FocusId, Input};

use winter_model::layout::TabId;

use crate::window::App;
use crate::window::input::overlay::Overlay;

// ========================================================================
// Constants
// ========================================================================

/// The Floating Terminal's id among the layers over the panes, which misty
/// keeps the keyboard in and puts away on a press outside.
const FLOATING_LAYER: FocusId = FocusId::new("winter.floating");

/// What a program in focus-event mode is sent when its tab gains the keyboard.
const FOCUS_IN: &[u8] = b"\x1b[I";

/// What it is sent when its tab loses the keyboard.
const FOCUS_OUT: &[u8] = b"\x1b[O";

/// How long a focus flash takes to fade out: long enough to be seen from
/// across a split window, short enough to be gone before typing starts.
const FLASH_DURATION: Duration = Duration::from_millis(500);

/// How often a fading flash is drawn again: about a display's refresh.
const FLASH_FRAME: Duration = Duration::from_millis(16);

// ========================================================================
// Data Structures
// ========================================================================

/// Focus as the programs in the tabs see it: whether the window has the
/// keyboard, which tab last heard it gained it, and the flash marking a
/// focus change.
pub(in crate::window) struct WindowFocus {
    /// Whether the OS window currently has keyboard focus. `false` while the
    /// user has switched away (alt-tab, another app clicked to front), which
    /// draws the focused pane's cursor in its unfocused form, a hollow block
    /// outline whatever its shape, matching the convention most terminals use to signal
    /// "not receiving your keystrokes right now".
    pub(in crate::window) window: bool,
    /// Where the keyboard was when focus events were last reported, so the
    /// next report goes only to the programs whose focus changed.
    pub(in crate::window) reported: Option<FocusSpot>,
    /// The line lit in the tab that just took the keyboard, while it fades.
    pub(in crate::window) flash: Option<FocusFlash>,
}

/// The line lit in the tab that just took the keyboard, while it fades.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct FocusFlash {
    started: Instant,
    pub(in crate::window) tab: TabId,
}

/// Where the keyboard is: the focused tab, and whether the window itself has
/// it. A tab only has the keyboard while its window does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct FocusSpot {
    pub(in crate::window) tab: TabId,
    pub(in crate::window) window: bool,
}

/// The reports one move of the keyboard calls for.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct FocusReports {
    /// The tab that has the keyboard now and did not before.
    gained: Option<TabId>,
    /// The tab that had the keyboard and no longer does.
    lost: Option<TabId>,
}

// ========================================================================
// WindowFocus Implementations
// ========================================================================

impl Default for WindowFocus {
    fn default() -> Self {
        Self {
            window: true,
            reported: None,
            flash: None,
        }
    }
}

// ========================================================================
// FocusFlash Implementations
// ========================================================================

impl FocusFlash {
    /// A flash in tab `tab`, lit at `now`.
    pub(in crate::window) fn new(tab: TabId, now: Instant) -> Self {
        Self { started: now, tab }
    }

    /// How strongly the line is lit at `now`: 1 as it lights, easing out to
    /// nothing over [`FLASH_DURATION`]. `None` once it has faded.
    pub(in crate::window) fn strength(&self, now: Instant) -> Option<f32> {
        let elapsed = now.saturating_duration_since(self.started);
        let t = elapsed.as_secs_f32() / FLASH_DURATION.as_secs_f32();
        (t < 1.0).then(|| (1.0 - t).powi(2))
    }
}

// ========================================================================
// FocusSpot Implementations
// ========================================================================

impl FocusSpot {
    /// The tab holding the keyboard here, if the window has it.
    fn holder(self) -> Option<TabId> {
        self.window.then_some(self.tab)
    }
}

// ========================================================================
// App: focus
// ========================================================================

impl App {
    /// The tab input acts on, the one answer every key, paste, and window
    /// command asks: the Floating Terminal while it shows, else the focused
    /// pane's tab. The layout's focused tab is only the pane to come back
    /// to, never where input goes.
    pub(in crate::window) fn input_tab(&self) -> TabId {
        self.floating_terminal_shown()
            .unwrap_or_else(|| self.layout().focused())
    }

    /// Hand `input` to the layers over the panes ahead of everything else,
    /// as misty's popovers: a press outside the Floating Terminal puts it
    /// away and goes on to what it landed on, so one click on a pane both
    /// puts it away and acts there.
    pub(in crate::window) fn offer_to_layers(&mut self, input: &Input) {
        let shown = self.floating_terminal_shown().is_some();
        let frame = self.floating_terminal_frame();
        let layers = &mut self.input.layers;
        layers.begin_frame();
        if shown {
            if !layers.is_trapped() {
                layers.open_popover(FLOATING_LAYER);
            }
            layers.register(FLOATING_LAYER, frame);
        }
        layers.end_frame();
        if !matches!(input, Input::PointerButton(button) if button.pressed) {
            return;
        }
        layers.dispatch(input, |_, _| false);
        if layers.take_dismissed().contains(&FLOATING_LAYER) {
            self.hide_floating_terminal();
        }
    }

    /// The pane drawn as the active one: the focused tab, unless a popup or
    /// the Floating Terminal holds the keyboard over the panes, when every pane
    /// is drawn inactive.
    pub(in crate::window) fn active_pane(&self) -> Option<TabId> {
        if self.floating_terminal_shown().is_some() {
            return None;
        }
        match &self.parts.overlay {
            None => Some(self.layout().focused()),
            // A search's popup leaves the pane it searches lit: that pane is
            // still what is being read, and its matches show as they are typed.
            Some(Overlay::EditorPrompt(prompt)) if prompt.typed_search().is_some() => {
                Some(prompt.tab)
            }
            Some(_) => None,
        }
    }

    /// Give the keyboard to tab `tab`, telling the programs on either side.
    /// Returns whether the layout holds the tab to focus.
    pub(in crate::window) fn set_focus(&mut self, tab: TabId) -> bool {
        let focused = self.layout_mut().focus(tab);
        self.sync_focus_reports();
        focused
    }

    /// Tell the programs that asked for focus events where the keyboard went
    /// since this was last called, however it got there: a pane switch, a
    /// closed tab, the window losing or gaining the keyboard.
    pub(in crate::window) fn sync_focus_reports(&mut self) {
        let now = FocusSpot {
            tab: self.input_tab(),
            window: self.input.focus.window,
        };
        let reports = focus_reports(self.input.focus.reported, now);
        // A tab taking the keyboard from another flashes, and so does the
        // focused tab when the window gains the keyboard, so the eye finds
        // the line on coming back from another window. The first tab of a
        // window opening does not.
        let flashes = self
            .input
            .focus
            .reported
            .is_some_and(|last| last.tab != now.tab || (now.window && !last.window));
        if flashes {
            self.input.focus.flash = Some(FocusFlash::new(now.tab, Instant::now()));
            self.dirty = true;
        }
        self.input.focus.reported = Some(now);
        if let Some(tab) = reports.lost {
            self.send_focus_report(tab, FOCUS_OUT);
            self.save_on_focus_lost(tab);
        }
        if let Some(tab) = reports.gained {
            self.send_focus_report(tab, FOCUS_IN);
            if let Some(editor) = self
                .open_tabs
                .page_mut(&tab)
                .and_then(|slot| slot.page.as_editor_mut())
            {
                editor.focus_gained();
            }
        }
    }

    /// Fade the focus flash a step, and say when it next needs drawing; put
    /// it out once it has faded.
    pub(in crate::window) fn tick_focus_flash(&mut self, now: Instant) -> Option<Instant> {
        let flash = self.input.focus.flash?;
        self.dirty = true;
        if flash.strength(now).is_none() {
            self.input.focus.flash = None;
            return None;
        }
        Some(now + FLASH_FRAME)
    }

    /// Write `report` to tab `tab`'s program, if it asked for focus events.
    /// Have the editor of tab `tab`, which the keyboard has just left,
    /// write what it can without asking, and follow each file written as
    /// a save of it is followed.
    fn save_on_focus_lost(&mut self, tab: TabId) {
        let Some(slot) = self.open_tabs.page_mut(&tab) else {
            return;
        };
        let written = slot
            .page
            .as_editor_mut()
            .map_or_else(Vec::new, |editor| editor.focus_lost());
        // Reaching the tab loaded its view; the focused tab's goes back.
        let focused = self.layout().focused();
        self.open_tabs.load_view(focused);
        for path in &written {
            self.on_file_written(path);
        }
        if !written.is_empty() {
            self.dirty = true;
        }
    }

    fn send_focus_report(&mut self, tab: TabId, report: &[u8]) {
        if let Some(terminal) = self.open_tabs.terminal_mut(&tab)
            && terminal.focus_event()
        {
            terminal.write(report);
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The reports moving the keyboard from `last` to `now` calls for. Nothing is
/// reported the first time, when no program can have asked yet.
fn focus_reports(last: Option<FocusSpot>, now: FocusSpot) -> FocusReports {
    let Some(last) = last else {
        return FocusReports::default();
    };
    let (before, after) = (last.holder(), now.holder());
    if before == after {
        return FocusReports::default();
    }
    FocusReports {
        gained: after,
        lost: before,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(tab: u64, window: bool) -> FocusSpot {
        FocusSpot {
            tab: TabId(tab),
            window,
        }
    }

    #[test]
    fn test_input_paths_ask_where_input_goes_never_the_pane_focus() {
        // The modules that act on keys, pastes, and what the status bar
        // tells of: each asks `input_tab`, which the Floating Terminal
        // answers while it shows, never the layout's focused tab behind it.
        const INPUT_PATHS: &[&str] = &[
            "input/actions.rs",
            "input/describe.rs",
            "input/keys.rs",
            "input/sequence.rs",
            "picker/mod.rs",
            "runtime/event_loop.rs",
            "status/mod.rs",
            "terminal/navigation/open.rs",
            "terminal/pointer/clipboard.rs",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/window");
        let found: Vec<String> = INPUT_PATHS
            .iter()
            .filter(|path| {
                let text = std::fs::read_to_string(root.join(path)).expect("a source file");
                let code = text.split("\nmod tests {").next().unwrap_or_default();
                code.contains("layout().focused()")
            })
            .map(|path| path.to_string())
            .collect();
        assert!(found.is_empty(), "ask `input_tab()` in: {found:?}");
    }

    #[test]
    fn test_a_pane_switch_tells_the_pane_left_and_the_pane_reached() {
        // Regression: only a window switch was reported, so a program in a
        // pane left behind never heard it had lost the keyboard.
        assert_eq!(
            focus_reports(Some(spot(1, true)), spot(2, true)),
            FocusReports {
                gained: Some(TabId(2)),
                lost: Some(TabId(1)),
            }
        );
    }

    #[test]
    fn test_a_window_switch_tells_only_the_focused_pane() {
        assert_eq!(
            focus_reports(Some(spot(1, true)), spot(1, false)),
            FocusReports {
                gained: None,
                lost: Some(TabId(1)),
            }
        );
        assert_eq!(
            focus_reports(Some(spot(1, false)), spot(1, true)),
            FocusReports {
                gained: Some(TabId(1)),
                lost: None,
            }
        );
    }

    #[test]
    fn test_a_pane_switch_in_a_window_without_the_keyboard_tells_nobody() {
        assert_eq!(
            focus_reports(Some(spot(1, false)), spot(2, false)),
            FocusReports::default()
        );
        assert_eq!(focus_reports(None, spot(1, true)), FocusReports::default());
    }

    #[test]
    fn test_a_flash_fades_from_full_to_nothing() {
        let now = Instant::now();
        let flash = FocusFlash::new(TabId(1), now);
        assert_eq!(flash.strength(now), Some(1.0));
        let early = flash.strength(now + FLASH_DURATION / 4).expect("lit");
        let late = flash.strength(now + FLASH_DURATION * 3 / 4).expect("lit");
        assert!(early > late && late > 0.0, "fading: {early} then {late}");
        assert_eq!(flash.strength(now + FLASH_DURATION), None, "gone");
    }

    #[test]
    fn test_a_tab_taking_the_keyboard_or_the_window_regaining_it_flashes() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.input.focus.window = true;

        app.sync_focus_reports();
        assert_eq!(app.input.focus.flash, None, "the window's first tab");

        app.input.focus.reported = Some(FocusSpot {
            tab: focused,
            window: false,
        });
        app.sync_focus_reports();
        assert_eq!(
            app.input.focus.flash.map(|flash| flash.tab),
            Some(focused),
            "the window coming back to it"
        );

        app.input.focus.flash = None;
        app.input.focus.window = false;
        app.sync_focus_reports();
        assert_eq!(
            app.input.focus.flash, None,
            "the window losing the keyboard"
        );
        app.input.focus.window = true;

        app.input.focus.reported = Some(FocusSpot {
            tab: TabId(focused.0 + 1),
            window: true,
        });
        app.sync_focus_reports();
        assert_eq!(app.input.focus.flash.map(|flash| flash.tab), Some(focused));
    }

    #[test]
    fn test_a_flash_is_drawn_again_while_it_fades_and_put_out_after() {
        let mut app = App::new();
        let now = Instant::now();
        app.input.focus.flash = Some(FocusFlash::new(TabId(1), now));
        assert_eq!(app.tick_focus_flash(now), Some(now + FLASH_FRAME));
        assert_eq!(app.tick_focus_flash(now + FLASH_DURATION), None);
        assert_eq!(app.input.focus.flash, None);
        assert!(app.dirty, "the faded line is drawn away");
    }
}
