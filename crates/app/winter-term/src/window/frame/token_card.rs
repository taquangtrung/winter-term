//! The token inspector's card: what the character under the cursor is, where
//! it is, the theme rule its color comes from, and the scopes it sits in,
//! innermost first, hung by the cursor.
//!
//! Misty draws it, its words in the interface font; only what is code (the
//! character, the rule, the color, the scopes) is in the monospace font.

use crate::render::TokenInspectView;
use misty::view::{Overlay as Layer, canvas, overlay};
use misty::widgets::DetailCard;
use misty::{
    Element, FocusId, FontFamily, Rect, Rgb, Rgba, Span, StyledText, TextColor, TextSize,
    ThemeToken, Widget,
};

use crate::window::App;

// ========================================================================
// Constants
// ========================================================================

/// What screen readers call the card.
const CARD_NAME: &str = "Token Inspector";

/// The card's id among what the window describes to screen readers.
const CARD_ID: FocusId = FocusId::new("token inspector");

/// What a row with no value of its own says.
const NONE: &str = "none";

/// How many scopes the card has room for before it grows: as many as most
/// tokens sit in, so moving the cursor leaves the card its size.
const SCOPE_LINES: usize = 6;

/// How much larger than the card's words the character under the cursor
/// is drawn at the card's top.
const TITLE_SCALE: f32 = 2.0;

/// What the title says of a character that draws nothing.
const BLANK: &str = "blank";

// ========================================================================
// App: the token card misty draws
// ========================================================================

