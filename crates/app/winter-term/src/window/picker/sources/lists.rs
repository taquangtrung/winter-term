//! The pickers over what the window holds, each a listing built afresh when
//! it opens and when it is resumed: the recent list (`C-S-z`), the buffers
//! (`C-x C-b`), the panes, the directories the shells were in, the clipboard
//! history, and the shell history.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use misty::picker::{MultiSource, PreviewKind, Row, RowKey};
use winter_model::layout::TabId;
use winter_model::paint::IconKind;
use winter_model::path::abbreviate_home;

use super::listing::{Entry, Listing};
use super::subject::{BufferRow, Subject};
use crate::window::App;
use crate::window::editor::buffers::{BufferId, buffer_label, tab_icon};
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::IconRow;
use crate::window::picker::{FilePreview, Preview};
use crate::window::recent::merged;

// ========================================================================
// Constants
// ========================================================================

/// What a buried buffer's row says at its right.
pub(in crate::window) const BURIED_HINT: &str = "buried";

/// What a Floating Terminal's row says at its right.
pub(in crate::window) const FLOATING_HINT: &str = "floating";

/// What each listing is headed by.
const QUICK_OPEN_TITLE: &str = "Quick Open";
const BUFFERS_TITLE: &str = "Buffers";
const PANES_TITLE: &str = "Panes: a tab's number goes straight to it";
const RECENT_DIRS_TITLE: &str = "Recent directories: Enter changes to one";
const CLIP_HISTORY_TITLE: &str = "Clipboard history: Enter pastes one";
const HISTORY_TITLE: &str = "Shell history: newest first, Enter inserts it";

/// The ids of the clipboard history and the shell history, pickers that act on
/// the terminal in front.
pub(in crate::window) const CLIP_HISTORY: &str = "clip_history";
pub(in crate::window) const SHELL_HISTORY: &str = "shell_history";

/// Section headings in Quick Open.
const SECTION_BUFFERS: &str = "Buffers";
const SECTION_PAGES: &str = "Pages";
const SECTION_FILES: &str = "Files";
const SECTION_DIRS: &str = "Directories";

/// How much of a copied text's first line its row shows.
const CLIP_PREVIEW_CHARS: usize = 120;

/// How many commands of the shell's history are listed.
const HISTORY_MAX: usize = 500;

/// The history files looked for in the home directory, after `$HISTFILE`.
const HISTORY_FILES: [&str; 2] = [".zsh_history", ".bash_history"];

/// zsh's meta byte: in its history file a byte that is not plain text is
/// written as this, then the byte with [`ZSH_META_FLIP`] flipped.
const ZSH_META: u8 = 0x83;
const ZSH_META_FLIP: u8 = 0x20;

// ========================================================================
// App: the listings
// ========================================================================

impl App {
    /// The recent picker: open pane tabs, buried buffers, recently opened
    /// files, and recent directories, each from its own source under a
    /// section heading. A local file or directory that is gone is left out,
    /// and a file a tab or a buried buffer holds is offered only as that tab
    /// or buffer.
    pub(in crate::window) fn recent_listing(&self) -> MultiSource<WindowOutcome, Preview> {
        let saved = crate::config::load_state();
        MultiSource::new("recent", QUICK_OPEN_TITLE)
            .placeholder("Buffer, page, file, or directory")
            .preview(PreviewKind::Panel)
            .section(SECTION_BUFFERS, self.recent_buffers_source())
            .section(SECTION_PAGES, self.recent_pages_source())
            .section(SECTION_FILES, self.recent_files_source(saved.recent_files))
            .section(SECTION_DIRS, self.recent_dirs_source(saved.recent_dirs))
    }

    /// Every buffer for the recent picker, terminals' included: the ones
    /// shown, in pane order, each gone to in the tab showing it, then the
    /// Floating Terminals, then the buried ones, the most recently buried
    /// first. A buffer several tabs show is one row, gone to in the first of
    /// them.
    fn recent_buffers_source(&self) -> Listing {
        let mut list = Listing::new("recent_buffers", SECTION_BUFFERS);
        let mut listed = HashSet::new();
        for (pane_index, tabs) in self.layout().pane_members().into_iter().enumerate() {
            for tab in tabs {
                // A page holds no buffer to list; a buffer is listed once.
                let Some(buffer) = self.open_tabs.buffer_of(&tab) else {
                    continue;
                };
                if listed.insert(buffer) {
                    let row = self.tab_row(tab).with_hint(pane_hint(pane_index));
                    list.push(shown_buffer_entry(row, buffer, tab));
                }
            }
        }
        for entry in self
            .floating_entries()
            .into_iter()
            .chain(self.buried_entries())
        {
            list.push(entry);
        }
        list
    }

