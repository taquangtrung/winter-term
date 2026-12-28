//! What an extension acts on Winter through: the window, seen as a [`Host`]
//! narrow enough to promise to extensions. A command, an event handler, and
//! the reply of slow work all run on the window's thread, with the tab in
//! front as the one they are about; slow work itself runs on a thread of
//! its own and hands its reply back through [`Replies`].
//!
//! An extension that panics is stopped there and named in a notice, rather
//! than taking the window down with it.
//!
//! A picker an extension opens is one of the window's own: its rows come
//! through a link the window pushes into, the queries it hears are taken from
//! that link each turn of the loop, and what is chosen in it is handed back
//! as a command's is run, with the tab in front as the picker closes.
//!
//! What extensions hear of the editors comes from one [`Watch`], which
//! compares what the tabs show with what it saw last: each pass of the event
//! loop, and at once as a tab opens or closes. However a tab came to show a
//! file, then, it is heard of.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use winter_ext_api::{
    Command, Diagnostic, Document, Event, Fetched, Field, Host, InlineAnswer, InlineOffer,
    MIN_TIMER, PickerChoice, PickerEvent, PickerEvents, PickerId, PickerRow, PickerSpec,
    ProgramOutput, Ran, Repaint, Reply, Request, RunError, Settings, Severity, Status, Work,
};

use crate::editors::extension::ExtensionEditor;
use crate::extensions::{http, secret};
use crate::icons;
use winter_base::paths::home_dir;
use winter_base::process;
use winter_base::wake::wake_window;
use winter_base::watch::FileWatch;
use winter_lsp::diagnostics::{self, Backend};
use winter_lsp::protocol::{self, Position, Range};
use winter_model::editor::OpenTarget;
use winter_model::editor::SpawnRequest;
use winter_model::layout::TabId;
use winter_model::paint::IconKind;

use super::App;
use super::editor::EditorKind;
use super::extension_folder::FolderQuestion;
use super::frame::date_picker::DateOverlay;
use super::frame::floating_editor::Purpose;
use super::input::overlay::{Overlay, SecretInput};
use super::picker::sources::{ExtensionChoice, ExtensionSource, PickerLink};
use crate::window::notice::{
    ExtensionMessage, ExtensionOpenFailure, ExtensionProgram, ExtensionUrl, SecretKey, WindowNotice,
};

// ========================================================================
// Constants
// ========================================================================

/// How long the typing in the file in front has to pause before
/// extensions hear it changed.
const CHANGE_SETTLE: Duration = Duration::from_millis(300);

/// What a page an extension opens must start with.
const HTTPS: &str = "https://";

// ========================================================================
// Data Structures
// ========================================================================

/// The window, lent to the extension `extension` for one call, made with
/// the tab `focused` in front.
struct ExtensionHost<'a> {
    app: &'a mut App,
    extension: &'static str,
    focused: TabId,
}

/// A picker an extension opened, while it is open.
struct ExtensionPicker {
    /// What it is told of what happens in it; taken while it is being told,
    /// so the picker stays findable for the rows pushed meanwhile.
    events: Option<PickerEvents>,
    /// The extension that opened it.
    extension: &'static str,
    /// Where its rows go, and its queries come from.
    link: PickerLink,
}

/// What the window keeps for its extensions.
#[derive(Default)]
pub(in crate::window) struct Extensions {
    /// The command waiting for its extension's folder to be chosen, while
    /// the question is asked.
    pub(in crate::window) asking: Option<FolderQuestion>,
    /// The settings each extension was last told it has, by its id.
    configured: HashMap<&'static str, Settings>,
    /// The folder of the user's each extension keeping one was let reach,
    /// by its id.
    pub(in crate::window) granted_folders: HashMap<&'static str, PathBuf>,
    /// The pickers they have open, by id.
    pickers: HashMap<PickerId, ExtensionPicker>,
    /// What their slow work and their requests have handed back, waiting
    /// to run on this thread.
    replies: Replies,
    /// Each extension status bar segment's icon, by its full id, looked up
    /// the first time it is shown.
    segment_icons: HashMap<&'static str, IconKind>,
    /// What each extension status bar segment shows, by its full id; one
    /// showing nothing is absent.
    segments: HashMap<&'static str, Status>,
    /// The extensions something of whose was shown when last looked.
    shown: HashSet<&'static str>,
    /// The timers they set, until each rings.
    timers: Vec<Timer>,
    /// What they were last told the editors show.
    watch: Watch,
    /// The files they watch.
    watched: Vec<WatchedFile>,
}

