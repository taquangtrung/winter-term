//! The PDF viewer's tests, over documents made of text alone: the keys'
//! grammar, and what each command does to the view and the cursor.

use winter_model::editor::test_support::{assert_navigates, assert_shows_search};
use winter_model::editor::{
    CommandOutput, Editor, JobReply, JobRequest, Nav, Page, PickPlacement, PromptReply,
};
use winter_model::input::table;
use winter_model::input::{KeyCode, format_key};
use winter_model::modal::EditMode;
use winter_model::paint::{Frame, Point};

use super::annotate::MarkKind;
use super::caret::Pos;
use super::controls::CHOOSE_ZOOM;
use super::forms::{ASK_FIELD, CHOOSE_FIELD};
use super::keys::{COMMON_KEYS, CURSOR_KEYS, NORMAL_KEYS, SENTENCE_TOGGLE, WINDOW_KEYS};
use super::links::LinkTo;
use super::markup::{ASK_NOTE, ASK_TEXT, CHOOSE_COLOR, Marked};
use super::notice::{CaretRefusal, CountOf, PdfNotice, Position, Suggestions, WordCount};
use super::text::PageText;
use super::text::tests::words;
use super::*;

/// A US Letter page, in points.
const LETTER: (f32, f32) = (612.0, 792.0);

/// A pane that fits a letter page's width at scale one, and shows most of
/// one page's height.
const PANE: (f32, f32) = (636.0, 600.0);

/// A viewer over `pages`, each a list of lines set down the page from the
/// top, laid out in [`PANE`].
fn reader(pages: &[&[&str]]) -> PdfEditor {
    let texts = pages
        .iter()
        .map(|lines| {
            let lines = lines
                .iter()
                .enumerate()
                .flat_map(|(row, line)| words(line, 40.0, 60.0 + row as f32 * 14.0, 10.0))
                .collect();
            PageText::new(lines)
        })
        .collect();
    let mut pdf = PdfEditor::opening(None, PathBuf::from("/tmp/paper.pdf"));
    pdf.take_document(Document::of_text(vec![LETTER; pages.len()], texts));
    pdf.set_pane_size(PANE);
    pdf
}

/// The rows and columns [`PANE`] is painted as.
const GRID: (usize, usize) = (30, 60);

/// Paint `pdf` and tell it its pane, as the host does each frame.
fn painted(pdf: &mut PdfEditor) -> Frame {
    let frame = pdf.content(GRID.0, GRID.1, false);
    pdf.set_pane_size(PANE);
    frame
}

/// A viewer over ten pages of the same few lines.
fn long_reader() -> PdfEditor {
    let page: &[&str] = &["first line here", "second line", "third one"];
    reader(&[page; 10])
}

fn press(code: KeyCode) -> Key {
    Key::plain(code)
}

/// Type `keys` as plain presses, and hand back what the last one did.
fn typed(pdf: &mut PdfEditor, keys: &str) -> EditorOutcome {
    let mut last = EditorOutcome::Ignored;
    for key in keys.chars() {
        last = pdf.on_key(&press(KeyCode::Char(key)));
    }
    last
}

fn answer(pdf: &mut PdfEditor, tag: &'static str, pattern: Option<&str>) -> EditorOutcome {
    pdf.on_prompt(PromptReply {
        answer: pattern.map(str::to_string),
        tag,
    })
}

/// What copying `text` comes back as.
fn copied(text: impl Into<String>) -> EditorOutcome {
    EditorOutcome::copied(text.into())
}

fn page_of(pdf: &PdfEditor) -> String {
    pdf.page_label()
}

#[test]
fn test_only_pdf_paths_are_claimed() {
    // The host routes on this, so a miss sends a PDF to the editor, which
    // refuses it as binary.
    assert!(PdfEditor::handles(Path::new("a/paper.pdf")));
    assert!(PdfEditor::handles(Path::new("a/PAPER.PDF")));
    assert!(!PdfEditor::handles(Path::new("a/paper.pdf.gz")));
    assert!(!PdfEditor::handles(Path::new("a/paper")));
}

/// Where the view lands, once the glide on its way there has finished.
fn landed(pdf: &mut PdfEditor) -> f32 {
    pdf.step_glide(Instant::now() + GLIDE);
    pdf.scroll.1
}

#[test]
fn test_a_tab_s_view_comes_back_where_it_was_after_another_tab_moved_on() {
    // Two tabs on one document: the window keeps each one's view while the
    // other's is loaded.
    let mut pdf = long_reader();
    painted(&mut pdf);
    let start = landed(&mut pdf);
    let first = pdf.save_view().expect("a view to keep");
    typed(&mut pdf, "G");
    assert_ne!(landed(&mut pdf), start, "the other tab went to the end");
    pdf.restore_view(first);
    assert_eq!(landed(&mut pdf), start, "and this one is where it was");
}

#[test]
fn test_the_reader_navigates_to_the_first_and_last_page_and_by_screens() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    let start = landed(&mut pdf);
    typed(&mut pdf, "G");
    let end = landed(&mut pdf);
    typed(&mut pdf, "gg");
    pdf.navigate(Nav::Bottom);
    assert_eq!(landed(&mut pdf), end, "where `G` goes");
    pdf.navigate(Nav::Top);
    assert_eq!(landed(&mut pdf), start, "where `gg` goes");
    assert_navigates(&mut pdf, |pdf| landed(pdf) as usize);
}

#[test]
fn test_a_count_multiplies_the_motion_it_precedes_and_is_spent_by_it() {
    let mut pdf = long_reader();
    typed(&mut pdf, "3j");
    assert_eq!(
        landed(&mut pdf),
        3.0 * LINE_PX,
        "three lines, not line three"
    );
    typed(&mut pdf, "j");
    assert_eq!(landed(&mut pdf), 4.0 * LINE_PX, "the next motion runs once");
}

#[test]
fn test_a_leading_zero_is_a_key_and_not_a_count() {
    let mut pdf = long_reader();
    pdf.on_key(&press(KeyCode::Char('0')));
    assert_eq!(pdf.pending.count, None);
    typed(&mut pdf, "10j");
    assert_eq!(landed(&mut pdf), 10.0 * LINE_PX);
}

#[test]
fn test_g_reads_its_count_as_a_page_and_not_a_repeat() {
    let mut pdf = long_reader();
    typed(&mut pdf, "7gg");
    assert_eq!(page_of(&pdf), "Page 7 / 10");
    typed(&mut pdf, "gg");
    assert_eq!(page_of(&pdf), "Page 1 / 10");
    typed(&mut pdf, "5G");
    assert_eq!(page_of(&pdf), "Page 5 / 10");
    typed(&mut pdf, "G");
    assert_eq!(page_of(&pdf), "Page 10 / 10", "a bare G is the end");
}

#[test]
fn test_a_prefix_owns_the_key_after_it() {
    // The `b` of `zb` is not a screen back.
    let mut pdf = long_reader();
    typed(&mut pdf, "3G");
    let page = pdf.column().expect("laid out").pages[2];
    typed(&mut pdf, "zb");
    assert_eq!(
        pdf.scroll.1,
        page.y - (PANE.1 - page.height - layout::GAP),
        "the page's foot at the pane's"
    );
    typed(&mut pdf, "zt");
    assert_eq!(
        pdf.scroll.1,
        page.y - layout::GAP,
        "and its head at the top"
    );
}

#[test]
fn test_an_unfinished_prefix_is_abandoned_rather_than_left_pending() {
    let mut pdf = long_reader();
    typed(&mut pdf, "zx");
    assert_eq!(pdf.pending, Pending::default());
    typed(&mut pdf, "j");
    assert_eq!(landed(&mut pdf), LINE_PX);
}

#[test]
fn test_escape_abandons_a_half_typed_command() {
    let mut pdf = long_reader();
    typed(&mut pdf, "12");
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.pending, Pending::default());
    typed(&mut pdf, "j");
    assert_eq!(landed(&mut pdf), LINE_PX);
}

#[test]
fn test_the_half_and_full_screen_scrolls_differ() {
    let mut pdf = long_reader();
    pdf.on_key(&Key::with_ctrl(KeyCode::Char('d')));
    assert_eq!(landed(&mut pdf), PANE.1 * 0.5);
    pdf.on_key(&Key::with_ctrl(KeyCode::Char('f')));
    assert_eq!(landed(&mut pdf), PANE.1 * 1.4);
}

#[test]
fn test_shift_space_scrolls_a_screen_back_up() {
    let mut pdf = long_reader();
    pdf.on_key(&press(KeyCode::Space));
    pdf.on_key(&press(KeyCode::Space));
    let down = landed(&mut pdf);
    let shift_space = Key {
        shift: true,
        ..press(KeyCode::Space)
    };
    pdf.on_key(&shift_space);
    assert!(landed(&mut pdf) < down, "S-SPC scrolls up");
}

#[test]
fn test_every_reading_key_moves_the_document() {
    for code in [
        KeyCode::Space,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::Left,
        KeyCode::Right,
    ] {
        let mut pdf = long_reader();
        assert_eq!(
            pdf.on_key(&press(code)),
            EditorOutcome::Consumed,
            "{code:?} must move the document"
        );
    }
}

#[test]
fn test_i_puts_a_cursor_in_the_text_and_escape_takes_it_out() {
    let mut pdf = long_reader();
    assert_eq!(pdf.status().mode, None, "scrolling is no mode");
    typed(&mut pdf, "i");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 0, 0)),
        "the first line in view"
    );
    assert_eq!(pdf.status().mode, Some(EditMode::Normal));
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.caret.pos, None);
}

#[test]
fn test_the_same_key_means_different_things_in_the_two_modes() {
    // `b` is a screen back with no cursor and a word back with one.
    let mut pdf = long_reader();
    typed(&mut pdf, "3j");
    typed(&mut pdf, "b");
    assert_eq!(pdf.scroll.1, 0.0, "a screen back, as far as the top");
    typed(&mut pdf, "i$");
    typed(&mut pdf, "b");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 11)), "back to `here`");
}

#[test]
fn test_a_count_reaches_a_cursor_motion() {
    let mut pdf = long_reader();
    typed(&mut pdf, "i3w");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 1, 0)),
        "two words on, then the next line"
    );
}

#[test]
fn test_yank_composes_with_the_motion_that_follows_it() {
    let mut pdf = long_reader();
    typed(&mut pdf, "i");
    assert_eq!(typed(&mut pdf, "yw"), copied("first ".to_string()));
    assert_eq!(typed(&mut pdf, "2ye"), copied("first line".to_string()));
    assert_eq!(typed(&mut pdf, "y$"), copied("first line here".to_string()));
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 0, 0)),
        "a yank leaves the cursor"
    );
}

#[test]
fn test_yank_doubled_takes_whole_lines() {
    let mut pdf = long_reader();
    typed(&mut pdf, "iw");
    assert_eq!(
        typed(&mut pdf, "yy"),
        copied("first line here".to_string()),
        "the whole line, however far in the cursor is"
    );
    assert_eq!(
        typed(&mut pdf, "2yy"),
        copied("first line here\nsecond line".to_string())
    );
    assert_eq!(
        typed(&mut pdf, "Y"),
        copied("line here".to_string()),
        "Y yanks from cursor to line end"
    );
}

#[test]
fn test_find_waits_for_its_character_and_composes_with_yank() {
    let mut pdf = long_reader();
    typed(&mut pdf, "i");
    typed(&mut pdf, "f");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 0, 0)),
        "f alone is not a motion"
    );
    typed(&mut pdf, "l");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 6)));
    assert_eq!(
        typed(&mut pdf, "yth"),
        copied("line ".to_string()),
        "up to the h and not over it"
    );
}

#[test]
fn test_semicolon_and_comma_repeat_the_last_find_either_way() {
    let mut pdf = long_reader();
    typed(&mut pdf, "ifi");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 1)));
    typed(&mut pdf, ";");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 7)));
    typed(&mut pdf, ",");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 1)));
}

