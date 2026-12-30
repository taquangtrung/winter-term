//! A tab an extension draws: its [`View`]'s lines as the tab's rows, and the
//! keys pressed in it matched against the actions its kind declared, the
//! view told only which action ran. A key it did not declare is Winter's.
//!
//! A view acts on Winter through a [`Host`] while it takes a key, but the
//! editor has no window to lend it: what it asks is kept, and the window
//! does it once the key is done (see
//! [`winter_model::editor::Page::take_extension_calls`]).
//! A view that panics is stopped there, its tab saying so, and Winter goes
//! on.
//!
//! The header a view says it has as it is drawn is the tab's header, as
//! every tab's is drawn: a press on a part of it runs that part's action,
//! and a press on a part of its path that lists places asks which, from a
//! list.

use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::Duration;

use winter_ext_api::{
    Diagnostic, Document, Field, HeaderItem, Host, Icon, InlineAnswer, InlineOffer, Line,
    NAV_BOTTOM, NAV_PAGE_DOWN, NAV_PAGE_UP, NAV_TOP, PickerEvents, PickerId, PickerRow, PickerSpec,
    Repaint, Reply, Request, Status, Tone, View, ViewHeader, ViewKind, Work,
};

use winter_model::editor::{
    Appearance, EditorOutcome, Header, HeaderPart, HeaderPlace, HeaderSegment, Nav, Notice, Page,
    PathPart, PickPlacement, PickRequest, PromptReply, ScrollPosition,
};
use winter_model::input::Key;
use winter_model::input::table::{self, KeyHelp, KeyTable, TableMatch};
use winter_model::paint::{DiagnosticLevel, Frame, IconKind, Point, Span, Style};
use winter_model::picture::Tile;
use winter_model::view::ToolbarTone;
use winter_model::vim::nav::{VimKey, VimNav};

use winter_model::paint::Row;

use super::notice::ExtensionViewNotice;
use super::web_page::PageView;

// ========================================================================
// Constants
// ========================================================================

/// The question a press on a part of the header's path that lists places
/// asks, answered with the place's name.
const PLACE_PICK: &str = "extension.header-place";

/// The keys of a view whose kind has no table: one Winter did not build,
/// which answers nothing.
static NO_KEYS: KeyTable<&'static str> = KeyTable {
    block: "",
    bindings: &[],
    configurable: false,
    title: "",
};

// ========================================================================
// Data Structures
// ========================================================================

/// A tab showing an extension's view.
pub struct ExtensionEditor {
    /// What the view asked of Winter while taking keys, not yet done.
    calls: Vec<Reply>,
    /// The extension the view is of.
    extension: &'static str,
    /// The header the view said it has as it was last drawn.
    header: Option<ViewHeader>,
    /// Whether the view panicked, and is no longer called.
    failed: bool,
    /// What its tab is drawn with, as its kind says.
    icon: Option<&'static Icon>,
    /// The actions the view's kind declared, and the keys they run on.
    keys: &'static KeyTable<&'static str>,
    /// The Vim keys that scroll the page, for the keys the view leaves.
    nav: VimNav,
    /// What to tell the user, once the window asks.
    notice: Option<ExtensionViewNotice>,
    /// What the tab is called.
    title: &'static str,
    /// The keys of a sequence typed so far, waiting for the rest.
    typed: Vec<Key>,
    /// The view laid out as a page, while it offers one.
    page: PageView,
    view: Box<dyn View>,
}

/// A [`Host`] that keeps what is asked of it, for the window to do later.
#[derive(Default)]
struct Deferred {
    calls: Vec<Reply>,
}

/// What stands in for a view whose constructor panicked: it shows nothing
/// and takes nothing, the tab saying it failed.
struct Unopened;

// ========================================================================
// ExtensionEditor
// ========================================================================

