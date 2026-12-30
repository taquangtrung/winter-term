//! The Todo page: the comments across a project that hold one of the
//! `todo-keywords`, under the file each is in. Each shows its keyword as a
//! badge and the words after it, the comment's marks dropped; the footer
//! shows the selected one's place and its line as written. The tabs at the
//! heading's right narrow the list to one keyword.
//!
//! Misty draws the page as a view ([`PageView`]); its keys are Winter's, in
//! the `todo` block of `keybindings.darl`, moving the page's own cursor.
//! The comments are found by the window's search job, again when the page
//! comes back into sight or is asked to (`r`).

use std::path::{Path, PathBuf};
use std::time::Instant;

use misty::view::{Item, LazySource, Press, Space, badge, column, item, lazy_column, page, text};
use misty::{AccessAction, Element, EventCx, Frame as MistyFrame, HostedView, Input, Rect};
use misty::{Theme, ThemeToken};

use winter_model::editor::{
    EditorOutcome, EditorStatus, JobReply, JobRequest, Nav, Notice, OpenTarget, Page, PageView,
    SearchHit, SearchRequest, SearchResult,
};
use winter_model::input::Key;
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed, TableMatch};
use winter_model::paint::{Frame, Row};

mod comment;

pub(crate) use comment::Comments;

// ========================================================================
// Constants
// ========================================================================

/// What the page and its tab are called.
const TITLE: &str = "Todo";

/// The gap between two rows of the list, in text rows.
const ROW_GAP: f32 = 0.25;

/// What the first of the heading's tabs, every keyword at once, is called.
const ALL: &str = "All";

/// What the page says while it looks, and with nothing found.
const SEARCHING: &str = "Looking for comments…";
const NOTHING_FOUND: &str = "Nothing to do";
const NOTHING_FOUND_DETAIL: &str = "No comment here holds one of the todo-keywords";

/// What an item says when its comment has no words past its keyword.
const NO_WORDS: &str = "(no words)";

/// What a comment may open or close with around its words, dropped from
/// what an item says: the marks of the languages' comments and the
/// punctuation a keyword is written with (`TODO:`, `TODO -`).
const LEADING_MARKS: &[char] = &[':', '-', ' ', '\t'];
const TRAILING_MARKS: &[&str] = &["*/", "-->", "#}", "%}", "--}}", "*)"];

/// The clicks in a row that open it.
const DOUBLE_CLICK: u8 = 2;

/// The page's keys, block `todo`.
const KEYS: KeyTable<Act> = KeyTable {
    block: "todo",
    bindings: &[
        Binding {
            action: Act::Down,
            id: "next_row",
            keys: &["j", "<down>"],
            label: "Next Comment",
        },
        Binding {
            action: Act::Up,
            id: "previous_row",
            keys: &["k", "<up>"],
            label: "Previous Comment",
        },
        Binding {
            action: Act::NextFile,
            id: "next_file",
            keys: &["J", "M-n"],
            label: "First Comment of the Next File",
        },
        Binding {
            action: Act::PreviousFile,
            id: "previous_file",
            keys: &["K", "M-p"],
            label: "First Comment of the Previous File",
        },
        Binding {
            action: Act::First,
            id: "first_row",
            keys: &["g g", "<home>"],
            label: "First Comment",
        },
        Binding {
            action: Act::Last,
            id: "last_row",
            keys: &["G", "<end>"],
            label: "Last Comment",
        },
        Binding {
            action: Act::Open,
            id: "open",
            keys: &["RET"],
            label: "Open the Comment's Line",
        },
        Binding {
            action: Act::OpenBeside,
            id: "open_beside",
            keys: &["o"],
            label: "Open the Comment's Line Beside",
        },
        Binding {
            action: Act::NextKeyword,
            id: "next_keyword",
            keys: &["]"],
            label: "Only the Next Keyword",
        },
        Binding {
            action: Act::PreviousKeyword,
            id: "previous_keyword",
            keys: &["["],
            label: "Only the Previous Keyword",
        },
        Binding {
            action: Act::Refresh,
            id: "refresh",
            keys: &["r", "C-r"],
            label: "Read Again",
        },
    ],
    configurable: true,
    title: "Todo",
};