#[test]
fn test_a_search_asks_the_host_and_lands_on_the_match() {
    let mut pdf = long_reader();
    let asked = pdf.on_key(&press(KeyCode::Char('/')));
    let EditorOutcome::Prompt(request) = asked else {
        panic!("`/` asks what to look for, got {asked:?}");
    };
    assert_eq!(request.label, "/");
    assert_eq!(request.tag, ASK_SEARCH);
    answer(&mut pdf, ASK_SEARCH, Some("third"));
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 2, 0)),
        "a search leaves a cursor"
    );
    let report = pdf.shown_search().expect("the host shows the query");
    assert_eq!((report.query.as_str(), report.reverse), ("third", false));
    assert_eq!(
        (report.index, report.total),
        (1, 10),
        "the first of the ten the document holds, one a page"
    );
    // `Esc` gives up the cursor and the search with it: the status bar's
    // count goes too (it once stayed, the window keeping a copy).
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.shown_search(), None, "Esc ended the search");
    typed(&mut pdf, "n");
    let again = pdf.shown_search().expect("n shows it again");
    assert_eq!(
        (again.query.as_str(), again.index, again.total),
        ("third", 2, 10)
    );
    assert_shows_search(&mut pdf, "third", |pdf| {
        typed(pdf, "n");
    });
}

#[test]
fn test_a_cancelled_search_puts_the_cursor_back() {
    let mut pdf = long_reader();
    typed(&mut pdf, "ij");
    pdf.on_key(&press(KeyCode::Char('?')));
    pdf.on_prompt_input("first", ASK_SEARCH_BACK);
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(0, 0, 0)),
        "it searches as you type"
    );
    answer(&mut pdf, ASK_SEARCH_BACK, None);
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 1, 0)), "back where it was");
    assert_eq!(pdf.caret.found, None);
    assert!(
        pdf.search.is_none(),
        "and what was typed is not kept for `n`"
    );
}

#[test]
fn test_typing_at_the_prompt_searches_from_where_it_opened() {
    // Each letter searches again from the same place, so a longer query
    // refines the match rather than skipping past it.
    let mut pdf = reader(&[&["the theme then"]]);
    typed(&mut pdf, "i");
    pdf.on_key(&press(KeyCode::Char('/')));
    pdf.on_prompt_input("th", ASK_SEARCH);
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 4)));
    pdf.on_prompt_input("then", ASK_SEARCH);
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 10)));
}

#[test]
fn test_n_needs_a_search_to_repeat_and_then_goes_either_way() {
    let mut pdf = long_reader();
    typed(&mut pdf, "n");
    assert_eq!(
        pdf.notice.take(),
        Some(PdfNotice::Refused(CaretRefusal::NothingSearched)),
        "nothing to repeat yet, and says so"
    );

    pdf.on_key(&press(KeyCode::Char('/')));
    answer(&mut pdf, ASK_SEARCH, Some("line"));
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 6)));
    typed(&mut pdf, "n");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 1, 7)));
    typed(&mut pdf, "2N");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(9, 1, 7)),
        "`N` goes the other way, round the start, and a count multiplies it"
    );
}

#[test]
fn test_a_count_and_an_operator_survive_the_question() {
    // `y2/line` copies up to the second match.
    let mut pdf = long_reader();
    typed(&mut pdf, "iy2");
    pdf.on_key(&press(KeyCode::Char('/')));
    let outcome = answer(&mut pdf, ASK_SEARCH, Some("line"));
    assert_eq!(outcome, copied("first line here\nsecond ".to_string()));
    assert_eq!(pdf.pending, Pending::default(), "and are spent by it");
}

#[test]
fn test_visual_selects_and_yank_takes_what_is_selected() {
    let mut pdf = long_reader();
    typed(&mut pdf, "iv");
    assert_eq!(pdf.status().mode, Some(EditMode::Visual));
    typed(&mut pdf, "e");
    assert_eq!(typed(&mut pdf, "y"), copied("first".to_string()));
    assert_eq!(pdf.caret.visual, Visual::None, "a yank ends the selection");
}

#[test]
fn test_the_same_visual_key_again_drops_the_selection_and_the_other_switches() {
    let mut pdf = long_reader();
    typed(&mut pdf, "iv");
    typed(&mut pdf, "V");
    assert_eq!(pdf.caret.visual, Visual::Line, "V switches the kind");
    typed(&mut pdf, "V");
    assert_eq!(pdf.caret.visual, Visual::None);
}

#[test]
fn test_escape_steps_back_one_thing_at_a_time() {
    let mut pdf = long_reader();
    typed(&mut pdf, "iv12");
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.pending, Pending::default(), "the count goes first");
    assert_eq!(pdf.caret.visual, Visual::Char, "the selection survives it");
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.caret.visual, Visual::None);
    assert!(pdf.caret.pos.is_some(), "the cursor survives it");
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.caret.pos, None);
}

#[test]
fn test_the_prefixes_mean_the_cursor_once_there_is_one() {
    let mut pdf = long_reader();
    typed(&mut pdf, "iG");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(9, 2, 8)),
        "the end of the text"
    );
    typed(&mut pdf, "gg");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 0, 0)));
    typed(&mut pdf, "6gg");
    assert_eq!(
        pdf.caret.pos,
        Some(Pos::new(5, 0, 0)),
        "page six's first line"
    );
}

#[test]
fn test_the_window_keys_still_work_with_a_cursor_in_the_text() {
    let mut pdf = long_reader();
    typed(&mut pdf, "i]");
    assert_eq!(page_of(&pdf), "Page 2 / 10");
    pdf.on_key(&Key::with_ctrl(KeyCode::Char('d')));
    assert!(pdf.caret.pos.is_some(), "and leave the cursor where it is");
}

#[test]
fn test_zoom_in_and_fit_width_are_told_apart() {
    let mut pdf = long_reader();
    typed(&mut pdf, "+");
    assert!(pdf.scale() > 1.0);
    typed(&mut pdf, "=");
    assert_eq!(pdf.scale(), 1.0, "fitted to the width again");
}

#[test]
fn test_a_page_wider_than_the_pane_scrolls_across_from_its_bottom_bar() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    assert_eq!(pdf.scroll_position_across(), None, "fitted to the width");
    typed(&mut pdf, "+");
    painted(&mut pdf);
    let across = pdf.scroll_position_across().expect("wider than the pane");
    assert_eq!(across.visible, PANE.0 as usize);
    assert!(across.total > across.visible);
    pdf.scroll_across_to(0);
    assert_eq!(pdf.scroll_position_across().map(|at| at.offset), Some(0));
    pdf.scroll_across_to(usize::MAX / 2);
    let end = pdf.scroll_position_across().expect("still wider");
    assert_eq!(
        end.offset,
        end.total - end.visible,
        "stops at the right edge"
    );
}

#[test]
fn test_p_fits_the_page_and_t_fits_the_text_s_width_from_its_left() {
    let mut pdf = long_reader();
    typed(&mut pdf, "P");
    assert_eq!(pdf.zoom, Zoom::FitPage);
    assert!(pdf.scale() < 1.0, "a letter page is taller than the pane");
    typed(&mut pdf, "T");
    assert_eq!(pdf.zoom, Zoom::FitContent);
    let (left, _, width, _) = pdf.text_box.expect("measured");
    assert!(pdf.scale() > 1.0, "the text is narrower than the page");
    let column = pdf.column().expect("laid out");
    let text_left = column.pages[0].origin().0 + left * pdf.scale() - pdf.scroll.0;
    assert_eq!(text_left.round(), layout::GAP, "the margin is off the side");
    assert!((width * pdf.scale() - (PANE.0 - 2.0 * layout::GAP)).abs() < 1.0);
}

#[test]
fn test_c_crops_the_pages_to_their_text_and_back_keeping_the_page_read() {
    let mut pdf = long_reader();
    typed(&mut pdf, "5gg");
    let whole = pdf.column().expect("laid out").pages[0];
    typed(&mut pdf, "C");
    let (_, _, width, height) = pdf.crop().expect("cropped");
    assert!(
        width < LETTER.0 && height < LETTER.1,
        "the margins are cut off"
    );
    let cut = pdf.column().expect("laid out").pages[0];
    assert_eq!(
        (cut.width, cut.height),
        (width * pdf.scale(), height * pdf.scale())
    );
    assert!(
        pdf.scale() > 1.0,
        "fitted to the width, what is left is drawn larger"
    );
    assert_eq!(page_of(&pdf), "Page 5 / 10", "the page read stays in view");
    typed(&mut pdf, "C");
    assert!(pdf.crop().is_none());
    assert_eq!(pdf.column().expect("laid out").pages[0], whole);
    assert_eq!(page_of(&pdf), "Page 5 / 10");
}

#[test]
fn test_e_centers_a_page_wider_than_the_pane() {
    let mut pdf = long_reader();
    typed(&mut pdf, "++");
    typed(&mut pdf, "E");
    let column = pdf.column().expect("laid out");
    assert_eq!(pdf.scroll.0, (column.width - PANE.0) / 2.0);
}

#[test]
fn test_an_unbound_key_falls_through_to_the_host() {
    // The chords that switch panes and tabs have to survive a document.
    let mut pdf = long_reader();
    assert_eq!(typed(&mut pdf, "Z"), EditorOutcome::Ignored);
    assert_eq!(
        pdf.on_key(&Key::with_alt(KeyCode::Char('h'))),
        EditorOutcome::Ignored
    );
}

#[test]
fn test_a_pending_prefix_offers_its_own_key_hints() {
    let mut pdf = long_reader();
    assert!(pdf.hint().is_none(), "nothing is pending yet");
    typed(&mut pdf, "z");
    let hint = pdf.hint().expect("z is waiting for its second key");
    let keys: Vec<String> = hint.items.into_iter().map(|(key, _)| key).collect();
    assert_eq!(keys, vec!["t", "z", "b", "g"]);
}

#[test]
fn test_the_status_stays_quiet_until_the_document_has_opened() {
    let pdf = PdfEditor::opening(None, PathBuf::from("/tmp/paper.pdf"));
    assert!(pdf.status().segments.is_empty(), "nothing is known yet");
}

#[test]
fn test_the_status_bar_says_where_the_reader_is_and_what_is_selecting() {
    let mut pdf = long_reader();
    assert_eq!(pdf.status().segments, ["Page 1 / 10"]);
    typed(&mut pdf, "ijV2");
    let status = pdf.status();
    assert_eq!(status.mode, Some(EditMode::Visual));
    assert_eq!(status.segments, ["Page 1 / 10", "Line 2", "2"]);
}

#[test]
fn test_asking_where_you_are_names_the_file_page_and_progress() {
    let mut pdf = long_reader();
    pdf.on_key(&Key::with_ctrl(KeyCode::Char('g')));
    assert_eq!(
        pdf.notice.take(),
        Some(PdfNotice::Position(Position {
            file: "paper.pdf".to_string(),
            page: 0,
            pages: 10,
            percent: 0,
        }))
    );
}

#[test]
fn test_g_c_g_counts_the_words_selected_or_with_none_the_document_s() {
    let mut pdf = long_reader();
    let count = |pdf: &mut PdfEditor| {
        typed(pdf, "g");
        pdf.on_key(&Key::with_ctrl(KeyCode::Char('g')));
        pdf.notice.take()
    };
    let words = |words, rest| Some(PdfNotice::Counted(WordCount { rest, words }));
    // Ten pages of "first line here", "second line", "third one".
    assert_eq!(count(&mut pdf), words(70, CountOf::Pages(10)));
    // The first word, `first`, selected.
    typed(&mut pdf, "ive");
    assert_eq!(count(&mut pdf), words(1, CountOf::Characters(5)));
}

#[test]
fn test_the_window_s_sentence_highlight_tints_each_sentence_in_view_and_takes_them_off() {
    let mut pdf = reader(&[&["One here. Two runs", "on over a line."]]);
    let tint = Key {
        alt: true,
        shift: true,
        ..press(KeyCode::Char('s'))
    };
    let column = pdf.column().expect("laid out");
    assert!(pdf.sentence_tiles(&column).is_empty(), "none until asked");
    // `M-S-s` asks the window, whose one toggle tints every pane's sentences.
    assert_eq!(
        pdf.on_key(&tint),
        EditorOutcome::RunActionHere(SENTENCE_TOGGLE.to_string())
    );
    pdf.set_sentence_wash(true);
    // One tint for the first sentence, one each for the two lines the
    // second covers, in the next color.
    let tiles = pdf.sentence_tiles(&column);
    assert_eq!(tiles.len(), 3);
    assert_ne!(tiles[0].key, tiles[1].key);
    assert_eq!(tiles[1].key, tiles[2].key);
    pdf.set_sentence_wash(false);
    assert!(pdf.sentence_tiles(&column).is_empty());
}

