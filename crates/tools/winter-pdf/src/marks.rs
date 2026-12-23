//! What the PDF viewer draws over its pages: words spelled wrong, sentence
//! tints, link boxes, and the caret, selection, and matches.

use std::collections::hash_map::Entry;
use std::ops::Range;

use pdfty::text::TextRotation;
use winter_spell::DEFAULT_SUGGESTION_LIMIT;

use winter_model::editor::{EditorOutcome, PdfMark};
use winter_model::picture::Tile;
use winter_spell::shared;

use super::document::Document;
use super::layout::Column;
use super::links::{Link, LinkTo};
use super::notice::{PdfNotice, Suggestions, WordFailure};
use super::{
    Bounds, CARET_WIDTH, LINK_LINE, MIN_CARET_HEIGHT, MIN_MARK_WIDTH, PdfEditor, SENTENCE_TINTS,
    SPELLING_LINE, Spelling, caret, frame, spelling,
};

// ========================================================================
// PdfEditor
// ========================================================================

impl PdfEditor {
    /// How many words page `page` has spelled wrong, the page checked the
    /// first time it is asked about.
    pub(super) fn misspellings_on(&mut self, page: usize) -> usize {
        let (Some(spelling), Some(doc)) = (self.spelling.as_mut(), self.document.as_mut()) else {
            return 0;
        };
        if let Entry::Vacant(slot) = spelling.found.entry(page) {
            let found = doc
                .text(page)
                .map(|text| spelling::misspelled(text, &shared::dictionary()))
                .unwrap_or_default();
            slot.insert(found);
        }
        spelling.found.get(&page).map_or(0, Vec::len)
    }

    /// Go to the next word spelled wrong (`forward`), or the previous, from
    /// the last one stepped to or from the page being read, round past the
    /// document's end; checking starts if it had not.
    pub(super) fn step_misspelling(&mut self, forward: bool) -> EditorOutcome {
        let count = self.page_count();
        if count == 0 {
            return EditorOutcome::Consumed;
        }
        let first = self.current_page();
        let at = self.spelling.get_or_insert_with(Spelling::default).at;
        let from = at.map_or(first, |(page, _)| page);
        for step in 0..=count {
            let page = match forward {
                true => (from + step) % count,
                false => (from + count - step % count) % count,
            };
            let found = self.misspellings_on(page);
            let pick = match at {
                Some((last, index)) if step == 0 && last == page => match forward {
                    true => (index + 1 < found).then_some(index + 1),
                    false => index.checked_sub(1),
                },
                _ if found == 0 => None,
                _ => Some(if forward { 0 } else { found - 1 }),
            };
            if let Some(index) = pick {
                return self.land_on_misspelling(page, index);
            }
        }
        self.notice = Some(PdfNotice::NoMisspellings);
        EditorOutcome::Consumed
    }

    /// Mark misspelling `index` of page `page` and bring it into view,
    /// saying how it might be spelled.
    pub(super) fn land_on_misspelling(&mut self, page: usize, index: usize) -> EditorOutcome {
        let Some(spelling) = self.spelling.as_mut() else {
            return EditorOutcome::Consumed;
        };
        spelling.at = Some((page, index));
        let Some((word, bounds)) = self.misspelled_word(page, index) else {
            return EditorOutcome::Consumed;
        };
        let (left, top, width, height) = bounds;
        self.reveal_mark(PdfMark {
            height,
            left,
            page,
            top,
            width,
        });
        let offered = shared::dictionary().suggest(&word, DEFAULT_SUGGESTION_LIMIT);
        self.notice = Some(PdfNotice::Suggestions(Suggestions { offered, word }));
        EditorOutcome::Consumed
    }

    /// Misspelling `index` of page `page`: the word, and its box.
    pub(super) fn misspelled_word(&self, page: usize, index: usize) -> Option<(String, Bounds)> {
        let run = *self.spelling.as_ref()?.found.get(&page)?.get(index)?;
        let line = self.document.as_ref()?.read(page)?.lines.get(run.line)?;
        let word = line.text.get(run.from..=run.to)?.iter().collect();
        let bounds = line.span(run.from, run.to)?;
        Some((word, bounds))
    }