    /// The open pages for the recent picker, in pane order: Winter's own
    /// state, which holds no buffer.
    fn recent_pages_source(&self) -> Listing {
        let mut list = Listing::new("recent_pages", SECTION_PAGES);
        for (pane_index, tabs) in self.layout().pane_members().into_iter().enumerate() {
            for tab in tabs {
                if let Some(slot) = self.open_tabs.page(&tab)
                    && slot.buffer.is_none()
                {
                    let row = self.tab_row(tab).with_hint(pane_hint(pane_index));
                    list.push(Entry::new(row, WindowOutcome::FocusTab(tab)));
                }
            }
        }
        list
    }

    /// Recently opened files source for the recent picker, excluding files
    /// already held by an open or buried tab.
    fn recent_files_source(&self, saved: Vec<PathBuf>) -> Listing {
        let mut list = Listing::new("recent_files", SECTION_FILES).preview(PreviewKind::Panel);
        for path in merged([self.recent.files.clone(), saved]) {
            // A remote file is offered without a round trip to check on it.
            if winter_base::remote::parse(&path).is_none() && !path.is_file() {
                continue;
            }
            if self.any_buffer_holding(None, &path).is_some() {
                continue;
            }
            let row = Row::new(RowKey(0), abbreviate_home(&path)).with_icon_kind(file_icon(&path));
            let preview = Preview::File(FilePreview {
                column: None,
                line: 1,
                path: path.clone(),
            });
            list.push(Entry::showing(row, Subject::File(path)).with_preview(preview));
        }
        list
    }

    /// Recently visited directories source for the recent picker.
    fn recent_dirs_source(&self, saved: Vec<PathBuf>) -> Listing {
        let mut list = Listing::new("recent_dirs", SECTION_DIRS);
        for path in merged([self.recent.dirs.clone(), saved, self.shell_dirs()]) {
            if !path.is_dir() {
                continue;
            }
            let row = Row::new(RowKey(0), abbreviate_home(&path)).with_icon_kind(dir_icon(&path));
            list.push(Entry::showing(row, Subject::Dir(path)));
        }
        list
    }

    /// The buffer list: every terminal tab in pane order, then the Floating
    /// Terminals, then the buried buffers, the most recently buried first,
    /// then the buffers shown, one
    /// row each however many tabs show it. A page holds no buffer, so none
    /// is listed.
    pub(in crate::window) fn buffer_listing(&self) -> Listing {
        let mut list = Listing::new("buffers", BUFFERS_TITLE).placeholder("Buffer name");
        let mut shown = Vec::new();
        let mut listed = HashSet::new();
        for (pane_index, tabs) in self.layout().pane_members().into_iter().enumerate() {
            let pane = pane_hint(pane_index);
            for tab in tabs {
                // A page holds no buffer to list; a buffer is listed once.
                let Some(buffer) = self.open_tabs.buffer_of(&tab) else {
                    continue;
                };
                if !listed.insert(buffer) {
                    continue;
                }
                match self.open_tabs.is_terminal_buffer(buffer) {
                    true => {
                        let row = self.tab_row(tab).with_hint(pane.clone());
                        list.push(shown_buffer_entry(row, buffer, tab));
                    }
                    false => shown.extend(self.buffer_entry(buffer, &pane)),
                }
            }
        }
        let entries = self.floating_entries().into_iter();
        for entry in entries.chain(self.buried_entries()).chain(shown) {
            list.push(entry);
        }
        list
    }

