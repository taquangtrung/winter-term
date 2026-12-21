//! Winter's own optional tools: built in, yet switched off as extensions
//! are, by their id in the `extensions` block of `settings.darl`.
//!
//! A tool joins the window only through [`BuiltIn::register`], which hands
//! its tabs, its commands, and the work it runs to a [`Registrar`]. The
//! window lists only what the enabled tools registered, so one disabled
//! leaves nothing behind: no command, tab, key, or work.

use std::sync::atomic::AtomicBool;

use crate::editor::{JobReply, JobRequest, Page};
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

/// What runs a tool's work off the event loop, with the flag that cancels
/// it: the reply to a request it answers, `None` for one it does not.
pub type JobRunner = fn(&JobRequest, &AtomicBool) -> Option<JobReply>;

/// What a built-in tool adds to the window, gathered as it registers.
#[derive(Default)]
pub struct Registrar {
    commands: Vec<OpenCommand>,
    jobs: Vec<JobRunner>,
    tabs: Vec<TabKind>,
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

    /// Everything `other` registered, after what this holds.
    pub fn extend(&mut self, other: Registrar) {
        self.commands.extend(other.commands);
        self.jobs.extend(other.jobs);
        self.tabs.extend(other.tabs);
    }
}