/// The page's key tables, for the Keys page and `keybindings.darl`.
pub(crate) const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

// ========================================================================
// Data Structures
// ========================================================================

/// What a Todo key does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Act {
    Down,
    First,
    Last,
    NextFile,
    NextKeyword,
    Open,
    OpenBeside,
    PreviousFile,
    PreviousKeyword,
    Refresh,
    Up,
}

/// The Todo page.
pub(crate) struct TodoPage {
    /// The page's view and what it shows.
    view: PageView<Todos>,
}

/// What the page shows and where its cursor is: the state its view is
/// built from and its keys and clicks change.
struct Todos {
    /// The comments found, a file at a time, in line order.
    found: Vec<Todo>,
    /// The words searched for, in the order the heading's tabs list them.
    keywords: Vec<String>,
    /// Whether a search is to be asked for on the next tick.
    look: bool,
    /// What to tell the user, until the window takes it.
    notice: Option<Notice>,
    /// What a click asked of the window, until the window takes it.
    outcome: Option<EditorOutcome>,
    /// The project searched.
    root: PathBuf,
    /// The rows of the list: the comments the tab chosen keeps, each file's
    /// name above its first.
    rows: Vec<Line>,
    /// How many rows showed in the last frame: a page of the navigation
    /// keys.
    page: usize,
    /// The heading's tab chosen: `0` for every keyword, else one past the
    /// keyword's place in `keywords`.
    scope: usize,
    /// Whether a search is out.
    searching: bool,
    /// The row the cursor is on, a comment's whenever there is one.
    selected: usize,
    /// How many files hold a keyword but were too large to read.
    too_large: usize,
    /// The keys of a sequence typed so far (`g` of `g g`).
    typed: Vec<Key>,
}

/// One comment found.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Todo {
    /// Which keyword it holds, as `keywords` writes it.
    pub(crate) keyword: usize,
    /// Which line of its file it is on, counting from one.
    pub(crate) line: usize,
    /// The file it is in.
    pub(crate) path: PathBuf,
    /// Its line as written.
    source: String,
    /// The words after its keyword, its marks dropped.
    pub(crate) words: String,
}

/// One row of the list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Line {
    /// The name of the file the comments under it are in, by the first.
    File(usize),
    /// A comment, by its place in `found`.
    Todo(usize),
}

// ========================================================================
// TodoPage
// ========================================================================

impl TodoPage {
    /// The page over the project at `root`, looking for `keywords`.
    pub(crate) fn new(root: PathBuf, keywords: &[String]) -> Self {
        Self {
            view: PageView::new(Todos {
                found: Vec::new(),
                keywords: keywords.to_vec(),
                look: true,
                notice: None,
                outcome: None,
                root,
                page: 0,
                rows: Vec::new(),
                scope: 0,
                searching: false,
                selected: 0,
                too_large: 0,
                typed: Vec::new(),
            }),
        }
    }
}

impl Page for TodoPage {
    fn on_shown(&mut self) -> EditorOutcome {
        EditorOutcome::Consumed
    }

