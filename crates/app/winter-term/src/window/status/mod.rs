//! The status bar, built for the focused tab: where commands run and the mode
//! on its left, then the segments `status-bar { segments ... }` names on its
//! right, each from its own source.
//!
//! A new segment is a [`StatusSegmentKind`] with its `settings.darl` name, and
//! an arm in [`segments_of`] saying where its text comes from. An
//! extension's segments show what the extension last set them to.

mod view;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use misty::widgets::{StatusLine, StatusSegment};
use misty::{AnyIcon, Rgba, Span, StyledText, TextColor, ThemeToken};
use winter_base::paths::is_local_host;
use winter_ext_api::Status;

use crate::render::{StatusSearch, THIN_SPACE, Theme, ThemeRgb};

use crate::config::{StatusBarConfig, StatusSegmentKind};
use crate::window::debug::shown::DebugStanding;
use winter_model::editor::{EditorStatus, Page};
use winter_model::layout::TabId;
use winter_model::modal::EditMode;
use winter_model::mode::Mode;
use winter_model::paint::IconKind;
use winter_terminal::session::Host;

use crate::window::App;
use crate::window::agents::model::Standing;

use crate::window::tabbar::with_keys;

// ========================================================================
// Constants
// ========================================================================

/// The icon before a host reached over ssh: codicon `remote`, the one VS
/// Code marks a remote window with.
const SSH_HOST_ICON: &str = "symbols/remote";

/// The icon before a container: a shipping container, never a brand's
/// logo.
const CONTAINER_HOST_ICON: &str = "symbols/container";

/// The codicon-style icon before the branch, by its stem, as a header part
/// names it, and by its full name, as the status bar does.
pub(in crate::window) const BRANCH_SYMBOL: &str = "git-branch";
const BRANCH_ICON: &str = "symbols/git-branch";

/// The icon drawn before the project's name: a folder, one outline that
/// stays clear at the bar's size.
const PROJECT_ICON: &str = "symbols/folder";

/// The agents segment's icon, a robot's head: an agent, never a brand, so
/// it is not taken for a quota's. Then what it calls an agent of no kind
/// it knows, and its words.
const AGENTS_ICON: &str = "symbols/hubot";
const UNKNOWN_AGENT: &str = "agent";
const ASKING: &str = "asking";
const WORKING: &str = "working";
const SHELLS: &str = "in the background";
const WAITING: &str = "waiting";
const AGENTS_CLICK_NOTE: &str = "Click to show them in Sessions: Gallery";
/// The command a click on the agents segment runs, its key named in the
/// tooltip.
const AGENTS_CLICK_COMMAND: &str = "sessions_gallery";
const COUNTS_SEPARATOR: &str = " \u{00b7} ";

/// The debugger segment's icons: the program stopped, and running.
const STOPPED_ICON: &str = "symbols/debug-pause";
const RUNNING_ICON: &str = "symbols/play-circle";

/// What the progress item's stop button's tooltip says before the task.
const CANCEL_TASK_TIP: &str = "Stop";

/// The id of the bell segment.
pub(in crate::window) const BELL_ID: &str = "winter.status.bell";

/// The id of the mode segment.
pub(in crate::window) const MODE_ID: &str = "winter.status.mode";

/// The names of the left side's host, project, and branch segments, for
/// their tooltips.
const HOST_ID: &str = "winter.status.host";
const PROJECT_ID: &str = "winter.status.project";
const BRANCH_ID: &str = "winter.status.branch";

/// The ids of the marks before the mode: typing goes to every pane, and a
/// macro is being recorded.
pub(in crate::window) const BROADCAST_ID: &str = "winter.status.broadcast";
pub(in crate::window) const RECORDING_ID: &str = "winter.status.recording";

/// The marks' icons, and what their tooltips say.
const BROADCAST_ICON: &str = "symbols/broadcast";
const BROADCAST_TIP: &str = "Typing into every pane";
const RECORDING_ICON: &str = "symbols/record";
const RECORDING_TIP: &str = "Recording a macro";

/// The icon of each mode.
const INSERT_ICON: &str = "symbols/cursor-text";
const NORMAL_ICON: &str = "symbols/cursor";
const REPLACE_ICON: &str = "symbols/replace";
const VISUAL_ICON: &str = "symbols/select-all";

/// The ids of the right side's segments, by their index: misty names a
/// clickable segment by a static id.
const SEGMENT_IDS: [&str; 16] = [
    "winter.status.0",
    "winter.status.1",
    "winter.status.2",
    "winter.status.3",
    "winter.status.4",
    "winter.status.5",
    "winter.status.6",
    "winter.status.7",
    "winter.status.8",
    "winter.status.9",
    "winter.status.10",
    "winter.status.11",
    "winter.status.12",
    "winter.status.13",
    "winter.status.14",
    "winter.status.15",
];

/// How long a directory's project and branch, read off the disk, stand
/// before they are read again: the bar is drawn every frame, each read
/// walks up the tree looking for `.git`, and a checkout shows this soon.
pub(in crate::window) const PLACE_FOR: Duration = Duration::from_secs(2);

// ========================================================================
// Data Structures
// ========================================================================

/// Where the right side's segments get what they say.
struct SegmentSources<'a> {
    /// The editor that has the keyboard, if an editor does.
    editor: Option<FocusedEditor>,
    /// Each extension segment's icon, by its full id.
    extension_icons: &'a HashMap<&'static str, IconKind>,
    /// What each extension segment shows, by its full id.
    extensions: &'a HashMap<&'static str, Status>,
    /// How the agents stand.
    agents: AgentSummary,
    /// The program being debugged, if one is.
    debugged: Option<DebugStanding>,
}

/// How the agents in the window's terminals stand, for the agents segment:
/// how many stand each way, and the same by kind.
#[derive(Debug, Default, Eq, PartialEq)]
pub(in crate::window) struct AgentSummary {
    /// The counts by the kind `settings.darl` names.
    by_kind: BTreeMap<String, Counts>,
    /// The counts across every kind.
    total: Counts,
}

/// How many agents ask you something, work, wait on their shells, and wait
/// for you.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Counts {
    asking: usize,
    shells: usize,
    waiting: usize,
    working: usize,
}