impl ExtensionEditor {
    /// A tab showing a fresh view of `kind`.
    pub fn new(kind: &'static ViewKind) -> Self {
        // Guarded like every other call into the view: a constructor's panic
        // took the window down with it.
        let opened = panic::catch_unwind(AssertUnwindSafe(|| (kind.open)()));
        let failed = opened.is_err();
        Self {
            calls: Vec::new(),
            extension: kind.extension,
            failed,
            header: None,
            icon: kind.icon.as_ref(),
            keys: crate::extensions::keys::view_table(&kind.id).unwrap_or(&NO_KEYS),
            nav: VimNav::default(),
            notice: failed.then(|| ExtensionViewNotice::Stopped(kind.extension.to_string())),
            title: kind.title.as_str(),
            typed: Vec::new(),
            page: PageView::default(),
            view: opened.unwrap_or_else(|_| Box::new(Unopened)),
        }
    }

    /// A key the view left, as a Vim motion scrolling its page (`C-f`,
    /// `C-b`, `C-d`, `C-u`, `g g`, `G`, …); Winter's while the view shows
    /// lines, which it scrolls itself.
    fn nav_key(&mut self, key: &Key) -> EditorOutcome {
        if !self.page.is_shown() {
            return EditorOutcome::Ignored;
        }
        match self.nav.row_key(key) {
            VimKey::Motion(motion) => match self.page.apply_motion(motion) {
                true => EditorOutcome::Consumed,
                false => EditorOutcome::Ignored,
            },
            VimKey::Pending => EditorOutcome::Consumed,
            VimKey::Unhandled => EditorOutcome::Ignored,
        }
    }

    /// Run the action the view's kind declared under `id`, as a key bound
    /// to it does; nothing for one it did not declare.
    fn run_declared(&mut self, id: &str) {
        let declared = self
            .keys
            .bindings
            .iter()
            .find(|binding| binding.id == id)
            .map(|binding| binding.action);
        if let Some(action) = declared {
            let mut deferred = Deferred::default();
            self.guarded(|view| view.on_action(&mut deferred, action));
            self.calls.append(&mut deferred.calls);
        }
    }

    /// The header's summary then its controls, each told back by its place
    /// among them.
    fn header_items(&self) -> impl Iterator<Item = &HeaderItem> {
        let header = self.header.iter();
        header.flat_map(|header| header.summary.iter().chain(&header.controls))
    }

    /// Call into the view with `call`; a panic stops it, and is named in a
    /// notice. `None` when it panicked, or had before.
    fn guarded<T>(&mut self, call: impl FnOnce(&mut dyn View) -> T) -> Option<T> {
        if self.failed {
            return None;
        }
        let view = &mut *self.view;
        let ran = panic::catch_unwind(AssertUnwindSafe(|| call(view)));
        if ran.is_err() {
            self.failed = true;
            self.notice = Some(ExtensionViewNotice::Stopped(self.extension.to_string()));
        }
        ran.ok()
    }
}

/// The id of the action a view's kind declares to answer `nav` over its
/// lines.
fn nav_action(nav: Nav) -> &'static str {
    match nav {
        Nav::Bottom => NAV_BOTTOM,
        Nav::PageDown => NAV_PAGE_DOWN,
        Nav::PageUp => NAV_PAGE_UP,
        Nav::Top => NAV_TOP,
    }
}

impl Page for ExtensionEditor {
    fn on_shown(&mut self) -> EditorOutcome {
        EditorOutcome::Consumed
    }