    fn read_again(&mut self) -> Option<EditorOutcome> {
        Some(self.view.state_mut().run(Act::Refresh))
    }

    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        self.view.state_mut().navigate(nav);
        EditorOutcome::Consumed
    }

    fn title(&self) -> String {
        TITLE.to_string()
    }

    /// Misty draws the page; the grid under it is empty.
    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        Frame::new(vec![Row::new()])
    }

    fn is_view(&self) -> bool {
        true
    }

    fn draw_view(&mut self, frame: &mut MistyFrame, area: Rect, theme: &Theme) {
        self.view.draw_view(frame, area, theme);
    }

    fn cursor_at(&self, point: misty::Point) -> Option<misty::CursorIcon> {
        self.view.cursor_at(point)
    }

    /// The view's clicks and tabs, and what they asked of the window; its
    /// keys go on to [`Page::on_key`].
    fn view_input(&mut self, input: &Input, cx: &mut EventCx<'_>) -> Option<EditorOutcome> {
        let used = self.view.view_input(input, cx);
        let asked = self.view.state_mut().outcome.take();
        asked.or(used.then_some(EditorOutcome::Consumed))
    }

    fn view_access_action(&mut self, action: AccessAction) -> Option<EditorOutcome> {
        let used = self.view.access_action(action);
        let asked = self.view.state_mut().outcome.take();
        asked.or(used.then_some(EditorOutcome::Consumed))
    }

    fn view_about_to_wait(&mut self, cx: &mut EventCx<'_>) -> Option<Instant> {
        self.view.view_about_to_wait(cx)
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        self.view.state_mut().on_key(key)
    }

    fn on_job(&mut self, reply: JobReply) -> EditorOutcome {
        if let JobReply::Search(found) = reply {
            self.view.state_mut().take_found(found);
        }
        EditorOutcome::Consumed
    }

    fn next_tick(&self) -> Option<Instant> {
        self.view.state().look.then(Instant::now)
    }

    fn on_tick(&mut self, _now: Instant) -> EditorOutcome {
        self.view.state_mut().search()
    }

    /// What was found may have changed while the page was covered.
    fn on_resume(&mut self) -> EditorOutcome {
        self.view.state_mut().search()
    }

    fn keys(&self) -> Vec<KeyHelp> {
        table::help(&KEYS)
    }

    fn status(&self) -> EditorStatus {
        EditorStatus {
            mode: None,
            segments: std::iter::once(self.view.state().tally())
                .chain(skipped_files(self.view.state().too_large))
                .collect(),
        }
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.view.state_mut().notice.take()
    }

    fn header_path(&self) -> Option<PathBuf> {
        Some(self.view.state().root.clone())
    }

    fn cwd(&self) -> Option<PathBuf> {
        Some(self.view.state().root.clone())
    }
}

// ========================================================================
// Todos
// ========================================================================

impl Todos {
    /// Ask the window to look for the comments, unless it is looking now.
    fn search(&mut self) -> EditorOutcome {
        self.look = false;
        if self.searching || self.keywords.is_empty() {
            return EditorOutcome::Consumed;
        }
        self.searching = true;
        EditorOutcome::Job(JobRequest::Search(SearchRequest {
            root: self.root.clone(),
            words: self.keywords.clone(),
            todos: true,
        }))
    }

    /// Take what a search found, keeping the cursor on the comment it was
    /// on where that is still there.
    fn take_found(&mut self, found: SearchResult) {
        self.searching = false;
        self.too_large = found.too_large;
        let was = self.selected_todo().cloned();
        self.found = found
            .hits
            .iter()
            .filter_map(|hit| todo_of(hit, &self.keywords))
            .collect();
        self.rebuild();
        if let Some(was) = was {
            let again = self.rows.iter().position(|line| {
                matches!(line, Line::Todo(at)
                    if self.found[*at].path == was.path && self.found[*at].source == was.source)
            });
            if let Some(again) = again {
                self.selected = again;
            }
        }
    }

    /// The rows the chosen tab keeps, the cursor kept on a comment.
    fn rebuild(&mut self) {
        self.rows = rows(&self.found, self.scope);
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.settle(1);
    }

    /// Carry out `nav` over the rows, landing on a comment.
    fn navigate(&mut self, nav: Nav) {
        self.selected = nav.index(self.selected, self.rows.len(), self.page);
        self.settle(match nav {
            Nav::PageDown | Nav::Top => 1,
            Nav::Bottom | Nav::PageUp => -1,
        });
    }

    /// Put the cursor on a comment, stepping off a file's name the way
    /// `step` goes (`1` down, `-1` up), and back the other way at an end.
    fn settle(&mut self, step: isize) {
        for step in [step, -step] {
            let mut at = self.selected;
            loop {
                if matches!(self.rows.get(at), Some(Line::Todo(_))) {
                    self.selected = at;
                    return;
                }
                match at.checked_add_signed(step) {
                    Some(next) if next < self.rows.len() => at = next,
                    _ => break,
                }
            }
        }
    }

