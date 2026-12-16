//! The window's side of notifications: posting them, expiring and dismissing
//! toasts, the bell, the history in the palette, and what the renderer is
//! handed to draw. What a notification is and how long it lasts lives in
//! [`winter_model::notify`].

use std::time::{Instant, SystemTime};

use crate::render::{NoticeKind, StatusBell, StatusNotice};

use crate::editors::notifications::NotificationsEditor;
use misty::view::{Overlay as Layer, toasts};
use misty::widgets::{Corner, SeverityMark, Toasts};
use misty::{Routing, Svg};
use winter_model::input::Key;
use winter_model::layout::TabId;
use winter_model::notify::{LoggedNotice, Notice, Severity};

use crate::window::App;
use crate::window::WindowParts;
use crate::window::editor::EditorKind;
use crate::window::input::overlay::{ErrorChoice, ErrorDialog, Overlay};
use crate::window::notice::WindowNotice;
use crate::window::terminal::notice::TerminalNotice;

// ========================================================================
// Constants
// ========================================================================

/// The bell while nothing is unread: the codicon VS Code's status bar uses,
/// drawn from the bundled SVG rather than a font, since the bar's
/// proportional font has no codicons and another font's glyph at the same
/// private-use codepoint would show in its place.
pub(in crate::window) const BELL_ICON: &str = "symbols/bell";

/// The bell with a dot, while an error or a warning is unread.
pub(in crate::window) const BELL_UNREAD_ICON: &str = "symbols/bell-dot";

/// What the dialog reporting an error is titled, after who reports it.
const ERROR_TITLE: &str = "Error";

/// The bundled symbol icons used on toast cards for each severity.
const TOAST_SEVERITY_ICONS: [(Severity, &str); 4] = [
    (Severity::Error, "symbols/error"),
    (Severity::Info, "symbols/info"),
    (Severity::Refusal, "symbols/circle-slash"),
    (Severity::Warning, "symbols/warning"),
];

// ========================================================================
// Free functions
// ========================================================================

/// Now, in seconds since the Unix epoch.
pub(in crate::window) fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The toast cards widget the window's tree starts its cards from, with
/// bundled severity SVG icons. The top of a pane holds its oldest lines,
/// where an agent's prompt and status, at its bottom, never are.
fn toast_cards() -> Toasts {
    let mut cards = Toasts::new()
        .with_corner(Corner::TopRight)
        .with_severity_mark(SeverityMark::Icon);
    for (severity, name) in TOAST_SEVERITY_ICONS {
        if let Some(svg) = crate::icons::named_svg(name).and_then(|bytes| Svg::parse(&bytes).ok()) {
            cards = cards.with_icon(severity, svg);
        }
    }
    cards
}

/// How the renderer colors a severity.
fn notice_kind(severity: Severity) -> NoticeKind {
    match severity {
        Severity::Error => NoticeKind::Error,
        Severity::Info => NoticeKind::Info,
        Severity::Refusal | Severity::Warning => NoticeKind::Warning,
    }
}

/// `text`, said by `source` when one is named.
fn attributed(source: Option<&str>, text: &str) -> String {
    match source {
        Some(source) => format!("{source}: {text}"),
        None => text.to_string(),
    }
}