/// The status bar built for a frame: what it shows, and the tooltip of each
/// part that has one, by the part's id.
pub(in crate::window) struct DrawnStatus {
    pub(in crate::window) line: StatusLine,
    pub(in crate::window) tips: Vec<(&'static str, String)>,
}

/// What the focused editor gives the status bar: where its keys stand, and
/// the shorter form of each segment, if it has one, for a bar short of room.
struct FocusedEditor {
    shorts: Vec<Option<String>>,
    status: EditorStatus,
}

/// Where the focused tab's commands run and what it works in: the host,
/// its directory, and that directory's project and branch.
struct FocusedPlace {
    branch: Option<String>,
    cwd: Option<PathBuf>,
    host: Host,
    project: String,
}

/// How the bar shows a mode: its icon, in a color of the theme's palette, and
/// the name its tooltip says.
pub(in crate::window) struct ModeLook {
    /// The index of its color in the terminal's palette.
    ansi: usize,
    icon: &'static str,
    pub(in crate::window) name: &'static str,
}

/// The project and branch the status bar last read off the disk, for the
/// one tab it shows: read again when the tab or its directory changes, or
/// once [`PLACE_FOR`] has passed.
#[derive(Default)]
pub(in crate::window) struct PlaceCache(RefCell<Option<ReadPlace>>);

/// A directory's project and branch as read, for which tab, and when.
struct ReadPlace {
    branch: Option<String>,
    cwd: PathBuf,
    project: String,
    read_at: Instant,
    tab: TabId,
}

// ========================================================================
// PlaceCache Implementations
// ========================================================================

impl PlaceCache {
    /// The project and branch of `cwd`, tab `tab`'s directory, as of `now`.
    fn project_and_branch(&self, tab: TabId, cwd: &Path, now: Instant) -> (String, Option<String>) {
        let mut slot = self.0.borrow_mut();
        let fresh = slot
            .as_ref()
            .filter(|read| read.tab == tab && read.cwd == cwd && now < read.read_at + PLACE_FOR);
        if let Some(read) = fresh {
            return (read.project.clone(), read.branch.clone());
        }
        let (project, branch) = discover_project_and_branch(cwd);
        *slot = Some(ReadPlace {
            branch: branch.clone(),
            cwd: cwd.to_path_buf(),
            project: project.clone(),
            read_at: now,
            tab,
        });
        (project, branch)
    }
}

// ========================================================================
// App: status bar
// ========================================================================

impl App {
    /// Where tab `focused`'s commands run and what it works in.
    fn focused_place(&self, focused: &TabId) -> FocusedPlace {
        // Read through the terminal's own cache of its processes: the bar is
        // drawn every frame, and each fresh read is a few files of `/proc`.
        let terminal = self.open_tabs.terminal(focused);
        let facts = terminal.map(|terminal| terminal.title_facts());
        let reported_host = terminal.and_then(|terminal| terminal.scrollback().cwd_host());
        let host = place_host(
            facts
                .as_ref()
                .map_or(Host::Local, |facts| facts.host.clone()),
            reported_host,
        );
        let cwd = match facts {
            Some(facts) => facts.cwd.map(PathBuf::from),
            None => self
                .open_tabs
                .page(focused)
                .and_then(|slot| slot.page.cwd()),
        };
        // A directory on another machine is not looked for on this one: the
        // same path here is some other repository, or none.
        let (project, branch) = match (&host, &cwd) {
            (Host::Local, Some(cwd)) => {
                self.parts
                    .place
                    .project_and_branch(*focused, cwd, Instant::now())
            }
            _ => Default::default(),
        };
        FocusedPlace {
            branch,
            cwd,
            host,
            project,
        }
    }

