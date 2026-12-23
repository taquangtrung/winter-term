//! The PDF viewer as an editor tab: what the window asks of every editor, and
//! what it asks of this one alone.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use winter_base::watch::FileWatch;
use winter_model::editor::{
    Editor, EditorHint, EditorMenuItem, EditorOutcome, EditorStatus, Freshness, Header, JobReply,
    JumpStep, JumpTarget, Nav, Notice, OpenTarget, Page, PaletteCommand, PathPart, PdfMark, Popups,
    PromptMode, PromptReply, PromptRequest, ScrollPosition, SearchReport, menu_groups,
};
use winter_model::input::table::{KeyHelp, TableMatch};
use winter_model::input::{Key, KeyCode, Mods, table};
use winter_model::paint::{Frame, IconKind, Point, Span, Style};
use winter_model::path::{abbreviate_home, path_part_label, path_parts};
use winter_model::picture::{Blend, Content, Tile};
use winter_model::search::Search;
use winter_model::view::ActionMenuView;

use super::annotations::Pointed;
use super::caret::{Effect, Operator};
use super::controls::CHOOSE_ZOOM;
use super::forms::{ASK_FIELD, CHOOSE_FIELD};
use super::header::Button;
use super::keys::{COMMON_KEYS, CURSOR_KEYS, NORMAL_KEYS, WINDOW_KEYS};
use super::markup::{ASK_NOTE, ASK_TEXT, CHOOSE_COLOR};
use super::notice::PdfNotice;
use super::worker::Worker;
use super::{
    ASK_PAGE, ASK_PASSWORD, ASK_SEARCH, ASK_SEARCH_BACK, ASK_ZOOM, Act, BackSync, Command,
    FULL_SCREEN, GLIDE_FRAME, MENU, MENU_ANNOTATE, MENU_COPY, MENU_DELETE, MarkColors, Mode,
    PdfEditor, PdfView, Pending, Prefix, SETTLE, header, open_source,
};
use winter_synctex::Source;

// ========================================================================
// Constants
// ========================================================================

/// What the pane says of an encrypted document until it is unlocked.
const LOCKED: &str = "This PDF is encrypted. Press RET to type its password.";

// ========================================================================
// PdfEditor: what only the window asks of it
// ========================================================================

impl PdfEditor {
    /// Bring `mark` into view and mark it, for an editor showing a PDF.
    /// Editors showing anything else never implement it.
    pub fn show_mark(&mut self, mark: PdfMark) {
        self.waiting_mark = Some(mark);
        self.reveal_waiting_mark();
    }

    /// How many rows of breathing room the view keeps above and below a
    /// revealed cursor or off-viewport search match, from the window's
    /// `scroll-margin`.
    pub fn set_scroll_margin(&mut self, rows: usize) {
        self.scroll_margin = rows;
    }

    /// Draw the marks over the pages in the theme's `colors`.
    pub fn set_mark_colors(&mut self, colors: MarkColors) {
        let overlays = &mut self.overlays;
        overlays.caret.set_rgba(colors.caret);
        overlays
            .highlight
            .set_over_text(colors.annotation_highlight);
        overlays.note.set_rgba(colors.annotation_note);
        overlays.strike_out.set_rgba(colors.annotation_strike_out);
        overlays.underline.set_rgba(colors.annotation_underline);
        overlays.link.set_rgba(colors.link);
        overlays.spelling.set_rgba(colors.spelling);
        overlays.url.set_rgba(colors.url);
        overlays.selection.set_over_text(colors.selection);
        overlays
            .found_dark
            .set_over_text(colors.search_current_dark);
        overlays
            .found_light
            .set_over_text(colors.search_current_light);
        overlays
            .search_match_dark
            .set_over_text(colors.search_match_dark);
        overlays
            .search_match_light
            .set_over_text(colors.search_match_light);
        for (tint, color) in overlays.tints.iter_mut().zip(colors.tints) {
            tint.line.set_rgba(color);
            tint.wash.set_over_text(color);
        }
        for (tint, color) in overlays.sentences.iter_mut().zip(colors.sentences) {
            tint.set_over_text(color);
        }
    }