/// `text` with its first letter a capital, which sets a notice apart from what
/// the status bar always shows. Only a plain word is capitalized: a first
/// word that is a file (`settings.darl`), a command (`git`'s flags), or a
/// name with capitals or digits is left as written.
pub(in crate::window) fn capitalized(text: &str) -> String {
    let first_word = text.split(' ').next().unwrap_or_default();
    if !first_word.chars().all(|c| c.is_ascii_lowercase()) {
        return text.to_string();
    }
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// `text` as a headline and its cause, split where Winter's messages say
/// what happened and then why (`could not open a.rs: permission denied`,
/// `settings.darl was not applied; line 3: …`): at the first `: ` or `; ` outside
/// quotes and backticks, once the headline is a phrase of two words or
/// more. A message of another shape is all headline.
pub(in crate::window) fn headline_and_cause(text: &str) -> (&str, Option<&str>) {
    let mut quoted: Option<char> = None;
    for (at, c) in text.char_indices() {
        match (quoted, c) {
            (Some(open), c) if c == open => quoted = None,
            (Some(_), _) => {}
            (None, '`' | '"') => quoted = Some(c),
            (None, ':' | ';') if text[at + 1..].starts_with(' ') => {
                let (head, rest) = (&text[..at], text[at + 2..].trim_start());
                if !head.trim().contains(' ') || rest.is_empty() {
                    return (text, None);
                }
                return (head, Some(rest));
            }
            (None, _) => {}
        }
    }
    (text, None)
}

/// `text`, counted when it came more than once.
fn counted(text: String, repeats: usize) -> String {
    match repeats {
        1 => text,
        repeats => format!("{text} ({repeats}x)"),
    }
}

// ========================================================================
// App: posting
// ========================================================================

impl App {
    /// Tell the user `notice`: an error in a dialog, anything else as a toast
    /// (or in the status bar), and, unless it says otherwise, kept in the
    /// history.
    pub(in crate::window) fn notify(&mut self, notice: impl Into<Notice>) {
        self.notify_from(None, notice.into());
    }

    /// Tell the user `notice` as [`Self::notify`] does, posted by tab `tab`'s
    /// editor where one did: an action chosen on its dialog goes back there.
    pub(in crate::window) fn notify_from(&mut self, tab: Option<TabId>, notice: Notice) {
        match notice.severity {
            Severity::Error => {
                if notice.logged {
                    self.parts.notifier.log_mut().record(&notice, now_seconds());
                }
                self.report_error(tab, &notice);
            }
            Severity::Info | Severity::Refusal | Severity::Warning => {
                self.parts
                    .notifier
                    .post(&notice, Instant::now(), now_seconds());
            }
        }
        if notice.logged {
            self.sync_notification_tabs();
        }
        self.dirty = true;
    }

    /// Open the dialog reporting the error `notice` from tab `tab`, which
    /// waits its turn behind any dialog already up.
    fn report_error(&mut self, tab: Option<TabId>, notice: &Notice) {
        let title = match notice.source.as_deref() {
            Some(source) => format!("{ERROR_TITLE} in {source}"),
            None => ERROR_TITLE.to_string(),
        };
        self.open_overlay(Overlay::Error(ErrorDialog::new(tab, notice, title)));
    }

    /// Route one key into the error dialog: a button's key carries it out.
    pub(in crate::window) fn handle_error_dialog_key(&mut self, key: &Key) {
        let Some(Overlay::Error(dialog)) = &mut self.parts.overlay else {
            return;
        };
        let choice = dialog.buttons.on_key(key);
        self.dirty = true;
        if let Some(choice) = choice {
            self.choose_on_error_dialog(choice);
        }
    }

    /// Put the error dialog away, carrying out `choice`: the poster's
    /// action handed back to its editor, or the details copied.
    pub(in crate::window) fn choose_on_error_dialog(&mut self, choice: ErrorChoice) {
        let Some(Overlay::Error(dialog)) = self
            .parts
            .overlay
            .take_if(|overlay| matches!(overlay, Overlay::Error(_)))
        else {
            return;
        };
        self.dirty = true;
        match choice {
            ErrorChoice::Dismiss => {}
            ErrorChoice::Copy => {
                let copied = self.input.copy_to_system(&dialog.message());
                match copied {
                    true => self.notify(WindowNotice::DetailsCopied),
                    false => self.notify(TerminalNotice::ClipboardFailed),
                }
            }
            ErrorChoice::Action(id) => {
                let Some(tab) = dialog.tab else {
                    return;
                };
                let Some(slot) = self.open_tabs.page_mut(&tab) else {
                    return;
                };
                let outcome = slot.page.on_notice_action(id);
                self.act_on_editor_outcome(tab, outcome);
            }
        }
    }

    /// Take the notices that stay only until the next key or click off
    /// screen, as one came: before it is handled, so what it says stays.
    pub(in crate::window) fn dismiss_notices_on_input(&mut self) {
        if self.parts.notifier.toasts_mut().dismiss_on_input() {
            self.dirty = true;
        }
    }

    /// Take the toasts whose time is up off screen, and return when the next
    /// one is due, for the event loop to wake at.
    pub(in crate::window) fn expire_toasts(&mut self, now: Instant) -> Option<Instant> {
        if self.parts.notifier.toasts_mut().expire(now) {
            self.dirty = true;
        }
        self.parts.notifier.toasts().next_expiry()
    }
}

// ========================================================================
// App: what is drawn
// ========================================================================

impl App {
    /// Tell the notifier where each notice shows: a warning or an error as
    /// a card when cards are on, and every notice while the status bar is
    /// hidden, having nowhere else to go.
    pub(in crate::window) fn sync_notice_routing(&mut self) {
        let routing = Routing {
            cards_from: self
                .config
                .notifications
                .toasts
                .then_some(Severity::Warning),
            status_bar: self.status_bar_visible(),
        };
        self.parts.notifier.set_routing(routing);
    }

    /// What the status bar says of the oldest task under way: who runs it,
    /// what it is doing and how far it has got, how many more run, and how
    /// to stop it when it may be stopped.
    fn progress_line(&self) -> Option<String> {
        let tasks = self.parts.notifier.tasks();
        let task = tasks.first()?;
        let mut line = attributed(task.source(), task.title());
        if let Some(step) = task.step() {
            line.push_str(&format!(" \u{00b7} {step}"));
        }
        if let Some(fraction) = task.fraction() {
            line.push_str(&format!(" {:.0}%", fraction * 100.0));
        }
        if tasks.len() > 1 {
            line.push_str(&format!(" +{}", tasks.len() - 1));
        }
        if task.is_cancellable() && self.is_job_task(task.id()) {
            let stop =
                winter_model::input::format_key(&crate::window::runtime::jobs::STOP_TASKS_KEY);
            line.push_str(&format!(" ({stop} to stop)"));
        }
        Some(line)
    }

    /// What the status bar says after its mode: the newest notice not drawn
    /// as a card, else the progress of a program still running.
    pub(in crate::window) fn status_notice(&self) -> Option<StatusNotice> {
        let newest = self.parts.notifier.status_message();
        match newest {
            Some(toast) => Some(StatusNotice {
                kind: notice_kind(toast.severity()),
                text: counted(
                    attributed(toast.source(), &capitalized(toast.text())),
                    toast.repeats(),
                ),
            }),
            None => self.progress_line().map(|text| StatusNotice {
                kind: NoticeKind::Progress,
                text,
            }),
        }
    }
}

// ========================================================================
// App: the pointer
// ========================================================================

impl App {}

// ========================================================================
// App: the cards misty draws
// ========================================================================

impl App {
    /// The notifier's cards as a layer of the window's tree, stacked from
    /// the top-right corner of [`App::cards_area`]: not modal, they take
    /// the pointer only where they are. A click on a card opens the
    /// history; Cancel on a task stops its work. Misty holds, dismisses,
    /// and expires the toasts on the window's notifier.
    pub(in crate::window) fn cards_layer(&self) -> Layer<'_, App> {
        let cards = toasts(&self.parts.notifier, |app: &mut App| {
            &mut app.parts.notifier
        })
        .corner(Corner::TopRight)
        .cards(toast_cards)
        .on_open(|app: &mut App, _| app.open_notifications())
        .on_cancel(|app: &mut App, task| app.cancel_task(task));
        Layer::from(cards).over_rect(self.cards_area())
    }

    /// Whether the notifier has a card to show.
    pub(in crate::window) fn shows_cards(&self) -> bool {
        self.parts.notifier.cards().next().is_some()
    }

    /// Where the cards stack from the top-right corner: the main area under
    /// the panes' tab strips, so every tab stays in sight.
    fn cards_area(&self) -> misty::Rect {
        let main = self.viewport_rect();
        let strip = self.strip_height().min(main.height);
        misty::Rect::new(main.x, main.y + strip, main.width, main.height - strip)
    }
}