    /// A key, a sequence of the page's own (`g g`) waited out.
    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        self.typed.push(*key);
        match table::lookup(&KEYS, &self.typed) {
            TableMatch::Exact(act) => {
                self.typed.clear();
                self.run(act)
            }
            TableMatch::Prefix => EditorOutcome::Consumed,
            TableMatch::Miss => {
                let ended = self.typed.len() > 1;
                self.typed.clear();
                match ended {
                    true => EditorOutcome::Consumed,
                    false => EditorOutcome::Ignored,
                }
            }
        }
    }

    fn run(&mut self, act: Act) -> EditorOutcome {
        match act {
            Act::Down => self.move_by(1),
            Act::Up => self.move_by(-1),
            Act::First => {
                self.selected = 0;
                self.settle(1);
            }
            Act::Last => {
                self.selected = self.rows.len().saturating_sub(1);
                self.settle(-1);
            }
            Act::NextFile => self.step_file(1),
            Act::PreviousFile => self.step_file(-1),
            Act::NextKeyword => self.choose((self.scope + 1).min(self.keywords.len())),
            Act::PreviousKeyword => self.choose(self.scope.saturating_sub(1)),
            Act::Open => return self.open(false),
            Act::OpenBeside => return self.open(true),
            Act::Refresh => return self.search(),
        }
        EditorOutcome::Consumed
    }

    /// Move the cursor `delta` comments, over the files' names.
    fn move_by(&mut self, delta: isize) {
        let step = delta.signum();
        for _ in 0..delta.unsigned_abs() {
            let mut at = self.selected;
            loop {
                match at.checked_add_signed(step) {
                    Some(next) if next < self.rows.len() => at = next,
                    _ => return,
                }
                if matches!(self.rows[at], Line::Todo(_)) {
                    self.selected = at;
                    break;
                }
            }
        }
    }

    /// Put the cursor on the first comment of the file after the one it is
    /// in, or before it (`step` `-1`); the first of its own file when it is
    /// past that going back.
    fn step_file(&mut self, step: isize) {
        let starts: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, line)| matches!(line, Line::File(_)))
            .map(|(at, _)| at + 1)
            .collect();
        let target = match step > 0 {
            true => starts.iter().find(|&&start| start > self.selected),
            false => starts.iter().rev().find(|&&start| start < self.selected),
        };
        if let Some(&target) = target {
            self.selected = target;
        }
    }

    /// Show only the keyword of tab `scope`, or all of them at `0`.
    fn choose(&mut self, scope: usize) {
        if scope == self.scope {
            return;
        }
        self.scope = scope;
        self.selected = 0;
        self.rebuild();
    }

    /// Open the selected comment's line, in this pane or `beside` it.
    fn open(&self, beside: bool) -> EditorOutcome {
        let Some(todo) = self.selected_todo() else {
            return EditorOutcome::Consumed;
        };
        let target = OpenTarget::at_line(todo.path.clone(), todo.line);
        match beside {
            true => EditorOutcome::SpawnEditor(target),
            false => EditorOutcome::OpenPath(target),
        }
    }

    /// Select the row at `at`, and open it on a double click.
    fn click(&mut self, at: usize, press: Press) {
        self.selected = at;
        if press.clicks >= DOUBLE_CLICK {
            self.outcome = Some(self.open(false));
        }
    }

    fn selected_todo(&self) -> Option<&Todo> {
        match self.rows.get(self.selected)? {
            Line::Todo(at) => self.found.get(*at),
            Line::File(_) => None,
        }
    }

    /// How many comments are listed, and in how many files.
    fn tally(&self) -> String {
        let todos = self
            .rows
            .iter()
            .filter(|line| matches!(line, Line::Todo(_)))
            .count();
        let files = self.rows.len() - todos;
        match (todos, files) {
            (1, _) => "1 comment".to_string(),
            (todos, 1) => format!("{todos} comments in 1 file"),
            (todos, files) => format!("{todos} comments in {files} files"),
        }
    }

    /// The heading's tabs: every keyword, then each one with how many
    /// comments hold it.
    fn scopes(&self) -> Vec<String> {
        let mut names = vec![format!("{ALL} {}", self.found.len())];
        names.extend(self.keywords.iter().enumerate().map(|(at, keyword)| {
            let held = self.found.iter().filter(|todo| todo.keyword == at).count();
            format!("{keyword} {held}")
        }));
        names
    }

    /// The row at `at`: a file's name, or a comment's words with its
    /// keyword's badge and its line number.
    fn row_view(&self, at: usize) -> Element<'_, Self> {
        match self.rows[at] {
            Line::File(first) => text(relative(&self.root, &self.found[first].path))
                .monospace()
                .muted()
                .into(),
            Line::Todo(todo) => self.todo_view(at, &self.found[todo]).into(),
        }
    }

    fn todo_view<'a>(&'a self, at: usize, todo: &'a Todo) -> Item<'a, Self> {
        let keyword = &self.keywords[todo.keyword];
        item(todo.words.as_str())
            .selected(at == self.selected)
            .badge(badge(keyword.as_str(), tone(keyword)))
            .trailing(text(todo.line.to_string()).monospace().muted())
            .tooltip(format!("Line {} of {}", todo.line, todo.path.display()))
            .on_pointer_press(move |todos: &mut Self, press: Press| todos.click(at, press))
    }

    /// The selected comment's place and its line as written.
    fn footer(&self) -> Option<Element<'_, Self>> {
        let todo = self.selected_todo()?;
        let place = format!("{}:{}", relative(&self.root, &todo.path), todo.line);
        Some(
            column([
                text(place).monospace().muted().into(),
                text(todo.source.trim()).monospace().into(),
            ])
            .gap(Space::Text(0.25)),
        )
    }
}