    /// Ask for the document's password, while it waits for one.
    pub(super) fn ask_password(&mut self) -> EditorOutcome {
        self.pending = Pending::default();
        if !self.locked {
            return EditorOutcome::Consumed;
        }
        EditorOutcome::Prompt(PromptRequest {
            initial: String::new(),
            label: "Password: ".to_string(),
            mode: PromptMode::Secret,
            tag: ASK_PASSWORD,
        })
    }

    /// Open the document with the password typed, when one was.
    fn unlock(&mut self, password: Option<String>) -> EditorOutcome {
        if let Some(password) = password.filter(|_| self.locked) {
            self.password = Some(password);
            self.locked = false;
            self.worker = Some(Worker::open(self.source()));
        }
        EditorOutcome::Consumed
    }

    /// Tint the sentences, or stop, as the window's sentence highlight says,
    /// before each paint: one toggle for every pane, a terminal's and a
    /// file's alike.
    pub fn set_sentence_wash(&mut self, on: bool) {
        if on == self.sentences.is_some() {
            return;
        }
        self.sentences = on.then(HashMap::new);
        self.read_visible();
    }
}

impl Page for PdfEditor {
    /// To the first page and the last, a screen up and down; link hints and
    /// the outline list keep the key while they are up.
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        if self.hints.is_some() || self.outline.is_some() {
            return EditorOutcome::Ignored;
        }
        let act = match nav {
            Nav::Bottom => Act::Last,
            Nav::PageDown => Act::Screens(FULL_SCREEN),
            Nav::PageUp => Act::Screens(-FULL_SCREEN),
            Nav::Top => Act::Home,
        };
        self.on_key_act(act, None)
    }

    /// Shown, the viewer watches its file and looks at it at once: it may
    /// have been rebuilt meanwhile. Not shown, it stops drawing and lets the
    /// watch go.
    fn on_shown(&mut self) -> EditorOutcome {
        self.hidden = false;
        if self.disk_watch.show(|| FileWatch::start(&self.path)) == Freshness::Stale {
            self.disk_due = true;
        }
        EditorOutcome::Consumed
    }

    fn on_hidden(&mut self) {
        self.hidden = true;
        self.disk_watch.hide();
    }

    fn context_items(&self) -> Vec<EditorMenuItem> {
        let has_outline = self
            .document
            .as_ref()
            .is_some_and(|doc| !doc.outline().is_empty());
        let entry = |act: Act, label: &str| {
            [&COMMON_KEYS, &NORMAL_KEYS, &CURSOR_KEYS, &WINDOW_KEYS]
                .into_iter()
                .find_map(|keys| EditorMenuItem::bound_as(keys, act, label))
        };
        let copy = match self.caret.selection() {
            Some(_) => entry(Act::Yank, MENU_COPY).into_iter().collect(),
            None => Vec::new(),
        };
        let annotation = match self.markup.selected {
            Some(_) => [
                entry(Act::Annotate, MENU_ANNOTATE),
                entry(Act::DeleteAnnotation, MENU_DELETE),
            ]
            .into_iter()
            .flatten()
            .collect(),
            None => Vec::new(),
        };
        let has_synctex = winter_synctex::has_data(&self.path);
        let rest = MENU.iter().map(|group| {
            group
                .iter()
                .filter(|(act, _)| *act != Act::Outline || has_outline)
                .filter(|(act, _)| *act != Act::SyncBack || has_synctex)
                .filter_map(|&(act, label)| entry(act, label))
                .collect()
        });
        menu_groups([copy, annotation].into_iter().chain(rest))
    }

    /// A right-click moves nothing and presses no toolbar button: the
    /// selection stays for the menu's Copy, an annotation is selected for
    /// its entries, and the menu's entries act on
    /// the document rather than on a spot in it, save SyncTeX Backward,
    /// which goes back from the character the menu was opened over.
    fn on_context_mouse(&mut self, at: Point) -> EditorOutcome {
        self.menu_spot = self.char_under(at);
        let (x, y) = self.page_point(at);
        self.markup.selected = match self.pointed_at(x, y) {
            Some(Pointed::Annotation(annotation)) => Some(annotation),
            Some(Pointed::Field(_)) | None => None,
        };
        EditorOutcome::Consumed
    }

    /// A double-click on the pages goes back to the LaTeX source there.
    fn on_double_click(&mut self, at: Point) -> EditorOutcome {
        match self.char_under(at) {
            Some(pos) => self.sync_back(Some(pos)),
            None => EditorOutcome::Ignored,
        }
    }

    fn on_job(&mut self, reply: JobReply) -> EditorOutcome {
        match (self.sync.take(), reply) {
            (Some(BackSync::Locating(context)), JobReply::Command(output)) => {
                self.sync_located(context, output)
            }
            (Some(BackSync::Reading(context, source)), JobReply::Files(files)) => {
                self.sync_read(context, source, files)
            }
            (Some(BackSync::Including(context, source)), JobReply::Files(files)) => {
                let found = files.into_iter().find_map(|(path, content)| {
                    winter_synctex::find_in(&content, &context, None)
                        .map(|line| Source { line, path })
                });
                open_source(found.unwrap_or(source))
            }
            _ => EditorOutcome::Consumed,
        }
    }

    fn title(&self) -> String {
        self.file_name()
    }

    fn icon(&self) -> Option<IconKind> {
        Some(IconKind::File {
            name: self.file_name(),
        })
    }

    fn content(&mut self, rows: usize, cols: usize, _wrap: bool) -> Frame {
        // No rows: the pages the host draws cover the pane, and the
        // outline, while it is open, drops down over them (see `drop_list`).
        self.grid = (rows, cols);
        self.outline_drop = self.outline_list(rows, cols);
        match self.locked {
            true => Frame::new(vec![vec![Span::new(Style::Dim, LOCKED)]]),
            false => Frame::new(Vec::new()),
        }
    }

    fn popups(&self) -> Popups {
        Popups {
            card: self.annotation_card(),
            drop_list: self.outline.as_ref().and(self.outline_drop.clone()),
            ..Popups::default()
        }
    }

    fn header_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    /// The path to the file, the section and the page, and the zoom.
    fn header(&self) -> Header {
        let path = path_parts(&self.path)
            .iter()
            .map(|part| PathPart::new(path_part_label(part)))
            .collect();
        header::header(&self.bar_state(), path, |button| {
            self.button_tooltip(button)
        })
    }

    fn on_header_part(&mut self, action: u16) -> EditorOutcome {
        match Button::from_id(action) {
            Some(button) => self.press(button),
            None => EditorOutcome::Ignored,
        }
    }

    /// The outline's sections, for `File: Go to Symbol`.
    fn outline_targets(&mut self) -> Option<Vec<JumpTarget>> {
        self.section_targets()
    }

    fn outline_revision(&self) -> Option<u64> {
        Some(self.outline_revision)
    }

    fn annotation_targets(&mut self) -> Option<Vec<JumpTarget>> {
        self.annotation_rows()
    }

    fn annotation_revision(&self) -> Option<u64> {
        Some(self.markup.revision)
    }

    fn go_to_annotation(&mut self, target: usize) {
        self.select_annotation(target);
    }

    /// The section being read, so the picker opens on it.
    fn jump_cursor(&self) -> Option<usize> {
        self.current_section()
    }

    fn on_jump(&mut self, step: JumpStep) {
        self.step_through_sections(step);
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take().map(PdfNotice::into_notice)
    }

    /// What was looked for, how many times the document holds it, and
    /// which of those the cursor is on, as counted when it last ran.
    fn shown_search(&self) -> Option<SearchReport> {
        self.counted.clone().filter(|_| self.search_highlighted)
    }

    fn end_search(&mut self) {
        self.search_highlighted = false;
    }

    /// The page, the cursor's line once there is a cursor, and what has been
    /// typed towards a command, the way vim shows a pending count.
    fn status(&self) -> EditorStatus {
        let mut segments = Vec::new();
        let page = self.page_label();
        if !page.is_empty() {
            segments.push(page);
        }
        if let Some(pos) = self.caret.shown() {
            segments.push(format!("Line {}", pos.line + 1));
        }
        let typed = self.typed();
        if !typed.is_empty() {
            segments.push(typed);
        }
        segments.extend(self.hovered_uri().map(str::to_string));
        EditorStatus {
            mode: self.edit_mode(),
            segments,
        }
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        // The space bar may come as the character it types.
        let key = &match key.code {
            // key-exact: rewrites the code alone, keeping every modifier
            KeyCode::Char(' ') => Key {
                code: KeyCode::Space,
                ..*key
            },
            _ => *key,
        };
        // The spot a right-click opened the menu over lasts for the one key
        // the menu sends, and no longer.
        let menu_spot = self.menu_spot.take();
        self.mark = None;
        if self.markup.is_menu_up() {
            return self.on_annotate_menu_key(key);
        }
        if self.hints.is_some() {
            return self.on_hint_key(key);
        }
        // A preview is followed with Enter, put away with Escape, and put
        // away by any other key, which then goes on to mean what it means.
        if let Some(preview) = self.preview.take() {
            match key.chord() {
                (Mods::NONE, KeyCode::Enter) => return self.follow(preview.link),
                (Mods::NONE, KeyCode::Escape) => return EditorOutcome::Consumed,
                _ => {}
            }
        }
        if self.outline.is_some() {
            return self.on_outline_key(key);
        }
        // A prefix owns the key after it: the `t` of `zt` is not the till
        // find, and the `g` of `gg` is not a fresh prefix.
        match self.pending.prefix {
            Prefix::Find(kind) => return self.on_find_key(kind, key),
            Prefix::Keys(first) => return self.on_sequence_key(first, key),
            Prefix::None => {}
        }
        // A count is typed ahead of the motion it multiplies.
        if let (Mods::NONE, KeyCode::Char(digit)) = key.chord()
            && self.take_count_digit(digit)
        {
            return EditorOutcome::Consumed;
        }
        match table::lookup(&COMMON_KEYS, std::slice::from_ref(key)) {
            TableMatch::Exact(act) => return self.on_key_act(act, menu_spot),
            TableMatch::Prefix => {
                self.pending.prefix = Prefix::Keys(*key);
                return EditorOutcome::Consumed;
            }
            TableMatch::Miss => {}
        }
        // Past the jumps' browser keys, the Alt chords are the window's: no
        // mode table binds one, so each misses below and is ignored.
        let act = self
            .mode_tables()
            .into_iter()
            .find_map(|keys| table::find(keys, key));
        match act {
            Some(act) => self.on_key_act(act, menu_spot),
            None => EditorOutcome::Ignored,
        }
    }

    fn keys(&self) -> Vec<KeyHelp> {
        let mut rows: Vec<KeyHelp> = self
            .mode_tables()
            .into_iter()
            .flat_map(table::help)
            .collect();
        rows.extend(table::help(&COMMON_KEYS));
        rows
    }

    fn action_menu(&self) -> Option<ActionMenuView> {
        self.annotate_menu()
    }

    fn select_action_menu_row(&mut self, row: usize) {
        self.select_annotate_row(row);
    }

    fn hint(&self) -> Option<EditorHint> {
        let items = match self.pending.prefix {
            Prefix::Find(_) => vec![(
                "{char}".to_string(),
                "the character on this line to move to".to_string(),
            )],
            Prefix::Keys(first) => table::continuations(&COMMON_KEYS, &[first]),
            Prefix::None => return None,
        };
        Some(EditorHint {
            items,
            menu: false,
            title: self.typed(),
        })
    }

    fn on_mouse(&mut self, at: Point) -> EditorOutcome {
        let (rows, cols) = self.grid;
        if rows == 0 || cols == 0 {
            return EditorOutcome::Ignored;
        }
        if let Some(outcome) = self.on_controls_mouse(at) {
            return outcome;
        }
        if self.locked && !at.drag {
            return self.ask_password();
        }
        self.mark = None;
        self.hints = None;
        self.hover = None;
        if !at.drag {
            self.markup.selected = None;
        }
        self.preview = None;
        if self.thumbs_width() > 0.0 && (at.col as f32 + 0.5) * self.cell.0 < self.thumbs_width() {
            if let (false, Some(page)) = (at.drag, self.thumb_at(at)) {
                return self.act(Command::GoToPage(page + 1));
            }
            return EditorOutcome::Consumed;
        }
        let (x, y) = self.page_point(at);
        if !at.drag
            && let Some((_, link)) = self.link_at(x, y)
        {
            return self.follow(link);
        }
        if !at.drag
            && let Some(outcome) = self.click_pointed(at)
        {
            return outcome;
        }
        let Some(pos) = self.char_at(x, y) else {
            return EditorOutcome::Consumed;
        };
        // With no cursor in the text a click only lets go of a selection:
        // the cursor is asked for with `i`, never put down by the pointer.
        // A drag from it still selects, and copies what it selects.
        let no_cursor = self.mode() == Mode::Normal;
        match (at.drag, no_cursor) {
            (true, _) => self.caret.point(pos, self.drag_origin),
            (false, true) => {
                self.drag_origin = Some(pos);
                self.caret.leave();
            }
            (false, false) => {
                self.drag_origin = Some(pos);
                self.caret.point(pos, None);
            }
        }
        // What a drag selects is copied as it grows, the way a terminal's
        // selection is: the host hears of no release to wait for.
        if !at.drag {
            return EditorOutcome::Consumed;
        }
        let selected = self
            .document
            .as_mut()
            .and_then(|doc| self.caret.selected_text(doc));
        match selected {
            Some(text) if !text.is_empty() => EditorOutcome::copied(text),
            _ => EditorOutcome::Consumed,
        }
    }

    fn scrolls_smoothly(&self) -> bool {
        true
    }

    fn on_scroll_pixels(&mut self, pixels: f32) -> EditorOutcome {
        self.hover_link(None);
        self.point_at(None);
        self.scroll_pixels(pixels);
        EditorOutcome::Consumed
    }

    fn on_scroll(&mut self, lines: isize) -> EditorOutcome {
        // The link under the pointer slides away from it.
        self.hover_link(None);
        self.point_at(None);
        // The wheel reports rows the way the grid counts them, positive
        // upwards, which is the opposite of how far the pages move.
        self.execute(Command::ScrollLines(-lines))
    }

    fn scroll_position(&self) -> Option<ScrollPosition> {
        let column = self.column()?;
        let (_, max_y) = column.max_scroll(self.pane);
        let visible = self.pane.1;
        let total = max_y + visible;
        (max_y > 0.0 && visible > 0.0).then_some(ScrollPosition::new(
            self.scroll.1.round() as usize,
            visible.round() as usize,
            total.round() as usize,
        ))
    }

    fn scroll_to(&mut self, offset: usize) -> EditorOutcome {
        self.scroll_to((self.scroll.0, offset as f32));
        EditorOutcome::Consumed
    }

    fn scroll_position_across(&self) -> Option<ScrollPosition> {
        let column = self.column()?;
        let (max_x, _) = column.max_scroll(self.pane);
        let visible = self.pane.0;
        (max_x > 0.0 && visible > 0.0).then_some(ScrollPosition::new(
            self.scroll.0.round() as usize,
            visible.round() as usize,
            (max_x + visible).round() as usize,
        ))
    }

    fn scroll_across_to(&mut self, offset: usize) -> EditorOutcome {
        self.scroll_to((offset as f32, self.scroll.1));
        EditorOutcome::Consumed
    }

    fn on_side_button(&mut self, back: bool) -> EditorOutcome {
        self.jump(back)
    }

    fn on_hover(&mut self, at: Option<Point>) -> EditorOutcome {
        let spot = at.map(|at| self.page_point(at));
        let link = spot.and_then(|(x, y)| self.link_at(x, y));
        let pointed = spot
            .filter(|_| link.is_none())
            .and_then(|(x, y)| self.pointed_at(x, y));
        match self.point_at(pointed) {
            true => {
                self.hover_link(link);
                EditorOutcome::Consumed
            }
            false => self.hover_link(link),
        }
    }

    fn on_prompt(&mut self, reply: PromptReply) -> EditorOutcome {
        match (reply.tag, reply.answer) {
            (ASK_PAGE, answer) => match answer.and_then(|page| page.trim().parse::<usize>().ok()) {
                Some(page) => self.act(Command::GoToPage(page)),
                None => EditorOutcome::Consumed,
            },
            (ASK_ZOOM, answer) => match answer.as_deref().and_then(Self::parse_zoom) {
                Some(zoom) => self.act(Command::SetZoom(zoom)),
                None => EditorOutcome::Consumed,
            },
            (CHOOSE_ZOOM, answer) => self.on_zoom_choice(answer.as_deref()),
            (ASK_SEARCH, Some(pattern)) => self.start_search(pattern, true),
            (ASK_SEARCH_BACK, Some(pattern)) => self.start_search(pattern, false),
            (ASK_NOTE, answer) => self.on_note(answer),
            (ASK_TEXT, answer) => self.on_annotation_text(answer),
            (CHOOSE_COLOR, answer) => self.on_annotation_color(answer.as_deref()),
            (ASK_FIELD, answer) => self.on_field_text(answer),
            (CHOOSE_FIELD, answer) => self.on_field_choice(answer),
            (ASK_PASSWORD, answer) => self.unlock(answer),
            _ => {
                // A prompt escaped out of leaves the cursor and the last
                // search as they were, and takes the half-typed command
                // with it.
                self.back_to_search_origin();
                if let Some(origin) = self.search_origin.take() {
                    self.search = origin.search;
                    self.search_highlighted = origin.highlighted;
                }
                self.pending = Pending::default();
                EditorOutcome::Consumed
            }
        }
    }

    fn on_confirm(&mut self, yes: bool) -> EditorOutcome {
        self.on_delete_answer(yes)
    }

    /// Each letter typed at the prompt searches again from where it opened,
    /// so the match follows the typing. Not under an operator: `y/` copies
    /// once, when the answer is in.
    fn on_prompt_input(&mut self, query: &str, tag: &'static str) -> EditorOutcome {
        let forward = tag == ASK_SEARCH;
        if !(forward || tag == ASK_SEARCH_BACK) || self.pending.operator != Operator::Move {
            return EditorOutcome::Consumed;
        }
        self.back_to_search_origin();
        if query.is_empty() {
            self.search = None;
            self.search_highlighted = false;
            return EditorOutcome::Consumed;
        }
        let from = self.screen_line(0.0);
        if let Some(doc) = self.document.as_mut() {
            let found = self
                .caret
                .search(doc, query, forward, 1, Operator::Move, from);
            if found == Effect::Moved {
                self.scroll_search_into_view();
            }
        }
        // Shown in the bar as it is typed, with how many there are.
        self.search = Some(Search::new(query.to_string(), forward));
        self.search_highlighted = true;
        self.count_search();
        EditorOutcome::Consumed
    }

    /// Soon while a drawing or a reread is on its way; otherwise only when
    /// the file changed, and again once it has had time to settle.
    fn next_tick(&self) -> Option<Instant> {
        if self.hidden {
            return None;
        }
        let now = Instant::now();
        // A reply worth drawing wakes the window as it is sent: looked at
        // then, never again and again while a page is drawn.
        let news = [&self.worker, &self.reload]
            .into_iter()
            .flatten()
            .any(Worker::has_news);
        let news = news || self.markup.has_news();
        let work = match (self.glide.is_some(), news) {
            (true, _) => Some(now + GLIDE_FRAME),
            (false, true) => Some(now),
            (false, false) => None,
        };
        let disk = match (self.disk_due, self.changed.is_some()) {
            (true, _) => Some(now),
            (false, true) => Some(now + SETTLE),
            (false, false) => self.disk_watch.get().and_then(|watch| watch.next_look(now)),
        };
        let hover = self.hover.as_ref().and_then(|hover| hover.due);
        [work, disk, hover].into_iter().flatten().min()
    }

    fn on_tick(&mut self, now: Instant) -> EditorOutcome {
        self.step_glide(now);
        self.show_hover(now);
        self.take_replies();
        self.fill_preview();
        self.take_reload();
        self.take_saved();
        let watched = self
            .disk_watch
            .get_mut()
            .is_some_and(|watch| watch.changed(now));
        if std::mem::take(&mut self.disk_due) || watched || self.changed.is_some() {
            self.watch_disk();
        }
        EditorOutcome::Consumed
    }

    fn tiles(&self) -> Vec<Tile> {
        let Some(column) = self.column() else {
            return Vec::new();
        };
        let scale = self.scale();
        let mut tiles: Vec<Tile> = column
            .visible(self.scroll.1, self.pane.1)
            .map(|page| {
                let rect = column.pages[page];
                let blank = match self.inverted {
                    true => &self.overlays.blank_inverted,
                    false => &self.overlays.blank,
                };
                let crop = self.crop();
                let (key, pixels) = match self.pages.get(&page) {
                    Some(drawn) => match (&drawn.cropped, crop) {
                        (Some((cut, key, pixels)), Some(crop)) if *cut == crop => {
                            (*key, Arc::clone(pixels))
                        }
                        _ => (drawn.key, Arc::clone(&drawn.pixels)),
                    },
                    None => (blank.key, Arc::clone(&blank.pixels)),
                };
                // A page drawn at the scale it is shown at is shown at its
                // own pixel size, one pixel for one: the column's size is a
                // fraction of a pixel off it, and stretching across that
                // blurs every line of text.
                let (width, height) = match self.pages.get(&page) {
                    Some(drawn) if drawn.scale == scale && !drawn.stale => {
                        (pixels.width as f32, pixels.height as f32)
                    }
                    _ => (rect.width, rect.height),
                };
                Tile {
                    blend: Blend::Over,
                    content: Content::Pixels(pixels),
                    height,
                    key,
                    width,
                    x: rect.x - self.scroll.0,
                    y: rect.y - self.scroll.1,
                }
            })
            .collect();
        tiles.extend(self.part_tiles(&column));
        tiles.extend(self.sentence_tiles(&column));
        tiles.extend(self.spelling_tiles(&column));
        tiles.extend(self.markup_tiles(&column));
        tiles.extend(self.link_box_tiles(&column));
        tiles.extend(self.pointed_tiles(&column));
        tiles.extend(self.overlay_tiles(&column));
        tiles.extend(self.link_tiles(&column));
        // An inverted page's text is light: a highlight lightens it rather
        // than darkening it, keeping the text white.
        if self.inverted {
            for tile in &mut tiles {
                if tile.blend == Blend::Multiply {
                    tile.blend = Blend::Screen;
                }
            }
        }
        // Laid out in the pane right of the thumbnails, and placed in the
        // whole.
        let left = self.thumbs_width();
        for tile in &mut tiles {
            tile.x += left;
        }
        tiles.extend(self.thumb_tiles());
        tiles
    }

    fn set_pane_size(&mut self, pane: (f32, f32)) {
        // The pages are laid out measured in the cells the last paint
        // counted, right of the thumbnails.
        self.outer = pane;
        let (rows, cols) = self.grid;
        if rows > 0 && cols > 0 {
            self.cell = (pane.0 / cols as f32, pane.1 / rows as f32);
        }
        let pane = ((pane.0 - self.thumbs_width()).max(0.0), pane.1);
        if pane != self.pane {
            // A resize keeps the reader on the same spot of the same page, as
            // a zoom does: fitted to the width, it is one.
            let zoom = self.zoom;
            let resized = self.pane != (0.0, 0.0);
            self.pane = pane;
            match resized {
                true => self.set_zoom(zoom),
                false => self.request_visible(),
            }
            self.reveal_waiting_mark();
        }
        self.read_visible();
    }

    fn run_command(&mut self, name: &str) -> Option<EditorOutcome> {
        match name {
            winter_model::editor::SYNCTEX_BACKWARD => Some(self.sync_back(None)),
            _ => self.run_entry(name),
        }
    }

    fn palette_commands(&self) -> Vec<PaletteCommand> {
        self.palette()
    }

    fn cwd(&self) -> Option<PathBuf> {
        self.path.parent().map(Path::to_path_buf)
    }
}