// ========================================================================
// App: the history
// ========================================================================

impl App {
    /// Show the history in a Notifications tab beside the focused one, or
    /// go to the one the pane already has, count it as read, and take the
    /// toasts down: they are all in the list.
    pub(in crate::window) fn open_notifications(&mut self) {
        // The page is handed the history as it was before it was read, so
        // it can still mark which it was that had not been.
        let unread = self.parts.notification_entries();
        self.parts.notifier.log_mut().mark_read();
        self.parts.notifier.toasts_mut().dismiss_all();
        let now = now_seconds();
        self.open_page(EditorKind::Notifications, |_| {
            Box::new(NotificationsEditor::new(unread.clone(), now))
        });
        for page in self.open_tabs.own_pages_mut() {
            page.with_kind_mut(|tab: &mut NotificationsEditor| tab.set_notifications(&unread, now));
        }
        self.dirty = true;
    }

    /// Hand the history to every Notifications tab, after it changed.
    pub(in crate::window) fn sync_notification_tabs(&mut self) {
        let entries = self.parts.notification_entries();
        let now = now_seconds();
        for page in self.open_tabs.own_pages_mut() {
            page.with_kind_mut(|tab: &mut NotificationsEditor| {
                tab.set_notifications(&entries, now)
            });
        }
    }