#[test]
fn test_v_shows_the_pages_small_down_the_left_and_a_click_on_one_goes_there() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    let whole = pdf.pane.0;
    typed(&mut pdf, "V");
    painted(&mut pdf);
    let strip = pdf.thumbs_width();
    assert!(strip >= THUMB_MIN_WIDTH);
    assert_eq!(
        pdf.pane.0,
        whole - strip,
        "the pages are laid out right of it"
    );
    // A thumbnail for each page in the strip, and the frame's four sides
    // round the one being read.
    let (column, scroll) = pdf.thumbs_column().expect("laid out");
    let shown = column.visible(scroll, pdf.pane.1).len();
    assert_eq!(pdf.thumb_tiles().len(), shown + 4);
    // The cell over the middle of page two's thumbnail.
    let rect = column.pages[1];
    let row = (rect.y + rect.height / 2.0 - scroll) / pdf.cell.1;
    let at = Point {
        col: 1,
        drag: false,
        row: row as usize,
    };
    assert_eq!(pdf.on_mouse(at), EditorOutcome::Consumed);
    assert_eq!(page_of(&pdf), "Page 2 / 10");
    typed(&mut pdf, "V");
    painted(&mut pdf);
    assert_eq!(pdf.pane.0, whole);
    assert!(pdf.thumb_tiles().is_empty());
}

/// Ctrl, Alt, and `c`.
fn ctrl_alt(c: char) -> Key {
    Key {
        alt: true,
        ctrl: true,
        ..press(KeyCode::Char(c))
    }
}

#[test]
fn test_misspelled_words_are_underlined_and_stepped_through_round_the_end() {
    let mut pdf = reader(&[&["We recieve the letter."], &["And teh reply."]]);
    painted(&mut pdf);
    let column = pdf.column().expect("laid out");
    assert!(pdf.spelling_tiles(&column).is_empty(), "none until asked");
    pdf.on_key(&Key {
        alt: true,
        shift: true,
        ..press(KeyCode::Char('i'))
    });
    painted(&mut pdf);
    assert!(
        !pdf.spelling_tiles(&column).is_empty(),
        "the first page's in view"
    );
    // The word stepped to, and the spellings offered for it.
    let said = |pdf: &mut PdfEditor| match pdf.notice.take() {
        Some(PdfNotice::Suggestions(Suggestions { offered, word })) => (word, offered),
        other => panic!("expected suggestions, got {other:?}"),
    };
    pdf.on_key(&ctrl_alt('n'));
    let (word, offered) = said(&mut pdf);
    assert_eq!(word, "recieve");
    assert!(
        offered.iter().any(|spelling| spelling == "receive"),
        "{offered:?}"
    );
    assert_eq!(
        pdf.mark.map(|mark| mark.page),
        Some(0),
        "marked where it is"
    );
    pdf.on_key(&ctrl_alt('n'));
    assert_eq!(said(&mut pdf).0, "teh");
    assert_eq!(page_of(&pdf), "Page 2 / 2", "brought into view");
    pdf.on_key(&ctrl_alt('n'));
    assert_eq!(said(&mut pdf).0, "recieve", "round past the end");
    pdf.on_key(&ctrl_alt('p'));
    assert_eq!(said(&mut pdf).0, "teh", "and back");
}

#[test]
fn test_the_palette_lists_the_viewer_s_commands_and_each_runs() {
    use super::keys::{COMMON_PALETTE, VIEW_PALETTE};
    use winter_model::editor::test_support::assert_palette_commands_run;
    assert_eq!(
        table::unknown_ids(&COMMON_KEYS, &COMMON_PALETTE),
        Vec::<&str>::new()
    );
    assert_eq!(
        table::unknown_ids(&WINDOW_KEYS, &VIEW_PALETTE),
        Vec::<&str>::new()
    );
    assert_eq!(
        long_reader().palette_commands().len(),
        COMMON_PALETTE.len() + VIEW_PALETTE.len()
    );
    assert_palette_commands_run(long_reader);
}

#[test]
fn test_every_key_of_the_viewer_is_spelled_right() {
    for keys in [&COMMON_KEYS, &NORMAL_KEYS, &WINDOW_KEYS, &CURSOR_KEYS] {
        assert_eq!(table::invalid_specs(keys), Vec::<&str>::new());
    }
}

#[test]
fn test_a_restart_brings_the_document_back_at_the_page_it_was_on() {
    let mut pdf = long_reader();
    typed(&mut pdf, "7G");
    let saved = pdf.snapshot().expect("a PDF is saved with the session");
    assert_eq!(saved.path, PathBuf::from("/tmp/paper.pdf"));
    assert_eq!(saved.line, Some(7));

    let mut back = PdfEditor {
        resume_page: saved.line,
        ..PdfEditor::opening(None, saved.path)
    };
    assert_eq!(
        back.snapshot().and_then(|at| at.line),
        Some(7),
        "saved again before it opens, it keeps the page"
    );
    back.set_pane_size(PANE);
    let page: &[&str] = &["text"];
    back.take_document(Document::of_text(
        vec![LETTER; 10],
        vec![PageText::new(words(page[0], 40.0, 60.0, 10.0).into_iter().collect()); 10],
    ));
    assert_eq!(page_of(&back), "Page 7 / 10");
}

#[test]
fn test_a_click_puts_no_cursor_down_but_a_drag_selects() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    // Cells are 10.6 pixels across and 20 down in this pane, the pages at
    // its top. The page stands a gap in from its
    // edges, its first line's letters 5 points each from 40 points in, on a
    // baseline 60 points down.
    let cell = |col: usize, row: usize, drag: bool| Point { col, drag, row };
    pdf.on_mouse(cell(5, 3, false));
    assert_eq!(
        pdf.caret.shown(),
        None,
        "the cursor is only asked for with i"
    );
    assert_eq!(pdf.mode(), Mode::Normal);
    let EditorOutcome::Copy { notice, text } = pdf.on_mouse(cell(7, 3, true)) else {
        panic!("a drag copies what it selects");
    };
    assert_eq!(
        (notice.as_str(), text.as_str()),
        ("Copied 5 characters", "irst ")
    );
    assert_eq!(pdf.caret.visual, Visual::Char, "and leaves it selected");
    assert_eq!(pdf.caret.shown(), None, "still with no cursor drawn");
    let dragged_to = pdf.caret.pos;
    typed(&mut pdf, "i");
    assert_eq!(
        pdf.caret.shown(),
        dragged_to,
        "i starts it where the drag ended"
    );
    pdf.on_mouse(cell(5, 3, false));
    assert_eq!(
        pdf.caret.shown(),
        Some(Pos::new(0, 0, 1)),
        "with the cursor on, a click moves it"
    );
}

#[test]
fn test_the_cursor_and_what_is_selected_are_drawn_over_the_page() {
    let mut pdf = long_reader();
    let blank = pdf.tiles().len();
    typed(&mut pdf, "ive");
    let tiles = pdf.tiles();
    assert_eq!(tiles.len(), blank + 2, "the selection and the cursor's bar");
    let bar = tiles.last().expect("the bar is drawn last, over the rest");
    assert_eq!(bar.width, CARET_WIDTH);
}

/// The header's summary and controls as the window draws them, each set
/// off by a space.
fn bar_text(pdf: &PdfEditor) -> String {
    let header = pdf.header();
    let texts: Vec<&str> = header.trailing().map(|part| part.text.as_str()).collect();
    texts.join(" ")
}

/// A press on the header part saying `label`, or showing the codicon
/// `label`, as the window reports one.
fn click_bar(pdf: &mut PdfEditor, label: &'static str) -> EditorOutcome {
    let icon = winter_model::paint::IconKind::Symbol { name: label };
    let action = pdf
        .header()
        .trailing()
        .find(|part| part.text.contains(label) || part.icon.as_ref() == Some(&icon))
        .and_then(|part| part.action)
        .unwrap_or_else(|| panic!("a button saying {label}"));
    pdf.on_header_part(action)
}

/// [`long_reader`] with an outline of three sections, the second with two
/// under it, painted once.
fn outlined_reader() -> PdfEditor {
    use outline_list::tests::entry;
    let mut pdf = long_reader();
    let doc = pdf.document.take().expect("the document");
    pdf.take_document(doc.with_outline(vec![
        entry(0, "One", 0, 0.0),
        entry(0, "Two", 3, 0.0),
        entry(1, "Two A", 4, 0.0),
        entry(1, "Two B", 5, 0.0),
        entry(0, "Three", 8, 0.0),
    ]));
    painted(&mut pdf);
    pdf
}

#[test]
fn test_the_header_names_the_file_and_the_pages_take_the_whole_pane() {
    let mut pdf = long_reader();
    let frame = painted(&mut pdf);
    assert!(frame.rows.is_empty(), "no row is left blank for a bar");
    assert_eq!(pdf.header_rows(), 0);
    let header = pdf.header();
    let file = header.path().last().expect("the file's part");
    assert_eq!(
        Some(file.name.as_str()),
        pdf.path.file_name().and_then(|name| name.to_str())
    );
    assert!(bar_text(&pdf).contains("1 / 10"), "{}", bar_text(&pdf));
    assert!(bar_text(&pdf).contains("No outline"));
    let first = &pdf.tiles()[0];
    assert_eq!(first.y, layout::GAP, "a gap over the first page");
}

#[test]
fn test_the_page_buttons_step_and_the_zoom_buttons_zoom() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    click_bar(&mut pdf, "chevron-right");
    assert_eq!(page_of(&pdf), "Page 2 / 10");
    click_bar(&mut pdf, "chevron-left");
    assert_eq!(page_of(&pdf), "Page 1 / 10");
    let before = pdf.scale();
    click_bar(&mut pdf, "zoom-out");
    assert!((pdf.scale() - before / ZOOM_STEP).abs() < 1e-4);
    painted(&mut pdf);
    click_bar(&mut pdf, "zoom-in");
    assert!((pdf.scale() - before).abs() < 1e-4);
}

#[test]
fn test_the_zoom_level_opens_a_menu_of_fits_and_percentages_under_it() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    let EditorOutcome::Pick(menu) = click_bar(&mut pdf, "%") else {
        panic!("the zoom level opens its menu");
    };
    assert_eq!(menu.placement, PickPlacement::HeaderPart, "hung under it");
    assert_eq!(menu.tag, CHOOSE_ZOOM);
    for choice in [
        "Fit Width",
        "Fit Height",
        "Fit Page",
        "100%",
        "200%",
        "Other…",
    ] {
        assert!(menu.items.iter().any(|item| item == choice), "{choice}");
    }
    answer(&mut pdf, CHOOSE_ZOOM, Some("200%"));
    assert_eq!(pdf.zoom, Zoom::Scale(2.0));
    answer(&mut pdf, CHOOSE_ZOOM, Some("Fit Page"));
    assert_eq!(pdf.zoom, Zoom::FitPage);
    answer(&mut pdf, CHOOSE_ZOOM, None);
    assert_eq!(pdf.zoom, Zoom::FitPage, "closed without a choice");
}

#[test]
fn test_the_zoom_asks_for_a_percentage_or_a_fit() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    click_bar(&mut pdf, "%");
    let EditorOutcome::Prompt(ask) = answer(&mut pdf, CHOOSE_ZOOM, Some("Other…")) else {
        panic!("the menu's last choice asks");
    };
    assert_eq!(ask.tag, ASK_ZOOM);
    answer(&mut pdf, ASK_ZOOM, Some("150%"));
    assert_eq!(pdf.zoom, Zoom::Scale(1.5));
    answer(&mut pdf, ASK_ZOOM, Some("p"));
    assert_eq!(pdf.zoom, Zoom::FitPage);
    assert!(
        pdf.scale() < layout::fit_width(&[LETTER], pdf.pane.0),
        "the height binds"
    );
    answer(&mut pdf, ASK_ZOOM, Some("height"));
    assert_eq!(pdf.zoom, Zoom::FitHeight);
    answer(&mut pdf, ASK_ZOOM, Some("huge"));
    assert_eq!(
        pdf.zoom,
        Zoom::FitHeight,
        "what reads as no zoom changes none"
    );
}

#[test]
fn test_colon_asks_for_a_page_and_goes_there() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    let EditorOutcome::Prompt(ask) = typed(&mut pdf, ":") else {
        panic!("the page is asked for");
    };
    assert_eq!((ask.tag, ask.initial.as_str()), (ASK_PAGE, "1"));
    answer(&mut pdf, ASK_PAGE, Some("5"));
    assert_eq!(page_of(&pdf), "Page 5 / 10");
    answer(&mut pdf, ASK_PAGE, Some("five"));
    assert_eq!(page_of(&pdf), "Page 5 / 10", "no page, no jump");
}