    /// The status bar for tab `focused`, whose terminal is in `mode` (`None`
    /// for an editor): where commands run, the mode, the project and branch,
    /// the search, the segments, the bell, and what each part means.
    pub(in crate::window) fn build_status_bar(
        &self,
        mode: Option<Mode>,
        theme: &Theme,
        search: Option<StatusSearch>,
        focused: &TabId,
    ) -> DrawnStatus {
        let editor = self
            .open_tabs
            .page(focused)
            .map(|slot| FocusedEditor::of(&*slot.page));
        let editor_mode = editor.as_ref().and_then(|editor| editor.status.mode);
        let FocusedPlace {
            branch,
            cwd,
            host,
            project,
        } = self.focused_place(focused);
        let mut tips: Vec<(&'static str, String)> = place_tips(&host, &project, cwd, &branch);
        tips.extend(self.mode_tooltip().map(|tip| (MODE_ID, tip)));
        tips.extend(
            self.status_progress_tooltip()
                .map(|tip| (StatusSegment::PROGRESS_ID, tip)),
        );
        tips.extend(
            self.cancel_task_tooltip()
                .map(|tip| (StatusSegment::CANCEL_TASK_ID, tip)),
        );
        tips.push((BELL_ID, self.parts.bell_tooltip()));
        let mut marks = Vec::new();
        if self.term.broadcast {
            marks.push(mark(BROADCAST_ID, BROADCAST_ICON, ThemeToken::Warning));
            tips.push((BROADCAST_ID, BROADCAST_TIP.to_string()));
        }
        if self.input.macro_state.is_recording() {
            marks.push(mark(RECORDING_ID, RECORDING_ICON, ThemeToken::Danger));
            tips.push((RECORDING_ID, RECORDING_TIP.to_string()));
        }
        // A search being typed is shown in the find popup; the bar keeps
        // only how far it has got.
        let mut line = status_bar(
            mode,
            editor_mode,
            theme,
            host_segment(&host),
            marks,
            None,
            search,
            &self.config.status_bar,
        );
        if !project.is_empty() {
            let segment = StatusSegment::new(segment_text(&project)).with_name(PROJECT_ID);
            line = line.with_left(with_icon(segment, PROJECT_ICON));
        }
        if let Some(branch) = branch.filter(|branch| !branch.is_empty()) {
            let segment = StatusSegment::new(segment_text(&branch))
                .with_icon(BRANCH_ICON)
                .with_name(BRANCH_ID);
            line = line.with_left(segment);
        }
        // The running tasks' progress follows the message.
        let progress =
            StatusSegment::progress().with_details(self.config.status_bar.progress_details);
        line = line.with_after_primary(progress);
        let sources = SegmentSources {
            agents: self.agent_summary(),
            debugged: self.debug_standing(),
            editor,
            extension_icons: self.host.extensions.segment_icons(),
            extensions: self.host.extensions.segments(),
        };
        let segments = segments_of(
            &StatusSegmentKind::shown(),
            &self.config.status_bar.priority,
            &sources,
        );
        // An extension's segment is told of a click; the rest are only
        // named, for their tooltips.
        for (index, (kind, segment)) in segments.into_iter().enumerate() {
            if let Some(id) = SEGMENT_IDS.get(index)
                && let Some(tip) = self.segment_tooltip(kind, &segment)
            {
                tips.push((id, tip));
            }
            line = line.with_segment(match SEGMENT_IDS.get(index) {
                // An extension's segment is told of a click, and the
                // agents segment opens the Sessions gallery.
                Some(id)
                    if matches!(
                        kind,
                        StatusSegmentKind::Agents
                            | StatusSegmentKind::Debugger
                            | StatusSegmentKind::Extension(_)
                    ) =>
                {
                    segment.with_id(id)
                }
                Some(id) => segment.with_name(id),
                None => segment,
            });
        }
        let bell = self.parts.status_bell();
        let line = line.with_segment(
            StatusSegment::new(segment_text(""))
                .with_icon(bell.icon)
                .with_id(BELL_ID),
        );
        DrawnStatus { line, tips }
    }

    /// What the progress item leaves out while its details are hidden: the
    /// oldest task's step, for its tooltip.
    pub(in crate::window) fn status_progress_tooltip(&self) -> Option<String> {
        if self.config.status_bar.progress_details {
            return None;
        }
        let task = self.parts.notifier.tasks().first()?;
        task.step().map(str::to_owned)
    }

    /// What the stop button after the progress item stops, while the
    /// oldest task may be stopped: `Stop cargo build`.
    fn cancel_task_tooltip(&self) -> Option<String> {
        let task = self.parts.notifier.tasks().first()?;
        task.is_cancellable()
            .then(|| format!("{CANCEL_TASK_TIP} {}", task.title()))
    }

    /// What segment `segment`, said by `kind`, means, for its tooltip.
    fn segment_tooltip(&self, kind: StatusSegmentKind, segment: &StatusSegment) -> Option<String> {
        let clean = plain_text(segment.text());
        if clean.is_empty() {
            return None;
        }
        match kind {
            // An editor's segments say in words what they mean, or nothing,
            // rather than repeating themselves.
            StatusSegmentKind::Editor => {
                let focused = self.input_tab();
                let slot = self.open_tabs.page(&focused)?;
                slot.page.status_tooltip(&clean)
            }
            // An extension's says what the extension gave it, or nothing.
            StatusSegmentKind::Extension(id) => {
                self.host.extensions.segment_tip(id).map(str::to_owned)
            }
            StatusSegmentKind::Debugger => Some(self.debug_standing()?.tooltip()),
            StatusSegmentKind::Agents => {
                let keys = self.keymap.chord_hint(AGENTS_CLICK_COMMAND);
                Some(
                    self.agent_summary()
                        .tooltip(&with_keys(AGENTS_CLICK_NOTE, &keys)),
                )
            }
        }
    }

    /// Tell the extension whose segment is segment `idx` of the status bar's
    /// right side that it was clicked.
    pub(in crate::window) fn click_status_segment(&mut self, idx: usize) {
        match self.status_segment_at(idx) {
            Some((StatusSegmentKind::Extension(id), _)) => self.click_extension_segment(id),
            Some((StatusSegmentKind::Agents, _)) => self.open_sessions_overview(),
            Some((StatusSegmentKind::Debugger, _)) => self.show_debug_sidebar(),
            Some((StatusSegmentKind::Editor, _)) | None => {}
        }
    }

    /// How the agents in the window's terminals stand (see
    /// [`App::terminal_standing`]), by the kind its programs say each is.
    pub(in crate::window) fn agent_summary(&self) -> AgentSummary {
        let mut summary = AgentSummary::default();
        for (buffer, terminal) in self.open_tabs.terminals() {
            let Some(standing) = self.terminal_standing(buffer) else {
                continue;
            };
            let kind = self
                .agent_kind_in(&terminal.title_facts().programs)
                .map_or_else(|| UNKNOWN_AGENT.to_string(), |kind| kind.name.clone());
            summary.by_kind.entry(kind).or_default().add(standing);
            summary.total.add(standing);
        }
        summary
    }

    /// Segment `idx` of the status bar's right side, as the bar numbers them
    /// (dropped ones counted), with the kind that said it.
    pub(in crate::window) fn status_segment_at(
        &self,
        idx: usize,
    ) -> Option<(StatusSegmentKind, StatusSegment)> {
        let focused = self.input_tab();
        let editor = self
            .open_tabs
            .page(&focused)
            .map(|slot| FocusedEditor::of(&*slot.page));
        let sources = SegmentSources {
            agents: self.agent_summary(),
            debugged: self.debug_standing(),
            editor,
            extension_icons: self.host.extensions.segment_icons(),
            extensions: self.host.extensions.segments(),
        };
        segments_of(
            &StatusSegmentKind::shown(),
            &self.config.status_bar.priority,
            &sources,
        )
        .into_iter()
        .nth(idx)
    }
}

#[cfg(test)]
impl App {
    /// The tooltip the status bar built for the focused tab gives its part
    /// `id`, if any.
    pub(in crate::window) fn status_tip(&self, id: &str) -> Option<String> {
        let focused = self.input_tab();
        let drawn = self.build_status_bar(None, &Theme::default(), None, &focused);
        drawn
            .tips
            .into_iter()
            .find(|(part, _)| *part == id)
            .map(|(_, tip)| tip)
    }

    /// The tooltip of segment `index` of the status bar's right side.
    pub(in crate::window) fn status_segment_tip(&self, index: usize) -> Option<String> {
        self.status_tip(SEGMENT_IDS[index])
    }
}

// ========================================================================
// FocusedEditor
// ========================================================================

impl FocusedEditor {
    /// What `page` gives the bar while it has the keyboard.
    fn of(page: &dyn Page) -> Self {
        let status = page.status();
        let shorts = status
            .segments
            .iter()
            .map(|segment| page.status_short(segment))
            .collect();
        Self { shorts, status }
    }
}

// ========================================================================
// AgentSummary
// ========================================================================

impl AgentSummary {
    /// How many stand each way, across every kind, a count of none left
    /// out: `2 working · 1 waiting`.
    fn counts(&self) -> String {
        self.total.said(COUNTS_SEPARATOR)
    }

    /// Each kind of agent with how many of it stand each way, for the
    /// tooltip, a count of none left out (`2 working, 1 waiting`). Empty
    /// while no agent runs.
    fn kinds(&self) -> Vec<(&str, String)> {
        self.by_kind
            .iter()
            .map(|(kind, counts)| (kind.as_str(), counts.said(", ")))
            .collect()
    }