    /// Forget the history and take the toasts down.
    pub(in crate::window) fn clear_notifications(&mut self) {
        self.parts.notifier.log_mut().clear();
        self.parts.notifier.toasts_mut().dismiss_all();
        self.sync_notification_tabs();
        self.notify(WindowNotice::NotificationsCleared);
    }
}

// ========================================================================
// WindowParts
// ========================================================================

impl WindowParts {
    /// The text of the newest notice still on screen, the error dialog's
    /// ahead of any toast, for tests that check what was said.
    #[cfg(test)]
    pub(in crate::window) fn notice_text(&self) -> Option<&str> {
        self.error_dialog()
            .map(|dialog| dialog.summary.as_str())
            .or_else(|| self.notifier.toasts().newest().map(|toast| toast.text()))
    }

    /// The bell as the status bar draws it: dotted while a notification is
    /// unread, plain otherwise. The dot says enough; how many is the list's
    /// to say.
    pub(in crate::window) fn status_bell(&self) -> StatusBell {
        let icon = match self.notifier.log().unread() {
            0 => BELL_ICON,
            _ => BELL_UNREAD_ICON,
        };
        StatusBell { icon }
    }

    /// What the bell says under the pointer: how many notifications are
    /// unread, if any.
    pub(in crate::window) fn bell_tooltip(&self) -> String {
        match self.notifier.log().unread() {
            0 => "Notifications".to_string(),
            1 => "1 unread notification".to_string(),
            n => format!("{n} unread notifications"),
        }
    }