#[test]
fn test_the_header_names_the_section_being_read() {
    let mut pdf = outlined_reader();
    assert!(bar_text(&pdf).contains("One"), "{}", bar_text(&pdf));
    typed(&mut pdf, "5gg");
    painted(&mut pdf);
    assert!(bar_text(&pdf).contains("Two A"), "{}", bar_text(&pdf));
}

#[test]
fn test_a_header_button_s_tooltip_names_its_key_and_the_outline_its_section() {
    let pdf = outlined_reader();
    let header = pdf.header();
    let tip = |button: header::Button| header.tooltip(button.id()).expect("a tooltip");
    assert_eq!(tip(header::Button::NextPage), "Next Page (])");
    assert_eq!(
        tip(header::Button::Zoom),
        "Zoom Level",
        "no key shows the level"
    );
    assert_eq!(
        tip(header::Button::Outline),
        "One · Table of Contents (S-o)"
    );
}

#[test]
fn test_the_outline_opens_under_the_header_and_jumps_to_a_section() {
    let mut pdf = outlined_reader();
    typed(&mut pdf, "O");
    painted(&mut pdf);
    let list = pdf
        .popups()
        .drop_list
        .expect("a drop-down under the header");
    assert_eq!(list.rows.len(), 3, "folded to the top level");
    assert_eq!(list.cell.0, 0, "at the top of the pages");
    assert_eq!(
        list.cell.1 + list.cols + OUTLINE_COL,
        GRID.1,
        "at the right, under its button"
    );
    assert_eq!(list.selected, Some(0), "on the section being read");
    // Down to Two, unfolded, into Two A, and there.
    typed(&mut pdf, "jll");
    pdf.on_key(&press(KeyCode::Enter));
    assert!(pdf.outline.is_none(), "a jump closes it");
    assert_eq!(page_of(&pdf), "Page 5 / 10");
}

#[test]
fn test_the_file_s_symbols_are_its_sections_shown_and_kept_or_called_off() {
    use winter_model::editor::{JumpPreview, JumpStep};
    let mut pdf = outlined_reader();
    let targets = pdf.outline_targets().expect("sections");
    let labels: Vec<&str> = targets.iter().map(|target| target.label.as_str()).collect();
    assert_eq!(
        labels,
        ["1  One", "4  Two", "5    Two A", "6    Two B", "9  Three"],
        "each its page, then its title set in by its depth"
    );
    assert_eq!(targets[2].depth, 1);
    typed(&mut pdf, "5gg");
    painted(&mut pdf);
    assert_eq!(pdf.jump_cursor(), Some(2), "on the section being read");
    let preview = |target| {
        JumpStep::Preview(JumpPreview {
            covered: None,
            target,
        })
    };
    pdf.on_jump(preview(4));
    assert_eq!(page_of(&pdf), "Page 9 / 10");
    pdf.on_jump(JumpStep::Cancel);
    assert_eq!(page_of(&pdf), "Page 5 / 10", "back where it began");
    pdf.on_jump(preview(1));
    pdf.on_jump(JumpStep::Confirm(1));
    assert_eq!(page_of(&pdf), "Page 4 / 10");
    pdf.jump(true);
    assert_eq!(
        page_of(&pdf),
        "Page 5 / 10",
        "C-o goes back to where it began"
    );
}

#[test]
fn test_a_click_on_the_section_toggles_the_outline_and_one_on_a_row_jumps() {
    let mut pdf = outlined_reader();
    click_bar(&mut pdf, "One");
    painted(&mut pdf);
    let list = pdf.popups().drop_list.expect("open");
    // The third row of the list is Three.
    pdf.on_mouse(Point {
        col: list.cell.1 + 2,
        drag: false,
        row: list.cell.0 + 2,
    });
    assert_eq!(page_of(&pdf), "Page 9 / 10");
    assert!(pdf.outline.is_none());
}

#[test]
fn test_a_click_on_the_pages_beside_the_outline_closes_it_and_goes_nowhere() {
    let mut pdf = outlined_reader();
    click_bar(&mut pdf, "One");
    painted(&mut pdf);
    let list = pdf.popups().drop_list.expect("open");
    let before = page_of(&pdf);
    // The row of Three, but left of the card.
    pdf.on_mouse(Point {
        col: list.cell.1 - 2,
        drag: false,
        row: list.cell.0 + 2,
    });
    assert!(pdf.outline.is_none());
    assert_eq!(page_of(&pdf), before);
}

#[test]
fn test_escape_closes_the_outline_and_keeps_the_keys_from_the_pages() {
    let mut pdf = outlined_reader();
    typed(&mut pdf, "O");
    typed(&mut pdf, "j");
    assert_eq!(
        pdf.scroll.1, 0.0,
        "j moved the outline's cursor, not the page"
    );
    pdf.on_key(&press(KeyCode::Escape));
    assert!(pdf.outline.is_none());
}

#[test]
fn test_inverting_draws_the_pages_again_inverted() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    let generation = pdf.generation;
    click_bar(&mut pdf, "color-mode");
    assert!(pdf.inverted);
    assert_eq!(pdf.generation, generation + 1, "drawn again");
    assert_eq!(
        pdf.tiles()[0].key,
        pdf.overlays.blank_inverted.key,
        "a page not drawn yet is dark"
    );
    typed(&mut pdf, "I");
    assert!(!pdf.inverted);
}

/// The labels of `pdf`'s menu, separators left out.
fn menu_labels(pdf: &PdfEditor) -> Vec<String> {
    pdf.context_items()
        .into_iter()
        .filter(|item| !item.is_separator())
        .map(|item| item.label)
        .collect()
}

#[test]
fn test_the_menu_offers_copy_only_over_a_selection_and_a_right_click_keeps_it() {
    let mut pdf = long_reader();
    painted(&mut pdf);
    assert_eq!(
        menu_labels(&pdf),
        [
            "Find",
            "Go to Page",
            "Zoom In",
            "Zoom Out",
            "Fit Width",
            "Invert Colors",
            "Show Links"
        ],
        "no outline to open, nothing to copy"
    );
    typed(&mut pdf, "ive");
    pdf.on_context_mouse(Point {
        col: 40,
        drag: false,
        row: 20,
    });
    assert!(
        pdf.caret.selection().is_some(),
        "the right-click moved nothing"
    );
    let items = pdf.context_items();
    assert_eq!(items[0].label, "Copy");
    assert!(items[1].is_separator());
    let mut last = EditorOutcome::Ignored;
    for key in items[0].keys() {
        last = pdf.on_key(key);
    }
    assert_eq!(last, copied("first"));
}

#[test]
fn test_the_menu_opens_the_outline_when_there_is_one() {
    let mut pdf = outlined_reader();
    assert!(menu_labels(&pdf).contains(&"Outline".to_string()));
    let item = pdf
        .context_items()
        .into_iter()
        .find(|item| item.label == "Outline")
        .unwrap();
    pdf.on_key(&item.keys()[0]);
    assert!(pdf.outline.is_some());
}

#[test]
fn test_every_pdf_menu_entry_is_a_key_the_viewer_answers() {
    let pdf = outlined_reader();
    for item in pdf
        .context_items()
        .into_iter()
        .filter(|item| !item.is_separator())
    {
        let mut probe = outlined_reader();
        assert_ne!(
            probe.on_key(&item.keys()[0]),
            EditorOutcome::Ignored,
            "{}",
            item.label
        );
    }
}

/// What `synctex edit` says when it names `input` at `line`.
fn synctex_said(input: &str, line: usize) -> JobReply {
    JobReply::Command(CommandOutput {
        id: 0,
        code: Some(0),
        stderr: String::new(),
        stdout: format!("SyncTeX result begin\nInput:{input}\nLine:{line}\nColumn:-1\n"),
        tag: winter_synctex::TAG_EDIT,
    })
}

#[test]
fn test_synctex_backward_narrows_the_line_by_the_text_around_the_cursor() {
    let mut pdf = reader(&[&["We prove the theorem here", "second line"]]);
    // A cursor on "prove", then back to the source from there.
    let EditorOutcome::Job(JobRequest::Command(request)) = typed(&mut pdf, "iwS") else {
        panic!("S runs synctex");
    };
    assert_eq!(request.tag, winter_synctex::TAG_EDIT);
    assert!(request.args[2].starts_with("1:") && request.args[2].ends_with(":/tmp/paper.pdf"));

    // SyncTeX names the paragraph's start; the text is three lines down.
    let read = pdf.on_job(synctex_said("/tmp/./paper.tex", 2));
    let source = PathBuf::from("/tmp/paper.tex");
    assert_eq!(
        read,
        EditorOutcome::Job(JobRequest::ReadFiles(vec![source.clone()]))
    );
    let content = "\\begin{document}\n\\section{A}\nIntro.\n\nWe prove the theorem here\n";
    assert_eq!(
        pdf.on_job(JobReply::Files(vec![(source.clone(), content.to_string())])),
        EditorOutcome::OpenBeside(OpenTarget::at_line(source, 5))
    );
}

#[test]
fn test_s_labels_each_line_in_view_and_a_label_goes_back_from_its_start() {
    let mut pdf = reader(&[&["We prove the theorem here", "second line"]]);
    painted(&mut pdf);
    typed(&mut pdf, "s");
    let hints = pdf.hints.as_ref().expect("labels up");
    assert_eq!(hints.links.len(), 2, "one a line");
    let second = Pos {
        char: 0,
        line: 1,
        page: 0,
    };
    let (spot, _) = pdf.spot_and_context(second).expect("text there");
    let EditorOutcome::Job(JobRequest::Command(request)) = typed(&mut pdf, "s") else {
        panic!("a label runs synctex");
    };
    assert_eq!(request.tag, winter_synctex::TAG_EDIT);
    assert_eq!(
        request.args,
        winter_synctex::edit_request(&pdf.path, spot).args
    );
    assert!(pdf.hints.is_none());
}

#[test]
fn test_synctex_backward_looks_in_the_files_included_near_its_line() {
    // SyncTeX names the `\input` line; the text is in the file it brings in.
    let mut pdf = reader(&[&["We prove the theorem here"]]);
    typed(&mut pdf, "iS");
    pdf.on_job(synctex_said("/tmp/paper.tex", 2));
    let main = "\\begin{document}\n\\input{body}\n\\end{document}\n";
    let includes = pdf.on_job(JobReply::Files(vec![(
        PathBuf::from("/tmp/paper.tex"),
        main.to_string(),
    )]));
    let body = PathBuf::from("/tmp/body.tex");
    assert_eq!(
        includes,
        EditorOutcome::Job(JobRequest::ReadFiles(vec![
            body.clone(),
            PathBuf::from("/tmp/body"),
        ]))
    );
    assert_eq!(
        pdf.on_job(JobReply::Files(vec![(
            body.clone(),
            "% body\nWe prove the theorem here\n".to_string(),
        )])),
        EditorOutcome::OpenBeside(OpenTarget::at_line(body, 2))
    );
}

#[test]
fn test_a_synctex_mark_waits_for_the_document_then_comes_to_the_reading_line() {
    let page: &[&str] = &["first line here", "second line"];
    let mut pdf = PdfEditor::opening(None, PathBuf::from("/tmp/paper.pdf"));
    let mark = PdfMark {
        height: 10.0,
        left: 40.0,
        page: 3,
        top: 200.0,
        width: 100.0,
    };
    // Shown before the document has opened, it waits for it.
    pdf.show_mark(mark);
    assert_eq!(pdf.mark, None);
    pdf.set_pane_size(PANE);
    let texts = (0..6).map(|_| PageText::new(Vec::new())).collect();
    pdf.take_document(Document::of_text(vec![LETTER; 6], texts));
    assert_eq!(pdf.mark, Some(mark));
    let column = pdf.column().expect("laid out");
    let top = column.pages[3].y + 200.0 * pdf.scale() - pdf.pane.1 * READING_LINE;
    assert!(
        (pdf.scroll.1 - top).abs() < 0.5,
        "{} vs {top}",
        pdf.scroll.1
    );
    assert_eq!(page_of(&pdf), "Page 4 / 6");

    // The next key puts the mark out.
    let mut read = reader(&[page]);
    read.show_mark(PdfMark { page: 0, ..mark });
    assert!(read.mark.is_some());
    typed(&mut read, "j");
    assert_eq!(read.mark, None);
}