    /// Over the page while one shows; over lines, the view's own action of
    /// the navigation's name, where its kind declared one.
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        if self.failed {
            return EditorOutcome::Ignored;
        }
        if self.page.is_shown() {
            self.page.apply_motion(nav.motion());
            return EditorOutcome::Consumed;
        }
        let id = nav_action(nav);
        let Some(action) = self.keys.bindings.iter().find(|b| b.id == id) else {
            return EditorOutcome::Ignored;
        };
        let mut deferred = Deferred::default();
        self.guarded(|view| view.on_action(&mut deferred, action.action));
        self.calls.append(&mut deferred.calls);
        EditorOutcome::Consumed
    }

    fn title(&self) -> String {
        self.title.to_string()
    }

    fn icon(&self) -> Option<IconKind> {
        self.icon.map(crate::icons::extension_icon)
    }

    fn content(&mut self, rows: usize, cols: usize, _wrap: bool) -> Frame {
        // A view that offers a page is drawn as one, over every row.
        match self.guarded(|view| view.page()).flatten() {
            Some(markup) => {
                self.header = self.guarded(|view| view.header()).flatten();
                self.page.show(markup, (rows, cols));
                return Frame::new(vec![Row::new()]);
            }
            None => self.page.hide(),
        }
        let lines = self.guarded(|view| (view.render(rows, cols), view.cursor_line()));
        self.header = self.guarded(|view| view.header()).flatten();
        let Some((lines, cursor_line)) = lines else {
            let said = vec![Span::new(Style::Dim, failure(self.extension))];
            return Frame {
                rows: vec![said],
                ..Frame::default()
            };
        };
        let rows = lines
            .into_iter()
            .take(rows)
            .map(|line| {
                line.into_iter()
                    .map(|run| Span::new(style_of(run.tone), run.text))
                    .collect()
            })
            .collect();
        Frame {
            cursor_line,
            rows,
            ..Frame::default()
        }
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        // A view that panicked answers nothing: its keys are Winter's again.
        if self.failed {
            return EditorOutcome::Ignored;
        }
        if self.nav.in_sequence() {
            return self.nav_key(key);
        }
        self.typed.push(*key);
        let action = match table::lookup(self.keys, &self.typed) {
            TableMatch::Exact(action) => action,
            TableMatch::Prefix => return EditorOutcome::Consumed,
            // A key the view did not declare scrolls its page as in Vim, or
            // else is Winter's; one that ends a sequence the view started is
            // spent with it.
            TableMatch::Miss => {
                let ended = self.typed.len() > 1;
                self.typed.clear();
                return match ended {
                    true => EditorOutcome::Consumed,
                    false => self.nav_key(key),
                };
            }
        };
        self.typed.clear();
        let mut deferred = Deferred::default();
        self.guarded(|view| view.on_action(&mut deferred, action));
        self.calls.append(&mut deferred.calls);
        EditorOutcome::Consumed
    }

    fn header(&self) -> Header {
        let Some(header) = &self.header else {
            return Header::default();
        };
        let mut actions = 0..=HeaderPart::MAX_ACTION;
        let mut part = |item: &HeaderItem| {
            let action = actions.next();
            header_part(item, action.filter(|_| item.action.is_some()))
        };
        let summary = header.summary.iter().map(&mut part).collect();
        let controls = header.controls.iter().map(&mut part).collect();
        let path = header.path.iter().map(|step| {
            let places = step.places.iter().map(|place| HeaderPlace {
                action: 0,
                current: place.current,
                name: place.name.clone(),
            });
            PathPart::listing(step.name.clone(), places.collect())
        });
        let mut segments = vec![
            HeaderSegment::Path(path.collect()),
            HeaderSegment::Summary(summary),
            HeaderSegment::Controls(controls),
        ];
        // A view with a title gets the big header.
        segments.extend(header.title.clone().map(HeaderSegment::Title));
        Header::new(segments)
    }

    fn on_header_part(&mut self, action: u16) -> EditorOutcome {
        let chosen = self.header_items().nth(usize::from(action));
        let Some(id) = chosen.and_then(|item| item.action.clone()) else {
            return EditorOutcome::Ignored;
        };
        self.run_declared(&id);
        EditorOutcome::Consumed
    }

    fn on_path_part(&mut self, index: usize) -> EditorOutcome {
        let step = self
            .header
            .as_ref()
            .and_then(|header| header.path.get(index));
        let Some(step) = step.filter(|step| !step.places.is_empty()) else {
            return EditorOutcome::Ignored;
        };
        EditorOutcome::Pick(PickRequest {
            icons: Vec::new(),
            items: step.places.iter().map(|place| place.name.clone()).collect(),
            label: step.name.clone(),
            placeholder: String::new(),
            placement: PickPlacement::Centered,
            tag: PLACE_PICK,
        })
    }

    fn on_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        let Some(name) = reply.answer.filter(|_| reply.tag == PLACE_PICK) else {
            return EditorOutcome::Ignored;
        };
        let place = self.header.iter().flat_map(|header| &header.path);
        let place = place
            .flat_map(|step| &step.places)
            .find(|place| place.name == name);
        if let Some(action) = place.map(|place| place.action.clone()) {
            self.run_declared(&action);
        }
        EditorOutcome::Consumed
    }

    fn keys(&self) -> Vec<KeyHelp> {
        let mut rows = table::help(self.keys);
        if self.page.is_shown() {
            rows.extend(VimNav::help());
        }
        rows
    }

    fn on_mouse(&mut self, at: Point) -> EditorOutcome {
        // A press, not the drag after it.
        if at.drag {
            return EditorOutcome::Ignored;
        }
        if self.page.is_shown() {
            // A page's click is the action its element names, if the view
            // declared it; nothing else of the pointer reaches the view.
            if let Some(named) = self.page.action_at(at) {
                self.run_declared(&named);
            }
            return EditorOutcome::Consumed;
        }
        let mut deferred = Deferred::default();
        let taken = self.guarded(|view| view.on_click(&mut deferred, at.row, at.col));
        self.calls.append(&mut deferred.calls);
        outcome(taken)
    }

    fn on_scroll(&mut self, lines: isize) -> EditorOutcome {
        if self.page.is_shown() {
            self.page.scroll_rows(lines);
            return EditorOutcome::Consumed;
        }
        outcome(self.guarded(|view| view.on_scroll(lines)))
    }

    fn scrolls_smoothly(&self) -> bool {
        self.page.is_shown()
    }

    fn on_scroll_pixels(&mut self, pixels: f32) -> EditorOutcome {
        if self.page.is_shown() {
            self.page.scroll_by(pixels);
            return EditorOutcome::Consumed;
        }
        EditorOutcome::Ignored
    }

    fn scroll_position(&self) -> Option<ScrollPosition> {
        self.page.scroll_position()
    }

    fn scroll_to(&mut self, offset: usize) -> EditorOutcome {
        if self.page.is_shown() {
            self.page.scroll_to(offset as f32);
            return EditorOutcome::Consumed;
        }
        EditorOutcome::Ignored
    }

    fn tiles(&self) -> Vec<Tile> {
        self.page.tiles()
    }

    fn on_pointer_pixels(&mut self, at: Option<(f32, f32)>) -> bool {
        self.page.hover(at)
    }

    /// The arrow over a page, which draws controls, not text.
    fn cursor_at(&self, _point: misty::Point) -> Option<misty::CursorIcon> {
        self.page.is_shown().then_some(misty::CursorIcon::Default)
    }

    fn set_appearance(&mut self, appearance: &Appearance) {
        self.page.set_appearance(appearance.theme, appearance.scale);
    }

    fn set_pane_size(&mut self, pane: (f32, f32)) {
        self.page.set_pane_size(pane);
    }

    fn take_extension_calls(&mut self) -> Vec<(&'static str, Reply)> {
        let extension = self.extension;
        self.calls.drain(..).map(|call| (extension, call)).collect()
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take().map(ExtensionViewNotice::into_notice)
    }
}