    /// Every tab of every pane, named after its pane, its place on that
    /// pane's strip at its right.
    pub(in crate::window) fn pane_listing(&self) -> Listing {
        let mut list = Listing::new("panes", PANES_TITLE).placeholder("Tab name or number");
        for (pane_index, &shown) in self.layout().shown_tabs().iter().enumerate() {
            for (tab_index, tab) in self.layout().tabs_in_pane(shown).into_iter().enumerate() {
                let label = format!("{}: {}", pane_index + 1, self.tab_full_name(tab));
                let row = Row::new(RowKey(0), label)
                    .with_hint((tab_index + 1).to_string())
                    .with_icon_kind(self.tab_icon_kind(tab));
                list.push(Entry::new(row, WindowOutcome::FocusTab(tab)));
            }
        }
        list
    }

    /// The directories the focused terminal's commands ran in, newest first,
    /// to `cd` back into.
    pub(in crate::window) fn recent_dir_listing(&self, focused: TabId) -> Listing {
        let mut list = Listing::new("recent_dirs", RECENT_DIRS_TITLE).placeholder("Directory path");
        let mut seen = HashSet::new();
        let dirs = self.open_tabs.terminal(&focused).map(|terminal| {
            terminal
                .scrollback()
                .blocks()
                .iter()
                .rev()
                .filter_map(|block| block.cwd.as_deref())
                .filter(|dir| seen.insert(dir.to_string()))
                .map(str::to_string)
                .collect::<Vec<_>>()
        });
        for dir in dirs.unwrap_or_default() {
            let row = Row::new(RowKey(0), dir.clone()).with_icon_kind(dir_icon(Path::new(&dir)));
            list.push(Entry::new(row, WindowOutcome::ChangeDirectory(dir)));
        }
        list
    }

    /// What was copied lately, newest first, each by its first line, the
    /// number of lines at its right when it has more than one.
    pub(in crate::window) fn clip_history_listing(&self, copied: &[String]) -> Listing {
        let mut list = Listing::new(CLIP_HISTORY, CLIP_HISTORY_TITLE)
            .placeholder("Filter copied text")
            .preview(PreviewKind::Panel);
        for (at, text) in copied.iter().enumerate() {
            let first: String = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .chars()
                .take(CLIP_PREVIEW_CHARS)
                .collect();
            let row = match text.lines().count() {
                0 | 1 => Row::new(RowKey(0), first),
                lines => Row::new(RowKey(0), first).with_hint(format!("{lines} lines")),
            };
            let entry =
                Entry::new(row, WindowOutcome::Paste(at)).with_preview(Preview::Text(text.clone()));
            list.push(entry);
        }
        list
    }

    /// The shell's history, newest first, each command once, to type into
    /// the focused terminal.
    pub(in crate::window) fn shell_history_listing(&self) -> Listing {
        let mut list = Listing::new(SHELL_HISTORY, HISTORY_TITLE).placeholder("Command");
        for command in parse_history_lines(&unmetafy(&read_shell_history())) {
            let row = Row::new(RowKey(0), command.clone());
            list.push(Entry::new(row, WindowOutcome::TypeIntoTerminal(command)));
        }
        list
    }

    /// Show buffer `buffer` in the focused pane and focus it: the pane's own
    /// tab on it where it has one, a buried buffer brought back in a new
    /// tab, else a new view of a buffer only other panes show. A pane never
    /// has two tabs on one buffer. A buried terminal comes back here too;
    /// one a tab shows is gone to wherever that is, as it shows in one tab
    /// at a time.
    pub(in crate::window) fn show_buffer(&mut self, buffer: BufferId) {
        if let Some(viewer) = self
            .open_tabs
            .tab_of(buffer)
            .filter(|_| self.open_tabs.is_terminal_buffer(buffer))
        {
            self.reveal_tab(viewer);
            return;
        }
        if !self.open_tabs.is_buried(buffer) {
            self.focus_main_area();
            self.show_view_here(buffer);
            return;
        }
        let tab = self.alloc_tab_id();
        if let Err(viewer) = self.open_tabs.show(buffer, tab) {
            self.reveal_tab(viewer);
            return;
        }
        self.focus_main_area();
        self.layout_mut().add_tab(tab);
        self.resume_editor(tab);
        self.after_tab_change();
    }

    /// Go to the focused pane's tab on editor buffer `buffer`, or open a
    /// view of it there.
    fn show_view_here(&mut self, buffer: BufferId) {
        let pane = self.layout().tabs_in_pane(self.layout().focused());
        let views = self.open_tabs.views_of_buffer(buffer);
        if let Some(here) = views.iter().find(|view| pane.contains(view)) {
            self.switch_to_tab(*here);
            return;
        }
        let Some(of) = views.first() else {
            return;
        };
        let view = self.alloc_tab_id();
        self.open_tabs.add_view(view, of);
        self.layout_mut().add_tab(view);
        self.after_tab_change();
    }