/// A PDF of `pages` empty pages, 200 by 100 points, for a viewer to read
/// from disk.
fn pdf_of(pages: usize) -> String {
    let kids: Vec<String> = (0..pages).map(|page| format!("{} 0 R", page + 3)).collect();
    let mut pdf = format!(
        "%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n\
         2 0 obj << /Type /Pages /Kids [{}] /Count {pages} >> endobj\n",
        kids.join(" ")
    );
    for page in 0..pages {
        pdf.push_str(&format!(
            "{} 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] >> endobj\n",
            page + 3
        ));
    }
    pdf.push_str("trailer << /Root 1 0 R >>\n%%EOF\n");
    pdf
}

/// Tick `pdf` until `done` says so, or panic after a while.
fn tick_until(pdf: &mut PdfEditor, what: &str, done: impl Fn(&PdfEditor) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(pdf) {
        assert!(Instant::now() < deadline, "never {what}");
        pdf.on_tick(Instant::now());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn test_a_shown_viewer_at_rest_asks_for_no_tick_and_a_hidden_one_lets_its_watch_go() {
    let mut pdf = long_reader();
    assert_eq!(pdf.next_tick(), None, "not shown, nothing");
    let _ = pdf.on_shown();
    assert!(
        pdf.next_tick().is_some(),
        "shown, it looks at its file once"
    );
    pdf.on_tick(Instant::now());
    assert_eq!(pdf.next_tick(), None, "then only when the file changes");
    pdf.on_hidden();
    assert!(!pdf.disk_watch.is_watching());
}

#[test]
fn test_a_rebuilt_pdf_is_read_again_keeping_the_page_being_read() {
    let path = std::env::temp_dir().join(format!("winter-reload-{}.pdf", std::process::id()));
    fs::write(&path, pdf_of(4)).expect("a scratch PDF");
    let mut pdf = PdfEditor::new(path.clone());
    pdf.set_pane_size(PANE);
    let _ = pdf.on_shown();
    // The Outline view reads the bookmarks again only when told they moved.
    let unread = pdf.outline_revision();
    tick_until(&mut pdf, "opened", |pdf| pdf.document.is_some());
    let first = pdf.outline_revision();
    assert_ne!(first, unread);
    pdf.go_to_page(2);
    let page = page_of(&pdf);

    // The build writes a longer document; the viewer reads it once it holds
    // still, and stays on the page it was on.
    fs::write(&path, pdf_of(6)).expect("rebuilt");
    tick_until(&mut pdf, "read the rebuild", |pdf| pdf.page_count() == 6);
    assert_eq!(page_of(&pdf), page.replace("/ 4", "/ 6"));
    assert_ne!(pdf.outline_revision(), first);

    // A file that will not open keeps the document on screen, and is given
    // up on after a few tries.
    fs::write(&path, "not a pdf at all").expect("broken");
    tick_until(&mut pdf, "gave up", |pdf| pdf.notice.is_some());
    assert_eq!(pdf.page_count(), 6, "the last good document stays");
    assert!(matches!(pdf.notice, Some(PdfNotice::ReloadFailed(_))));
    let _ = fs::remove_file(&path);
}

/// `C-` and the letter `c`.
fn ctrl(c: char) -> Key {
    Key {
        ctrl: true,
        ..press(KeyCode::Char(c))
    }
}

/// A ten-page reader whose first page's first line links to the top of
/// page four, and whose second line links out to a URL.
fn linked_reader() -> PdfEditor {
    let mut pdf = long_reader();
    let doc = pdf.document.take().expect("a document");
    let links = vec![
        Link {
            bounds: (40.0, 50.0, 100.0, 12.0),
            to: LinkTo::Spot(Target { page: 3, y: 0.0 }),
        },
        Link {
            bounds: (40.0, 64.0, 100.0, 12.0),
            to: LinkTo::Uri("https://example.org".to_string()),
        },
    ];
    pdf.take_document(doc.with_links(0, links));
    painted(&mut pdf);
    pdf
}

#[test]
fn test_a_click_on_a_link_follows_it_and_c_o_comes_back() {
    let mut pdf = linked_reader();
    assert_eq!(page_of(&pdf), "Page 1 / 10");
    // The cell over the first line's link.
    let at = Point {
        col: 5,
        drag: false,
        row: 3,
    };
    assert_eq!(pdf.on_mouse(at), EditorOutcome::Consumed);
    assert_eq!(page_of(&pdf), "Page 4 / 10", "followed to page four");
    assert_eq!(pdf.on_key(&ctrl('o')), EditorOutcome::Consumed);
    assert_eq!(page_of(&pdf), "Page 1 / 10", "and back");
    pdf.on_key(&ctrl('i'));
    assert_eq!(page_of(&pdf), "Page 4 / 10", "and forward again");
}

#[test]
fn test_the_page_jumps_are_kept_and_every_back_key_comes_back() {
    let mut pdf = long_reader();
    typed(&mut pdf, "5gg");
    typed(&mut pdf, "G");
    assert_eq!(page_of(&pdf), "Page 10 / 10");
    pdf.on_key(&Key::with_alt(KeyCode::Left));
    assert_eq!(page_of(&pdf), "Page 5 / 10", "back from the last page");
    assert_eq!(pdf.on_side_button(true), EditorOutcome::Consumed);
    assert_eq!(page_of(&pdf), "Page 1 / 10", "the mouse's back button too");
    pdf.on_key(&Key::with_alt(KeyCode::Right));
    assert_eq!(page_of(&pdf), "Page 5 / 10");
    pdf.on_side_button(false);
    assert_eq!(page_of(&pdf), "Page 10 / 10", "and forward to the last");
}

#[test]
fn test_a_jump_from_where_the_last_one_left_keeps_no_twin_of_it() {
    let mut pdf = long_reader();
    // Both jumps leave the top of page one: `C-o` has one place to go
    // back to, not the same one twice.
    typed(&mut pdf, "gggg");
    assert_eq!(pdf.jumps_back.len(), 1);
}

/// The pointer resting on the cell at `row`, `col`.
fn hover(pdf: &mut PdfEditor, row: usize, col: usize) -> EditorOutcome {
    pdf.on_hover(Some(Point {
        col,
        drag: false,
        row,
    }))
}

#[test]
fn test_resting_on_a_link_previews_it_and_leaving_the_link_closes_it() {
    let mut pdf = linked_reader();
    // The cell over the first line's link, as a click lands on it.
    assert_eq!(hover(&mut pdf, 3, 5), EditorOutcome::Consumed);
    assert_eq!(
        hover(&mut pdf, 3, 6),
        EditorOutcome::Ignored,
        "still the same link"
    );
    pdf.on_tick(Instant::now());
    assert!(pdf.preview.is_none(), "a pointer passing over is let be");
    pdf.on_tick(Instant::now() + HOVER_DELAY);
    let preview = pdf.preview.as_ref().expect("a preview");
    assert_eq!(preview.target, Target { page: 3, y: 0.0 });
    assert_eq!(page_of(&pdf), "Page 1 / 10", "previewing moves nothing");
    hover(&mut pdf, 20, 5);
    assert!(pdf.preview.is_none(), "off the link, it closes");
    hover(&mut pdf, 3, 5);
    pdf.on_hover(None);
    pdf.on_tick(Instant::now() + HOVER_DELAY);
    assert!(pdf.preview.is_none(), "nor shows once the pointer has gone");
}

#[test]
fn test_resting_on_a_url_says_it_in_the_status_bar() {
    let mut pdf = linked_reader();
    // The URL's line is thinner than a row, so the pointer is put on it
    // rather than on a cell.
    let url = pdf.document.as_mut().expect("a document").links(0)[1].clone();
    pdf.hover_link(Some((0, url)));
    pdf.on_tick(Instant::now() + HOVER_DELAY);
    assert!(pdf.preview.is_none(), "a URL has no page to show");
    assert!(
        pdf.status()
            .segments
            .contains(&"https://example.org".to_string())
    );
    hover(&mut pdf, 20, 5);
    assert!(
        !pdf.status()
            .segments
            .contains(&"https://example.org".to_string())
    );
}

/// Alt, Shift, and `o`, as the host hands it on.
fn show_links_key() -> Key {
    Key {
        alt: true,
        shift: true,
        ..press(KeyCode::Char('o'))
    }
}

#[test]
fn test_m_s_o_outlines_every_link_in_view_and_again_only_the_hovered_one() {
    let mut pdf = linked_reader();
    let column = pdf.column().expect("laid out");
    assert_eq!(format_key(&show_links_key()), "M-S-o");
    assert!(pdf.link_box_tiles(&column).is_empty(), "none until asked");
    assert_eq!(pdf.on_key(&show_links_key()), EditorOutcome::Consumed);
    painted(&mut pdf);
    // A frame of four lines around the link to page four, a line under the
    // URL.
    assert_eq!(pdf.link_box_tiles(&column).len(), 4 + 1);
    pdf.on_key(&show_links_key());
    assert!(pdf.link_box_tiles(&column).is_empty());
    hover(&mut pdf, 3, 5);
    assert_eq!(
        pdf.link_box_tiles(&column).len(),
        4,
        "the link under the pointer"
    );
}

#[test]
fn test_a_preview_asked_for_with_a_key_outlasts_the_pointer() {
    let mut pdf = linked_reader();
    typed(&mut pdf, "Fa");
    hover(&mut pdf, 3, 5);
    hover(&mut pdf, 20, 5);
    assert!(
        pdf.preview.is_some(),
        "only `Enter` or another key puts it away"
    );
}

#[test]
fn test_a_citation_the_pdf_names_no_spot_for_leads_to_its_bibliography_entry() {
    // Prose citing [2] and [9] on page one, the references on page three.
    let mut pdf = reader(&[
        &["as [2] shows, and [9]"],
        &["[1] An early line"],
        &["[1] A. One.", "[2] B. Two.", "[3] C. Three."],
    ]);
    let doc = pdf.document.take().expect("a document");
    // `words` sets each character 5 points wide from x = 40: `[2]` is the
    // fourth to sixth, `[9]` the eighteenth to twentieth.
    let cite = |at: f32| (40.0 + at * 5.0, 50.0, 15.0, 14.0);
    pdf.take_document(doc.with_citations(0, vec![cite(3.0), cite(17.0)]));
    let links = pdf.document.as_mut().expect("a document").links(0).to_vec();
    assert_eq!(links.len(), 1, "no entry [9]: the link leads nowhere");
    let LinkTo::Spot(target) = links[0].to else {
        panic!("a spot");
    };
    assert_eq!(target.page, 2, "the list, not the stray [1] before it");
    assert!(target.y > 60.0, "the second entry, under the first");
}

#[test]
fn test_f_labels_the_links_in_view_and_a_label_follows_its_link() {
    let mut pdf = linked_reader();
    typed(&mut pdf, "f");
    let labels: Vec<String> = pdf
        .hints
        .as_ref()
        .expect("labels up")
        .links
        .iter()
        .map(|hint| hint.label.clone())
        .collect();
    assert_eq!(labels, ["a", "s"]);
    assert_eq!(
        typed(&mut pdf, "s"),
        EditorOutcome::OpenExternal(PathBuf::from("https://example.org"))
    );
    assert!(pdf.hints.is_none());

    typed(&mut pdf, "f");
    typed(&mut pdf, "x");
    assert!(
        pdf.hints.is_none(),
        "a letter no label starts with puts them away"
    );
    assert_eq!(page_of(&pdf), "Page 1 / 10");
}

#[test]
fn test_a_preview_shows_where_a_link_leads_and_enter_follows_it() {
    let mut pdf = linked_reader();
    typed(&mut pdf, "Fa");
    let preview = pdf.preview.as_ref().expect("a preview");
    assert_eq!(preview.target, Target { page: 3, y: 0.0 });
    assert_eq!(page_of(&pdf), "Page 1 / 10", "previewing moves nothing");
    pdf.on_key(&press(KeyCode::Enter));
    assert_eq!(page_of(&pdf), "Page 4 / 10");
    assert!(pdf.preview.is_none());

    // Any other key puts it away and goes on to mean what it means.
    pdf.on_key(&ctrl('o'));
    typed(&mut pdf, "Fa");
    typed(&mut pdf, "]");
    assert!(pdf.preview.is_none());
    assert_eq!(page_of(&pdf), "Page 2 / 10");
}

#[test]
fn test_the_cursor_follows_and_previews_the_link_it_is_on() {
    let mut pdf = linked_reader();
    typed(&mut pdf, "iK");
    assert!(
        pdf.preview.is_some(),
        "K previews the link under the cursor"
    );
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.on_key(&press(KeyCode::Enter)), EditorOutcome::Consumed);
    assert_eq!(page_of(&pdf), "Page 4 / 10");
}

#[test]
fn test_labels_are_as_short_as_the_links_in_view_allow_and_each_its_own() {
    assert_eq!(hint_labels(3), ["a", "s", "d"]);
    let many = hint_labels(HINT_KEYS.len() + 1);
    assert!(many.iter().all(|label| label.len() == 2));
    assert_eq!(&many[..2], ["aa", "as"]);
    let unique: HashSet<&String> = many.iter().collect();
    assert_eq!(unique.len(), many.len());
}

#[test]
fn test_a_crop_takes_the_rect_asked_for_and_stops_at_the_edges() {
    // Four by four, each pixel's bytes its row times ten and its column.
    let pixels = Pixels {
        height: 4,
        rgba: (0..4u8)
            .flat_map(|row| (0..4u8).flat_map(move |col| [row * 10 + col; 4]))
            .collect(),
        width: 4,
    };
    let crop = crop_rect(&pixels, (1, 1, 2, 2));
    assert_eq!((crop.width, crop.height), (2, 2));
    let firsts: Vec<u8> = crop.rgba.chunks(4).map(|pixel| pixel[0]).collect();
    assert_eq!(firsts, [11, 12, 21, 22]);
    let edge = crop_rect(&pixels, (3, 3, 10, 10));
    assert_eq!((edge.width, edge.height), (1, 1));
}

#[test]
fn test_a_scroll_glides_to_where_it_lands_and_scrolls_in_a_row_add_up() {
    let mut pdf = long_reader();
    typed(&mut pdf, "j");
    assert_eq!(pdf.scroll.1, 0.0, "nothing moves until the glide is drawn");
    let started = pdf.glide.expect("gliding").started;
    pdf.step_glide(started + GLIDE / 2);
    assert!(
        pdf.scroll.1 > 0.0 && pdf.scroll.1 < LINE_PX,
        "part of the way: {}",
        pdf.scroll.1
    );
    // Another line while the first glides goes on from where it lands.
    typed(&mut pdf, "j");
    assert_eq!(landed(&mut pdf), 2.0 * LINE_PX);
    assert!(pdf.glide.is_none(), "landed, it stops");
    assert!(
        pdf.next_tick()
            .is_none_or(|at| at > Instant::now() + GLIDE_FRAME),
        "no more glide frames"
    );
}

#[test]
fn test_a_jump_lands_at_once_over_a_glide_and_a_touchpad_moves_by_its_pixels() {
    let mut pdf = long_reader();
    typed(&mut pdf, "j");
    typed(&mut pdf, "]");
    assert!(pdf.glide.is_none(), "the page key lands at once");
    assert_eq!(page_of(&pdf), "Page 2 / 10");
    let before = pdf.scroll.1;
    pdf.on_scroll_pixels(-7.5);
    assert_eq!(pdf.scroll.1, before + 7.5, "a touchpad's own pixels, down");
}

#[test]
fn test_a_pdf_not_on_disk_is_missing_once_shown() {
    let path = std::env::temp_dir().join(format!("winter-pdf-gone-{}.pdf", std::process::id()));
    let mut editor = PdfEditor::new(path);
    let _ = editor.on_shown();
    editor.on_tick(std::time::Instant::now());
    assert!(editor.is_missing_on_disk());
}

#[test]
fn test_search_highlights_all_matches_and_distinguishes_the_active_one() {
    let mut pdf = reader(&[&["alpha one alpha", "second alpha"]]);
    painted(&mut pdf);
    let count_key = |pdf: &PdfEditor, key: u64| {
        pdf.tiles()
            .into_iter()
            .filter(|tile| tile.key == key)
            .count()
    };

    pdf.on_key(&press(KeyCode::Char('/')));
    assert_eq!(
        count_key(&pdf, pdf.overlays.caret.key),
        0,
        "no caret bar while the search prompt is open"
    );
    answer(&mut pdf, ASK_SEARCH, Some("alpha"));
    assert_eq!(
        count_key(&pdf, pdf.overlays.found_light.key),
        1,
        "one active match in the active highlight color"
    );
    assert_eq!(
        count_key(&pdf, pdf.overlays.search_match_light.key),
        2,
        "the other two matches in the non-active highlight color"
    );
    assert_eq!(
        count_key(&pdf, pdf.overlays.caret.key),
        0,
        "no caret bar over an active search match"
    );

    // Stepping to the next match keeps all other matches highlighted and
    // moves the active highlight without double-drawing it.
    typed(&mut pdf, "n");
    assert_eq!(count_key(&pdf, pdf.overlays.found_light.key), 1);
    assert_eq!(count_key(&pdf, pdf.overlays.search_match_light.key), 2);
    assert_eq!(count_key(&pdf, pdf.overlays.caret.key), 0);
    assert_eq!(
        pdf.caret.shown(),
        None,
        "searching without a cursor does not enter cursor mode"
    );
    assert_eq!(pdf.status().mode, None);

    // Escape clears search highlights.
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(count_key(&pdf, pdf.overlays.found_light.key), 0);
    assert_eq!(count_key(&pdf, pdf.overlays.search_match_light.key), 0);
    assert_eq!(count_key(&pdf, pdf.overlays.caret.key), 0);

    // `n` revives the search and both highlight kinds without showing a cursor.
    typed(&mut pdf, "n");
    assert_eq!(count_key(&pdf, pdf.overlays.found_light.key), 1);
    assert_eq!(count_key(&pdf, pdf.overlays.search_match_light.key), 2);
    assert_eq!(count_key(&pdf, pdf.overlays.caret.key), 0);
}

#[test]
fn test_search_does_not_scroll_while_the_match_is_still_in_the_viewport() {
    // Build a dense page whose lines span from y=60 past the 600px viewport.
    let lines: Vec<String> = (0..45)
        .map(|row| match row {
            1 | 15 | 35 => format!("match at row {row}"),
            _ => format!("plain line {row}"),
        })
        .collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut pdf = reader(&[&refs]);
    painted(&mut pdf);
    pdf.set_scroll_margin(5);

    // Row 35 sits at y = 12 (gap) + 60 + 35 * 14 = 562..572: inside the 600px
    // viewport, even though it lies inside the 5-row (100px) bottom margin.
    pdf.on_key(&press(KeyCode::Char('/')));
    answer(&mut pdf, ASK_SEARCH, Some("match"));
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 1, 0)));
    assert_eq!(pdf.scroll.1, 0.0, "first match is already in view");

    typed(&mut pdf, "n");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 15, 0)));
    assert_eq!(pdf.scroll.1, 0.0, "middle match is still in view");

    typed(&mut pdf, "n");
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 35, 0)));
    assert_eq!(
        pdf.scroll.1, 0.0,
        "match near the bottom edge is still in the viewport so do not scroll"
    );
}