impl Editor for PdfEditor {
    /// Changes made and not in the file yet.
    fn is_dirty(&self) -> bool {
        self.markup.is_dirty()
    }

    /// The file was not there when last looked at.
    fn is_missing_on_disk(&self) -> bool {
        self.missing
    }

    /// The PDF.
    fn presence_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn set_missing_on_disk(&mut self, missing: bool) {
        self.missing = missing;
    }

    fn save_view(&self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(PdfView {
            caret: self.caret.clone(),
            cell: self.cell,
            grid: self.grid,
            jumps_ahead: self.jumps_ahead.clone(),
            jumps_back: self.jumps_back.clone(),
            outer: self.outer,
            pane: self.pane,
            scroll: self.scroll,
            zoom: self.zoom,
        }))
    }

    fn restore_view(&mut self, state: Box<dyn std::any::Any>) {
        let Ok(view) = state.downcast::<PdfView>() else {
            return;
        };
        self.caret = view.caret;
        self.cell = view.cell;
        self.grid = view.grid;
        self.jumps_ahead = view.jumps_ahead;
        self.jumps_back = view.jumps_back;
        self.outer = view.outer;
        self.pane = view.pane;
        self.scroll = view.scroll;
        self.zoom = view.zoom;
        self.request_visible();
    }

    fn shed_caches(&mut self) {
        self.pages.clear();
        self.parts.clear();
        self.wanted_at.clear();
        self.requested.clear();
        if let Some(thumbnails) = self.thumbnails.as_mut() {
            thumbnails.drawn.clear();
            thumbnails.requested.clear();
        }
    }

    fn address(&self) -> Option<String> {
        Some(abbreviate_home(&self.path))
    }

    fn file_reference(&self) -> Option<String> {
        let base = abbreviate_home(&self.path);
        match self.page_count() {
            0 => Some(base),
            _ => Some(format!("{base}:{}", self.current_page() + 1)),
        }
    }

    /// The document, at the page being read, so a restart brings the tab
    /// back where it was.
    fn snapshot(&self) -> Option<OpenTarget> {
        let page = match self.page_count() {
            0 => self.resume_page.unwrap_or(1),
            _ => self.current_page() + 1,
        };
        Some(OpenTarget::at_line(self.path.clone(), page))
    }

    /// The document it shows, turned to the page `target` names as its
    /// line, the way a tab restored after a restart is.
    fn open_file(&mut self, target: OpenTarget) -> bool {
        if target.path != self.path {
            return false;
        }
        if let Some(page) = target.line.filter(|page| *page >= 1) {
            match self.document.is_some() {
                true => self.go_to_page(page - 1),
                false => self.resume_page = Some(page),
            }
        }
        true
    }

    fn holds_file(&self, path: &Path) -> bool {
        self.path == path || self.path.canonicalize().ok() == path.canonicalize().ok()
    }
}