// ========================================================================
// Unopened
// ========================================================================

impl View for Unopened {
    fn render(&mut self, _rows: usize, _columns: usize) -> Vec<Line> {
        Vec::new()
    }

    fn on_action(&mut self, _host: &mut dyn Host, _action: &str) {}
}

// ========================================================================
// Deferred
// ========================================================================

impl Deferred {
    /// Keep `call`, to be made on the window's host.
    fn later(&mut self, call: impl FnOnce(&mut dyn Host) + Send + 'static) {
        self.calls.push(Box::new(call));
    }
}

impl Host for Deferred {
    fn notify(&mut self, message: &str) {
        let message = message.to_string();
        self.later(move |host| host.notify(&message));
    }

    fn open_file(&mut self, path: &Path, line: Option<usize>) {
        let path = path.to_path_buf();
        self.later(move |host| host.open_file(&path, line));
    }

    fn open_view(&mut self, name: &str) {
        let name = name.to_string();
        self.later(move |host| host.open_view(&name));
    }

    fn document(&self) -> Option<Document> {
        None
    }

    fn publish_diagnostics(&mut self, path: &Path, diagnostics: Vec<Diagnostic>) {
        let path = path.to_path_buf();
        self.later(move |host| host.publish_diagnostics(&path, diagnostics));
    }