    /// One row per buried buffer, the most recently buried first.
    fn buried_entries(&self) -> Vec<Entry> {
        self.open_tabs
            .buried()
            .into_iter()
            .rev()
            .filter_map(|buffer| match self.open_tabs.is_terminal_buffer(buffer) {
                true => Some(self.unshown_terminal_entry(buffer, BURIED_HINT)),
                false => self.buffer_entry(buffer, BURIED_HINT),
            })
            .collect()
    }

    /// One row per Floating Terminal running, shown or put away: choosing
    /// one shows it over the window.
    fn floating_entries(&self) -> Vec<Entry> {
        self.parts
            .floating
            .tabs()
            .iter()
            .filter_map(|tab| self.open_tabs.buffer_of(tab))
            .map(|terminal| self.unshown_terminal_entry(terminal, FLOATING_HINT))
            .collect()
    }

    /// The row of `terminal`, which no pane shows, `hint` at its right:
    /// shown where it shows, or brought back.
    fn unshown_terminal_entry(&self, terminal: BufferId, hint: &str) -> Entry {
        let row = Row::new(RowKey(0), self.buffer_full_name(terminal))
            .with_icon_kind(self.buffer_icon_kind(terminal))
            .with_hint(hint);
        let subject = BufferRow {
            buffer: terminal,
            tab: None,
        };
        Entry::showing(row, Subject::Buffer(subject))
    }

    /// The row of editor buffer `buffer`, `hint` at its right: shown in the
    /// focused pane.
    fn buffer_entry(&self, buffer: BufferId, hint: &str) -> Option<Entry> {
        let slot = self.open_tabs.buffer_page(buffer)?;
        let label = buffer_label(slot.kind(), slot.page.as_editor()?);
        let row = Row::new(RowKey(0), label)
            .with_hint(hint)
            .with_icon_kind(tab_icon(slot.kind(), &*slot.page));
        let subject = BufferRow { buffer, tab: None };
        Some(Entry::showing(row, Subject::Buffer(subject)))
    }

    /// A tab's row: its full name and its icon.
    fn tab_row(&self, tab: TabId) -> Row {
        Row::new(RowKey(0), self.tab_full_name(tab)).with_icon_kind(self.tab_icon_kind(tab))
    }

