//! Winter's own optional tools: built in, yet switched off as extensions
//! are, by their id in the `extensions` block of `settings.darl`.
//!
//! A tool joins the window only through [`BuiltIn::register`], which hands
//! its tabs, the files it shows, its commands, and the work it runs to a
//! [`Registrar`]. The window lists only what the enabled tools registered,
//! so one disabled leaves nothing behind: no command, tab, key, or work.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use winter_theme::Theme;

use crate::editor::{Editor, JobReply, JobRequest, Page, PdfMark};
use crate::input::table::Listed;

// ========================================================================
// Data Structures
// ========================================================================

/// A kind of tab a built-in tool opens: one page of its kind per window,
/// built fresh when opened.
pub struct TabKind {
    /// The page, built as it opens: it stores what it needs and reads
    /// nothing until shown.
    pub build: fn() -> Box<dyn Page>,
    /// The icon its tab wears, by its bundled name (`tabs/ports`).
    pub icon: &'static str,
    /// The key tables its page answers, for the Shortcut Keys page and for
    /// `keybindings.darl` to rebind.
    pub key_tables: &'static [&'static dyn Listed],
    /// The name a session file records it by (`proc`).
    pub name: &'static str,
    /// How the tab strip and the window title name it.
    pub title: &'static str,
}

/// A kind of tab showing one local file, the way a tool draws it: an image,
/// a PDF, a file's bytes.
pub struct FileViewer {
    /// Whether a file opened plainly at this path shows here rather than in
    /// the text editor (`a.png` in the image viewer).
    pub claims: fn(&Path) -> bool,
    /// The symbols its header draws, by their bundled names, so a test can
    /// hold each to being bundled.
    pub header_icons: &'static [&'static str],
    /// The icon its tab wears, by its bundled name.
    pub icon: &'static str,
    /// The key tables its editor answers.
    pub key_tables: &'static [&'static dyn Listed],
    /// The name a session file records it by (`image`).
    pub name: &'static str,
    /// Whether `File: Open With` offers it for the file at this path.
    pub offers: fn(&Path) -> bool,
    /// The editor showing the file at `path`, at the line or page a saved
    /// session gives, where it gives one.
    pub open: fn(PathBuf, Option<usize>) -> Box<dyn Editor>,
    /// The text of each page of a file it claims, a page's lines in reading
    /// order, for project search to look through; `None` for a viewer whose
    /// files hold no text to search, or bytes it cannot read.
    pub page_text: Option<PageText>,
    /// What it takes from the window before each frame it is drawn in.
    pub prepare: Option<fn(&mut dyn Page, &ViewSettings)>,
    /// Bring `mark`, a spot SyncTeX found, into view; `None` for a viewer
    /// that shows no compiled document.
    pub show_mark: Option<fn(&mut dyn Page, PdfMark)>,
    /// Whether it shows a file the text editor finds is no text, as its
    /// bytes.
    pub shows_any_bytes: bool,
    /// How the tab strip and the window title name it.
    pub title: &'static str,
}

/// What the window hands a file viewer before each frame it is drawn in.
pub struct ViewSettings<'a> {
    /// The rows kept between the cursor and a pane's edge.
    pub scroll_margin: usize,
    /// Whether sentences are washed in turn, to read them apart.
    pub sentences: bool,
    /// The window's theme.
    pub theme: &'a Theme,
}

/// A command that brings the tool's tab of a kind to the front, opening it
/// when none is open.
pub struct OpenCommand {
    /// What the palette, the menus, and a key binding name it by.
    pub id: &'static str,
    /// The [`TabKind::name`] of the tab it opens.
    pub opens: &'static str,
    /// What the palette calls it.
    pub title: &'static str,
}

/// What reads the text of each page of a file's bytes, a page's lines in
/// reading order; `None` for bytes it cannot read.
pub type PageText = fn(Vec<u8>) -> Option<Vec<Vec<String>>>;

/// What runs a tool's work off the event loop, with the flag that cancels
/// it: the reply to a request it answers, `None` for one it does not.
pub type JobRunner = fn(&JobRequest, &AtomicBool) -> Option<JobReply>;

/// What a built-in tool adds to the window, gathered as it registers.
#[derive(Default)]
pub struct Registrar {
    commands: Vec<OpenCommand>,
    jobs: Vec<JobRunner>,
    tabs: Vec<TabKind>,
    viewers: Vec<FileViewer>,
}

// ========================================================================
// Traits
// ========================================================================

/// A tool Winter builds in and may switch off.
pub trait BuiltIn: Sync {
    /// The id the `extensions` block of `settings.darl` disables it by
    /// (`monitor`).
    fn id(&self) -> &'static str;

    /// Add the tool's tabs, commands, and work to `registrar`: descriptions
    /// only, so registering starts nothing.
    fn register(&self, registrar: &mut Registrar);
}

// ========================================================================
// Registrar
// ========================================================================

impl Registrar {
    /// Add a command opening one of the tool's tabs.
    pub fn command(&mut self, command: OpenCommand) {
        self.commands.push(command);
    }

    /// The commands registered, in their order.
    pub fn commands(&self) -> &[OpenCommand] {
        &self.commands
    }

    /// Have `run` answer the work requests the tool's pages ask for.
    pub fn jobs(&mut self, run: JobRunner) {
        self.jobs.push(run);
    }

    /// The work runners registered.
    pub fn job_runners(&self) -> &[JobRunner] {
        &self.jobs
    }

    /// Add a kind of tab.
    pub fn tab(&mut self, tab: TabKind) {
        self.tabs.push(tab);
    }

    /// The kinds of tab registered, in their order.
    pub fn tabs(&self) -> &[TabKind] {
        &self.tabs
    }

    /// Add a kind of tab showing a file.
    pub fn viewer(&mut self, viewer: FileViewer) {
        self.viewers.push(viewer);
    }

    /// The kinds of tab showing a file registered, in their order.
    pub fn viewers(&self) -> &[FileViewer] {
        &self.viewers
    }

    /// Everything `other` registered, after what this holds.
    pub fn extend(&mut self, other: Registrar) {
        self.commands.extend(other.commands);
        self.jobs.extend(other.jobs);
        self.tabs.extend(other.tabs);
        self.viewers.extend(other.viewers);
    }
}