#[test]
fn test_search_applies_scroll_margin_when_revealing_an_off_viewport_match() {
    // Two pages with a match near the top of page 0 and another on page 1.
    let mut pdf = long_reader();
    painted(&mut pdf);
    pdf.set_scroll_margin(5);
    let margin = 5.0 * pdf.cell.1;

    // Start on page 0's match, then step to page 1's match (off-screen below).
    pdf.on_key(&press(KeyCode::Char('/')));
    answer(&mut pdf, ASK_SEARCH, Some("third"));
    assert_eq!(pdf.caret.pos, Some(Pos::new(0, 2, 0)));
    assert_eq!(pdf.scroll.1, 0.0);

    typed(&mut pdf, "n");
    assert_eq!(pdf.caret.pos, Some(Pos::new(1, 2, 0)));
    let rect = pdf.caret_line_rect().expect("match rect on screen");
    let bottom_gap = pdf.pane.1 - (rect.1 + rect.3);
    assert!(
        (bottom_gap - margin).abs() < 1.0,
        "off-viewport match below should land scroll_margin above the bottom: gap={bottom_gap}, margin={margin}"
    );

    // Step back up to page 0's match (now off-screen above): it should land
    // scroll_margin below the top (clamped to 0 if closer to the document top).
    typed(&mut pdf, "2n");
    assert_eq!(pdf.caret.pos, Some(Pos::new(3, 2, 0)));
    typed(&mut pdf, "N");
    assert_eq!(pdf.caret.pos, Some(Pos::new(2, 2, 0)));
    let rect = pdf.caret_line_rect().expect("match rect on screen");
    assert!(
        (rect.1 - margin).abs() < 1.0,
        "off-viewport match above should land scroll_margin below the top: y={}, margin={margin}",
        rect.1
    );
}

#[test]
fn test_cursor_motions_apply_scroll_margin() {
    let lines: Vec<String> = (0..50).map(|row| format!("line number {row}")).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let mut pdf = reader(&[&refs]);
    painted(&mut pdf);
    pdf.set_scroll_margin(5);
    let margin = 5.0 * pdf.cell.1;

    // Move the cursor down into the bottom margin zone (row 35 is at y~562 > 500).
    typed(&mut pdf, "i35j");
    assert!(
        pdf.scroll.1 > 0.0,
        "cursor motion should scroll once inside the scroll margin"
    );
    let rect = pdf.caret_line_rect().expect("caret rect");
    let bottom_gap = pdf.pane.1 - (rect.1 + rect.3);
    assert!(
        (bottom_gap - margin).abs() < 1.0,
        "cursor should stay scroll_margin above the bottom edge: gap={bottom_gap}, margin={margin}"
    );
}

#[test]
fn test_search_colors_follow_the_theme_and_switch_with_invert() {
    let mut pdf = reader(&[&["alpha one alpha"]]);
    painted(&mut pdf);
    let old_found_light = pdf.overlays.found_light.key;
    let old_found_dark = pdf.overlays.found_dark.key;
    let old_match_light = pdf.overlays.search_match_light.key;
    let old_match_dark = pdf.overlays.search_match_dark.key;

    let colors = MarkColors {
        caret: [1, 2, 3, 255],
        search_current_dark: [10, 20, 30, 150],
        search_current_light: [12, 34, 56, 255],
        search_match_dark: [40, 50, 60, 120],
        search_match_light: [78, 90, 123, 255],
        ..MarkColors::default()
    };
    pdf.set_mark_colors(colors);
    assert_ne!(pdf.overlays.found_light.key, old_found_light);
    assert_ne!(pdf.overlays.found_dark.key, old_found_dark);
    assert_ne!(pdf.overlays.search_match_light.key, old_match_light);
    assert_ne!(pdf.overlays.search_match_dark.key, old_match_dark);
    // A solid color over the text is made see-through; one with its own
    // opacity keeps it, and the caret, over no text, stays solid.
    assert_eq!(
        pdf.overlays.found_light.pixels.rgba,
        [12, 34, 56, OVER_TEXT_ALPHA]
    );
    assert_eq!(pdf.overlays.found_dark.pixels.rgba, [10, 20, 30, 150]);
    assert_eq!(
        pdf.overlays.search_match_light.pixels.rgba,
        [78, 90, 123, OVER_TEXT_ALPHA]
    );
    assert_eq!(
        pdf.overlays.search_match_dark.pixels.rgba,
        [40, 50, 60, 120]
    );
    assert_eq!(pdf.overlays.caret.pixels.rgba, [1, 2, 3, 255]);

    // Repeating the same colors keeps the texture keys stable.
    let (fl, fd, ml, md) = (
        pdf.overlays.found_light.key,
        pdf.overlays.found_dark.key,
        pdf.overlays.search_match_light.key,
        pdf.overlays.search_match_dark.key,
    );
    pdf.set_mark_colors(colors);
    assert_eq!(pdf.overlays.found_light.key, fl);
    assert_eq!(pdf.overlays.found_dark.key, fd);
    assert_eq!(pdf.overlays.search_match_light.key, ml);
    assert_eq!(pdf.overlays.search_match_dark.key, md);

    // Searching uses light colors on normal pages and dark colors when inverted.
    pdf.on_key(&press(KeyCode::Char('/')));
    answer(&mut pdf, ASK_SEARCH, Some("alpha"));
    let count_key = |pdf: &PdfEditor, key: u64| {
        pdf.tiles()
            .into_iter()
            .filter(|tile| tile.key == key)
            .count()
    };
    assert_eq!(count_key(&pdf, fl), 1);
    assert_eq!(count_key(&pdf, ml), 1);
    assert_eq!(count_key(&pdf, fd), 0);
    assert_eq!(count_key(&pdf, md), 0);
    // Multiplied into a light page, so the dark text under a match stays
    // dark; screened over an inverted one, so its light text stays light.
    let blends = |pdf: &PdfEditor, keys: [u64; 2]| -> Vec<Blend> {
        pdf.tiles()
            .into_iter()
            .filter(|tile| keys.contains(&tile.key))
            .map(|tile| tile.blend)
            .collect()
    };
    assert_eq!(blends(&pdf, [fl, ml]), [Blend::Multiply; 2]);

    typed(&mut pdf, "I");
    assert_eq!(count_key(&pdf, fd), 1);
    assert_eq!(count_key(&pdf, md), 1);
    assert_eq!(count_key(&pdf, fl), 0);
    assert_eq!(count_key(&pdf, ml), 0);
    assert_eq!(blends(&pdf, [fd, md]), [Blend::Screen; 2]);
    assert!(
        pdf.tiles()
            .iter()
            .filter(|tile| tile.key != fd && tile.key != md)
            .all(|tile| tile.blend != Blend::Multiply),
        "nothing else multiplied on an inverted page"
    );
}