impl LazySource<Todos> for Todos {
    fn count(&self) -> usize {
        self.rows.len()
    }

    /// Row `index`, half the gap between rows above it and half below, so
    /// the rows keep their spacing however many are built.
    fn row(&self, index: usize) -> Element<'_, Todos> {
        column([self.row_view(index)]).padding(0.0, ROW_GAP / 2.0)
    }
}

impl HostedView for Todos {
    /// The heading with a tab for each keyword, the comments, misty
    /// building those that show and scrolling to the selected one, and the
    /// selected one's line at the foot.
    fn view(&self) -> Element<'_, Self> {
        let body: Element<'_, Self> = match (self.rows.is_empty(), self.searching) {
            (true, true) => text(SEARCHING).muted().into(),
            (true, false) => column(
                [
                    text(NOTHING_FOUND).into(),
                    text(NOTHING_FOUND_DETAIL).muted().into(),
                ]
                .into_iter()
                .chain(skipped_files(self.too_large).map(|skipped| text(skipped).muted().into()))
                .collect::<Vec<_>>(),
            ),
            // A project can hold thousands of comments.
            (false, _) => lazy_column(self, self.selected)
                .on_shown(|todos: &mut Self, rows| todos.page = rows.len())
                .into(),
        };
        let mut shown = page(TITLE)
            .scopes(self.scopes(), self.scope, |todos: &mut Self, scope| {
                todos.choose(scope)
            })
            .filled(body);
        if let Some(footer) = self.footer() {
            shown = shown.footer(footer);
        }
        shown.into()
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The todo `hit` is, by the keyword of `keywords` standing whole at its
/// column, as [`find_todo`] places it; `None` for a hit at none.
pub(crate) fn todo_of(hit: &SearchHit, keywords: &[String]) -> Option<Todo> {
    let rest = hit.text.get(hit.column..)?;
    let keyword = keywords.iter().position(|keyword| {
        rest.starts_with(keyword.as_str())
            && comment::whole_words(&hit.text, keyword).any(|at| at == hit.column)
    })?;
    Some(Todo {
        keyword,
        line: hit.line,
        path: hit.path.clone(),
        source: hit.text.clone(),
        words: words_after(&rest[keywords[keyword].len()..]),
    })
}

/// What is said of the `count` files holding a keyword that were too large
/// to read, `None` where there are none.
pub(crate) fn skipped_files(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 large file skipped".to_string()),
        count => Some(format!("{count} large files skipped")),
    }
}