/// What extensions' threads hand back, sent to the window's, each with the
/// extension it is for.
struct Replies {
    received: Receiver<(&'static str, Returned)>,
    sender: Sender<(&'static str, Returned)>,
}

/// What a thread working for an extension hands back.
enum Returned {
    /// Something to tell the extension, as what a request came to.
    Event(Event),
    /// Slow work's reply, to run with the window as its host.
    Reply(Reply),
}

/// A timer an extension set, until it rings.
struct Timer {
    due: Instant,
    extension: &'static str,
    name: String,
}

/// A file an extension watches. The watch is kept only while the extension
/// is shown; started again, the extension hears the file changed, since it
/// may have while no one looked.
struct WatchedFile {
    extension: &'static str,
    path: PathBuf,
    /// Whether it has been watched before, so a fresh watch owes a look.
    started: bool,
    /// The watch while the extension is shown: `Some(None)` where the
    /// platform cannot watch, so it is not tried again until shown again.
    watch: Option<Option<FileWatch>>,
}

/// What the editors showed when extensions were last told, to tell them
/// what has changed since.
#[derive(Default)]
struct Watch {
    /// The file in front.
    front: Option<PathBuf>,
    /// Its text's revision.
    revision: Option<usize>,
    /// When the file in front's latest edit will have settled, and the file.
    settle: Option<(Instant, PathBuf)>,
    /// The file each editor tab in sight showed.
    shown: BTreeMap<TabId, PathBuf>,
}

/// What the editors show now, for a [`Watch`] to compare.
struct Seen {
    front: Option<PathBuf>,
    revision: Option<usize>,
    shown: BTreeMap<TabId, PathBuf>,
}

// ========================================================================
// App: extensions
// ========================================================================

impl App {
    /// Run the extension command `command`, with the tab `focused` in front:
    /// once its extension's folder is chosen, where it keeps one.
    pub(in crate::window) fn run_extension_command(
        &mut self,
        command: &'static Command,
        focused: TabId,
    ) {
        if self.ask_extension_folder(command, focused) {
            return;
        }
        self.as_extension(command.extension, focused, |host| (command.run)(host));
    }

    /// Tell every extension that asked that `event` has happened.
    pub(in crate::window) fn emit_extension_event(&mut self, event: &Event) {
        let focused = self.layout().focused();
        for subscription in crate::extensions::registry().subscriptions() {
            self.as_extension(subscription.extension, focused, |host| {
                (subscription.handle)(host, event)
            });
        }
    }

    /// Tell each extension its settings where they are not what it was last
    /// told: once as the window starts, and after any change to them, the
    /// folder they name for its files granted to it first.
    pub(in crate::window) fn tell_extension_settings(&mut self) {
        let registry = crate::extensions::registry();
        let mut extensions: Vec<&'static str> = registry
            .settings()
            .iter()
            .map(|setting| setting.extension)
            .collect();
        extensions.dedup();
        for extension in extensions {
            let settings = self.config.extension_settings.of(registry, extension);
            if self.host.extensions.configured.get(extension) == Some(&settings) {
                continue;
            }
            self.host
                .extensions
                .configured
                .insert(extension, settings.clone());
            self.grant_extension_folder(extension);
            self.tell_extension(extension, &Event::Configured(settings));
        }
    }

    /// Tell `extension` alone that `event` has happened: what is its own,
    /// as its settings and its servers' words are.
    pub(in crate::window) fn tell_extension(&mut self, extension: &'static str, event: &Event) {
        let focused = self.layout().focused();
        let theirs = crate::extensions::registry()
            .subscriptions()
            .iter()
            .filter(|subscription| subscription.extension == extension);
        for subscription in theirs {
            self.as_extension(extension, focused, |host| {
                (subscription.handle)(host, event)
            });
        }
    }

    /// Tell the extensions what the editors show that they have not heard
    /// of, and their settings where they changed. The moment a pending edit
    /// settles, if one is.
    pub(in crate::window) fn watch_for_extensions(&mut self) -> Option<Instant> {
        self.watch_for_extensions_at(Instant::now())
    }

    /// The same, as of `now`.
    fn watch_for_extensions_at(&mut self, now: Instant) -> Option<Instant> {
        if crate::extensions::registry().subscriptions().is_empty() {
            return None;
        }
        self.tell_extension_settings();
        let shown = self
            .open_tabs
            .pages()
            .filter_map(|(id, slot)| {
                Some((
                    *id,
                    slot.page
                        .as_editor()
                        .and_then(|editor| editor.document_path())?,
                ))
            })
            .collect();
        let front = self.open_tabs.page(&self.layout().focused());
        let seen = Seen {
            front: front.as_ref().and_then(|slot| {
                slot.page
                    .as_editor()
                    .and_then(|editor| editor.document_path())
            }),
            revision: front.and_then(|slot| {
                slot.page
                    .as_editor()
                    .and_then(|editor| editor.text_revision())
            }),
            shown,
        };
        // Taken in full before any is told, so a handler opening a file is
        // heard of on its own.
        let events = self.host.extensions.watch.update(seen, now);
        for event in &events {
            self.emit_extension_event(event);
        }
        self.tell_extensions_shown();
        [
            self.host.extensions.watch.due(),
            self.ring_extension_timers(now),
            self.look_at_watched_files(now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Tell each extension listening whose segment or view has come into
    /// sight that it is shown.
    fn tell_extensions_shown(&mut self) {
        let mut listening: Vec<&'static str> = crate::extensions::registry()
            .subscriptions()
            .iter()
            .map(|subscription| subscription.extension)
            .collect();
        listening.dedup();
        for extension in listening {
            let shown = self.is_extension_shown(extension);
            let newly = match shown {
                true => self.host.extensions.shown.insert(extension),
                false => {
                    self.host.extensions.shown.remove(extension);
                    false
                }
            };
            if newly {
                self.tell_extension(extension, &Event::Shown);
            }
        }
    }

    /// Ring the timers due by `now` of the extensions shown; when the next
    /// of theirs falls due. A hidden extension's timer waits, however late,
    /// for it to be shown again.
    fn ring_extension_timers(&mut self, now: Instant) -> Option<Instant> {
        let timers = std::mem::take(&mut self.host.extensions.timers);
        let (shown, hidden): (Vec<Timer>, Vec<Timer>) = timers
            .into_iter()
            .partition(|timer| self.is_extension_shown(timer.extension));
        let (ringing, waiting): (Vec<Timer>, Vec<Timer>) =
            shown.into_iter().partition(|timer| timer.due <= now);
        let next = waiting.iter().map(|timer| timer.due).min();
        self.host.extensions.timers = waiting.into_iter().chain(hidden).collect();
        for timer in ringing {
            self.tell_extension(timer.extension, &Event::Timer(timer.name));
        }
        next
    }

    /// Watch the files the extensions shown watch, and stop watching the
    /// rest; tell each its files' changes, and of a file watched afresh
    /// after a time hidden. When to look again, if before the watcher wakes
    /// the window itself.
    fn look_at_watched_files(&mut self, now: Instant) -> Option<Instant> {
        let mut watched = std::mem::take(&mut self.host.extensions.watched);
        let mut changed = Vec::new();
        for file in &mut watched {
            if !self.is_extension_shown(file.extension) {
                file.watch = None;
                continue;
            }
            match &mut file.watch {
                Some(Some(watch)) => {
                    if watch.changed(now) {
                        changed.push((file.extension, file.path.clone()));
                    }
                }
                Some(None) => {}
                None => {
                    file.watch = Some(match file.path.is_dir() {
                        true => FileWatch::tree(&file.path),
                        false => FileWatch::start(&file.path),
                    });
                    if std::mem::replace(&mut file.started, true) {
                        changed.push((file.extension, file.path.clone()));
                    }
                }
            }
        }
        let next = watched
            .iter()
            .filter_map(|file| file.watch.as_ref()?.as_ref()?.next_look(now))
            .min();
        self.host.extensions.watched = watched;
        for (extension, path) in changed {
            self.tell_extension(extension, &Event::FileChanged(path));
        }
        next
    }

    /// Whether anything of `extension`'s is shown: one of its status bar
    /// segments on a bar in sight, or one of its views.
    fn is_extension_shown(&self, extension: &str) -> bool {
        let registry = crate::extensions::registry();
        let segment = self.status_bar_visible()
            && registry
                .segments()
                .iter()
                .any(|segment| segment.extension == extension);
        segment
            || self.tabs.shown.values().any(|tab| {
                self.open_tabs.page(tab).is_some_and(|slot| {
                    matches!(slot.kind(), EditorKind::Extension(id)
                        if registry.find_view(id).is_some_and(|v| v.extension == extension))
                })
            })
    }

    /// Tell the extension whose status bar segment `id` is that it was
    /// clicked.
    pub(in crate::window) fn click_extension_segment(&mut self, id: &str) {
        let Some(segment) = crate::extensions::registry().find_segment(id) else {
            return;
        };
        let name = crate::extensions::registry().local_name(segment.extension, id);
        self.tell_extension(segment.extension, &Event::Clicked(name.to_string()));
    }

    /// Keep `input`'s secret, answered in its dialog, in the system's
    /// secret store, or forget the one kept when it is blank, and tell the
    /// extension.
    pub(in crate::window) fn answer_secret(&mut self, input: SecretInput) {
        let SecretInput {
            extension,
            key,
            text,
            ..
        } = input;
        let named = SecretKey {
            extension: extension.to_string(),
            key: key.clone(),
        };
        match secret::set(extension, &key, &text) {
            Ok(()) if text.trim().is_empty() => self.notify(WindowNotice::SecretForgotten(named)),
            Ok(()) => self.notify(WindowNotice::SecretSaved(named)),
            Err(reason) => return self.notify(WindowNotice::SecretFailed(reason)),
        }
        self.tell_extension(extension, &Event::SecretChanged(key));
    }

    /// Run the replies extensions' slow work has handed back since last
    /// asked. Says whether there were any.
    pub(in crate::window) fn run_extension_replies(&mut self) -> bool {
        let replies: Vec<_> = self.host.extensions.replies.received.try_iter().collect();
        let focused = self.layout().focused();
        let any = !replies.is_empty();
        for (extension, returned) in replies {
            match returned {
                Returned::Event(event) => self.tell_extension(extension, &event),
                Returned::Reply(reply) => self.as_extension(extension, focused, reply),
            }
        }
        any
    }

    /// Tell the extension whose picker `choice` was made in what was chosen,
    /// with the tab `focused` in front. The picker has closed, so it is
    /// forgotten.
    pub(in crate::window) fn tell_extension_choice(
        &mut self,
        choice: ExtensionChoice,
        focused: TabId,
    ) {
        let Some(picker) = self.host.extensions.pickers.remove(&choice.picker) else {
            return;
        };
        let (extension, Some(mut events)) = (picker.extension, picker.events) else {
            return;
        };
        let chosen = PickerChoice::new(choice.action, choice.row);
        self.as_extension(extension, focused, |host| {
            events(host, choice.picker, PickerEvent::Chosen(chosen))
        });
    }

    /// Tell the extensions the queries their open pickers have settled on,
    /// and of the pickers put away, which are forgotten. Says whether any
    /// was told.
    pub(in crate::window) fn tell_extension_queries(&mut self) -> bool {
        let pickers = &mut self.host.extensions.pickers;
        let closed: Vec<PickerId> = pickers
            .iter()
            .filter(|(_, picker)| picker.link.is_closed())
            .map(|(id, _)| *id)
            .collect();
        let asked: Vec<(PickerId, String)> = pickers
            .iter()
            .filter_map(|(id, picker)| Some((*id, picker.link.take_query()?)))
            .collect();
        let focused = self.layout().focused();
        let any = !asked.is_empty() || !closed.is_empty();
        for id in closed {
            let Some(picker) = self.host.extensions.pickers.remove(&id) else {
                continue;
            };
            if let (extension, Some(mut events)) = (picker.extension, picker.events) {
                self.as_extension(extension, focused, |host| {
                    events(host, id, PickerEvent::Closed)
                });
            }
        }
        for (id, query) in asked {
            let Some(picker) = self.host.extensions.pickers.get_mut(&id) else {
                continue;
            };
            let (extension, Some(mut events)) = (picker.extension, picker.events.take()) else {
                continue;
            };
            self.as_extension(extension, focused, |host| {
                events(host, id, PickerEvent::Query(query))
            });
            if let Some(picker) = self.host.extensions.pickers.get_mut(&id) {
                picker.events = Some(events);
            }
        }
        any
    }

    /// Call into the extension `extension` with `call`, the tab `focused`
    /// in front: a panic in it is caught and named in a notice.
    pub(in crate::window) fn as_extension(
        &mut self,
        extension: &'static str,
        focused: TabId,
        call: impl FnOnce(&mut dyn Host),
    ) {
        let mut host = ExtensionHost {
            app: self,
            extension,
            focused,
        };
        let ran = panic::catch_unwind(AssertUnwindSafe(|| call(&mut host)));
        if ran.is_err() {
            self.notify(WindowNotice::ExtensionStopped(extension.to_string()));
        }
        self.dirty = true;
    }
}

// ========================================================================
// Extensions
// ========================================================================

impl Extensions {
    /// What each extension status bar segment shows, by its full id.
    pub(in crate::window) fn segments(&self) -> &HashMap<&'static str, Status> {
        &self.segments
    }

    /// The icon each extension status bar segment is drawn after, by its
    /// full id; one with none is absent.
    pub(in crate::window) fn segment_icons(&self) -> &HashMap<&'static str, IconKind> {
        &self.segment_icons
    }

    /// What the extension status bar segment `id` shows in its tooltip, if
    /// the extension gave it one.
    pub(in crate::window) fn segment_tip(&self, id: &str) -> Option<&str> {
        self.segments.get(id)?.tooltip.as_deref()
    }
}

// ========================================================================
// Watch
// ========================================================================

impl Watch {
    /// The events between what was seen last and `seen`, as of `now`:
    /// tabs no longer showing a file, then tabs newly showing one, then
    /// the file in front's edits once settled, or once it is left, then
    /// another file in front.
    fn update(&mut self, seen: Seen, now: Instant) -> Vec<Event> {
        let mut events: Vec<Event> = self
            .shown
            .iter()
            .filter(|(tab, path)| seen.shown.get(tab) != Some(path))
            .map(|(_, path)| Event::Closed(path.clone()))
            .collect();
        events.extend(
            seen.shown
                .iter()
                .filter(|(tab, path)| self.shown.get(tab) != Some(path))
                .map(|(_, path)| Event::Opened(path.clone())),
        );
        if seen.front != self.front {
            // Leaving a file is a pause in its typing.
            if let Some((_, edited)) = self.settle.take() {
                events.push(Event::Changed(edited));
            }
            events.push(Event::Focused(seen.front.clone()));
        } else if let (Some(front), Some(_), Some(_)) = (&seen.front, self.revision, seen.revision)
            && seen.revision != self.revision
        {
            self.settle = Some((now + CHANGE_SETTLE, front.clone()));
        }
        if self.settle.as_ref().is_some_and(|(due, _)| now >= *due)
            && let Some((_, edited)) = self.settle.take()
        {
            events.push(Event::Changed(edited));
        }
        self.front = seen.front;
        self.revision = seen.revision;
        self.shown = seen.shown;
        events
    }

    /// When the pending edit settles, if one is pending.
    fn due(&self) -> Option<Instant> {
        self.settle.as_ref().map(|(due, _)| *due)
    }
}

// ========================================================================
// Replies
// ========================================================================

impl Default for Replies {
    fn default() -> Self {
        let (sender, received) = mpsc::channel();
        Self { received, sender }
    }
}

// ========================================================================
// ExtensionHost
// ========================================================================

impl Host for ExtensionHost<'_> {
    fn notify(&mut self, message: &str) {
        self.app
            .notify(WindowNotice::ExtensionSaid(ExtensionMessage {
                extension: self.extension.to_string(),
                text: message.to_string(),
            }));
    }

    fn open_file(&mut self, path: &Path, line: Option<usize>) {
        self.app.open_path_editor(OpenTarget {
            column: None,
            line,
            path: path.to_path_buf(),
        });
    }

    fn open_view(&mut self, name: &str) {
        let id = crate::extensions::registry().full_id_of(self.extension, name);
        let Some(view) = crate::extensions::view(&id) else {
            return;
        };
        let kind = EditorKind::Extension(view.id.as_str());
        self.app
            .open_page(kind, |_| Box::new(ExtensionEditor::new(view)));
    }

    fn document(&self) -> Option<Document> {
        let slot = self.app.open_tabs.page(&self.focused)?;
        let (path, text) = slot.page.as_editor().and_then(|editor| editor.document())?;
        Some(Document::new(path, text))
    }

    fn publish_diagnostics(&mut self, path: &Path, found: Vec<Diagnostic>) {
        let found = found
            .into_iter()
            .map(|d| as_problem(d, self.extension))
            .collect();
        diagnostics::publish(Backend::Extension(self.extension), path, found);
        self.app.dirty = true;
    }

    fn run_command(&mut self, id: &str) {
        self.app.run_command(id, self.focused);
    }

    fn open_url(&mut self, url: &str) {
        let extension = self.extension;
        if !url.starts_with(HTTPS) {
            self.app
                .notify(WindowNotice::ExtensionNotHttps(ExtensionUrl {
                    extension: extension.to_string(),
                    url: url.to_string(),
                }));
            return;
        }
        match winter_base::process::open_externally(url) {
            Ok(()) => self.app.notify(WindowNotice::ExtensionOpened(ExtensionUrl {
                extension: extension.to_string(),
                url: url.to_string(),
            })),
            Err(e) => self
                .app
                .notify(WindowNotice::ExtensionOpenFailed(ExtensionOpenFailure {
                    error: e.to_string(),
                    page: ExtensionUrl {
                        extension: extension.to_string(),
                        url: url.to_string(),
                    },
                })),
        }
    }

    fn start_server(&mut self, name: &str, program: Option<PathBuf>) {
        self.app
            .start_extension_server(self.extension, name, program);
    }

    fn install_server(&mut self, name: &str) {
        self.app.install_extension_server(self.extension, name);
    }

    fn server_request(&mut self, name: &str, tag: u64, method: &str, params: &str) {
        self.app
            .extension_server_request(self.extension, name, tag, (method, params));
    }

    fn server_notify(&mut self, name: &str, method: &str, params: &str) {
        self.app
            .extension_server_notify(self.extension, name, (method, params));
    }

    fn offer_inline(&mut self, name: &str, offer: InlineOffer) {
        self.app.offer_extension_inline(self.extension, name, offer);
    }

    fn answer_inline(&mut self, ticket: u64, answer: InlineAnswer) {
        self.app.answer_extension_inline(ticket, &answer);
    }

    fn copy_text(&mut self, text: &str) {
        self.app.copy_quietly(text);
        let extension = self.extension;
        self.app
            .notify(WindowNotice::ExtensionCopied(extension.to_string()));
    }

    fn set_status(&mut self, name: &str, status: Option<Status>) {
        let id = crate::extensions::registry().full_id_of(self.extension, name);
        let Some(id) = crate::extensions::segment(&id) else {
            return;
        };
        let extensions = &mut self.app.host.extensions;
        match status {
            Some(status) => {
                let icon = crate::extensions::registry()
                    .find_segment(id)
                    .and_then(|segment| segment.icon.as_ref());
                if let Some(icon) = icon
                    && !extensions.segment_icons.contains_key(id)
                {
                    let icon = icons::extension_icon(icon);
                    extensions.segment_icons.insert(id, icon);
                }
                extensions.segments.insert(id, status)
            }
            None => extensions.segments.remove(id),
        };
        self.app.dirty = true;
    }

    fn fetch(&mut self, tag: u64, request: Request) {
        let (extension, sender) = (
            self.extension,
            self.app.host.extensions.replies.sender.clone(),
        );
        let started = thread::Builder::new()
            .name(format!("extension {extension} request"))
            .spawn(move || {
                let fetched = Fetched::new(tag, http::send(extension, &request));
                let _ = sender.send((extension, Returned::Event(Event::Fetched(fetched))));
                wake_window();
            });
        if started.is_err() {
            self.app
                .notify(WindowNotice::ExtensionNoRequest(extension.to_string()));
        }
    }

    fn set_timer(&mut self, name: &str, after: Duration) {
        let extension = self.extension;
        let timers = &mut self.app.host.extensions.timers;
        timers.retain(|timer| timer.extension != extension || timer.name != name);
        timers.push(Timer {
            due: Instant::now() + after.max(MIN_TIMER),
            extension,
            name: name.to_string(),
        });
    }

    fn watch_file(&mut self, path: &Path) {
        let extension = self.extension;
        let watched = &mut self.app.host.extensions.watched;
        if watched
            .iter()
            .any(|file| file.extension == extension && file.path == path)
        {
            return;
        }
        watched.push(WatchedFile {
            extension,
            path: path.to_path_buf(),
            started: false,
            watch: None,
        });
    }

    fn ask_secret(&mut self, key: &str, label: &str) {
        self.app.open_overlay(Overlay::Secret(SecretInput {
            extension: self.extension,
            text: String::new(),
            key: key.to_string(),
            label: label.to_string(),
        }));
    }

    fn utc_offset(&self, at: i64) -> i32 {
        winter_date::local_offset(at)
    }

    fn run(&mut self, tag: u64, program: &str, args: &[String]) {
        let (extension, sender) = (
            self.extension,
            self.app.host.extensions.replies.sender.clone(),
        );
        let mut command = process::command(program);
        command.args(args).current_dir(home_or_here());
        let started = thread::Builder::new()
            .name(format!("extension {extension} program"))
            .spawn(move || {
                let outcome = command
                    .output()
                    .map(|output| {
                        ProgramOutput::new(
                            output.status.code(),
                            String::from_utf8_lossy(&output.stdout),
                            String::from_utf8_lossy(&output.stderr),
                        )
                    })
                    .map_err(|error| RunError::Failed(error.to_string()));
                let ran = Event::Ran(Ran::new(tag, outcome));
                let _ = sender.send((extension, Returned::Event(ran)));
                wake_window();
            });
        if started.is_err() {
            self.app
                .notify(WindowNotice::ExtensionNoRun(ExtensionProgram {
                    extension: extension.to_string(),
                    program: program.to_string(),
                }));
        }
    }

    fn open_terminal(&mut self, program: &str, args: &[String]) {
        self.app.spawn_in_tab(SpawnRequest {
            args: args.to_vec(),
            cwd: home_or_here(),
            program: program.to_string(),
        });
    }

    fn repaint(&self) -> Repaint {
        crate::extensions::repaint()
    }

    fn open_picker(&mut self, id: PickerId, spec: PickerSpec, events: PickerEvents) {
        let link = PickerLink::new(spec.rows, spec.streamed);
        let source = ExtensionSource::new(id, spec.title, spec.hears_query, link.clone());
        self.app.host.extensions.pickers.insert(
            id,
            ExtensionPicker {
                events: Some(events),
                extension: self.extension,
                link,
            },
        );
        self.app.open_picker(Box::new(source));
    }

    fn open_date_picker(
        &mut self,
        id: PickerId,
        title: &str,
        initial: Option<&str>,
        events: PickerEvents,
    ) {
        let link = PickerLink::new(Vec::new(), false);
        self.app.host.extensions.pickers.insert(
            id,
            ExtensionPicker {
                events: Some(events),
                extension: self.extension,
                link: link.clone(),
            },
        );
        let open = DateOverlay::new(id, title, initial, link);
        self.app.open_overlay(Overlay::DatePicker(Box::new(open)));
    }

    fn open_text_editor(
        &mut self,
        id: PickerId,
        title: &str,
        initial: &str,
        fields: &[Field],
        events: PickerEvents,
    ) {
        let link = PickerLink::new(Vec::new(), false);
        self.app.host.extensions.pickers.insert(
            id,
            ExtensionPicker {
                events: Some(events),
                extension: self.extension,
                link: link.clone(),
            },
        );
        // A draft of its own for each of the extension's titles, so each
        // capture keeps its own text.
        let draft = draft_name(self.extension, title);
        let purpose = Purpose::Extension {
            _link: link,
            picker: id,
        };
        self.app
            .open_floating_editor(title, initial, &draft, purpose, fields.to_vec());
    }

    fn push_rows(&mut self, picker: PickerId, rows: Vec<PickerRow>, done: bool) {
        if let Some(open) = self.app.host.extensions.pickers.get(&picker) {
            open.link.push(rows, done);
            self.app.dirty = true;
        }
    }

    fn spawn_work(&mut self, work: Work) {
        let (extension, sender) = (
            self.extension,
            self.app.host.extensions.replies.sender.clone(),
        );
        let started = thread::Builder::new()
            .name(format!("extension {extension}"))
            .spawn(move || {
                // A panic here ends the work and its thread, and no reply comes.
                let _ = sender.send((extension, Returned::Reply(work())));
                wake_window();
            });
        if started.is_err() {
            self.app
                .notify(WindowNotice::ExtensionNoWork(extension.to_string()));
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The draft file the extension `extension` keeps a card titled `title` in:
/// both, lowercase, anything but letters and digits a dash.
fn draft_name(extension: &str, title: &str) -> String {
    format!("{extension}-{title}")
        .chars()
        .map(|c| match c.is_alphanumeric() {
            true => c.to_ascii_lowercase(),
            false => '-',
        })
        .collect()
}

/// Where an extension's programs run: the home directory, else wherever
/// Winter is.
fn home_or_here() -> PathBuf {
    home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// An extension's diagnostic as the problems store keeps one, named as
/// found by `extension`.
fn as_problem(found: Diagnostic, extension: &str) -> protocol::Diagnostic {
    let at = |character| Position {
        character,
        line: found.line,
    };
    protocol::Diagnostic {
        code: None,
        message: found.message,
        range: Range {
            end: at(found.end.max(found.start)),
            start: at(found.start),
        },
        severity: match found.severity {
            Severity::Error => protocol::Severity::Error,
            Severity::Hint => protocol::Severity::Hint,
            Severity::Info => protocol::Severity::Information,
            Severity::Warning => protocol::Severity::Warning,
            // A severity added to the API after this Winter was built.
            _ => protocol::Severity::Information,
        },
        source: Some(extension.to_string()),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    use misty::AnyIcon;

    use crate::config::Config;
    use crate::config::StatusSegmentKind;
    use crate::extensions::tests::{
        ASK, ASKED, BOARD, CHOICES, CHOOSE, CHOSE, CLICKED, DATED, FORMED, LOUD, OPENED, PONG,
        PRESSED, RUN_TAG, SAVED, SHOWN, SHOWN_ABOUT, SHOWN_SHORT, TIMER, WROTE, heard,
    };
    use crate::window::commands::{command_label, window_commands};
    use crate::window::editor::EditorKind;
    use winter_ext_api::SettingValue;
    use winter_model::input::Keymap;
    use winter_model::input::{Key, KeyCode};
    use winter_model::paint::Point;

    #[test]
    fn test_an_extension_s_commands_are_listed_named_and_bindable() {
        let palette = window_commands(&Keymap::default());
        let ping = palette
            .iter()
            .find(|entry| entry.action == "probe.ping")
            .expect("listed");
        assert_eq!(ping.label, "Probe: Ping");
        // What a key binding is checked against, and its key hint's label.
        assert_eq!(command_label("probe.ping"), Some("Probe: Ping"));
    }

    #[test]
    fn test_an_extension_s_command_runs_through_the_window() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.ping", focused);
        assert_eq!(app.parts.notice_text(), Some(PONG));
    }

    /// A text editor tab on a file holding "text", in a directory named
    /// for `name`, and the file.
    fn editing(app: &mut App, name: &str) -> (TabId, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("winter-ext-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("notes.txt");
        std::fs::write(&file, "text\n").expect("file");
        let editor = winter_text::TextEditor::new(file.clone(), None).expect("opens");
        (app.show_editor(EditorKind::Text, Box::new(editor)), file)
    }

    #[test]
    fn test_an_extension_hears_its_settings_once_and_again_when_they_change() {
        let mut app = App::new();
        let loud = |on| {
            Event::Configured(Settings::new(
                [(LOUD.to_string(), SettingValue::Switch(on))].into(),
            ))
        };
        app.watch_for_extensions();
        let first: Vec<Event> = heard()
            .into_iter()
            .filter(|e| matches!(e, Event::Configured(_)))
            .collect();
        assert_eq!(first, [loud(false)], "its defaults, as the window starts");
        app.watch_for_extensions();
        assert!(
            !heard().iter().any(|e| matches!(e, Event::Configured(_))),
            "unchanged: not again"
        );
        app.config.extension_settings =
            Config::parse("probe {\n  loud = true\n}\n").extension_settings;
        app.watch_for_extensions();
        let changed: Vec<Event> = heard()
            .into_iter()
            .filter(|e| matches!(e, Event::Configured(_)))
            .collect();
        assert_eq!(changed, [loud(true)]);
    }

    #[test]
    fn test_an_extension_hears_a_file_open_at_once() {
        let mut app = App::new();
        let (_, file) = editing(&mut app, "opened");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{OPENED} notes.txt").as_str())
        );
        let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
    }

    #[test]
    fn test_work_an_extension_starts_on_a_save_reports_back_on_the_window_s_thread() {
        let mut app = App::new();
        let (_, file) = editing(&mut app, "saved");
        app.on_file_written(&file);
        // The work runs on a thread of its own; its reply waits until the
        // window runs it.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !app.run_extension_replies() {
            assert!(
                std::time::Instant::now() < deadline,
                "the work reported back"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{SAVED} notes.txt").as_str())
        );
        let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
    }

    #[test]
    fn test_an_extension_s_segment_says_what_it_is_told_in_the_status_bar() {
        let mut app = App::new();
        let focused = app.layout().focused();
        assert!(
            StatusSegmentKind::shown().contains(&StatusSegmentKind::Extension("probe.said")),
            "always shown"
        );
        assert_eq!(
            StatusSegmentKind::from_name("probe.said"),
            Some(StatusSegmentKind::Extension("probe.said"))
        );
        app.run_command("probe.show", focused);
        let shown = app.host.extensions.segments.get("probe.said");
        assert_eq!(shown.map(|status| status.text.as_str()), Some(SHOWN));
        assert_eq!(
            shown.and_then(|status| status.short.as_deref()),
            Some(SHOWN_SHORT)
        );
        assert_eq!(
            app.status_segment_tip(0).as_deref(),
            Some(SHOWN_ABOUT),
            "the tooltip the extension gave it, not its text again"
        );
    }

    #[test]
    fn test_a_click_on_an_extension_s_segment_is_told_to_it_by_the_segment_s_name() {
        let mut app = App::new();
        heard();
        app.click_extension_segment("probe.said");
        assert!(heard().contains(&Event::Clicked("said".to_string())));
    }

    /// Show the status bar, and with it the probe's `said` segment, or hide
    /// it.
    fn show_probe(app: &mut App, shown: bool) {
        app.config.status_bar.enabled = shown;
    }

    #[test]
    fn test_an_extension_hears_it_is_shown_each_time_it_comes_into_sight() {
        let mut app = App::new();
        let now = Instant::now();
        let told = |events: Vec<Event>| events.iter().filter(|e| **e == Event::Shown).count();
        show_probe(&mut app, false);
        app.watch_for_extensions_at(now);
        assert_eq!(told(heard()), 0, "hidden");
        show_probe(&mut app, true);
        app.watch_for_extensions_at(now);
        app.watch_for_extensions_at(now);
        assert_eq!(told(heard()), 1, "once as it comes into sight");
        show_probe(&mut app, false);
        app.watch_for_extensions_at(now);
        show_probe(&mut app, true);
        app.watch_for_extensions_at(now);
        assert_eq!(told(heard()), 1, "again after a time hidden");
    }

    #[test]
    fn test_a_program_that_cannot_start_is_told_to_its_extension() {
        let mut app = App::new();
        let focused = app.layout().focused();
        heard();
        app.run_command("probe.run", focused);
        let deadline = Instant::now() + Duration::from_secs(5);
        let failed = |events: Vec<Event>| {
            events.iter().any(|event| {
                matches!(event, Event::Ran(ran)
                    if ran.tag == RUN_TAG && matches!(ran.outcome, Err(RunError::Failed(_))))
            })
        };
        loop {
            app.run_extension_replies();
            if failed(heard()) {
                break;
            }
            assert!(Instant::now() < deadline, "the run reported back");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn test_a_timer_rings_only_while_its_extension_is_shown() {
        let mut app = App::new();
        let focused = app.layout().focused();
        show_probe(&mut app, true);
        let set_at = Instant::now();
        app.run_command("probe.wait", focused);
        let due = app
            .watch_for_extensions_at(set_at)
            .expect("the loop wakes for it");
        assert!(
            due >= set_at + MIN_TIMER,
            "never sooner than the shortest wait"
        );
        show_probe(&mut app, false);
        let late = due + Duration::from_secs(1);
        heard();
        assert_eq!(
            app.watch_for_extensions_at(late),
            None,
            "hidden: no tick asked for"
        );
        let rang = |events: Vec<Event>| events.contains(&Event::Timer(TIMER.to_string()));
        assert!(!rang(heard()), "hidden: not rung");
        show_probe(&mut app, true);
        app.watch_for_extensions_at(late);
        assert!(rang(heard()), "shown again: rung, late");
        app.watch_for_extensions_at(late);
        assert!(!rang(heard()), "once");
    }

    #[test]
    fn test_a_watched_file_is_watched_only_while_its_extension_is_shown() {
        let mut app = App::new();
        let (tab, file) = editing(&mut app, "watched");
        show_probe(&mut app, false);
        app.run_command("probe.watch", tab);
        let now = Instant::now();
        let watching = |app: &App| {
            app.host
                .extensions
                .watched
                .iter()
                .any(|file| file.watch.is_some())
        };
        let looked = |events: Vec<Event>| {
            events
                .iter()
                .any(|event| matches!(event, Event::FileChanged(_)))
        };
        app.watch_for_extensions_at(now);
        assert!(!watching(&app), "hidden: nothing watched");
        heard();
        show_probe(&mut app, true);
        assert_eq!(
            app.watch_for_extensions_at(now),
            None,
            "shown, and nothing changed: no tick asked for"
        );
        assert!(watching(&app), "shown = watched");
        assert!(!looked(heard()), "nothing to catch up on yet");
        show_probe(&mut app, false);
        app.watch_for_extensions_at(now);
        assert!(!watching(&app), "hidden again: the watch let go");
        show_probe(&mut app, true);
        app.watch_for_extensions_at(now);
        assert!(looked(heard()), "shown again: told to look once");
        let _ = std::fs::remove_dir_all(file.parent().expect("dir"));
    }

    #[test]
    fn test_a_watched_file_in_a_missing_folder_is_not_told_changed_each_turn() {
        let mut app = App::new();
        let (tab, file) = editing(&mut app, "missing");
        std::fs::remove_dir_all(file.parent().expect("dir")).expect("folder removed");
        app.run_command("probe.watch", tab);
        show_probe(&mut app, true);
        let now = Instant::now();
        heard();
        for _ in 0..3 {
            app.watch_for_extensions_at(now);
        }
        let told = heard()
            .iter()
            .filter(|event| matches!(event, Event::FileChanged(_)))
            .count();
        // Each turn told it was a frame drawn as fast as the window could.
        assert_eq!(told, 0, "a missing folder is no change");
    }

    /// The text of each row the editor in tab `tab` paints.
    fn painted(app: &mut App, tab: TabId) -> Vec<String> {
        let slot = app.open_tabs.page_mut(&tab).expect("an editor");
        let frame = slot.page.content(10, 40, false);
        frame
            .rows
            .iter()
            .map(|row| row.iter().map(|span| span.text.as_str()).collect())
            .collect()
    }

    #[test]
    fn test_an_extension_s_view_opens_in_a_tab_of_its_own_once() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.board", focused);
        let board = app.layout().focused();
        assert_ne!(board, focused, "a tab of its own, in front");
        let slot = app.open_tabs.page(&board).expect("an editor");
        assert_eq!(slot.kind(), EditorKind::Extension("probe.board"));
        assert_eq!(slot.kind().title(), BOARD);
        assert_eq!(EditorKind::from_name("probe.board"), Some(slot.kind()));
        drop(slot);
        assert_eq!(painted(&mut app, board), [BOARD, "pressed 0", "scrolled 0"]);
        app.run_command("probe.board", board);
        assert_eq!(app.layout().focused(), board, "the open one, not another");
        assert_eq!(app.open_tabs.pages().count(), 1);
    }

    #[test]
    fn test_an_extension_s_page_keeps_the_arrow_through_the_window() {
        // Asked through the guard around every page, as the window asks.
        let mut app = App::new();
        let view = crate::extensions::view("probe.sheet").expect("the probe's sheet");
        app.open_page(EditorKind::Extension("probe.sheet"), |_| {
            Box::new(ExtensionEditor::new(view))
        });
        let sheet = app.layout().focused();
        painted(&mut app, sheet);
        let (_, rect) = app
            .pane_rects()
            .into_iter()
            .find(|(id, _)| *id == sheet)
            .expect("its pane");
        let pane = App::layout_rect_to_pane(rect);
        let (x, y) = (pane.x + pane.width / 2.0, pane.y + pane.height / 2.0);
        assert_eq!(app.cursor_icon_at(x, y), misty::CursorIcon::Default);
    }

    #[test]
    fn test_a_view_takes_its_keys_and_acts_through_the_window_once_done() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.board", focused);
        let board = app.layout().focused();
        assert!(app.offer_key_to_editor(board, &Key::plain(KeyCode::Char('n'))));
        assert_eq!(
            app.parts.notice_text(),
            Some(PRESSED),
            "what it asked, done"
        );
        assert_eq!(painted(&mut app, board)[1], "pressed 1");
        assert!(
            !app.offer_key_to_editor(board, &Key::plain(KeyCode::Char('z'))),
            "a key it does not take is left to Winter"
        );
    }

    #[test]
    fn test_a_chord_a_view_did_not_declare_is_left_to_winter() {
        // `n` is the probe's; `M-n` is not, whatever the view would make of
        // an `n`, so the window's own bindings answer it.
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.board", focused);
        let board = app.layout().focused();
        let alt_n = Key {
            alt: true,
            ..Key::plain(KeyCode::Char('n'))
        };
        assert!(!app.offer_key_to_editor(board, &alt_n));
        assert_eq!(
            painted(&mut app, board)[1],
            "pressed 0",
            "and the view hears nothing"
        );
    }

    #[test]
    fn test_a_view_s_keys_are_listed_and_rebound_as_winter_s_own() {
        let table = crate::window::input::key_tables::key_table("probe.board")
            .expect("listed as a key table");
        assert!(table.configurable(), "rebound in keybindings.darl");
        let press = table
            .listed()
            .into_iter()
            .find(|binding| binding.id == "press")
            .expect("the probe's press");
        assert_eq!(press.keys, ["n"]);
    }

    #[test]
    fn test_a_view_that_panics_is_stopped_and_its_tab_says_so() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.board", focused);
        let board = app.layout().focused();
        app.offer_key_to_editor(board, &Key::plain(KeyCode::Char('p')));
        let failed = "the probe extension failed and was stopped there";
        assert_eq!(app.parts.notice_text(), Some(failed));
        assert_eq!(painted(&mut app, board), [failed]);
        assert!(
            !app.offer_key_to_editor(board, &Key::plain(KeyCode::Char('n'))),
            "and is called no more"
        );
    }

    /// What the editors show: `front` in front at `revision`, and `shown`
    /// by tab.
    fn seen(front: Option<&str>, revision: Option<usize>, shown: &[(u64, &str)]) -> Seen {
        Seen {
            front: front.map(PathBuf::from),
            revision,
            shown: shown
                .iter()
                .map(|(tab, path)| (TabId(*tab), PathBuf::from(path)))
                .collect(),
        }
    }

    #[test]
    fn test_a_tab_turned_to_another_file_is_heard_closing_one_and_opening_the_other() {
        let mut watch = Watch::default();
        let now = Instant::now();
        let first = watch.update(seen(Some("/a"), Some(0), &[(1, "/a"), (2, "/b")]), now);
        let a = PathBuf::from("/a");
        let b = PathBuf::from("/b");
        let c = PathBuf::from("/c");
        assert_eq!(
            first,
            [
                Event::Opened(a.clone()),
                Event::Opened(b.clone()),
                Event::Focused(Some(a.clone()))
            ]
        );
        assert!(
            watch
                .update(seen(Some("/a"), Some(0), &[(1, "/a"), (2, "/b")]), now)
                .is_empty()
        );
        let turned = watch.update(seen(Some("/c"), Some(0), &[(1, "/c")]), now);
        assert_eq!(
            turned,
            [
                Event::Closed(a),
                Event::Closed(b),
                Event::Opened(c.clone()),
                Event::Focused(Some(c))
            ]
        );
        let left = watch.update(seen(None, None, &[]), now);
        assert_eq!(left[1], Event::Focused(None), "a terminal in front");
    }

    #[test]
    fn test_an_edit_is_heard_once_the_typing_pauses_or_the_file_is_left() {
        let mut watch = Watch::default();
        let start = Instant::now();
        let a = PathBuf::from("/a");
        watch.update(seen(Some("/a"), Some(0), &[(1, "/a")]), start);
        assert!(
            watch
                .update(seen(Some("/a"), Some(1), &[(1, "/a")]), start)
                .is_empty()
        );
        let typing = start + CHANGE_SETTLE / 2;
        assert!(
            watch
                .update(seen(Some("/a"), Some(2), &[(1, "/a")]), typing)
                .is_empty(),
            "still typing"
        );
        assert_eq!(
            watch.due(),
            Some(typing + CHANGE_SETTLE),
            "each key puts it off"
        );
        let paused = watch.update(
            seen(Some("/a"), Some(2), &[(1, "/a")]),
            typing + CHANGE_SETTLE,
        );
        assert_eq!(paused, [Event::Changed(a.clone())]);
        assert_eq!(watch.due(), None, "once");
        watch.update(seen(Some("/a"), Some(3), &[(1, "/a"), (2, "/b")]), start);
        let left = watch.update(seen(Some("/b"), Some(0), &[(1, "/a"), (2, "/b")]), start);
        assert_eq!(
            left,
            [Event::Changed(a), Event::Focused(Some(PathBuf::from("/b")))],
            "leaving the file is a pause"
        );
    }

    #[test]
    fn test_the_window_tells_extensions_of_files_shown_edited_and_closed() {
        let mut app = App::new();
        let (first, file) = editing(&mut app, "told");
        let other = file.with_file_name("other.txt");
        std::fs::write(&other, "more\n").expect("file");
        heard();
        // A tab put in place without being opened, as a restored session's
        // are, is heard of on the loop's next pass.
        let restored = app.alloc_tab_id();
        let editor = winter_text::TextEditor::new(other.clone(), None).expect("opens");
        app.open_tabs
            .insert_editor(restored, EditorKind::Text, Box::new(editor));
        let now = Instant::now();
        app.watch_for_extensions_at(now);
        assert_eq!(heard(), [Event::Opened(other.clone())]);
        let slot = app.open_tabs.page_mut(&first).expect("an editor");
        slot.page.on_paste("typed ".to_string());
        app.watch_for_extensions_at(now);
        assert!(heard().is_empty(), "not while typing");
        app.watch_for_extensions_at(now + CHANGE_SETTLE);
        assert_eq!(heard(), [Event::Changed(file.clone())]);
        app.close_tab(first);
        let closed = heard();
        assert_eq!(closed[0], Event::Closed(file), "at once");
        assert!(
            matches!(closed.last(), Some(Event::Focused(_))),
            "and what is in front now"
        );
        let _ = std::fs::remove_dir_all(other.parent().expect("dir"));
    }

    #[test]
    fn test_a_view_takes_clicks_and_the_wheel() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.board", focused);
        let board = app.layout().focused();
        let press = Point {
            col: 4,
            drag: false,
            row: 1,
        };
        assert!(app.offer_mouse_to_editor(board, press));
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{CLICKED} 1:4").as_str())
        );
        let drag = Point {
            drag: true,
            ..press
        };
        assert!(
            !app.offer_mouse_to_editor(board, drag),
            "a drag is no click"
        );
        app.offer_scroll_to_editor(board, -3);
        assert_eq!(painted(&mut app, board)[2], "scrolled -3");
    }

    #[test]
    fn test_an_extension_s_list_is_shown_in_the_picker_and_the_choice_handed_back() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.choose", focused);
        app.settle_picker();
        let view = app.parts.picker().expect("the picker, open").view();
        assert_eq!(view.title, CHOOSE);
        assert_eq!(app.picker_labels(), CHOICES);
        assert_eq!(
            view.rows[0].row.description, "probe",
            "its hint, after its label"
        );
        assert!(
            view.rows[0]
                .row
                .icon
                .as_ref()
                .and_then(AnyIcon::name)
                .map(str::to_owned)
                == crate::icons::name_for(&IconKind::File {
                    name: "first.md".to_string()
                }),
            "its file's icon"
        );
        assert!(view.rows[1].row.icon.is_none(), "no file, no icon");
        app.press_in_picker("<down> RET");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{CHOSE} {}", CHOICES[1]).as_str()),
            "the one selected, not the first"
        );
    }

    #[test]
    fn test_an_extension_s_date_picker_hands_back_the_day_chosen_or_none() {
        let mut app = App::new();
        let focused = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let mut press = |app: &mut App, spec: &str| {
            crate::window::frame::view_tree::test_support::press(app, &mut window, &[spec])
        };
        app.run_command("probe.date", focused);
        assert!(matches!(app.parts.overlay, Some(Overlay::DatePicker(_))));
        assert!(press(&mut app, "l"), "it takes the keys");
        press(&mut app, "RET");
        assert!(app.parts.overlay.is_none(), "put away once chosen");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{DATED} 2026-12-09").as_str())
        );
        app.run_command("probe.date", focused);
        press(&mut app, "<delete>");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{DATED} ").as_str()),
            "none"
        );
    }

    /// Held by each test that writes in `probe.write`'s card: they share
    /// its draft file, so two at once would read each other's text.
    fn probe_draft() -> std::sync::MutexGuard<'static, ()> {
        static DRAFT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        DRAFT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn test_an_extension_s_floating_editor_sends_what_was_written_and_keeps_a_draft() {
        let _draft = probe_draft();
        let mut app = App::new();
        let focused = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let mut press = |app: &mut App, keys: &[&str]| {
            crate::window::frame::view_tree::test_support::press(app, &mut window, keys)
        };
        app.run_command("probe.write", focused);
        assert!(matches!(
            app.parts.overlay,
            Some(Overlay::FloatingEditor(_))
        ));
        press(&mut app, &["SPC", "S-b", "o", "b", "RET", "h", "i", "ESC"]);
        assert!(
            app.parts.floating_editor().is_some(),
            "Esc is Vim's, not the card's"
        );
        press(&mut app, &["C-c", "C-k"]);
        assert!(app.parts.overlay.is_none(), "put away");
        assert_eq!(app.parts.notice_text(), None, "nothing sent");
        app.run_command("probe.write", focused);
        press(&mut app, &["C-c", "C-c"]);
        assert!(app.parts.overlay.is_none(), "put away once sent");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{WROTE} Dear Bob|hi").as_str()),
            "the kept draft came back"
        );
        app.run_command("probe.write", focused);
        press(&mut app, &["C-c", "C-c"]);
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{WROTE} Dear").as_str()),
            "a sent draft is gone"
        );
    }

    #[test]
    fn test_colon_q_closes_a_changed_card_keeping_its_text() {
        let _draft = probe_draft();
        let mut app = App::new();
        let focused = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let mut press = |app: &mut App, keys: &[&str]| {
            crate::window::frame::view_tree::test_support::press(app, &mut window, keys)
        };
        app.run_command("probe.write", focused);
        press(&mut app, &["SPC", "h", "i", "ESC", ":", "q", "RET"]);
        assert!(app.parts.overlay.is_none(), ":q closed it, changed");
        app.run_command("probe.write", focused);
        press(&mut app, &["C-c", "C-c"]);
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{WROTE} Dear hi").as_str()),
            "the text kept"
        );
    }

    #[test]
    fn test_c_s_q_closes_the_card_from_its_text_or_a_field_keeping_the_text() {
        let _draft = probe_draft();
        let mut app = App::new();
        let focused = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let mut press = |app: &mut App, keys: &[&str]| {
            crate::window::frame::view_tree::test_support::press(app, &mut window, keys)
        };
        app.run_command("probe.write", focused);
        press(&mut app, &["SPC", "h", "i", "C-S-q"]);
        assert!(app.parts.overlay.is_none(), "closed from the text");
        assert_eq!(app.parts.notice_text(), None, "nothing sent");
        app.run_command("probe.form", focused);
        press(&mut app, &["C-TAB", "C-S-q"]);
        assert!(app.parts.overlay.is_none(), "closed from a field");
        app.run_command("probe.write", focused);
        press(&mut app, &["C-c", "C-c"]);
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{WROTE} Dear hi").as_str()),
            "the text kept"
        );
    }

    #[test]
    fn test_an_extension_s_card_sends_its_fields_reached_by_c_tab() {
        let mut app = App::new();
        let focused = app.layout().focused();
        let mut window = misty::testing::TestWindow::new(800, 600);
        let mut press = |app: &mut App, keys: &[&str]| {
            crate::window::frame::view_tree::test_support::press(app, &mut window, keys)
        };
        app.run_command("probe.form", focused);
        press(&mut app, &["h", "i", "C-TAB", "TAB", "y", "ESC", "!"]);
        assert!(
            app.parts.floating_editor().is_some(),
            "Esc left the field only"
        );
        press(&mut app, &["C-c", "C-c"]);
        assert!(app.parts.overlay.is_none(), "put away once sent");
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{FORMED} hi!|Here,xy").as_str()),
            "the text, then each field's value"
        );
    }

    #[test]
    fn test_an_extension_s_picker_hears_its_query_and_is_told_the_action_chosen() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.ask", focused);
        app.settle_picker();
        assert_eq!(app.parts.picker().expect("open").view().title, ASK);
        app.press_in_picker("h i");
        assert_eq!(
            app.picker_labels(),
            ["hi!"],
            "the rows it gave for the query"
        );
        app.press_in_picker("C-m");
        let view = app.parts.picker().expect("open").view();
        let menu = view.menu.expect("the action menu");
        let titles: Vec<&str> = menu
            .actions
            .iter()
            .map(|action| action.title.as_str())
            .collect();
        assert_eq!(titles, ["Shout", "Whisper"]);
        app.press_in_picker("C-n RET");
        assert!(app.parts.picker().is_none());
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{ASKED} whisper 0").as_str()),
            "the action chosen in the menu, on the row given"
        );
        assert!(
            app.host.extensions.pickers.is_empty(),
            "a picker chosen in is forgotten"
        );
    }

    #[test]
    fn test_an_extension_is_told_its_picker_was_put_away() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.ask", focused);
        app.settle_picker();
        app.press_in_picker("ESC");
        app.tell_extension_queries();
        assert_eq!(
            app.parts.notice_text(),
            Some(format!("{ASKED} nothing").as_str())
        );
        assert!(app.host.extensions.pickers.is_empty());
    }

    #[test]
    fn test_an_extension_that_panics_is_stopped_and_named_not_the_window() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.run_command("probe.panic", focused);
        assert_eq!(
            app.parts.notice_text(),
            Some("the probe extension failed and was stopped there")
        );
        app.run_command("probe.ping", focused);
        assert_eq!(
            app.parts.notice_text(),
            Some(PONG),
            "and the window goes on"
        );
    }
}