    /// Take the word spelled wrong last stepped to as right, from now on and
    /// in every editor, and check the pages again for it.
    pub(super) fn add_word(&mut self) -> EditorOutcome {
        let word = self
            .spelling
            .as_ref()
            .and_then(|spelling| spelling.at)
            .and_then(|(page, index)| self.misspelled_word(page, index));
        let Some((word, _)) = word else {
            self.notice = Some(PdfNotice::StepToMisspelling);
            return EditorOutcome::Consumed;
        };
        self.notice = Some(match shared::add_word(&word) {
            Ok(()) => PdfNotice::TakenAsRight(word),
            Err(why) => PdfNotice::CouldNotAdd(WordFailure {
                why: why.to_string(),
                word,
            }),
        });
        if let Some(spelling) = self.spelling.as_mut() {
            *spelling = Spelling::default();
        }
        self.read_visible();
        EditorOutcome::Consumed
    }

    /// The lines under the words spelled wrong in view, while they are
    /// underlined.
    pub(super) fn spelling_tiles(&self, column: &Column) -> Vec<Tile> {
        let Some(spelling) = &self.spelling else {
            return Vec::new();
        };
        let mut tiles = Vec::new();
        for page in column.visible(self.scroll.1, self.pane.1) {
            for index in 0..spelling.found.get(&page).map_or(0, Vec::len) {
                let Some((_, bounds)) = self.misspelled_word(page, index) else {
                    continue;
                };
                let (x, y, width, height) = self.on_screen(column, page, bounds);
                let under = (x, y + height, width, SPELLING_LINE);
                tiles.push(self.overlays.spelling.tile(under));
            }
        }
        tiles
    }

    /// The tints over the sentences of the pages in view, while they are
    /// tinted: each its own color after the one before.
    pub(super) fn sentence_tiles(&self, column: &Column) -> Vec<Tile> {
        let (Some(split), Some(doc)) = (&self.sentences, &self.document) else {
            return Vec::new();
        };
        let mut tiles = Vec::new();
        for page in column.visible(self.scroll.1, self.pane.1) {
            let (Some(found), Some(text)) = (split.get(&page), doc.read(page)) else {
                continue;
            };
            for (index, runs) in found.iter().enumerate() {
                let tint = &self.overlays.sentences[index % SENTENCE_TINTS];
                for run in runs {
                    let Some(line) = text.lines.get(run.line) else {
                        continue;
                    };
                    let Some(bounds) = line.span(run.from, run.to) else {
                        continue;
                    };
                    tiles.push(tint.tile(self.on_screen(column, page, bounds)));
                }
            }
        }
        tiles
    }

    /// The boxes around the links in view while every link is outlined, or
    /// around the one under the pointer: a frame for a link to a spot in the
    /// document, a line under a URL.
    pub(super) fn link_box_tiles(&self, column: &Column) -> Vec<Tile> {
        let Some(doc) = self.document.as_ref() else {
            return Vec::new();
        };
        let shown = column.visible(self.scroll.1, self.pane.1);
        let mut links: Vec<(usize, &Link)> = Vec::new();
        if self.links_shown {
            for page in shown.clone() {
                links.extend(doc.read_links(page).iter().map(|link| (page, link)));
            }
        }
        if let Some(hover) = self.hover.as_ref().filter(|_| !self.links_shown)
            && shown.contains(&hover.page)
        {
            links.push((hover.page, &hover.link));
        }
        let mut tiles = Vec::new();
        for (page, link) in links {
            // On whole pixels: a one-pixel line at a fractional offset is
            // drawn as a soft two-pixel smear.
            let (x, y, width, height) = self.on_screen(column, page, link.bounds);
            let (x, y, width, height) = (x.round(), y.round(), width.round(), height.round());
            let bottom = (x, y + height - LINK_LINE, width, LINK_LINE);
            match link.to {
                LinkTo::Uri(_) => tiles.push(self.overlays.url.tile(bottom)),
                LinkTo::Spot(_) => {
                    tiles.extend(frame(&self.overlays.link, (x, y, width, height), LINK_LINE));
                }
            }
        }
        tiles
    }