/// Whether `hit` holds one of `keywords` as a todo, `comments` reading its
/// file's comments; its column is moved to the todo's keyword.
pub(crate) fn find_todo(hit: &mut SearchHit, keywords: &[String], comments: &mut Comments) -> bool {
    let on_line = comments.on_line(&hit.path, hit.line);
    match comment::todo_in(&hit.text, on_line, keywords) {
        Some((_, column)) => {
            hit.column = column;
            true
        }
        None => false,
    }
}

/// What a comment says past its keyword: its punctuation and the marks
/// that close a comment dropped.
fn words_after(rest: &str) -> String {
    let mut words = rest.trim_start_matches(LEADING_MARKS).trim_end();
    for mark in TRAILING_MARKS {
        words = words.strip_suffix(mark).unwrap_or(words).trim_end();
    }
    match words.is_empty() {
        true => NO_WORDS.to_string(),
        false => words.to_string(),
    }
}

/// The rows of `found` that tab `scope` keeps, each file's name above its
/// first comment.
fn rows(found: &[Todo], scope: usize) -> Vec<Line> {
    let mut rows = Vec::new();
    let mut file: Option<&Path> = None;
    let kept = found
        .iter()
        .enumerate()
        .filter(|(_, todo)| scope == 0 || todo.keyword == scope - 1);
    for (at, todo) in kept {
        if file != Some(todo.path.as_path()) {
            rows.push(Line::File(at));
            file = Some(todo.path.as_path());
        }
        rows.push(Line::Todo(at));
    }
    rows
}

/// The color a keyword's badge is in: what says something is broken in the
/// danger color, a shortcut taken in the warning one, a note muted, and
/// the rest in the accent.
pub(crate) fn tone(keyword: &str) -> ThemeToken {
    match keyword {
        "BUG" | "FIXME" => ThemeToken::Danger,
        "HACK" | "XXX" => ThemeToken::Warning,
        "NOTE" => ThemeToken::Muted,
        _ => ThemeToken::Accent,
    }
}