// ========================================================================
// Annotations
// ========================================================================

/// `C-S-s`.
fn save_key() -> Key {
    Key {
        ctrl: true,
        shift: true,
        ..press(KeyCode::Char('s'))
    }
}

/// The annotations made and not saved yet.
fn unsaved(pdf: &PdfEditor) -> Vec<Marked> {
    pdf.markup
        .new_marks()
        .map(|(_, mark)| mark.clone())
        .collect()
}

/// A reader with the cursor in its text and `selection` typed after `i`.
fn selecting(selection: &str) -> PdfEditor {
    let mut pdf = reader(&[&["first line here", "second line"], &["next page"]]);
    painted(&mut pdf);
    typed(&mut pdf, "i");
    typed(&mut pdf, selection);
    pdf
}

#[test]
fn test_a_a_highlights_the_selection_unsaved_and_u_takes_it_back() {
    let mut pdf = selecting("vj");
    assert!(!pdf.is_dirty());
    typed(&mut pdf, "a");
    assert!(pdf.action_menu().is_some(), "a opens the Annotate menu");
    typed(&mut pdf, "a");
    assert!(pdf.action_menu().is_none());
    assert!(pdf.is_dirty(), "an unsaved annotation marks the tab");
    let marks = unsaved(&pdf);
    assert_eq!(marks.len(), 1);
    let highlight = &marks[0].annotation;
    assert_eq!(highlight.kind, MarkKind::Highlight);
    assert_eq!(
        (highlight.page, highlight.quads.len()),
        (0, 2),
        "one quad a line"
    );
    assert_eq!(pdf.caret.selection(), None, "the selection is done with");
    typed(&mut pdf, "u");
    assert!(!pdf.is_dirty(), "u takes it back");
    typed(&mut pdf, "u");
    assert_eq!(pdf.notice, Some(PdfNotice::NothingToTakeBack));
}

#[test]
fn test_the_menu_s_letters_underline_and_strike_out_and_escape_makes_nothing() {
    let mut pdf = selecting("ve");
    typed(&mut pdf, "a");
    pdf.on_key(&press(KeyCode::Escape));
    assert!(pdf.action_menu().is_none() && !pdf.is_dirty());
    typed(&mut pdf, "au");
    typed(&mut pdf, "as");
    let kinds: Vec<MarkKind> = unsaved(&pdf)
        .iter()
        .map(|mark| mark.annotation.kind)
        .collect();
    assert_eq!(kinds, [MarkKind::Underline, MarkKind::StrikeOut]);
}

#[test]
fn test_with_nothing_selected_the_word_under_the_cursor_is_annotated() {
    let mut pdf = selecting("w");
    typed(&mut pdf, "aa");
    let marks = unsaved(&pdf);
    assert_eq!(marks[0].annotation.contents, "line");
    assert_eq!(marks[0].spans.len(), 1);
}

#[test]
fn test_a_selection_over_two_pages_is_one_annotation_on_each() {
    let mut pdf = selecting("vjjj");
    typed(&mut pdf, "aa");
    let pages: Vec<usize> = unsaved(&pdf)
        .iter()
        .map(|mark| mark.annotation.page)
        .collect();
    assert_eq!(pages, [0, 1]);
}

#[test]
fn test_a_note_asks_for_its_text_and_none_given_makes_none() {
    let mut pdf = selecting("ve");
    typed(&mut pdf, "a");
    let asked = typed(&mut pdf, "n");
    assert!(matches!(asked, EditorOutcome::Prompt(ref prompt) if prompt.tag == ASK_NOTE));
    answer(&mut pdf, ASK_NOTE, Some("  "));
    assert!(!pdf.is_dirty(), "a blank note is no note");

    typed(&mut pdf, "ve");
    typed(&mut pdf, "an");
    answer(&mut pdf, ASK_NOTE, Some("check this"));
    let note = &unsaved(&pdf)[0].annotation;
    assert_eq!(
        (note.kind, note.contents.as_str()),
        (MarkKind::Note, "check this")
    );
}

#[test]
fn test_an_annotation_s_quads_are_in_user_space_from_the_page_s_bottom() {
    let mut pdf = selecting("ve");
    typed(&mut pdf, "aa");
    let mark = &unsaved(&pdf)[0];
    let (left, top, width, height) = mark.spans[0];
    let quad = mark.annotation.quads[0];
    let page_height = f64::from(LETTER.1);
    let assert_at = |corner: (f64, f64), x: f32, y: f32| {
        let off = (corner.0 - f64::from(x)).hypot(corner.1 - (page_height - f64::from(y)));
        assert!(off < 0.001, "{corner:?} is not at ({x}, {y})");
    };
    assert_at(quad.top_left, left, top);
    assert_at(quad.bottom_right, left + width, top + height);
}

#[test]
fn test_unsaved_annotations_are_drawn_over_the_page() {
    // The same cursor, with no selection and no annotation.
    let before = selecting("e").tiles().len();
    let mut pdf = selecting("ve");
    typed(&mut pdf, "aa");
    assert!(pdf.tiles().len() > before, "the highlight is drawn");
}

#[test]
fn test_a_key_with_no_text_under_the_cursor_makes_no_annotation() {
    let mut pdf = reader(&[&[]]);
    painted(&mut pdf);
    typed(&mut pdf, "i");
    typed(&mut pdf, "a");
    assert!(pdf.action_menu().is_none());
}

#[test]
fn test_saving_appends_the_annotations_to_the_file_and_reads_it_again() {
    let path = std::env::temp_dir().join(format!("winter-annotate-{}.pdf", std::process::id()));
    let original = crate::test_support::pdf_with_text(&[&["the needle in the hay"]]);
    fs::write(&path, &original).expect("a scratch PDF");
    let mut pdf = PdfEditor::new(path.clone());
    pdf.set_pane_size(PANE);
    let _ = pdf.on_shown();
    tick_until(&mut pdf, "opened", |pdf| pdf.document.is_some());
    painted(&mut pdf);
    pdf.on_key(&save_key());
    assert_eq!(pdf.notice, Some(PdfNotice::NothingToSave));

    typed(&mut pdf, "i");
    typed(&mut pdf, "ve");
    typed(&mut pdf, "aa");
    assert_eq!(pdf.on_key(&save_key()), EditorOutcome::Consumed);
    assert!(pdf.is_dirty(), "dirty until written");
    tick_until(&mut pdf, "saved", |pdf| {
        pdf.notice == Some(PdfNotice::Saved(1))
    });
    assert!(!pdf.is_dirty());
    let saved = fs::read(&path).expect("the file");
    assert!(
        saved.starts_with(&original),
        "the bytes there stay as they were"
    );
    tick_until(&mut pdf, "read again", |pdf| {
        pdf.markup.drawn().count() == 0
    });
    let _ = fs::remove_file(&path);
}

#[test]
fn test_a_save_that_fails_keeps_the_annotations_unsaved() {
    let path =
        std::env::temp_dir().join(format!("winter-annotate-gone-{}.pdf", std::process::id()));
    let mut pdf = selecting("ve");
    pdf.path = path;
    typed(&mut pdf, "aa");
    pdf.on_key(&save_key());
    tick_until(&mut pdf, "failed", |pdf| {
        matches!(pdf.notice, Some(PdfNotice::SaveFailed(_)))
    });
    assert!(pdf.is_dirty());
    assert_eq!(unsaved(&pdf).len(), 1);
}

// ========================================================================
// Changes to what the file holds
// ========================================================================