    /// The history, newest first, as a Notifications tab lists it.
    pub(in crate::window) fn notification_entries(&self) -> Vec<LoggedNotice> {
        self.notifier.log().iter().cloned().collect()
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_slip_in_a_config_that_applied_is_a_card_not_an_error_dialog() {
        let mut app = App::new();
        let slip = "settings.darl: copilot has no setting named enable";
        app.notify(crate::window::notice::WindowNotice::ConfigSlip(
            slip.to_string(),
        ));
        assert!(app.parts.error_dialog().is_none(), "no dialog to dismiss");
        let card = app.parts.notifier.toasts().newest().expect("a card");
        assert_eq!(card.severity(), Severity::Warning);
        assert_eq!(card.text(), slip);
    }

    #[test]
    fn test_an_error_is_reported_in_a_dialog_until_acknowledged() {
        let mut app = App::new();
        app.notify(Notice::error("failed: cannot rebase").from_source("Git"));
        let dialog = app.parts.error_dialog().expect("a dialog, not a toast");
        assert_eq!(dialog.title, "Error in Git");
        assert_eq!(dialog.message(), "Error in Git\nfailed: cannot rebase");
        assert!(app.parts.notifier.toasts().newest().is_none());
        assert_eq!(
            app.parts.notifier.log().iter().count(),
            1,
            "kept in the history"
        );

        app.handle_error_dialog_key(&Key::plain(winter_model::input::KeyCode::Escape));
        assert!(app.parts.error_dialog().is_none(), "Esc presses its OK");
    }

    #[test]
    fn test_an_extension_that_did_not_load_is_named_where_the_error_shows() {
        let mut app = App::new();
        let problem = crate::extensions::LoadProblem::of("agenda", "did not load: no package");
        app.notify(WindowNotice::ExtensionNotLoaded(problem));
        let dialog = app.parts.error_dialog().expect("a dialog");
        assert_eq!(dialog.title, "Error in Extension agenda");
        assert_eq!(dialog.summary, "did not load: no package");
        let logged = app.parts.notifier.log().iter().next().expect("logged");
        assert_eq!(logged.source(), Some("Extension agenda"));
    }

    #[test]
    fn test_a_notice_names_where_it_came_from_once() {
        let mut app = App::new();
        app.notify(crate::window::editor::notice::HostNotice::LspStopped(
            "rust-analyzer".to_string(),
        ));
        app.sync_notice_routing();
        assert_eq!(
            app.status_notice().map(|notice| notice.text),
            Some("LSP: Stopped rust-analyzer".into()),
            "LSP said once, as its source"
        );
        app.notify(TerminalNotice::NoPromptMatch);
        app.sync_notice_routing();
        assert_eq!(
            app.status_notice().map(|notice| notice.text),
            Some("Terminal: No search match on the prompt line".into())
        );
    }

    #[test]
    fn test_an_error_s_dialog_shows_its_details_under_it_and_offers_its_actions() {
        let mut app = App::new();
        let notice = Notice::error("git rebase main failed")
            .with_detail("CONFLICT (content): Merge conflict in a.rs")
            .with_action("abort_rebase", "Abort Rebase")
            .from_source("Git");
        app.notify(notice);
        let dialog = app.parts.error_dialog().expect("a dialog");
        assert_eq!(
            dialog.message(),
            "Error in Git\ngit rebase main failed\n\nCONFLICT (content): Merge conflict in a.rs"
        );
        let labels: Vec<&str> = dialog
            .buttons
            .buttons()
            .iter()
            .map(|b| b.label.as_str())
            .collect();
        assert_eq!(labels, ["OK", "Abort Rebase", "Copy"]);
        assert_eq!(
            app.parts
                .notifier
                .log()
                .iter()
                .next()
                .and_then(|n| n.detail()),
            Some("CONFLICT (content): Merge conflict in a.rs"),
            "the history keeps the details"
        );
    }

    #[test]
    fn test_errors_wait_their_turn_and_a_repeat_is_counted() {
        let mut app = App::new();
        app.notify(Notice::error("first"));
        app.notify(Notice::error("second"));
        app.notify(Notice::error("second"));
        assert_eq!(
            app.parts.error_dialog().map(|d| d.summary.as_str()),
            Some("first")
        );
        app.handle_error_dialog_key(&Key::plain(winter_model::input::KeyCode::Enter));
        app.open_held_dialog();
        let next = app.parts.error_dialog().expect("the next one, not lost");
        assert_eq!((next.summary.as_str(), next.repeats), ("second", 2));
        assert_eq!(next.note().as_deref(), Some("This happened 2 times"));
    }

    #[test]
    fn test_a_message_splits_into_what_happened_and_why() {
        assert_eq!(
            headline_and_cause("settings.darl was not applied; line 3: unexpected `=`"),
            (
                "settings.darl was not applied",
                Some("line 3: unexpected `=`")
            )
        );
        assert_eq!(
            headline_and_cause("could not open a.rs: permission denied"),
            ("could not open a.rs", Some("permission denied"))
        );
        assert_eq!(
            headline_and_cause("rust-analyzer: cannot draw this"),
            ("rust-analyzer: cannot draw this", None),
            "a name is not a headline"
        );
        assert_eq!(
            headline_and_cause("expected `a: b` here"),
            ("expected `a: b` here", None),
            "quoted text is not split"
        );
    }

    #[test]
    fn test_only_a_plain_word_is_capitalized() {
        assert_eq!(capitalized("did not load"), "Did not load");
        assert_eq!(
            capitalized("settings.darl was not applied"),
            "settings.darl was not applied"
        );
        assert_eq!(capitalized("iOS build failed"), "iOS build failed");
    }

    #[test]
    fn test_an_error_s_long_details_are_cut_in_the_dialog_and_copied_whole() {
        let mut app = App::new();
        let detail: Vec<String> = (1..=40).map(|line| format!("line {line}")).collect();
        app.notify(Notice::error("build failed").with_detail(detail.join("\n")));
        let dialog = app.parts.error_dialog().expect("a dialog");
        let shown = dialog.shown_detail().expect("details");
        assert_eq!(shown.lines().count(), 13, "twelve lines and how many more");
        assert!(shown.ends_with("… 28 more lines: Copy copies them all"));
        assert!(
            dialog.message().ends_with("line 40"),
            "Copy takes every line"
        );
        let view = app.input_view().expect("drawn");
        assert_eq!(view.label, "Build failed", "a sentence, as drawn");
        app.handle_error_dialog_key(&Key::plain(winter_model::input::KeyCode::Escape));
        app.notify(Notice::error("could not open a.rs: permission denied"));
        let view = app.input_view().expect("drawn");
        assert_eq!(view.label, "Could not open a.rs");
        assert_eq!(view.cause.as_deref(), Some("Permission denied"));
        assert!(view.wide, "a report reads wide");
    }

    #[test]
    fn test_a_refusal_is_said_in_passing_and_never_kept() {
        let mut app = App::new();
        app.notify(Notice::refusal("nothing to undo"));
        assert!(
            app.parts.error_dialog().is_none(),
            "no dialog for a key that did nothing"
        );
        assert_eq!(app.parts.notice_text(), Some("nothing to undo"));
        assert_eq!(app.parts.notifier.log().iter().count(), 0, "not kept");
        assert_eq!(app.parts.status_bell().icon, BELL_ICON);
    }

    #[test]
    fn test_an_error_rings_the_bell_until_the_history_is_opened() {
        let mut app = App::new();
        app.notify(Notice::error("push failed"));
        assert_eq!(
            app.parts.status_bell().icon,
            BELL_UNREAD_ICON,
            "dotted, with no count"
        );
        app.handle_error_dialog_key(&Key::plain(winter_model::input::KeyCode::Enter));

        app.open_notifications();
        assert_eq!(app.parts.status_bell().icon, BELL_ICON);
        assert!(
            app.parts.notice_text().is_none(),
            "the toasts went into the list"
        );
        let tab = app.layout().focused();
        let slot = app
            .open_tabs
            .page(&tab)
            .expect("the history is open in a tab");
        assert_eq!(slot.kind(), EditorKind::Notifications);
        drop(slot);
        app.open_notifications();
        let tabs = app
            .open_tabs
            .pages()
            .filter(|(_, slot)| slot.kind() == EditorKind::Notifications)
            .count();
        assert_eq!(tabs, 1, "opening it again goes to the tab it has");

        app.clear_notifications();
        assert_eq!(
            app.parts.notifier.log().iter().count(),
            0,
            "clearing says so unlogged"
        );
    }

    #[test]
    fn test_problems_go_to_cards_and_confirmations_to_the_status_bar() {
        let mut app = App::new();
        app.notify(Notice::warning("slow").from_source("Git"));
        app.notify(Notice::info("copied"));
        app.sync_notice_routing();
        let cards: Vec<_> = app.parts.notifier.cards().collect();
        assert_eq!(cards.len(), 1, "only the warning is a card");
        assert_eq!(cards[0].source(), Some("Git"));
        assert_eq!(
            app.status_notice().map(|notice| notice.text),
            Some("Copied".into()),
            "capitalized, to stand apart in the bar"
        );

        app.config.notifications.toasts = false;
        app.sync_notice_routing();
        assert_eq!(
            app.parts.notifier.cards().count(),
            0,
            "cards off: all in the bar"
        );
        assert_eq!(
            app.status_notice().map(|notice| notice.text),
            Some("Copied".into())
        );

        app.config.status_bar.enabled = false;
        app.sync_notice_routing();
        assert_eq!(
            app.parts.notifier.cards().count(),
            2,
            "no bar: everything is a card"
        );
        assert!(app.status_notice().is_none());
    }

    #[test]
    fn test_the_tree_draws_a_notice_s_card_and_leaves_other_presses_to_the_window() {
        let mut app = App::new();
        let mut window = misty::testing::TestWindow::new(1000, 700);
        app.config.status_bar.enabled = false;
        app.sync_notice_routing();
        app.notify(Notice::info("Copied 1 line"));
        assert!(app.shows_cards());
        let text = crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        assert!(
            text.iter().any(|shown| shown == "Copied 1 line"),
            "{text:?}"
        );
        let elsewhere = misty::Point::new(100.0, 300.0);
        assert!(
            !crate::window::frame::view_tree::test_support::click(&mut app, &mut window, elsewhere),
            "the pane's press"
        );
    }

    #[test]
    fn test_with_no_notice_the_status_bar_shows_running_work() {
        let mut app = App::new();
        app.config.notifications.toasts = false;
        let progress = misty::Progress::new("cargo build").cancellable();
        let build = app.parts.notifier.start(progress, Instant::now());
        app.parts.notifier.set_step(build, Some("3/10".into()));
        let notice = app.status_notice().expect("the progress");
        assert_eq!(notice.kind, NoticeKind::Progress);
        assert_eq!(
            notice.text, "cargo build \u{00b7} 3/10",
            "the stop key only for a tab's programs, which it stops"
        );
    }

    #[test]
    fn test_unlogged_notice_shows_in_status_bar_without_logging() {
        let mut app = App::new();
        app.notify(Notice::info("Copied 1 line, 5 characters").unlogged());
        assert_eq!(
            app.status_notice().map(|notice| notice.text),
            Some("Copied 1 line, 5 characters".into())
        );
        assert_eq!(app.parts.notifier.log().iter().count(), 0);
    }

    #[test]
    fn test_cards_stack_under_the_tab_strips_within_the_main_area() {
        let app = App::new();
        let main = app.viewport_rect();
        let area = app.cards_area();
        assert!(area.y >= main.y + app.strip_height(), "no tab covered");
        assert!(
            area.y + area.height <= main.y + main.height,
            "above the status bar"
        );
    }

    #[test]
    fn test_every_toast_severity_icon_is_bundled() {
        for (severity, name) in TOAST_SEVERITY_ICONS {
            let bytes = crate::icons::named_svg(name)
                .unwrap_or_else(|| panic!("missing bundled icon {name} for {severity:?}"));
            assert!(
                Svg::parse(&bytes).is_ok(),
                "bundled icon {name} failed to parse as SVG"
            );
        }
    }
}