/// `path` from `root`, or whole where it is outside.
fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use misty::testing::TestWindow;

    use super::*;
    use winter_model::editor::test_support::assert_navigates;
    use winter_model::editor::test_support::{drawn, text_of};

    fn keywords() -> Vec<String> {
        ["TODO", "FIXME"].map(String::from).to_vec()
    }

    fn hit(path: &str, line: usize, text: &str) -> SearchHit {
        SearchHit {
            column: keywords()
                .iter()
                .filter_map(|keyword| text.find(keyword.as_str()))
                .min()
                .unwrap_or_default(),
            line,
            path: PathBuf::from("/repo").join(path),
            text: text.to_string(),
        }
    }

    /// The page over `/repo` with `hits` found.
    fn found(hits: Vec<SearchHit>) -> TodoPage {
        let mut page = TodoPage::new(PathBuf::from("/repo"), &keywords());
        assert!(matches!(
            page.on_tick(Instant::now()),
            EditorOutcome::Job(JobRequest::Search(_))
        ));
        page.on_job(JobReply::Search(SearchResult { hits, too_large: 0 }));
        page
    }

    fn sample() -> TodoPage {
        found(vec![
            hit("src/a.rs", 3, "    // TODO: cache the parse"),
            hit("src/a.rs", 9, "    /* FIXME - off by one */"),
            hit("src/b.py", 1, "# TODO"),
        ])
    }

    #[test]
    fn test_the_comments_navigate_landing_off_the_file_names() {
        let mut page = found(
            (1..=60)
                .map(|line| hit("src/a.rs", line, "// TODO: step"))
                .collect(),
        );
        assert_navigates(&mut page, |page| page.view.state().selected);
        page.navigate(Nav::Top);
        assert_eq!(
            page.view.state().selected,
            1,
            "the first comment, under its file"
        );
    }

    #[test]
    fn test_the_page_builds_only_the_comments_that_show() {
        winter_model::editor::test_support::assert_builds_only_what_shows(|comments| {
            found(
                (1..=comments)
                    .map(|line| hit("src/a.rs", line, "// TODO: step"))
                    .collect(),
            )
        });
    }

    fn selected(page: &TodoPage) -> Option<(String, usize)> {
        let todo = page.view.state().selected_todo()?;
        Some((relative(Path::new("/repo"), &todo.path), todo.line))
    }

    /// Press the first keys `act` is bound to.
    fn press(page: &mut TodoPage, act: Act) -> EditorOutcome {
        let (keys, _) = table::menu_typed(&KEYS, act).expect("bound");
        let mut last = EditorOutcome::Ignored;
        for key in keys {
            last = page.on_key(&key);
        }
        last
    }

    #[test]
    fn test_an_item_says_the_words_after_its_keyword_without_the_comments_marks() {
        let todo_in =
            |file: &str, text: &str| todo_of(&hit(file, 1, text), &keywords()).expect("a comment");
        let todo = |text: &str| todo_in("a.rs", text);
        assert_eq!(todo("// TODO: cache the parse").words, "cache the parse");
        assert_eq!(todo("/* FIXME - off by one */").words, "off by one");
        assert_eq!(
            todo_in("a.html", "<!-- TODO: alt text -->").words,
            "alt text"
        );
        assert_eq!(todo_in("a.py", "# TODO").words, NO_WORDS);
        // The keyword at the hit's column names it, whichever is listed first.
        assert_eq!(todo("// FIXME: TODO later").keyword, 1);
        let mut later = hit("a.rs", 1, "// FIXME: TODO later");
        later.column = later.text.find("TODO").expect("TODO");
        let todo_later = todo_of(&later, &keywords()).expect("a todo");
        assert_eq!(
            (todo_later.keyword, todo_later.words.as_str()),
            (0, "later")
        );
        assert!(
            todo_of(&hit("a.rs", 1, "let todos = TODOS;"), &keywords()).is_none(),
            "a keyword inside a word is none"
        );
    }

    #[test]
    fn test_each_file_is_named_once_above_its_comments_and_the_cursor_skips_the_names() {
        let mut page = sample();
        assert_eq!(page.view.state().rows.len(), 5, "two names, three comments");
        assert_eq!(selected(&page), Some(("src/a.rs".to_string(), 3)));
        press(&mut page, Act::Down);
        assert_eq!(selected(&page), Some(("src/a.rs".to_string(), 9)));
        press(&mut page, Act::Down);
        assert_eq!(
            selected(&page),
            Some(("src/b.py".to_string(), 1)),
            "over b.py's name"
        );
        press(&mut page, Act::Up);
        press(&mut page, Act::Up);
        press(&mut page, Act::Up);
        assert_eq!(
            selected(&page),
            Some(("src/a.rs".to_string(), 3)),
            "stops at the top"
        );
    }

    #[test]
    fn test_g_g_goes_to_the_first_comment_and_g_to_the_last() {
        let mut page = sample();
        press(&mut page, Act::Last);
        assert_eq!(selected(&page), Some(("src/b.py".to_string(), 1)));
        press(&mut page, Act::First);
        assert_eq!(
            selected(&page),
            Some(("src/a.rs".to_string(), 3)),
            "over a.rs's name"
        );
    }

    #[test]
    fn test_the_file_keys_step_a_file_at_a_time() {
        let mut page = sample();
        press(&mut page, Act::NextFile);
        assert_eq!(selected(&page), Some(("src/b.py".to_string(), 1)));
        press(&mut page, Act::PreviousFile);
        assert_eq!(selected(&page), Some(("src/a.rs".to_string(), 3)));
    }

    #[test]
    fn test_a_keyword_tab_keeps_only_its_comments_and_counts_each() {
        let mut page = sample();
        assert_eq!(page.view.state().scopes(), ["All 3", "TODO 2", "FIXME 1"]);
        press(&mut page, Act::NextKeyword);
        press(&mut page, Act::NextKeyword);
        assert_eq!(page.view.state().tally(), "1 comment");
        assert_eq!(selected(&page), Some(("src/a.rs".to_string(), 9)));
        press(&mut page, Act::NextKeyword);
        assert_eq!(page.view.state().scope, 2, "the last tab stays the last");
        press(&mut page, Act::PreviousKeyword);
        press(&mut page, Act::PreviousKeyword);
        assert_eq!(page.view.state().tally(), "3 comments in 2 files");
    }

    #[test]
    fn test_enter_opens_the_comments_line_and_o_opens_it_beside() {
        let mut page = sample();
        press(&mut page, Act::Down);
        let at = OpenTarget::at_line(PathBuf::from("/repo/src/a.rs"), 9);
        assert_eq!(
            press(&mut page, Act::Open),
            EditorOutcome::OpenPath(at.clone())
        );
        assert_eq!(
            press(&mut page, Act::OpenBeside),
            EditorOutcome::SpawnEditor(at)
        );
    }

    #[test]
    fn test_looking_again_keeps_the_cursor_on_the_same_comment() {
        let mut page = sample();
        press(&mut page, Act::Down);
        press(&mut page, Act::Down);
        assert!(matches!(
            press(&mut page, Act::Refresh),
            EditorOutcome::Job(JobRequest::Search(_))
        ));
        // A comment above it went, and one was added in a new file.
        page.on_job(JobReply::Search(SearchResult {
            hits: vec![
                hit("src/0.rs", 2, "// TODO: new"),
                hit("src/b.py", 1, "# TODO"),
            ],
            too_large: 0,
        }));
        assert_eq!(selected(&page), Some(("src/b.py".to_string(), 1)));
    }

    #[test]
    fn test_files_too_large_to_read_are_said_with_and_without_comments() {
        let mut page = sample();
        assert_eq!(page.status().segments.len(), 1, "nothing skipped");
        page.on_job(JobReply::Search(SearchResult {
            hits: Vec::new(),
            too_large: 2,
        }));
        assert_eq!(
            page.status().segments.last().map(String::as_str),
            Some("2 large files skipped")
        );
        let shown = text_of(&drawn(&mut page, &TestWindow::new(1000, 800)));
        assert!(shown.contains("2 large files skipped"), "{shown:?}");
    }

    #[test]
    fn test_the_page_shows_the_comments_and_the_selected_ones_line() {
        let mut page = sample();
        let shown = text_of(&drawn(&mut page, &TestWindow::new(1000, 800)));
        for expected in [
            "src/a.rs",
            "cache the parse",
            "FIXME",
            "off by one",
            "TODO 2",
        ] {
            assert!(shown.contains(expected), "{expected:?} in {shown:?}");
        }
        assert!(
            shown.contains("src/a.rs:3") && shown.contains("// TODO: cache the parse"),
            "the footer has the selected comment's place and line: {shown:?}"
        );
    }

    #[test]
    fn test_the_page_scrolls_the_selected_comment_into_view() {
        let hits = (1..=200)
            .map(|line| hit("src/a.rs", line, &format!("// TODO: item {line:03}")))
            .collect();
        let mut page = found(hits);
        let mut window = TestWindow::new(1000, 800);
        // The scroll jumps rather than glides, so one frame shows where it
        // went.
        window.set_reduced_motion(true);
        let shown = text_of(&drawn(&mut page, &window));
        assert!(shown.contains("item 001") && !shown.contains("item 200"));
        press(&mut page, Act::Last);
        drawn(&mut page, &window);
        page.view_about_to_wait(&mut window.cx());
        let shown = text_of(&drawn(&mut page, &window));
        assert!(shown.contains("item 200"), "the last, selected, in view");
        assert!(!shown.contains("item 001"), "the first scrolled away");
    }

    #[test]
    fn test_with_nothing_found_the_page_says_so() {
        let mut page = found(Vec::new());
        let shown = text_of(&drawn(&mut page, &TestWindow::new(1000, 800)));
        assert!(shown.contains(NOTHING_FOUND), "{shown:?}");
    }

    #[test]
    fn test_every_control_says_what_it_is_and_lights_under_the_pointer() {
        let mut page = sample();
        let frame = drawn(&mut page, &TestWindow::new(1000, 800));
        let unnamed = misty::testing::unnamed_controls(&frame);
        assert!(unnamed.is_empty(), "unnamed: {unnamed:?}");
        let mut window = TestWindow::new(1000, 800);
        let unlit = winter_model::editor::test_support::unlit(&mut page, &mut window);
        assert!(unlit.is_empty(), "unlit under the pointer: {unlit:?}");
    }
}