/// A file of its own for the test named `name`, holding `bytes`, removed
/// when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str, bytes: &[u8]) -> Self {
        let file = format!("winter-{name}-{}.pdf", std::process::id());
        let path = std::env::temp_dir().join(file);
        fs::write(&path, bytes).expect("a scratch PDF");
        Self(path)
    }

    /// A viewer of it, shown and opened.
    fn open(&self) -> PdfEditor {
        let mut pdf = PdfEditor::new(self.0.clone());
        pdf.set_pane_size(PANE);
        let _ = pdf.on_shown();
        tick_until(&mut pdf, "opened", |pdf| {
            pdf.document.is_some() || pdf.locked
        });
        painted(&mut pdf);
        pdf
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Save `pdf`, and wait for the file to be read again.
fn save(pdf: &mut PdfEditor) {
    pdf.on_key(&save_key());
    tick_until(pdf, "saved", |pdf| {
        matches!(pdf.notice, Some(PdfNotice::Saved(_)))
    });
    pdf.notice = None;
    settle(pdf);
}

/// Wait for `pdf` to read its file again with the changes made to it.
fn settle(pdf: &mut PdfEditor) {
    tick_until(pdf, "read again", |pdf| pdf.reload.is_none());
    assert_eq!(pdf.notice, None);
    painted(pdf);
}

/// Two pages with a highlight on the first and a note on the second, saved.
fn annotated(name: &str) -> (Scratch, PdfEditor) {
    let file = Scratch::new(
        name,
        &crate::test_support::pdf_with_text(&[&["the needle in the hay"], &["another page"]]),
    );
    let mut pdf = file.open();
    typed(&mut pdf, "iveaa");
    typed(&mut pdf, "jan");
    answer(&mut pdf, ASK_NOTE, Some("check this"));
    save(&mut pdf);
    pdf.on_key(&press(KeyCode::Escape));
    (file, pdf)
}

/// What page `page`'s annotations are and say.
fn listed(pdf: &mut PdfEditor, page: usize) -> Vec<(String, Option<String>)> {
    let doc = pdf.document.as_mut().expect("a document");
    let saved = doc.annotations(page).iter();
    saved
        .map(|saved| (saved.id.subtype.clone(), saved.comment.clone()))
        .collect()
}

#[test]
fn test_g_a_steps_through_the_annotations_round_the_end_and_shows_what_a_note_says() {
    let (_file, mut pdf) = annotated("step");
    typed(&mut pdf, "ga");
    assert_eq!(pdf.popups().card, None, "a highlight says nothing more");
    let on = |pdf: &PdfEditor| {
        let at = pdf.markup.selected.clone().expect("one selected");
        pdf.found(&at).expect("found").noun()
    };
    assert_eq!(on(&pdf), "highlight");
    typed(&mut pdf, "ga");
    assert_eq!(on(&pdf), "note");
    let card = pdf.popups().card.expect("the note's text");
    assert_eq!(card.text, "check this");
    typed(&mut pdf, "ga");
    assert_eq!(on(&pdf), "highlight", "round the end");
    typed(&mut pdf, "gA");
    assert_eq!(on(&pdf), "note", "and back");
    pdf.on_key(&press(KeyCode::Escape));
    assert_eq!(pdf.markup.selected, None);
}

#[test]
fn test_x_deletes_a_saved_annotation_once_asked_and_u_brings_it_back_until_saved() {
    let (file, mut pdf) = annotated("delete");
    let before = fs::read(&file.0).expect("the file");
    typed(&mut pdf, "x");
    assert_eq!(pdf.notice.take(), Some(PdfNotice::NoAnnotationHere));

    typed(&mut pdf, "ga");
    assert!(matches!(typed(&mut pdf, "x"), EditorOutcome::Confirm(_)));
    pdf.on_confirm(false);
    assert!(!pdf.is_dirty(), "a no deletes nothing");

    typed(&mut pdf, "x");
    pdf.on_confirm(true);
    settle(&mut pdf);
    assert!(pdf.is_dirty());
    assert_eq!(listed(&mut pdf, 0), [], "gone from the page");
    assert_eq!(
        fs::read(&file.0).expect("the file"),
        before,
        "not from the file"
    );
    typed(&mut pdf, "u");
    settle(&mut pdf);
    assert!(!pdf.is_dirty());
    assert_eq!(listed(&mut pdf, 0).len(), 1, "back");

    typed(&mut pdf, "gax");
    pdf.on_confirm(true);
    settle(&mut pdf);
    save(&mut pdf);
    assert!(fs::read(&file.0).expect("the file").starts_with(&before));
    let mut again = file.open();
    assert_eq!(listed(&mut again, 0), []);
    assert_eq!(listed(&mut again, 1).len(), 1, "the other page's stays");
}

#[test]
fn test_a_saved_annotation_is_given_a_text_and_a_color_from_the_menu() {
    let (file, mut pdf) = annotated("change");
    typed(&mut pdf, "gaa");
    let menu = pdf.action_menu().expect("the menu");
    assert_eq!(menu.commands.len(), 3, "no text under a cursor to mark");
    assert!(matches!(typed(&mut pdf, "e"), EditorOutcome::Prompt(_)));
    answer(&mut pdf, ASK_TEXT, Some("two⏎lines"));
    settle(&mut pdf);
    typed(&mut pdf, "a");
    assert!(matches!(typed(&mut pdf, "c"), EditorOutcome::Pick(_)));
    pdf.set_mark_colors(MarkColors {
        tints: [[0, 0, 255, 255]; 7],
        ..MarkColors::default()
    });
    answer(&mut pdf, CHOOSE_COLOR, Some("Blue"));
    settle(&mut pdf);
    let card = pdf.popups().card.expect("still selected, its text shown");
    assert_eq!(card.text, "two\nlines");
    save(&mut pdf);

    let mut again = file.open();
    assert_eq!(
        listed(&mut again, 0),
        [("Highlight".to_string(), Some("two\nlines".to_string()))]
    );
    let bytes = fs::read(&file.0).expect("the file");
    let drawn = super::file::PdfFile::read(bytes)
        .expect("a PDF")
        .draw(0, 2.0)
        .expect("a page")
        .expect("drawn");
    let blue = drawn.data.chunks(4).filter(|at| at[2] == 255 && at[0] == 0);
    assert!(blue.count() > 100, "drawn blue");
}

#[test]
fn test_an_unsaved_annotation_is_changed_and_deleted_without_reading_the_file_again() {
    let mut pdf = selecting("ve");
    typed(&mut pdf, "aa");
    typed(&mut pdf, "ae");
    answer(&mut pdf, ASK_TEXT, Some("why?"));
    assert_eq!(unsaved(&pdf)[0].annotation.contents, "why?");
    assert!(pdf.reload.is_none());
    typed(&mut pdf, "x");
    pdf.on_confirm(true);
    assert!(!pdf.is_dirty());
}

#[test]
fn test_an_edit_keeps_the_cursor_and_the_drawings_of_the_pages_it_does_not_touch() {
    // Read again whole, a long document would blank its thumbnails, lose
    // the cursor, and read every page's text anew for each highlight.
    let (_file, mut pdf) = annotated("keep");
    tick_until(&mut pdf, "drew both pages", |pdf| {
        pdf.pages.len() == 2 && pdf.pages.values().all(|drawn| !drawn.stale)
    });
    typed(&mut pdf, "i");
    let cursor = pdf.caret.shown();
    let other = pdf.pages[&1].key;
    typed(&mut pdf, "gax");
    pdf.on_confirm(true);
    settle(&mut pdf);
    assert_eq!(pdf.caret.shown(), cursor);
    assert_eq!(pdf.pages[&1].key, other);
    assert!(!pdf.pages[&1].stale);
    let doc = pdf.document.as_ref().expect("a document");
    assert!(doc.read(1).is_some(), "its text kept");
}

#[test]
fn test_an_edit_the_rebuilt_file_no_longer_takes_is_dropped_and_said() {
    let (file, mut pdf) = annotated("dropped");
    typed(&mut pdf, "gax");
    pdf.on_confirm(true);
    settle(&mut pdf);
    fs::write(&file.0, pdf_of(3)).expect("rebuilt");
    tick_until(&mut pdf, "read the rebuild", |pdf| pdf.page_count() == 3);
    assert_eq!(pdf.notice, Some(PdfNotice::ChangesDropped(1)));
    assert!(!pdf.is_dirty());
}

/// A one-page form: a text field called Full name, a check box, a list of
/// two choices, and a field not to be changed.
fn form() -> Vec<u8> {
    let field = |rest: &str, top: usize| {
        format!(
            "<< /Type /Annot /Subtype /Widget /Rect [20 {} 120 {top}] /P 3 0 R /F 4 {rest} >>",
            top - 20
        )
    };
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R 6 0 R 7 0 R 8 0 R] /DA (/Helv 12 Tf 0 g) >> >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Annots [5 0 R 6 0 R 7 0 R 8 0 R] >>".to_string(),
        "null".to_string(),
        field("/FT /Tx /T (name) /TU (Full name)", 190),
        field("/FT /Btn /T (agree)", 160),
        field("/FT /Ch /T (size) /Opt [(Small) (Large)]", 130),
        field("/FT /Tx /T (fixed) /Ff 1", 100),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (index, object) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj {object} endobj\n", index + 1));
    }
    let start = pdf.len();
    pdf.push_str(&format!(
        "{table}trailer << /Root 1 0 R /Size {} >>\nstartxref\n{start}\n%%EOF\n",
        objects.len() + 1
    ));
    pdf.into_bytes()
}

/// Label the form's fields, and choose the `index`th.
fn choose_field(pdf: &mut PdfEditor, index: usize) -> EditorOutcome {
    typed(pdf, "f");
    let label = pdf.hints.as_ref().expect("labels").links[index]
        .label
        .clone();
    typed(pdf, &label)
}

#[test]
fn test_a_form_is_filled_shown_filled_and_saved() {
    let file = Scratch::new("form", &form());
    let mut pdf = file.open();
    let asked = choose_field(&mut pdf, 0);
    let EditorOutcome::Prompt(asked) = asked else {
        panic!("a text field asks: {asked:?}");
    };
    assert_eq!(asked.label, "Full name: ", "by its name for people");
    answer(&mut pdf, ASK_FIELD, Some("Ada"));
    settle(&mut pdf);
    choose_field(&mut pdf, 1);
    settle(&mut pdf);
    assert!(matches!(
        choose_field(&mut pdf, 2),
        EditorOutcome::Pick(ref asked) if asked.items == ["Small", "Large"]
    ));
    answer(&mut pdf, CHOOSE_FIELD, Some("Large"));
    settle(&mut pdf);
    let text: String = pdf
        .document
        .as_mut()
        .and_then(|doc| doc.text(0))
        .map(|text| text.lines.iter().flat_map(|line| &line.text).collect())
        .unwrap_or_default();
    assert!(text.contains("Ada"), "shown before it is saved: {text}");
    save(&mut pdf);

    let values = |file: &Scratch| -> Vec<Option<String>> {
        let bytes = fs::read(&file.0).expect("the file");
        let read = super::file::PdfFile::read(bytes).expect("a PDF");
        let fields = pdfty::model::form_fields(read.store()).expect("a form");
        fields.into_iter().map(|field| field.value).collect()
    };
    let said = |value: &str| Some(value.to_string());
    assert_eq!(
        values(&file),
        [said("Ada"), said("Yes"), said("Large"), None]
    );

    // The check box again turns it off.
    choose_field(&mut pdf, 1);
    settle(&mut pdf);
    save(&mut pdf);
    assert_eq!(values(&file)[1], said("Off"));
}

#[test]
fn test_a_click_fills_a_field_and_refuses_one_not_to_be_changed() {
    let file = Scratch::new("form-click", &form());
    let mut pdf = file.open();
    let mut click_field = |field: usize| {
        let doc = pdf.document.as_mut().expect("a document");
        let bounds = doc.fields()[field].widgets()[0].bounds;
        let (x, y, width, height) = pdf.in_pane(0, bounds).expect("in view");
        let at = Point {
            col: ((x + width / 2.0) / pdf.cell.0) as usize,
            drag: false,
            row: ((y + height / 2.0) / pdf.cell.1) as usize,
        };
        let outcome = pdf.on_mouse(at);
        (outcome, pdf.notice.take())
    };
    assert!(matches!(click_field(0).0, EditorOutcome::Prompt(_)));
    assert_eq!(
        click_field(3).1,
        Some(PdfNotice::FieldLocked("fixed".to_string()))
    );
}

// ========================================================================
// Passwords
// ========================================================================

/// A page of text only `password` opens.
fn encrypted(password: &str) -> Vec<u8> {
    use pdfty::write::{Encryption, EncryptionAlgorithm, SaveMode, SaveOptions};
    let plain = crate::test_support::pdf_with_text(&[&["a secret"]]);
    let encryption = Encryption::new(
        EncryptionAlgorithm::Aes256,
        password.as_bytes().to_vec(),
        b"owner".to_vec(),
    );
    let options = SaveOptions::default().with_encryption(Some(encryption));
    pdfty::Document::from_bytes(plain, pdfty::OpenOptions::default())
        .and_then(|document| document.save(SaveMode::FullRewrite, &options))
        .expect("encrypted")
}

#[test]
fn test_an_encrypted_document_asks_for_its_password_and_is_annotated_with_it() {
    let file = Scratch::new("locked", &encrypted("ada"));
    let mut pdf = file.open();
    assert!(pdf.locked);
    assert!(!painted(&mut pdf).rows.is_empty(), "says what to do");
    let asked = pdf.on_key(&press(KeyCode::Enter));
    assert!(matches!(asked, EditorOutcome::Prompt(ref prompt)
        if prompt.mode == winter_model::editor::PromptMode::Secret));
    answer(&mut pdf, ASK_PASSWORD, Some("eve"));
    tick_until(&mut pdf, "refused", |pdf| pdf.notice.is_some());
    assert_eq!(pdf.notice.take(), Some(PdfNotice::WrongPassword));

    pdf.on_key(&press(KeyCode::Enter));
    answer(&mut pdf, ASK_PASSWORD, Some("ada"));
    tick_until(&mut pdf, "opened", |pdf| pdf.document.is_some());
    painted(&mut pdf);
    // Read again and saved with the same password.
    typed(&mut pdf, "iveaa");
    save(&mut pdf);
    assert_eq!(listed(&mut pdf, 0).len(), 1);
    assert!(file.open().locked, "still encrypted");
}

// ========================================================================
// Zoomed in far
// ========================================================================

#[test]
fn test_zoomed_in_past_a_whole_drawing_the_part_in_view_is_drawn_sharp() {
    let file = Scratch::new("sharp", &crate::test_support::pdf_with_text(&[&["text"]]));
    let mut pdf = file.open();
    pdf.set_zoom(Zoom::Scale(MAX_SCALE));
    let covers = |pdf: &PdfEditor| {
        let column = pdf.column().expect("laid out");
        pdf.part_tiles(&column).iter().any(|tile| {
            tile.x <= 0.0
                && tile.y <= 0.0
                && tile.x + tile.width >= pdf.pane.0
                && tile.y + tile.height >= pdf.pane.1
        })
    };
    pdf.scroll_to((400.0, 500.0));
    tick_until(&mut pdf, "drew the part", covers);
    pdf.scroll_to((2000.0, 1500.0));
    assert!(!covers(&pdf), "elsewhere, not drawn yet");
    tick_until(&mut pdf, "drew the part scrolled to", covers);
    pdf.scroll_to((2010.0, 1510.0));
    assert!(covers(&pdf), "a short scroll stays on it");

    pdf.set_zoom(Zoom::FitWidth);
    let column = pdf.column().expect("laid out");
    assert!(pdf.part_tiles(&column).is_empty(), "drawn whole again");
}

#[test]
fn test_the_annotations_are_listed_with_their_pages_and_gone_to_from_the_list() {
    let (_file, mut pdf) = annotated("list");
    let before = pdf.annotation_revision();
    typed(&mut pdf, "iveau");
    typed(&mut pdf, "u");
    assert_ne!(pdf.annotation_revision(), before, "read again");
    let rows = pdf.annotation_targets().expect("listed");
    let shown: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|row| (row.label.as_str(), row.detail.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("1  the", Some("highlight")),
            ("2  check this", Some("note"))
        ]
    );
    pdf.go_to_annotation(rows[1].target);
    let card = pdf.popups().card.expect("the note's text");
    assert_eq!(card.text, "check this");
}