    /// Where the shells have been, newest first, from each terminal's record
    /// of the directory every command ran in.
    fn shell_dirs(&self) -> Vec<PathBuf> {
        self.open_tabs
            .terminals()
            .flat_map(|(_, terminal)| {
                terminal
                    .scrollback()
                    .blocks()
                    .iter()
                    .rev()
                    .filter_map(|block| block.cwd.as_deref())
                    .map(PathBuf::from)
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The row of `buffer`, which `tab` shows, gone to there.
fn shown_buffer_entry(row: Row, buffer: BufferId, tab: TabId) -> Entry {
    let subject = BufferRow {
        buffer,
        tab: Some(tab),
    };
    Entry::showing(row, Subject::Buffer(subject))
}

/// The hint naming the pane at `pane_index` a row's buffer or page shows in.
pub(in crate::window) fn pane_hint(pane_index: usize) -> String {
    format!("pane {}", pane_index + 1)
}

fn file_icon(path: &Path) -> IconKind {
    IconKind::File {
        name: file_name(path),
    }
}

/// A folder's icon, by its own name, so `src` and `.git` get their artwork.
fn dir_icon(path: &Path) -> IconKind {
    IconKind::Dir {
        expanded: false,
        name: file_name(path),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The shell's history file, as bytes: `$HISTFILE`, else zsh's or bash's in
/// the home directory, the first that has anything in it.
fn read_shell_history() -> Vec<u8> {
    let home = env::var_os("HOME").map(PathBuf::from);
    env::var_os("HISTFILE")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            HISTORY_FILES
                .iter()
                .filter_map(|name| home.as_ref().map(|home| home.join(name))),
        )
        .filter_map(|path| fs::read(path).ok())
        .find(|contents| !contents.is_empty())
        .unwrap_or_default()
}

/// A history file's bytes as text: zsh's metafied bytes put back, and
/// anything still not UTF-8 replaced rather than costing the whole file.
fn unmetafy(contents: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(contents.len());
    let mut meta = false;
    for &byte in contents {
        match (meta, byte) {
            (false, ZSH_META) => meta = true,
            (true, byte) => {
                bytes.push(byte ^ ZSH_META_FLIP);
                meta = false;
            }
            (false, byte) => bytes.push(byte),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The commands of a history file, newest first, each once: zsh's extended
/// lines read for their command, comments left out.
fn parse_history_lines(content: &str) -> Vec<String> {
    let joined = join_continued_lines(content);
    let commands: Vec<&str> = joined
        .iter()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            // zsh's extended history: ": 1234567890:0;command"
            if let Some(rest) = line.strip_prefix(": ") {
                return rest
                    .split_once(';')
                    .map(|(_, command)| command.trim())
                    .filter(|command| !command.is_empty());
            }
            Some(line)
        })
        .collect();
    let mut seen = HashSet::new();
    let mut newest_first: Vec<String> = commands
        .iter()
        .rev()
        .filter(|&&command| seen.insert(command))
        .map(|&command| command.to_string())
        .collect();
    newest_first.truncate(HISTORY_MAX);
    newest_first
}

/// The lines of a history file with each command written over several
/// lines (each but its last ending in `\`) joined back into one.
fn join_continued_lines(content: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut continuing = false;
    for line in content.lines() {
        match (continuing, lines.last_mut()) {
            (true, Some(last)) => {
                last.push('\n');
                last.push_str(line);
            }
            (true, None) | (false, _) => lines.push(line.to_string()),
        }
        continuing = line.ends_with('\\');
        if continuing && let Some(last) = lines.last_mut() {
            last.pop();
        }
    }
    lines
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use winter_model::editor::OpenTarget;

    #[test]
    fn test_history_is_newest_first_each_command_once_zsh_stamps_dropped() {
        let commands = parse_history_lines("ls\n: 1700000000:0;pwd\nls\n# a note\ngit status\n");
        assert_eq!(commands, ["git status", "ls", "pwd"]);
    }

    #[test]
    fn test_a_command_over_several_lines_is_one() {
        let commands = parse_history_lines("echo a \\\nb\nls\n");
        assert_eq!(commands, ["ls", "echo a \nb"]);
    }

    #[test]
    fn test_a_zsh_history_with_metafied_bytes_is_read_not_skipped() {
        // `é` is 0xC3 0xA9; zsh writes the 0xA9 as 0x83 0x89.
        let text = unmetafy(&[
            b'e',
            b'c',
            b'h',
            b'o',
            b' ',
            0xC3,
            ZSH_META,
            0xA9 ^ ZSH_META_FLIP,
        ]);
        assert_eq!(text, "echo é");
    }

    #[test]
    fn test_a_recent_file_opens_over_the_pane_beside_it_or_as_root() {
        use misty::picker::{ActionId, Feed, Source};

        use crate::window::picker::sources::subject::RowAct;

        let dir = std::env::temp_dir().join(format!("winter-recent-acts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("notes.txt");
        std::fs::write(&file, "text\n").expect("file");
        let mut app = App::new();
        app.recent.files.insert(0, file.clone());

        let mut recent = app.recent_listing();
        let Feed::Fixed(rows) = recent.feed("") else {
            panic!("a listing gives its rows at once");
        };
        let row = rows
            .iter()
            .find(|row| row.section.as_deref() == Some(SECTION_FILES))
            .expect("the recent file's row")
            .key;
        let ids: Vec<ActionId> = recent.actions(row).iter().map(|action| action.id).collect();
        assert_eq!(
            ids,
            [
                RowAct::Open.id(),
                RowAct::OpenBeside.id(),
                RowAct::OpenAsRoot.id()
            ],
            "as the file pickers offer them"
        );
        let target = OpenTarget::file(file);
        assert_eq!(
            recent.run(RowAct::OpenBeside.id(), row, ""),
            Some(WindowOutcome::OpenFileBeside(target.clone()))
        );
        assert_eq!(
            recent.run(RowAct::OpenAsRoot.id(), row, ""),
            Some(WindowOutcome::OpenFileAsRoot(target))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_recent_picker_groups_rows_under_buffers_pages_files_and_dirs_sections() {
        use misty::picker::{Feed, PickerMemory, PickerSession, Source};
        use misty::testing::{TestWindow, drawn_text};
        use misty::widgets::Picker;
        use misty::{Theme, Widget};

        use crate::window::editor::EditorKind;

        let dir =
            std::env::temp_dir().join(format!("winter-recent-sections-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let open_file = dir.join("open.txt");
        let buried_file = dir.join("buried.txt");
        let recent_file = dir.join("recent.txt");
        std::fs::write(&open_file, "a\n").expect("open");
        std::fs::write(&buried_file, "b\n").expect("buried");
        std::fs::write(&recent_file, "c\n").expect("recent");

        let mut app = App::new();
        let open_ed = winter_text::TextEditor::new(open_file.clone(), None).expect("open editor");
        app.show_editor(EditorKind::Text, Box::new(open_ed));
        let buried_ed =
            winter_text::TextEditor::new(buried_file.clone(), None).expect("buried editor");
        let buried_tab = app.show_editor(EditorKind::Text, Box::new(buried_ed));
        app.open_tabs.bury(buried_tab);
        app.layout_mut().close(buried_tab);
        app.recent.files.insert(0, recent_file.clone());
        app.recent.dirs.insert(0, dir.clone());
        app.open_keys_editor();

        let mut source = app.recent_listing();
        let Feed::Fixed(rows) = source.feed("") else {
            panic!("fixed feed expected");
        };
        let mut seen_sections: Vec<&str> = Vec::new();
        for row in &rows {
            if let Some(section) = row.section.as_deref()
                && seen_sections.last().copied() != Some(section)
            {
                seen_sections.push(section);
            }
        }
        assert_eq!(
            seen_sections,
            [SECTION_BUFFERS, SECTION_PAGES, SECTION_FILES, SECTION_DIRS]
        );
        let hints: Vec<&str> = rows
            .iter()
            .filter(|row| row.section.as_deref() == Some(SECTION_BUFFERS))
            .map(|row| row.hint.as_str())
            .collect();
        assert_eq!(
            hints.last(),
            Some(&BURIED_HINT),
            "a buried buffer says so, after the shown ones: {hints:?}"
        );
        assert!(
            hints[..hints.len() - 1]
                .iter()
                .all(|hint| *hint == "pane 1"),
            "{hints:?}"
        );

        let mut picker = Picker::new(PickerSession::synchronous(
            Box::new(app.recent_listing()),
            PickerMemory::default(),
        ));
        let mut window = TestWindow::new(900, 600);
        picker.about_to_wait(&mut window.cx());
        let theme = Theme::dark();
        let mut frame = window.frame();
        let bounds = frame.bounds();
        picker.draw(&mut frame, bounds, &theme);
        let text = drawn_text(&frame).join("\n");
        for heading in [SECTION_BUFFERS, SECTION_PAGES, SECTION_FILES, SECTION_DIRS] {
            assert!(text.contains(heading), "{heading:?} in {text:?}");
        }

        let selected_section = |picker: &Picker<WindowOutcome, Preview>| {
            let view = picker.picker().view();
            view.selected
                .and_then(|at| view.rows.get(at))
                .and_then(|shown| shown.row.section.clone())
        };
        assert_eq!(selected_section(&picker).as_deref(), Some(SECTION_BUFFERS));
        picker.act(misty::picker::PickerAct::NextSection);
        assert_eq!(selected_section(&picker).as_deref(), Some(SECTION_PAGES));
        picker.act(misty::picker::PickerAct::NextSection);
        assert_eq!(selected_section(&picker).as_deref(), Some(SECTION_FILES));
        picker.act(misty::picker::PickerAct::NextSection);
        assert_eq!(selected_section(&picker).as_deref(), Some(SECTION_DIRS));
        picker.act(misty::picker::PickerAct::NextSection);
        assert_eq!(
            selected_section(&picker).as_deref(),
            Some(SECTION_BUFFERS),
            "wraps around to the first section"
        );
        picker.act(misty::picker::PickerAct::PreviousSection);
        assert_eq!(
            selected_section(&picker).as_deref(),
            Some(SECTION_DIRS),
            "wraps backward to the last section"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