    fn run_command(&mut self, id: &str) {
        let id = id.to_string();
        self.later(move |host| host.run_command(&id));
    }

    fn open_url(&mut self, url: &str) {
        let url = url.to_string();
        self.later(move |host| host.open_url(&url));
    }

    fn copy_text(&mut self, text: &str) {
        let text = text.to_string();
        self.later(move |host| host.copy_text(&text));
    }

    fn start_server(&mut self, name: &str, program: Option<PathBuf>) {
        let name = name.to_string();
        self.later(move |host| host.start_server(&name, program));
    }

    fn install_server(&mut self, name: &str) {
        let name = name.to_string();
        self.later(move |host| host.install_server(&name));
    }

    fn server_request(&mut self, name: &str, tag: u64, method: &str, params: &str) {
        let (name, method, params) = (name.to_string(), method.to_string(), params.to_string());
        self.later(move |host| host.server_request(&name, tag, &method, &params));
    }

    fn offer_inline(&mut self, name: &str, offer: InlineOffer) {
        let name = name.to_string();
        self.later(move |host| host.offer_inline(&name, offer));
    }

    fn answer_inline(&mut self, ticket: u64, answer: InlineAnswer) {
        self.later(move |host| host.answer_inline(ticket, answer));
    }

    fn server_notify(&mut self, name: &str, method: &str, params: &str) {
        let (name, method, params) = (name.to_string(), method.to_string(), params.to_string());
        self.later(move |host| host.server_notify(&name, &method, &params));
    }

    fn set_status(&mut self, name: &str, status: Option<Status>) {
        let name = name.to_string();
        self.later(move |host| host.set_status(&name, status));
    }

    fn fetch(&mut self, tag: u64, request: Request) {
        self.later(move |host| host.fetch(tag, request));
    }

    fn set_timer(&mut self, name: &str, after: Duration) {
        let name = name.to_string();
        self.later(move |host| host.set_timer(&name, after));
    }

    fn watch_file(&mut self, path: &Path) {
        let path = path.to_path_buf();
        self.later(move |host| host.watch_file(&path));
    }

    fn ask_secret(&mut self, key: &str, label: &str) {
        let (key, label) = (key.to_string(), label.to_string());
        self.later(move |host| host.ask_secret(&key, &label));
    }

    fn run(&mut self, tag: u64, program: &str, args: &[String]) {
        let (program, args) = (program.to_string(), args.to_vec());
        self.later(move |host| host.run(tag, &program, &args));
    }

    fn open_terminal(&mut self, program: &str, args: &[String]) {
        let (program, args) = (program.to_string(), args.to_vec());
        self.later(move |host| host.open_terminal(&program, &args));
    }

    fn utc_offset(&self, at: i64) -> i32 {
        winter_date::local_offset(at)
    }

    fn spawn_work(&mut self, work: Work) {
        self.later(move |host| host.spawn_work(work));
    }

    fn open_picker(&mut self, id: PickerId, spec: PickerSpec, events: PickerEvents) {
        self.later(move |host| host.open_picker(id, spec, events));
    }

    fn push_rows(&mut self, picker: PickerId, rows: Vec<PickerRow>, done: bool) {
        self.later(move |host| host.push_rows(picker, rows, done));
    }