impl App {
    /// The token inspector's card the last frame worked out, as a layer of
    /// the window's tree hung by the cursor: it only paints, so every press
    /// goes on to what is under it.
    pub(in crate::window) fn token_card_layer(&self) -> Option<Layer<'_, App>> {
        let view = self.parts.last_frame.token_inspect.as_ref()?;
        let card = canvas(move |frame, area, theme| {
            let mut card = card_of(view, frame.cell_metrics().width);
            card.draw(frame, area, theme);
            card.access(frame, CARD_ID);
        });
        Some(overlay(Element::from(card)))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The card for `view`, under its cell, `cell_width` wide: a header of the
/// character, large, its code point, and under them its language and place;
/// then the theme rule, its color, and its style; then each scope.
fn card_of(view: &TokenInspectView, cell_width: f32) -> DetailCard {
    let (x, top, bottom) = view.anchor;
    let anchor = Rect::new(x, top, cell_width, bottom - top);
    let place = format!("{} \u{b7} {}", view.language, view.position);
    let color = code(view.foreground_hex.as_deref());
    let style = match view.style.as_deref() {
        Some(style) => Span::new(style, ThemeToken::Foreground.into()),
        None => code(None),
    };
    let card = DetailCard::new(CARD_NAME, anchor)
        .with_line(title_of(view))
        .with_line(Span::new(place, ThemeToken::Muted.into()))
        .with_divider()
        .with_heading("Theme")
        .with_field("Rule", code(view.color_rule.as_deref()));
    let card = match view.foreground_hex.as_deref().and_then(parse_hex) {
        Some(swatch) => card.with_swatch_field("Color", swatch, color),
        None => card.with_field("Color", color),
    };
    let card = card
        .with_field("Style", style)
        .with_heading("Scopes")
        .with_section_lines(SCOPE_LINES);
    scopes_of(view)
        .into_iter()
        .fold(card, DetailCard::with_line)
}

/// The character under the cursor, large and as it is drawn there, then its
/// code point.
fn title_of(view: &TokenInspectView) -> StyledText {
    let (glyph, point) = glyph_and_point(&view.character);
    let glyph = match glyph.trim().is_empty() {
        true => Span::new(BLANK, ThemeToken::Muted.into()),
        false => as_drawn(Span::new(glyph, ThemeToken::Foreground.into()), view)
            .family(FontFamily::Monospace),
    };
    StyledText::from(glyph.size(TextSize::Scale(TITLE_SCALE)))
        .with(Span::new(format!("  {point}"), ThemeToken::Muted.into()))
}

/// The scopes the character sits in, innermost first and bold, as it is the
/// one the theme colors the token by; a line saying so when it is in none.
fn scopes_of(view: &TokenInspectView) -> Vec<Span> {
    if view.scopes.is_empty() {
        return vec![code(None)];
    }
    view.scopes
        .iter()
        .rev()
        .enumerate()
        .map(|(depth, scope)| match depth {
            0 => code(Some(scope)).bold(),
            _ => code(Some(scope)),
        })
        .collect()
}

/// `text` as code, or that there is none.
fn code(text: Option<&str>) -> Span {
    match text {
        Some(text) => Span::new(text, ThemeToken::Foreground.into()).family(FontFamily::Monospace),
        None => Span::new(NONE, ThemeToken::Muted.into()),
    }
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
    use misty::Theme;
    use misty::testing::TestWindow;

    use super::*;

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
    fn test_only_code_is_in_monospace_and_a_missing_value_says_so() {
        assert_eq!(code(Some("keyword")).family, FontFamily::Monospace);
        assert_eq!(code(None).text, NONE);
        assert_eq!(
            code(None).family,
            Span::new("", ThemeToken::Muted.into()).family
        );
        let title = title_of(&view());
        let [glyph, point] = title.spans() else {
            panic!("the character and its code point: {title:?}");
        };
        assert_eq!(glyph.text, "a", "the character, unquoted");
        assert_eq!(glyph.family, FontFamily::Monospace);
        assert_eq!(
            glyph.color,
            TextColor::Rgba(Rgba::new(0xc6, 0x78, 0xdd, 255)),
            "in the token's color"
        );
        assert!(!glyph.bold, "not bold, as the token is not");
        assert_eq!(point.text.trim(), "U+0061");
    }

    #[test]
    fn test_the_character_wears_the_token_s_style() {
        let title = title_of(&TokenInspectView {
            style: Some("bold italic underline".into()),
            ..view()
        });
        let glyph = &title.spans()[0];
        assert!(glyph.bold && glyph.italic && glyph.underline);
        assert!(!glyph.strikethrough, "only what the style names");
    }

    #[test]
    fn test_the_card_keeps_its_size_from_token_to_token() {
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
        let drawn_at = |view: &TokenInspectView| {
            let mut frame = TestWindow::new(900, 600).frame();
            let mut card = card_of(view, frame.cell_metrics().width);
            let area = frame.bounds();
            card.draw(&mut frame, area, &Theme::dark());
            card.rect().expect("drawn")
        };
        assert_eq!(drawn_at(&view()), drawn_at(&long));
    }

    #[test]
    fn test_the_drawn_card_shows_the_token_s_color_in_its_swatch() {
        let theme = Theme::dark();
        let Some(snapshot) = TestWindow::new(600, 400).render(|frame| {
            let mut card = card_of(&view(), frame.cell_metrics().width);
            card.draw(frame, frame.bounds(), &theme);
        }) else {
            return;
        };
        let purple = Rgb::new(0xc6, 0x78, 0xdd);
        let found = (0..400u32)
            .flat_map(|y| (0..600u32).map(move |x| (x, y)))
            .any(|(x, y)| snapshot.pixel(x as f32, y as f32) == purple);
        assert!(found, "the swatch is drawn in the token's color");
    }

    #[test]
    fn test_scopes_run_innermost_first_and_only_that_one_is_bold() {
        let scopes = scopes_of(&view());
        assert_eq!(scopes[0].text, "keyword.control", "innermost first");
        assert!(
            scopes[0].bold && !scopes[1].bold,
            "the innermost stands out"
        );
    }

    #[test]
    fn test_the_tree_draws_the_card_and_it_names_its_rule_and_place() {
        let mut app = App::new();
        let window = TestWindow::new(1000, 700);
        app.parts.last_frame.token_inspect = Some(view());
        let text = crate::window::frame::view_tree::test_support::draw(&mut app, &window);
        for words in ["Scopes", "keyword", "Rust \u{b7} ln 1, col 1"] {
            assert!(
                text.iter().any(|shown| shown == words),
                "{words:?} in {text:?}"
            );
        }
    }
}