    /// What is drawn over the pages in view: what a search found, what is
    /// selected, and the cursor's bar.
    pub(super) fn overlay_tiles(&self, column: &Column) -> Vec<Tile> {
        let Some(doc) = self.document.as_ref() else {
            return Vec::new();
        };
        let shown = column.visible(self.scroll.1, self.pane.1);
        let line_span = |page: usize, line: usize, from: usize, to: usize| {
            let rect = line_bounds(doc, page, line, from, to)?;
            Some(self.on_screen(column, page, rect))
        };
        let mut tiles = Vec::new();
        if let Some(mark) = self.mark.filter(|mark| shown.contains(&mark.page)) {
            let rect = (
                mark.left,
                mark.top,
                mark.width.max(MIN_MARK_WIDTH),
                mark.height,
            );
            tiles.push(
                self.overlays
                    .found(self.inverted)
                    .tile(self.on_screen(column, mark.page, rect)),
            );
        }
        if self.search_highlighted
            && let Some(search) = self.search.as_ref()
        {
            for page in shown.clone() {
                let Some(text) = doc.read(page) else {
                    continue;
                };
                for found in caret::page_matches(page, text, &search.pattern) {
                    if self.caret.found == Some(found) {
                        continue;
                    }
                    let at = found.at;
                    let end = at.char + found.length.saturating_sub(1);
                    if let Some(rect) = line_span(at.page, at.line, at.char, end) {
                        tiles.push(self.overlays.search_match(self.inverted).tile(rect));
                    }
                }
            }
        }
        if let Some(found) = self
            .caret
            .found
            .filter(|found| shown.contains(&found.at.page))
        {
            let at = found.at;
            let end = at.char + found.length.saturating_sub(1);
            if let Some(rect) = line_span(at.page, at.line, at.char, end) {
                tiles.push(self.overlays.found(self.inverted).tile(rect));
            }
        }
        for (page, rect) in self.selection_spans(shown.clone()) {
            tiles.push(
                self.overlays
                    .selection
                    .tile(self.on_screen(column, page, rect)),
            );
        }
        let searching = self.caret.found.is_some() || self.search_origin.is_some();
        if (!searching || self.caret.selection().is_some())
            && let Some(pos) = self.caret.shown().filter(|pos| shown.contains(&pos.page))
            && let Some((x, y, width, height)) = line_span(pos.page, pos.line, pos.char, pos.char)
            && let Some(line) = doc.read(pos.page).and_then(|text| text.lines.get(pos.line))
        {
            // Across the line, before the character as the line runs.
            let long = |length: f32| length.max(MIN_CARET_HEIGHT);
            let (x, y, width, height) = match line.rotation {
                TextRotation::Clockwise => (x, y, long(width), CARET_WIDTH),
                TextRotation::Counterclockwise => {
                    (x, y + height - CARET_WIDTH, long(width), CARET_WIDTH)
                }
                TextRotation::Upright => (x, y, CARET_WIDTH, long(height)),
                TextRotation::UpsideDown => (x + width - CARET_WIDTH, y, CARET_WIDTH, long(height)),
            };
            // On whole pixels: a two-pixel bar at a fractional offset is
            // drawn as a soft three-pixel smear.
            let rect = (x.round(), y.round(), width.round(), height.round());
            tiles.push(self.overlays.caret.tile(rect));
        }
        tiles
    }

    /// The selection's lines on `pages`, each as `(page, (left, top,
    /// width, height))` on its page as drawn at scale one: what is drawn
    /// selected, and what an annotation of it covers.
    pub(super) fn selection_spans(&self, pages: Range<usize>) -> Vec<(usize, Bounds)> {
        let (Some(doc), Some((start, end, linewise))) =
            (self.document.as_ref(), self.caret.selection())
        else {
            return Vec::new();
        };
        let mut spans = Vec::new();
        for page in start.page.max(pages.start)..=end.page.min(pages.end.saturating_sub(1)) {
            let Some(text) = doc.read(page) else {
                continue;
            };
            let first = if page == start.page { start.line } else { 0 };
            let last = match page == end.page {
                true => end.line,
                false => text.lines.len().saturating_sub(1),
            };
            for line in first..=last.min(text.lines.len().saturating_sub(1)) {
                let opens = page == start.page && line == start.line;
                let closes = page == end.page && line == end.line;
                let from = if linewise || !opens { 0 } else { start.char };
                let to = if linewise || !closes {
                    usize::MAX
                } else {
                    end.char
                };
                if let Some(rect) = line_bounds(doc, page, line, from, to) {
                    spans.push((page, rect));
                }
            }
        }
        spans
    }

    // --------------------------------------------------------------------
    // Saying where it is
    // --------------------------------------------------------------------
}

// ========================================================================
// Free functions
// ========================================================================

/// Characters `from` through `to` of line `line` of page `page`, as
/// `(left, top, width, height)` on the page as drawn at scale one; ends past
/// the line's last character stop there.
pub(super) fn line_bounds(
    doc: &Document,
    page: usize,
    line: usize,
    from: usize,
    to: usize,
) -> Option<Bounds> {
    let line = doc.read(page)?.lines.get(line)?;
    line.span(from, to)
}