    /// What its segment says on hover: each kind by name with its counts,
    /// a line each, then `click`: what a click does.
    fn tooltip(&self, click: &str) -> String {
        self.kinds()
            .into_iter()
            .map(|(kind, counts)| format!("{kind}: {counts}"))
            .chain([click.to_string()])
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// ========================================================================
// Functions
// ========================================================================

// ========================================================================
// Counts Implementations
// ========================================================================

impl Counts {
    /// Count one more agent standing at `standing`; a running or stopped
    /// one, which no tab reports, counts nowhere.
    fn add(&mut self, standing: Standing) {
        match standing {
            Standing::Asking(_) => self.asking += 1,
            Standing::Working => self.working += 1,
            Standing::Background => self.shells += 1,
            Standing::Waiting => self.waiting += 1,
            Standing::Running | Standing::Stopped => {}
        }
    }

    /// Whether it counts none.
    fn is_empty(&self) -> bool {
        self.asking + self.working + self.shells + self.waiting == 0
    }

    /// The counts in words, joined by `separator`, a count of none left out.
    fn said(&self, separator: &str) -> String {
        [
            (self.asking, ASKING),
            (self.working, WORKING),
            (self.shells, SHELLS),
            (self.waiting, WAITING),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, words)| format!("{count} {words}"))
        .collect::<Vec<_>>()
        .join(separator)
    }
}

/// How `(mode, editor_mode)` is shown: a terminal's mode, or the same one of
/// an editor. `None` for an editor with no mode of its own.
pub(in crate::window) fn mode_look(
    mode: Option<Mode>,
    editor_mode: Option<EditMode>,
) -> Option<ModeLook> {
    let (ansi, icon, name) = match (mode, editor_mode) {
        (Some(Mode::Insert), _) | (None, Some(EditMode::Insert)) => (12, INSERT_ICON, "Insert"),
        (Some(Mode::Normal), _) | (None, Some(EditMode::Normal)) => (4, NORMAL_ICON, "Normal"),
        (Some(Mode::Visual), _) | (None, Some(EditMode::Visual)) => (6, VISUAL_ICON, "Visual"),
        (None, Some(EditMode::Replace)) => (12, REPLACE_ICON, "Replace"),
        (None, None) => return None,
    };
    Some(ModeLook { ansi, icon, name })
}

/// The status bar's left side, for a terminal in `mode`, or an editor in
/// `editor_mode` (`None` for both: an editor with no mode of its own, showing
/// no mode label): `host` where commands run, then the mode after `marks`
/// (broadcasting, recording), with `prompt` (its label, what is typed, and
/// the caret) or `search` in the primary text's place. The icons and
/// colors are shared, so an editor in Insert reads as a terminal in Insert
/// does.
#[allow(clippy::too_many_arguments)]
fn status_bar(
    mode: Option<Mode>,
    editor_mode: Option<EditMode>,
    theme: &Theme,
    host: Option<StatusSegment>,
    marks: Vec<StatusSegment>,
    prompt: Option<(&str, &str, usize)>,
    search: Option<StatusSearch>,
    config: &StatusBarConfig,
) -> StatusLine {
    let prompted = prompt.is_some();
    let mut line = StatusLine::new(search_text(search));
    if let Some((label, text, caret)) = prompt {
        line = line.with_prompt(label, text, caret);
    }
    if let Some(host) = host {
        line = line.with_left(host);
    }
    for mark in marks {
        line = line.with_left(mark);
    }
    let look = mode_look(mode, editor_mode).filter(|_| config.show_mode && !prompted);
    if let Some(look) = look {
        // An icon alone takes the color of its text, though it has none.
        let tint = StyledText::from(Span::new("", color(theme.ansi[look.ansi])));
        let segment = StatusSegment::new(tint).with_icon(look.icon);
        line = line.with_left(segment.with_name(MODE_ID));
    }
    line
}

/// A mark of the bar's left side, `icon` alone in the color `tint`: a state
/// that lasts until it is turned off.
fn mark(id: &'static str, icon: &str, tint: ThemeToken) -> StatusSegment {
    StatusSegment::new(segment_text(""))
        .with_icon(AnyIcon::from(icon).tinted(tint))
        .with_name(id)
}

/// Which match a search is on of how many it found, `3/17`, as the status
/// bar and the find card both say it; `None` while it found none.
pub(in crate::window) fn match_count(index: usize, total: usize) -> Option<String> {
    (total > 0).then(|| format!("{index}/{total}"))
}

/// What the bar says of `search`: its query after `/` (or `?` backward),
/// then which match of how many; nothing without one.
fn search_text(search: Option<StatusSearch>) -> StyledText {
    let Some(search) = search else {
        return StyledText::new();
    };
    let prefix = if search.reverse { '?' } else { '/' };
    let count = match_count(search.match_index, search.match_total)
        .map_or_else(String::new, |count| format!("  {count}"));
    StyledText::plain(
        format!("{prefix}{}{count}", search.query),
        TextColor::Token(ThemeToken::Foreground),
    )
}

/// What the left side's host, project, and branch segments mean, for
/// their tooltips: where commands run, the project and the directory worked
/// in, the branch.
fn place_tips(
    host: &Host,
    project: &str,
    cwd: Option<PathBuf>,
    branch: &Option<String>,
) -> Vec<(&'static str, String)> {
    let mut tips = Vec::new();
    match host {
        Host::Container(name) => {
            tips.push((HOST_ID, format!("Commands run in the container {name}")));
        }
        Host::Ssh(name) => tips.push((HOST_ID, format!("Commands run on {name} over SSH"))),
        Host::Local => {}
    }
    if let Some(cwd) = cwd {
        let dir = winter_model::path::abbreviate_home(&cwd);
        tips.push((PROJECT_ID, format!("Project {project}, working in {dir}")));
    }
    if let Some(branch) = branch {
        tips.push((BRANCH_ID, format!("Git branch {branch}")));
    }
    tips
}

/// How the status bar names where commands run: nothing for this local
/// machine (so the mode indicator sits directly at the left edge), or the
/// name of a remote host or a container after its icon.
fn host_segment(host: &Host) -> Option<StatusSegment> {
    let (icon, name) = match host {
        Host::Container(name) => (CONTAINER_HOST_ICON, name),
        Host::Local => return None,
        Host::Ssh(name) => (SSH_HOST_ICON, name),
    };
    Some(
        StatusSegment::new(segment_text(name))
            .with_icon(icon)
            .with_name(HOST_ID),
    )
}

/// The right side's segments for `kinds`, in their order, each beside the
/// kind it is for. A kind with nothing to say (an extension's told nothing,
/// no editor focused) shows nothing. Each
/// holds on by its place in `priority`, the first listed longest; with none
/// listed they all rank alike and the bar drops from the left.
fn segments_of(
    kinds: &[StatusSegmentKind],
    priority: &[StatusSegmentKind],
    sources: &SegmentSources,
) -> Vec<(StatusSegmentKind, StatusSegment)> {
    kinds
        .iter()
        .flat_map(|kind| {
            let rank = priority
                .iter()
                .position(|listed| listed == kind)
                .map_or(0, |at| (priority.len() - at) as u32);
            let segments = match kind {
                StatusSegmentKind::Editor => editor_segments(sources),
                StatusSegmentKind::Agents => agents_segment(sources),
                StatusSegmentKind::Debugger => debugger_segment(sources),
                StatusSegmentKind::Extension(id) => extension_segment(sources, id),
            };
            segments
                .into_iter()
                .map(move |segment| (*kind, segment.with_priority(rank)))
        })
        .collect()
}

/// Each fact the focused editor reports, as a segment of its own so the bar
/// drops them one at a time when short of room. The editor's icon is left to
/// its tab, which already shows which editor is open.
fn editor_segments(sources: &SegmentSources) -> Vec<StatusSegment> {
    let Some(editor) = &sources.editor else {
        return Vec::new();
    };
    editor
        .status
        .segments
        .iter()
        .zip(&editor.shorts)
        .map(|(text, short)| {
            let segment = StatusSegment::new(segment_text(&widened(text)));
            match short {
                Some(short) => segment.with_short(segment_text(&widened(short))),
                None => segment,
            }
        })
        .collect()
}

/// The agents segment: one part, the agents' icon, then how many work and
/// how many wait, across every kind; each kind is named on hover. Nothing
/// while no agent runs.
fn agents_segment(sources: &SegmentSources) -> Vec<StatusSegment> {
    let summary = &sources.agents;
    if summary.total.is_empty() {
        return Vec::new();
    }
    vec![with_icon(
        StatusSegment::new(segment_text(&summary.counts())),
        AGENTS_ICON,
    )]
}

/// The debugger's segment: a symbol for whether the program runs or is
/// stopped, then its name. Nothing while nothing is debugged.
fn debugger_segment(sources: &SegmentSources) -> Vec<StatusSegment> {
    let Some(standing) = &sources.debugged else {
        return Vec::new();
    };
    let icon = match standing.stopped {
        true => STOPPED_ICON,
        false => RUNNING_ICON,
    };
    let segment = StatusSegment::new(segment_text(&standing.name));
    vec![with_icon(segment, icon)]
}

/// What the extension segment `id` was last told to show, if anything:
/// after its icon, shortened as the extension said where the bar is short
/// of room. A stale one is drawn as plainly as a fresh one: the bar dims no
/// words, which would only make them hard to read.
fn extension_segment(sources: &SegmentSources, id: &str) -> Vec<StatusSegment> {
    sources
        .extensions
        .get(id)
        .map(|status| {
            let segment = StatusSegment::new(segment_text(&widened(&status.text)));
            let icon = sources.extension_icons.get(id);
            let segment = match icon.and_then(crate::icons::colored_icon) {
                Some(icon) => segment.with_icon(icon),
                None => segment,
            };
            match &status.short {
                Some(short) => segment.with_short(segment_text(&widened(short))),
                None => segment,
            }
        })
        .into_iter()
        .collect()
}

/// `segment` after the icon named `icon`, drawn in its own colors.
fn with_icon(segment: StatusSegment, icon: &str) -> StatusSegment {
    segment.with_icon(AnyIcon::from(icon).colored())
}

/// `text` as a segment of the bar shows it, in the text color.
fn segment_text(text: &str) -> StyledText {
    StyledText::plain(text, TextColor::Token(ThemeToken::Foreground))
}

/// Misty's text color for Winter's `color`.
fn color(color: ThemeRgb) -> TextColor {
    TextColor::Rgba(Rgba::new(color.r, color.g, color.b, u8::MAX))
}

/// `text` with each [`THIN_SPACE`] a whole space, as the bar's cells draw
/// it.
fn widened(text: &str) -> String {
    text.replace(THIN_SPACE, " ")
}

/// What `text` says, without its colors.
fn plain_text(text: &StyledText) -> String {
    text.spans().iter().map(|span| span.text.as_str()).collect()
}

/// Find the project name and branch for `dir`.
///
/// If `dir` sits inside a working tree of any version control tool, returns
/// its root folder's name as the project name, and for git the current
/// branch name (or short commit hash if detached).
/// Elsewhere, returns `dir`'s folder name as the project name with no branch.
pub fn discover_project_and_branch(dir: &Path) -> (String, Option<String>) {
    if let Some(root) = winter_base::project::repository_root(dir) {
        let project_name = root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let dot_git = root.join(".git");
        let branch = dot_git
            .exists()
            .then(|| resolve_git_branch(&dot_git, &root))
            .flatten();
        return (project_name, branch);
    }

    let project_name = if let Some(home) = winter_base::paths::home_dir() {
        if dir == home {
            "~".to_string()
        } else {
            dir.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string()
        }
    } else {
        dir.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string()
    };
    (project_name, None)
}

/// Where a terminal's commands run: `host` as its processes say, unless they
/// say this machine while its shell reports a directory on `reported`, the
/// host its last OSC 7 named, which is another one (an `ssh` they did not
/// show, run under `tmux` or `mosh`).
fn place_host(host: Host, reported: Option<&str>) -> Host {
    match (host, reported) {
        (Host::Local, Some(name)) if !is_local_host(name) => Host::Ssh(name.to_string()),
        (host, _) => host,
    }
}

/// Read the current Git branch name from `.git` (or a worktree gitdir file).
fn resolve_git_branch(dot_git: &Path, repo_root: &Path) -> Option<String> {
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if dot_git.is_file() {
        let content = std::fs::read_to_string(dot_git).ok()?;
        let gitdir_str = content.trim().strip_prefix("gitdir:")?.trim();
        let gitdir_path = Path::new(gitdir_str);
        let resolved = if gitdir_path.is_relative() {
            repo_root.join(gitdir_path)
        } else {
            gitdir_path.to_path_buf()
        };
        resolved.join("HEAD")
    } else {
        return None;
    };

    let content = std::fs::read_to_string(head_path).ok()?;
    let trimmed = content.trim();
    if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
        Some(branch.to_string())
    } else if let Some(branch) = trimmed.strip_prefix("ref: ") {
        Some(branch.to_string())
    } else if !trimmed.is_empty() {
        let short = if trimmed.len() > 7 {
            &trimmed[..7]
        } else {
            trimmed
        };
        Some(format!("({short})"))
    } else {
        None
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use crate::window::notices::{BELL_ICON, BELL_UNREAD_ICON};

    #[test]
    fn test_a_mercurial_project_is_named_for_its_root_with_no_branch() {
        let base = std::env::temp_dir().join(format!("winter-sb-hg-{}", std::process::id()));
        let deep = base.join("shop").join("src");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir_all(base.join("shop").join(".hg")).unwrap();
        assert_eq!(
            discover_project_and_branch(&deep),
            ("shop".to_string(), None)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_the_agents_segment_is_one_part_with_the_agents_icon_never_a_brand() {
        let segment = |working: usize, waiting: usize| {
            let counts = Counts {
                asking: 0,
                shells: 0,
                waiting,
                working,
            };
            let sources = SegmentSources {
                agents: AgentSummary {
                    by_kind: BTreeMap::from([("claude".to_string(), counts)]),
                    total: counts,
                },
                debugged: None,
                editor: None,
                extension_icons: &HashMap::new(),
                extensions: &HashMap::new(),
            };
            agents_segment(&sources)
        };
        assert!(segment(0, 0).is_empty(), "no agent runs: no segment");
        let working = segment(2, 0);
        assert_eq!(working.len(), 1, "one part for every kind");
        assert_eq!(*working[0].text(), segment_text("2 working"));
        assert_eq!(
            *segment(2, 1)[0].text(),
            segment_text("2 working \u{00b7} 1 waiting")
        );
        assert!(crate::icons::contains(AGENTS_ICON), "bundled");
    }

    #[test]
    fn test_the_agents_segment_counts_an_agent_waiting_on_its_shells_apart() {
        let (mut app, tab) = crate::window::test_support::app_pane_and_id();
        let tab = app.open_tabs.buffer_of(&tab).expect("a terminal");
        app.take_hook_state(tab, crate::control::AgentState::Waiting);
        assert_eq!(app.agent_summary().counts(), "1 waiting");
        app.busy
            .background
            .insert(tab, vec!["npm run dev".to_string()]);
        assert_eq!(app.agent_summary().counts(), "1 in the background");
        let asking = crate::control::AgentState::Asking(crate::control::AskKind::Question);
        app.take_hook_state(tab, asking);
        assert_eq!(app.agent_summary().counts(), "1 asking");
    }

    #[test]
    fn test_the_agents_segment_counts_each_kind_and_names_them_on_hover() {
        let mut summary = AgentSummary::default();
        assert!(summary.kinds().is_empty(), "no agent runs: no segment");
        let counts = |working, shells, waiting| Counts {
            asking: 0,
            shells,
            waiting,
            working,
        };
        summary
            .by_kind
            .insert("claude".to_string(), counts(2, 1, 1));
        summary.by_kind.insert("codex".to_string(), counts(0, 0, 1));
        assert_eq!(
            summary.kinds(),
            [
                (
                    "claude",
                    "2 working, 1 in the background, 1 waiting".to_string()
                ),
                ("codex", "1 waiting".to_string())
            ],
            "a count of none left out"
        );
        assert_eq!(
            summary.tooltip(AGENTS_CLICK_NOTE),
            format!(
                "claude: 2 working, 1 in the background, 1 waiting\ncodex: 1 waiting\n{AGENTS_CLICK_NOTE}"
            )
        );
        assert_eq!(
            StatusSegmentKind::from_name("agents"),
            Some(StatusSegmentKind::Agents)
        );
        assert!(
            StatusSegmentKind::shown().contains(&StatusSegmentKind::Agents),
            "always shown"
        );
        // The tool leads, then the agents, before the extensions' quotas.
        let shown = StatusSegmentKind::shown();
        assert_eq!(
            shown[..3],
            [
                StatusSegmentKind::Editor,
                StatusSegmentKind::Debugger,
                StatusSegmentKind::Agents
            ]
        );
    }

    #[test]
    fn test_the_project_icon_is_one_the_icon_set_has() {
        // A name the set lacks would draw the glyph instead, silently.
        assert!(crate::icons::contains(PROJECT_ICON));
    }

    fn shown_mode() -> StatusBarConfig {
        StatusBarConfig {
            show_mode: true,
            ..StatusBarConfig::default()
        }
    }

    fn bar(mode: Option<Mode>, editor_mode: Option<EditMode>, cfg: &StatusBarConfig) -> StatusLine {
        status_bar(
            mode,
            editor_mode,
            &Theme::dark(),
            None,
            Vec::new(),
            None,
            None,
            cfg,
        )
    }

    /// The icon of `line`'s part `id`, if it has the part.
    fn icon_of(line: &StatusLine, id: &str) -> Option<String> {
        let segment = line.left().iter().find(|it| it.id() == Some(id))?;
        segment.icon()?.name().map(str::to_string)
    }

    /// The mode's icon, if `line` shows a mode.
    fn mode(line: &StatusLine) -> Option<String> {
        icon_of(line, MODE_ID)
    }

    /// The color the mode's icon takes, if `line` shows a mode.
    fn accent(line: &StatusLine) -> Option<TextColor> {
        let segment = line.left().iter().find(|it| it.id() == Some(MODE_ID))?;
        segment.text().spans().first().map(|span| span.color)
    }

    #[test]
    fn test_status_bar_shows_each_mode_by_its_icon() {
        let cfg = shown_mode();
        for (terminal, editor, icon) in [
            (Some(Mode::Insert), None, INSERT_ICON),
            (Some(Mode::Normal), None, NORMAL_ICON),
            (Some(Mode::Visual), None, VISUAL_ICON),
            (None, Some(EditMode::Replace), REPLACE_ICON),
        ] {
            assert_eq!(mode(&bar(terminal, editor, &cfg)).as_deref(), Some(icon));
        }
        assert_ne!(
            accent(&bar(Some(Mode::Insert), None, &cfg)),
            accent(&bar(Some(Mode::Normal), None, &cfg))
        );
    }

    #[test]
    fn test_a_focused_editor_puts_its_own_mode_in_the_bar() {
        // An editor in Insert reads as a terminal in Insert does, and an
        // editor with no mode of its own shows none.
        let cfg = shown_mode();
        let insert = bar(None, Some(EditMode::Insert), &cfg);
        assert_eq!(mode(&insert).as_deref(), Some(INSERT_ICON));
        assert_eq!(
            accent(&insert),
            accent(&bar(Some(Mode::Insert), None, &cfg))
        );
        assert_eq!(mode(&bar(None, None, &cfg)), None);
    }

    #[test]
    fn test_marks_lead_the_mode_and_say_what_they_mean() {
        let (mut app, tab) = crate::window::test_support::app_pane_and_id();
        app.term.broadcast = true;
        app.input.macro_state.recording = Some('a');
        let drawn = app.build_status_bar(Some(Mode::Normal), &Theme::dark(), None, &tab);
        let ids: Vec<_> = drawn.line.left().iter().filter_map(|it| it.id()).collect();
        assert!(
            ids.starts_with(&[BROADCAST_ID, RECORDING_ID, MODE_ID]),
            "{ids:?}"
        );
        for id in [BROADCAST_ID, RECORDING_ID] {
            assert!(icon_of(&drawn.line, id).is_some(), "{id}");
            assert!(drawn.tips.iter().any(|(tip, _)| *tip == id), "{id}");
        }
    }

    #[test]
    fn test_no_part_of_the_status_bar_spells_an_icon_as_a_character() {
        // A character's size and place are its font's, never the icons'.
        let symbols = '\u{2190}'..='\u{2bff}';
        let (mut app, tab) = crate::window::test_support::app_pane_and_id();
        app.term.broadcast = true;
        app.input.macro_state.recording = Some('a');
        for mode in [Mode::Insert, Mode::Normal, Mode::Visual] {
            let line = app
                .build_status_bar(Some(mode), &Theme::dark(), None, &tab)
                .line;
            for part in line.left().iter().chain(line.right()) {
                let said = plain_text(part.text());
                assert!(!said.contains(|c| symbols.contains(&c)), "{said}");
            }
        }
    }

    #[test]
    fn test_status_bar_show_mode_toggle_hides_mode_label() {
        let shown = StatusBarConfig::default();
        let hidden = StatusBarConfig {
            show_mode: false,
            ..StatusBarConfig::default()
        };
        assert_eq!(mode(&bar(Some(Mode::Normal), None, &hidden)), None);
        assert_eq!(
            mode(&bar(Some(Mode::Normal), None, &shown)).as_deref(),
            Some(NORMAL_ICON)
        );
    }

    #[test]
    fn test_status_bar_prompt_suppresses_mode_label() {
        let theme = Theme::dark();
        let cfg = shown_mode();
        let prompt = Some(("/", "foo", 3));
        let bar = status_bar(
            Some(Mode::Normal),
            None,
            &theme,
            None,
            Vec::new(),
            prompt,
            None,
            &cfg,
        );
        assert_eq!(mode(&bar), None, "prompt suppresses mode label");
        let prompt = bar.prompt().expect("the prompt is in the bar");
        assert_eq!(
            (prompt.label(), prompt.text(), prompt.caret()),
            ("/", "foo", 3)
        );
    }

    #[test]
    fn test_status_bar_carries_the_search_it_is_given() {
        let theme = Theme::dark();
        let cfg = StatusBarConfig::default();
        let search = StatusSearch {
            query: "foo".to_string(),
            match_index: 1,
            match_total: 3,
            reverse: false,
        };
        let bar = status_bar(
            Some(Mode::Normal),
            None,
            &theme,
            None,
            Vec::new(),
            None,
            Some(search),
            &cfg,
        );
        assert_eq!(plain_text(bar.primary()), "/foo  1/3");
        let unsearched = status_bar(
            Some(Mode::Normal),
            None,
            &theme,
            None,
            Vec::new(),
            None,
            None,
            &cfg,
        );
        assert_eq!(plain_text(unsearched.primary()), "");
    }

    #[test]
    fn test_segments_follow_the_configured_order_and_skip_what_has_nothing_to_say() {
        let extensions = HashMap::from([("probe.said", Status::new("said"))]);
        let icons = HashMap::new();
        let sources = SegmentSources {
            agents: AgentSummary::default(),
            debugged: None,
            editor: Some(FocusedEditor {
                shorts: vec![None, Some("12:5 340L".to_string())],
                status: EditorStatus {
                    mode: None,
                    segments: vec!["E2 W1".to_string(), "12:5 340 lines".to_string()],
                },
            }),
            extension_icons: &icons,
            extensions: &extensions,
        };
        let kinds = [
            StatusSegmentKind::Editor,
            StatusSegmentKind::Extension("probe.said"),
            StatusSegmentKind::Extension("probe.quiet"),
        ];
        let texts: Vec<String> = segments_of(&kinds, &[], &sources)
            .into_iter()
            .map(|(_, segment)| plain_text(segment.text()))
            .collect();
        assert_eq!(
            texts,
            ["E2 W1", "12:5 340 lines", "said"],
            "the editor's facts apart and no icon, an extension's segment as told \
             and one told nothing silent"
        );
        let shorts: Vec<Option<String>> = segments_of(&kinds, &[], &sources)
            .into_iter()
            .map(|(_, segment)| segment.short().map(plain_text))
            .collect();
        assert_eq!(
            shorts,
            [None, Some("12:5 340L".to_string()), None],
            "an editor's segment cut where the bar is short of room, as it says"
        );
        let said_by: Vec<StatusSegmentKind> = segments_of(&kinds, &[], &sources)
            .into_iter()
            .map(|(kind, _)| kind)
            .collect();
        assert_eq!(
            said_by,
            [
                StatusSegmentKind::Editor,
                StatusSegmentKind::Editor,
                StatusSegmentKind::Extension("probe.said"),
            ],
            "a click on the third segment is on the extension's, not the third kind named"
        );
        assert!(segments_of(&[], &[], &sources).is_empty(), "nothing named");
        let ranked = segments_of(&kinds, &[StatusSegmentKind::Editor], &sources);
        let ranks: Vec<u32> = ranked
            .iter()
            .map(|(_, segment)| segment.priority())
            .collect();
        assert_eq!(
            ranks,
            [1, 1, 0],
            "the listed editor outranks the unlisted extension"
        );
    }

    #[test]
    fn test_an_extension_s_segment_shows_all_it_was_told() {
        // A status given in parts drew its text with the last one's tooltip.
        let status = Status::new("42%\u{2009}14:05")
            .with_short("42%")
            .with_stale(true);
        let extensions = HashMap::from([("probe.quiet", status)]);
        let icon = IconKind::Named {
            name: AGENTS_ICON.to_string(),
        };
        let icons = HashMap::from([("probe.quiet", icon)]);
        let sources = SegmentSources {
            agents: AgentSummary::default(),
            debugged: None,
            editor: None,
            extension_icons: &icons,
            extensions: &extensions,
        };
        let [segment] = <[StatusSegment; 1]>::try_from(extension_segment(&sources, "probe.quiet"))
            .unwrap_or_else(|_| panic!("one segment"));
        assert_eq!(
            plain_text(segment.text()),
            "42% 14:05",
            "a thin space widened"
        );
        assert_eq!(
            segment.short().map(plain_text).as_deref(),
            Some("42%"),
            "shortened as told"
        );
        assert!(!segment.is_stale(), "never dimmed, out of date or not");
        assert!(segment.icon().is_some(), "after its icon");
    }

    #[test]
    fn test_the_host_segment_is_none_here_and_an_icon_then_the_name_elsewhere() {
        assert_eq!(host_segment(&Host::Local), None);
        let shown = |host: Host| {
            let segment = host_segment(&host).expect("a segment");
            (
                segment.icon().and_then(AnyIcon::name).map(str::to_string),
                plain_text(segment.text()),
            )
        };
        assert_eq!(
            shown(Host::Container("my-docker".to_string())),
            (
                Some(CONTAINER_HOST_ICON.to_string()),
                "my-docker".to_string()
            )
        );
        assert_eq!(
            shown(Host::Ssh("my-remote".to_string())),
            (Some(SSH_HOST_ICON.to_string()), "my-remote".to_string())
        );
    }

    #[test]
    fn test_every_icon_the_status_bar_names_is_bundled_and_parses() {
        let icons = crate::icons::icon_set();
        for name in [
            BELL_ICON,
            BELL_UNREAD_ICON,
            BRANCH_ICON,
            BROADCAST_ICON,
            CONTAINER_HOST_ICON,
            INSERT_ICON,
            NORMAL_ICON,
            RECORDING_ICON,
            REPLACE_ICON,
            SSH_HOST_ICON,
            VISUAL_ICON,
        ] {
            assert!(icons.get(name).is_some(), "{name}");
        }
        assert_eq!(
            BRANCH_ICON,
            format!("symbols/{BRANCH_SYMBOL}"),
            "a terminal's header draws the same branch"
        );
    }

    #[test]
    fn test_a_place_is_read_off_the_disk_again_only_when_it_changes_or_goes_stale() {
        // Read every frame, the walk up the tree stalled the window on a slow
        // filesystem; read once and kept, a checkout never showed.
        let base = std::env::temp_dir().join(format!("winter-sb-cache-{}", std::process::id()));
        let repo = base.join("repo");
        let other = base.join("other");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(other.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(other.join(".git/HEAD"), "ref: refs/heads/dev\n").unwrap();
        let cache = PlaceCache::default();
        let start = Instant::now();
        let read = |tab, cwd: &Path, at| cache.project_and_branch(TabId(tab), cwd, at);
        assert_eq!(
            read(1, &repo, start),
            ("repo".to_string(), Some("main".to_string()))
        );

        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/topic\n").unwrap();
        assert_eq!(
            read(1, &repo, start).1.as_deref(),
            Some("main"),
            "kept within its time"
        );
        assert_eq!(
            read(1, &other, start).1.as_deref(),
            Some("dev"),
            "a `cd` is read at once"
        );
        assert_eq!(
            read(2, &repo, start).1.as_deref(),
            Some("topic"),
            "so is another tab"
        );
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/later\n").unwrap();
        assert_eq!(
            read(2, &repo, start + PLACE_FOR).1.as_deref(),
            Some("later"),
            "a checkout shows once the time is up"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_a_shell_reporting_another_machine_is_taken_to_be_there() {
        // Its path looked up here named a local repository the bar then showed.
        assert_eq!(
            place_host(Host::Local, Some("far-box")),
            Host::Ssh("far-box".to_string())
        );
        assert_eq!(place_host(Host::Local, Some("localhost")), Host::Local);
        assert_eq!(place_host(Host::Local, None), Host::Local);
        let container = Host::Container("db".to_string());
        assert_eq!(
            place_host(container.clone(), Some("far-box")),
            container,
            "its processes say better"
        );
    }

    #[test]
    fn test_discover_project_and_branch_git_repo_and_subdirectories() {
        let base = std::env::temp_dir().join(format!("winter-sb-git-{}", std::process::id()));
        let repo_root = base.join("my-awesome-project");
        let git_dir = repo_root.join(".git");
        let sub_dir = repo_root.join("src").join("nested");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/feature/awesome\n").unwrap();

        // From root
        let (project, branch) = discover_project_and_branch(&repo_root);
        assert_eq!(project, "my-awesome-project");
        assert_eq!(branch, Some("feature/awesome".to_string()));

        // From nested subdirectory
        let (project_sub, branch_sub) = discover_project_and_branch(&sub_dir);
        assert_eq!(project_sub, "my-awesome-project");
        assert_eq!(branch_sub, Some("feature/awesome".to_string()));

        // Detached HEAD
        std::fs::write(
            git_dir.join("HEAD"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4\n",
        )
        .unwrap();
        let (project_det, branch_det) = discover_project_and_branch(&repo_root);
        assert_eq!(project_det, "my-awesome-project");
        assert_eq!(branch_det, Some("(e3b0c44)".to_string()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_discover_project_and_branch_worktree() {
        let base = std::env::temp_dir().join(format!("winter-sb-wt-{}", std::process::id()));
        let actual_git_dir = base.join("actual_git_dir");
        let worktree_dir = base.join("worktree-project");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&actual_git_dir).unwrap();
        std::fs::create_dir_all(&worktree_dir).unwrap();
        std::fs::write(actual_git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            worktree_dir.join(".git"),
            format!("gitdir: {}\n", actual_git_dir.display()),
        )
        .unwrap();

        let (project, branch) = discover_project_and_branch(&worktree_dir);
        assert_eq!(project, "worktree-project");
        assert_eq!(branch, Some("main".to_string()));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn test_discover_project_and_branch_non_git() {
        let base = std::env::temp_dir().join(format!("winter-sb-nongit-{}", std::process::id()));
        let dir = base.join("plain-folder");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&dir).unwrap();

        let (project, branch) = discover_project_and_branch(&dir);
        assert_eq!(project, "plain-folder");
        assert_eq!(branch, None);

        let _ = std::fs::remove_dir_all(&base);
    }
}