    fn open_date_picker(
        &mut self,
        id: PickerId,
        title: &str,
        initial: Option<&str>,
        events: PickerEvents,
    ) {
        let (title, initial) = (title.to_string(), initial.map(str::to_string));
        self.later(move |host| host.open_date_picker(id, &title, initial.as_deref(), events));
    }

    fn open_text_editor(
        &mut self,
        id: PickerId,
        title: &str,
        initial: &str,
        fields: &[Field],
        events: PickerEvents,
    ) {
        let (title, initial, fields) = (title.to_string(), initial.to_string(), fields.to_vec());
        self.later(move |host| host.open_text_editor(id, &title, &initial, &fields, events));
    }

    fn repaint(&self) -> Repaint {
        crate::extensions::repaint()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What a view's tab, and the notice, say once `extension` has panicked.
pub(crate) fn failure(extension: &str) -> String {
    format!("the {extension} extension failed and was stopped there")
}

/// What the window hears of a view taking a key, a click, or a turn of
/// the wheel (`Some(true)`), leaving it (`Some(false)`), or having failed.
fn outcome(taken: Option<bool>) -> EditorOutcome {
    match taken {
        Some(true) => EditorOutcome::Consumed,
        Some(false) | None => EditorOutcome::Ignored,
    }
}

/// The theme's style for `tone`.
/// `item` as a part of the tab's header, a press on it told back as
/// `action`. The chosen one of a set of choices needs none.
fn header_part(item: &HeaderItem, action: Option<u16>) -> HeaderPart {
    let tooltip = item.tooltip.clone().unwrap_or_default();
    match item.chosen {
        Some(true) => HeaderPart::choice(item.text.clone(), true, None, tooltip),
        Some(false) => HeaderPart::choice(item.text.clone(), false, action, tooltip),
        None => HeaderPart {
            action,
            chosen: None,
            icon: arrow_of(&item.text),
            text: match arrow_of(&item.text) {
                Some(_) => String::new(),
                None => item.text.clone(),
            },
            tone: toolbar_tone_of(item.tone),
            tooltip: item.tooltip.clone(),
            width: None,
        },
    }
}

/// The icon a header part saying only an arrow is drawn as, in place of the
/// font's.
fn arrow_of(text: &str) -> Option<IconKind> {
    let name = match text {
        "\u{2190}" => "chevron-left",
        "\u{2192}" => "chevron-right",
        _ => return None,
    };
    Some(IconKind::Symbol { name })
}

/// How a header part in `tone` is drawn.
fn toolbar_tone_of(tone: Tone) -> ToolbarTone {
    match tone {
        Tone::Accent => ToolbarTone::Accent,
        Tone::Dim => ToolbarTone::Dim,
        Tone::Error => ToolbarTone::Danger,
        Tone::Heading => ToolbarTone::Strong,
        Tone::Warning => ToolbarTone::Warning,
        _ => ToolbarTone::Normal,
    }
}

fn style_of(tone: Tone) -> Style {
    match tone {
        Tone::Accent => Style::Accent,
        Tone::Dim => Style::Dim,
        Tone::Error => Style::Diagnostic(DiagnosticLevel::Error),
        Tone::Heading => Style::Header,
        Tone::Info => Style::Diagnostic(DiagnosticLevel::Info),
        Tone::Warning => Style::Diagnostic(DiagnosticLevel::Warning),
        _ => Style::Normal,
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_ext_api::{Extension, Registry};

    use super::*;

    /// An extension adding a view that cannot be made.
    struct Broken;

    impl Extension for Broken {
        fn id(&self) -> &'static str {
            "probe"
        }

        fn activate(&self, registry: &mut Registry) {
            registry.view("broken", "Broken", Vec::new(), || {
                panic!("the view could not be made")
            });
        }
    }

    #[test]
    fn test_a_view_whose_constructor_panics_opens_as_a_failed_tab() {
        // Every call into a view was guarded but making it: a constructor's
        // panic brought the whole window down.
        let registry: &'static Registry =
            Box::leak(Box::new(Registry::activate_all(
                [&Broken as &dyn Extension],
            )));
        let kind = registry
            .find_view("probe.broken")
            .expect("the view is added");
        let mut editor = ExtensionEditor::new(kind);
        assert!(editor.failed);
        assert!(editor.notice.is_some(), "the tab says so");
        let _ = editor.content(5, 20, false);
    }

    #[test]
    fn test_a_header_button_saying_only_an_arrow_is_an_icon_and_keeps_its_tooltip() {
        let next = header_part(&HeaderItem::button("\u{2192}", "next", "Next Span"), None);
        let icon = IconKind::Symbol {
            name: "chevron-right",
        };
        assert_eq!((next.icon, next.text.as_str()), (Some(icon), ""));
        assert_eq!(next.tooltip.as_deref(), Some("Next Span"));
        let today = header_part(&HeaderItem::button("Today", "today", "Today"), None);
        assert_eq!((today.icon, today.text.as_str()), (None, "Today"));
    }

    #[test]
    fn test_a_view_s_header_is_the_tab_s_and_its_presses_run_its_actions() {
        use crate::extensions::tests::{AWAY, WENT};
        let kind = crate::extensions::registry()
            .find_view("probe.headed")
            .expect("the probe's headed view");
        let mut editor = ExtensionEditor::new(kind);
        let _ = editor.content(5, 40, false);
        let header = editor.header();
        assert_eq!(header.path().len(), 2);
        assert_eq!(header.path()[0].places[0].name, AWAY);
        let texts: Vec<&str> = header.summary().map(|part| part.text.as_str()).collect();
        assert_eq!(texts, ["0 presses"]);
        let press = header.controls().next().expect("a control");
        assert_eq!(press.tooltip.as_deref(), Some("Press (n)"));

        let action = press.action.expect("pressable");
        assert_eq!(editor.on_header_part(action), EditorOutcome::Consumed);
        let _ = editor.content(5, 40, false);
        let header = editor.header();
        let texts: Vec<&str> = header.summary().map(|part| part.text.as_str()).collect();
        assert_eq!(texts, ["1 presses"], "the press ran the view's action");

        let EditorOutcome::Pick(asked) = editor.on_path_part(0) else {
            panic!("a part listing places asks which");
        };
        assert_eq!(asked.items, [AWAY]);
        assert_eq!(
            editor.on_path_part(1),
            EditorOutcome::Ignored,
            "nothing listed"
        );
        let reply = PromptReply {
            answer: Some(AWAY.to_string()),
            tag: asked.tag,
        };
        editor.on_prompt(reply);
        let mut host = winter_ext_api::testing::Recorder::default();
        for (_, reply) in editor.take_extension_calls() {
            reply(&mut host);
        }
        assert!(host.said.iter().any(|text| text == WENT), "{:?}", host.said);
    }

    #[test]
    fn test_a_view_offering_a_page_is_drawn_as_one_and_a_click_runs_its_action() {
        let kind = crate::extensions::registry()
            .find_view("probe.sheet")
            .expect("the probe's sheet");
        let mut editor = ExtensionEditor::new(kind);
        editor
            .page
            .set_appearance(&crate::render::Theme::dark(), 1.0);
        editor.set_pane_size((400.0, 300.0));
        editor.content(10, 40, false);
        assert_eq!(editor.tiles().len(), 1, "drawn as a picture over the pane");
        assert_eq!(
            editor.cursor_at(misty::Point::new(20.0, 20.0)),
            Some(misty::CursorIcon::Default),
            "the arrow over a page's controls"
        );
        let on_the_block = Point {
            col: 20,
            drag: false,
            row: 5,
        };
        assert_eq!(editor.on_mouse(on_the_block), EditorOutcome::Consumed);
        assert_eq!(
            editor.take_extension_calls().len(),
            1,
            "the flip ran, asking the window to say so"
        );
        let painted = editor.tiles()[0].key;
        editor.content(10, 40, false);
        assert_ne!(
            editor.tiles()[0].key,
            painted,
            "the flipped page painted anew"
        );
    }
}
