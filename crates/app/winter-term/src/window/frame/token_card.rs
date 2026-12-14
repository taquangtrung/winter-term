//! The token inspector's card, drawn by misty: what the character under the
//! cursor is, where it is, the theme rule its color comes from, and the
//! scopes it sits in, innermost first, hung by the cursor.
//!
//! The card reads as Winter's other cards do: its words in the interface
//! font, in two columns measured from its labels, and only what is code (the
//! character, the rule, the color, the scopes) in the monospace font.

use crate::render::TokenInspectView;
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::{Popup, PopupSide};
use misty::{
    Element, FontFamily, Frame, Paragraph, Rect, Rgb, Rgba, Span, TextColor, TextSize, Theme,
    ThemeToken,
};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the card.
const CARD_NAME: &str = "Token Inspector";

/// What a row with no value of its own says.
const NONE: &str = "none";

/// The space around the card's rows, and between its label and value
/// columns, in logical pixels.
const PADDING: f32 = 10.0;
const COLUMN_GAP: f32 = 16.0;

/// The space above a section's heading, in logical pixels.
const SECTION_GAP: f32 = 6.0;

/// The widest the value column grows before its values wrap, in logical
/// pixels.
const MAX_VALUE_WIDTH: f32 = 420.0;

/// How many scopes the card has room for before it grows: as many as most
/// tokens sit in, so moving the cursor leaves the card its size.
const SCOPE_LINES: usize = 6;

/// How much larger than the card's words the character under the cursor
/// is drawn at the card's top.
const TITLE_SCALE: f32 = 2.0;

/// What the title says of a character that draws nothing.
const BLANK: &str = "blank";

/// The swatch before the color's hex, as a share of a line's height.
const SWATCH_SHARE: f32 = 0.7;

// ========================================================================
// Data Structures
// ========================================================================

/// One row of the card.
#[derive(Debug, PartialEq)]
enum CardRow {
    /// A line across the card, between its header and its sections.
    Divider,
    /// A label and its value, with the color the value names, if any, drawn
    /// as a swatch before it.
    Field {
        label: &'static str,
        swatch: Option<Rgb>,
        value: Span,
    },
    /// A section's title.
    Heading(&'static str),
    /// One scope, across both columns.
    Scope(Span),
    /// The line under the title: where the character is.
    Subtitle(Span),
    /// The card's title: the character, large, and its code point.
    Title(Span, Span),
}

// ========================================================================
// App: the token card misty draws
// ========================================================================

impl App {
    /// The token inspector's card the last frame worked out, as a layer of
    /// the window's tree hung by the cursor: it only paints, so every press
    /// goes on to what is under it.
    pub(in crate::window) fn token_card_layer(&self) -> Option<Layer<'_, App>> {
        let view = self.parts.drawn_token_inspect.as_ref()?;
        let rows = rows_of(view);
        let (x, top, bottom) = view.anchor;
        let card = canvas(move |frame, _, theme| {
            let anchor = Rect::new(x, top, frame.cell_metrics().width, bottom - top);
            let _ = draw_card(frame, &rows, anchor, theme);
        })
        .name(CARD_NAME);
        Some(overlay(Element::from(card)))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The card's rows for `view`: a header of the character, large, its code
/// point, and under them its language and place; then the theme rule, its
/// color, and its style; then each scope, innermost first and bold, as it
/// is the one the theme colors the token by.
fn rows_of(view: &TokenInspectView) -> Vec<CardRow> {
    let plain = TextColor::Token(ThemeToken::Foreground);
    let muted = TextColor::Token(ThemeToken::Muted);
    let words = |text: &str| Span::new(text.to_owned(), plain);
    let code = |text: Option<&str>| match text {
        Some(text) => Span::new(text.to_owned(), plain).family(FontFamily::Monospace),
        None => Span::new(NONE, muted),
    };
    let field = |label, value| CardRow::Field {
        label,
        swatch: None,
        value,
    };
    let (glyph, point) = glyph_and_point(&view.character);
    let glyph = match glyph.trim().is_empty() {
        true => Span::new(BLANK, muted).size(TextSize::Scale(TITLE_SCALE)),
        false => as_drawn(Span::new(glyph, plain), view)
            .family(FontFamily::Monospace)
            .size(TextSize::Scale(TITLE_SCALE)),
    };
    let point = Span::new(format!("  {point}"), muted);
    let place = format!("{} \u{b7} {}", view.language, view.position);
    let mut rows = vec![
        CardRow::Title(glyph, point),
        CardRow::Subtitle(Span::new(place, muted)),
        CardRow::Divider,
        CardRow::Heading("Theme"),
        field("Rule", code(view.color_rule.as_deref())),
        CardRow::Field {
            label: "Color",
            swatch: view.foreground_hex.as_deref().and_then(parse_hex),
            value: code(view.foreground_hex.as_deref()),
        },
        field(
            "Style",
            view.style.as_deref().map_or_else(|| code(None), words),
        ),
        CardRow::Heading("Scopes"),
    ];
    match view.scopes.is_empty() {
        true => rows.push(CardRow::Scope(code(None))),
        false => rows.extend(view.scopes.iter().rev().enumerate().map(|(depth, scope)| {
            let span = Span::new(scope.clone(), plain).family(FontFamily::Monospace);
            CardRow::Scope(match depth {
                0 => span.bold(),
                _ => span,
            })
        })),
    }
    rows
}

/// Draws `rows` as a card over `frame`'s overlay, hung under `anchor` (over
/// it where there is no room below): labels muted in a column as wide as
/// the widest, values beside them, headings in the accent color. The card
/// is one size whatever the token, as wide as its values may grow and as
/// tall as [`SCOPE_LINES`] scopes take, so it holds still as the cursor
/// moves; only a longer value or more scopes grow it. Returns where it was
/// drawn.
fn draw_card(frame: &mut Frame, rows: &[CardRow], anchor: Rect, theme: &Theme) -> Rect {
    let scale = frame.scale_factor() as f32;
    let px = |logical: f32| (logical * scale).round();
    let (padding, gap, section_gap) = (px(PADDING), px(COLUMN_GAP), px(SECTION_GAP));
    let stroke = scale.round().max(1.0);
    let line = frame.ui_line_height();
    let swatch_side = (line * SWATCH_SHARE).round();
    let muted = TextColor::Token(ThemeToken::Muted);
    let accent = TextColor::Token(ThemeToken::Accent);
    let label_of = |text: &str| Paragraph::new().with(Span::new(text.to_owned(), muted));
    let heading_of = |text: &str| Paragraph::new().with(Span::new(text.to_owned(), accent).bold());
    let para = |span: &Span| Paragraph::new().with(span.clone());
    let labels = rows.iter().filter_map(|row| match row {
        CardRow::Field { label, .. } => Some(frame.paragraph_width(&label_of(label))),
        _ => None,
    });
    let label_width = labels.fold(0.0_f32, f32::max).ceil();
    let swatch_room = |swatch: &Option<Rgb>| match swatch {
        Some(_) => swatch_side + px(PADDING / 2.0),
        None => 0.0,
    };
    let inner = (label_width + gap + px(MAX_VALUE_WIDTH)).ceil();
    let value_x = label_width + gap;
    let heights: Vec<f32> = rows
        .iter()
        .enumerate()
        .map(|(at, row)| match row {
            CardRow::Field { swatch, value, .. } => frame
                .measure_paragraph(&para(value), inner - value_x - swatch_room(swatch))
                .max(line),
            CardRow::Heading(_) if at > 0 && rows[at - 1] != CardRow::Divider => line + section_gap,
            CardRow::Heading(_) => line,
            CardRow::Scope(scope) => frame.measure_paragraph(&para(scope), inner).max(line),
            CardRow::Title(glyph, point) => frame
                .measure_paragraph(&title_of(glyph, point), inner)
                .max(line),
            CardRow::Subtitle(_) => line,
            CardRow::Divider => 2.0 * section_gap + stroke,
        })
        .collect();
    let inset = Popup::inset(&theme.shape, frame.scale_factor());
    let width = inner + 2.0 * (padding + inset);
    let scopes = rows
        .iter()
        .filter(|row| matches!(row, CardRow::Scope(_)))
        .count();
    let room = SCOPE_LINES.saturating_sub(scopes) as f32 * line;
    let height = heights.iter().sum::<f32>() + room + 2.0 * (padding + inset);
    let popup = Popup::new(anchor, width, height, PopupSide::Below, frame.bounds());
    let content = popup.content(&theme.shape, frame.scale_factor());
    let (left, mut top) = (content.x + padding, content.y + padding);
    let open = popup.open(frame, theme);
    frame.overlay(|frame| {
        for (row, height) in rows.iter().zip(&heights) {
            match row {
                CardRow::Field {
                    label,
                    swatch,
                    value,
                } => {
                    let rect = Rect::new(left, top, label_width, line);
                    frame.draw_paragraph(&label_of(label), rect, theme);
                    let mut x = left + value_x;
                    if let Some(color) = swatch {
                        let y = top + ((line - swatch_side) / 2.0).round();
                        let rect = Rect::new(x, y, swatch_side, swatch_side);
                        frame.fill_rect(rect, theme.border);
                        frame.fill_rect(inset_by(rect, scale), *color);
                        x += swatch_room(&Some(*color));
                    }
                    let rect = Rect::new(x, top, left + inner - x, *height);
                    frame.draw_paragraph(&para(value), rect, theme);
                }
                CardRow::Heading(title) => {
                    let y = top + height - line;
                    let rect = Rect::new(left, y, inner, line);
                    frame.draw_paragraph(&heading_of(title), rect, theme);
                }
                CardRow::Scope(scope) | CardRow::Subtitle(scope) => {
                    let rect = Rect::new(left, top, inner, *height);
                    frame.draw_paragraph(&para(scope), rect, theme);
                }
                CardRow::Title(glyph, point) => {
                    let rect = Rect::new(left, top, inner, *height);
                    frame.draw_paragraph(&title_of(glyph, point), rect, theme);
                }
                CardRow::Divider => {
                    let y = (top + section_gap).round();
                    let rect = Rect::new(content.x, y, content.width, stroke);
                    frame.fill_rect(rect, theme.border);
                }
            }
            top += height;
        }
    });
    frame.close_box(open);
    popup.rect()
}

/// `rect` shrunk by one physical pixel at `scale` on every side: a swatch's
/// fill inside its border, so a color like the card's own still shows.
fn inset_by(rect: Rect, scale: f32) -> Rect {
    let edge = scale.round().max(1.0);
    Rect::new(
        rect.x + edge,
        rect.y + edge,
        (rect.width - 2.0 * edge).max(0.0),
        (rect.height - 2.0 * edge).max(0.0),
    )
}

/// The character and its code point in `character`, as
/// [`TokenInspectData::format_char`](winter_model::editor::TokenInspectData::format_char)
/// writes them (`'f' (U+0066)`): the character without its quotes, and
/// `U+0066`. Text in no such shape is all character.
fn glyph_and_point(character: &str) -> (&str, &str) {
    let Some((glyph, point)) = character.rsplit_once(" (") else {
        return (character, "");
    };
    let glyph = glyph
        .strip_prefix('\'')
        .and_then(|glyph| glyph.strip_suffix('\''))
        .unwrap_or(glyph);
    (glyph, point.trim_end_matches(')'))
}

/// `span` as the inspected character is drawn where it is: in the token's
/// color, and bold, italic, underlined, or struck through as its style
/// says. Faint is left out, being a fade toward the pane's background,
/// which the card is not on.
fn as_drawn(span: Span, view: &TokenInspectView) -> Span {
    let span = match view.foreground_hex.as_deref().and_then(parse_hex) {
        Some(color) => Span {
            color: TextColor::Rgba(Rgba::from(color)),
            ..span
        },
        None => span,
    };
    let style = view.style.as_deref().unwrap_or_default();
    let has = |word: &str| style.split_whitespace().any(|part| part == word);
    Span {
        bold: has("bold"),
        italic: has("italic"),
        strikethrough: has("strikethrough"),
        underline: has("underline"),
        ..span
    }
}

/// The title's paragraph: the character, then its code point.
fn title_of(glyph: &Span, point: &Span) -> Paragraph {
    Paragraph::new().with(glyph.clone()).with(point.clone())
}

/// The color `#rrggbb` names.
fn parse_hex(hex: &str) -> Option<Rgb> {
    let parsed = crate::render::ThemeRgb::parse_hex(hex)?;
    Some(Rgb::new(parsed.r, parsed.g, parsed.b))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn muted() -> TextColor {
        TextColor::Token(ThemeToken::Muted)
    }

    fn view() -> TokenInspectView {
        TokenInspectView {
            anchor: (0.0, 0.0, 20.0),
            character: "'a' (U+0061)".into(),
            color_rule: Some("keyword".into()),
            foreground_hex: Some("#c678dd".into()),
            language: "Rust".into(),
            position: "ln 1, col 1".into(),
            scopes: vec!["source.rust".into(), "keyword.control".into()],
            style: None,
        }
    }

    #[test]
    fn test_words_are_in_the_interface_font_and_only_code_in_monospace() {
        let rows = rows_of(&view());
        let value = |label: &str| {
            rows.iter().find_map(|row| match row {
                CardRow::Field {
                    label: l, value, ..
                } if *l == label => Some(value.clone()),
                _ => None,
            })
        };
        let family = |label: &str| value(label).expect("a row").family;
        assert_eq!(family("Rule"), FontFamily::Monospace);
        let title = rows.iter().find_map(|row| match row {
            CardRow::Title(glyph, point) => Some([glyph.clone(), point.clone()]),
            _ => None,
        });
        let title = title.expect("a title");
        assert_eq!(title[0].text, "a", "the character, unquoted");
        assert_eq!(title[0].family, FontFamily::Monospace);
        assert_eq!(
            title[0].color,
            TextColor::Rgba(Rgba::new(0xc6, 0x78, 0xdd, 255)),
            "in the token's color"
        );
        assert!(!title[0].bold, "not bold, as the token is not");
        assert_eq!(title[1].text.trim(), "U+0061");
        assert!(
            rows.iter()
                .any(|row| *row == CardRow::Subtitle(Span::new("Rust \u{b7} ln 1, col 1", muted()))),
            "language and place under it"
        );
        assert_eq!(
            value("Style").expect("a row").text,
            NONE,
            "no style says so"
        );
    }

    #[test]
    fn test_the_character_wears_the_token_s_style() {
        let styled = TokenInspectView {
            style: Some("bold italic underline".into()),
            ..view()
        };
        let rows = rows_of(&styled);
        let glyph = rows.iter().find_map(|row| match row {
            CardRow::Title(glyph, _) => Some(glyph.clone()),
            _ => None,
        });
        let glyph = glyph.expect("a title");
        assert!(glyph.bold && glyph.italic && glyph.underline);
        assert!(!glyph.strikethrough, "only what the style names");
    }

    #[test]
    fn test_the_card_keeps_its_size_from_token_to_token() {
        let theme = Theme::dark();
        let window = misty::testing::TestWindow::new(900, 600);
        let mut rects = Vec::new();
        let long = TokenInspectView {
            character: "'\\n' (U+000A)".into(),
            language: "Markdown".into(),
            scopes: vec![
                "text.html.markdown".into(),
                "meta.paragraph.markdown".into(),
                "markup.bold.markdown".into(),
                "punctuation.definition.bold.markdown".into(),
            ],
            style: Some("bold italic".into()),
            ..view()
        };
        let Some(_) = window.render(|frame| {
            let anchor = Rect::new(20.0, 20.0, 8.0, 16.0);
            rects.push(draw_card(frame, &rows_of(&view()), anchor, &theme));
            rects.push(draw_card(frame, &rows_of(&long), anchor, &theme));
        }) else {
            return;
        };
        assert_eq!(rects[0], rects[1]);
    }

    #[test]
    fn test_the_drawn_card_shows_the_token_s_color_in_its_swatch() {
        let theme = Theme::dark();
        let window = misty::testing::TestWindow::new(600, 400);
        let mut drawn_at = None;
        let Some(snapshot) = window.render(|frame| {
            let anchor = Rect::new(20.0, 20.0, 8.0, 16.0);
            draw_card(frame, &rows_of(&view()), anchor, &theme);
            drawn_at = Some(frame.ui_line_height());
        }) else {
            return;
        };
        let line = drawn_at.expect("drawn");
        let purple = Rgb::new(0xc6, 0x78, 0xdd);
        let found = (0..400u32)
            .flat_map(|y| (0..600u32).map(move |x| (x, y)))
            .any(|(x, y)| snapshot.pixel(x as f32, y as f32) == purple);
        assert!(line > 0.0);
        assert!(found, "the swatch is drawn in the token's color");
    }

    #[test]
    fn test_the_color_has_its_swatch_and_scopes_run_innermost_first_and_bold() {
        let rows = rows_of(&view());
        let swatch = rows.iter().find_map(|row| match row {
            CardRow::Field {
                label: "Color",
                swatch,
                ..
            } => Some(*swatch),
            _ => None,
        });
        assert_eq!(swatch, Some(Some(Rgb::new(0xc6, 0x78, 0xdd))));
        let scopes: Vec<Span> = rows
            .iter()
            .filter_map(|row| match row {
                CardRow::Scope(scope) => Some(scope.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(scopes[0].text, "keyword.control", "innermost first");
        assert!(
            scopes[0].bold && !scopes[1].bold,
            "the innermost stands out"
        );
    }

    #[test]
    fn test_the_tree_draws_the_card_and_it_names_its_rule() {
        let mut app = App::new();
        let window = misty::testing::TestWindow::new(1000, 700);
        app.parts.drawn_token_inspect = Some(view());
        let text = crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        for words in ["Scopes", "keyword"] {
            assert!(
                text.iter().any(|shown| shown == words),
                "{words:?} in {text:?}"
            );
        }
    }
}
