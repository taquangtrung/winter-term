//! A page's text as lines of characters, each with its box, for the cursor
//! to move over and the marks to be drawn on.
//!
//! A PDF gives no lines, words, or spaces, only glyphs placed on the page.
//! pdfty puts them together, in the order a reader takes them in; here they
//! become the lines the viewer steps through.

use std::collections::HashSet;

use pdfty::Rect;
use pdfty::text::{self, TextRotation, TextWord};

// ========================================================================
// Constants
// ========================================================================

/// How far below the baseline a character's box reaches, as a share of its
/// font size: a box standing on the baseline would cut off every descender.
pub const DESCENT_RATIO: f32 = 0.2;

/// How much wider than the page's usual line gap a gap has to be to start a
/// paragraph.
const PARAGRAPH_GAP_MULTIPLIER: f32 = 1.6;

// ========================================================================
// Data Structures
// ========================================================================

/// A page's text, as lines in reading order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageText {
    /// The lines that start a paragraph.
    pub breaks: HashSet<usize>,
    pub lines: Vec<Line>,
}

/// One line: its characters, and a box for each.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Where its baseline is, along the way the lines of its text follow one
    /// another: down the page, but for text turned on it.
    pub across: f32,
    /// One per character of `text`.
    pub boxes: Vec<CharBox>,
    /// Which way it runs.
    pub rotation: TextRotation,
    pub text: Vec<char>,
}

/// Where a character stands: from its baseline's start, `width` along and
/// `height` its font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharBox {
    pub height: f32,
    pub width: f32,
    pub x: f32,
    pub y: f32,
}

// ========================================================================
// CharBox
// ========================================================================

impl CharBox {
    /// The box the glyph's ink falls in, as `(left, top, width, height)`:
    /// moved down off the baseline by a font's usual descent.
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let top = self.y - self.height * (1.0 - DESCENT_RATIO);
        (self.x, top, self.width, self.height)
    }

    /// `bounds`, measured up from the bottom of a page `height` points high.
    fn read(bounds: &Rect, height: f32) -> Self {
        let size = (bounds.y1 - bounds.y0) as f32;
        Self {
            height: size,
            width: (bounds.x1 - bounds.x0) as f32,
            x: bounds.x0 as f32,
            y: height - bounds.y0 as f32 - size * DESCENT_RATIO,
        }
    }

    /// The space between this character and `next` of a line running as
    /// `rotation` says, whichever side it is on; of no length between two
    /// that touch.
    fn gap_to(&self, next: &Self, rotation: TextRotation) -> Self {
        let between = |start: f32, length: f32, next: f32, next_length: f32| {
            let (end, next_end) = (start + length, next + next_length);
            match next_end <= start {
                true => (next_end, start - next_end),
                false => (end, (next - end).max(0.0)),
            }
        };
        if !is_sideways(rotation) {
            let (x, width) = between(self.x, self.width, next.x, next.width);
            return Self { width, x, ..*self };
        }
        let (top, next_top) = (self.bounds().1, next.bounds().1);
        let (top, height) = between(top, self.height, next_top, next.height);
        Self {
            height,
            y: top + height * (1.0 - DESCENT_RATIO),
            ..*self
        }
    }
}

// ========================================================================
// Line
// ========================================================================

impl Line {
    /// The box from the first character to the last, as `(left, top,
    /// width, height)`, or `None` for a line with none.
    pub fn bounds(&self) -> Option<(f32, f32, f32, f32)> {
        self.span(0, self.boxes.len())
    }

    /// The box around characters `from` through `to`, as `(left, top,
    /// width, height)`, an end past the last stopping there. Taken around
    /// all of them: in a line of two scripts, those between may stand
    /// outside its ends.
    pub fn span(&self, from: usize, to: usize) -> Option<(f32, f32, f32, f32)> {
        let last = self.boxes.len().checked_sub(1)?;
        self.boxes[from.min(last)..=to.min(last)]
            .iter()
            .map(CharBox::bounds)
            .reduce(union)
    }

    /// The character nearest to `(x, y)` along the line, the first of two.
    pub fn nearest(&self, (x, y): (f32, f32)) -> usize {
        let away = |at: &CharBox| {
            let (left, top, width, height) = at.bounds();
            match is_sideways(self.rotation) {
                true => (top - y).max(y - top - height).max(0.0),
                false => (left - x).max(x - left - width).max(0.0),
            }
        };
        let boxes = self.boxes.iter().enumerate();
        boxes
            .min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)))
            .map_or(0, |(index, _)| index)
    }

    /// The line of `words` running as `rotation` says on `baseline`, both
    /// measured up from the bottom of a page `height` points high; the
    /// baseline of one running up or down the page, from its left.
    fn read(words: &[TextWord], baseline: f64, rotation: TextRotation, height: f32) -> Self {
        let mut text = Vec::new();
        let mut boxes: Vec<CharBox> = Vec::new();
        for word in words {
            let mut placed = word
                .char_bounds
                .iter()
                .map(|bounds| CharBox::read(bounds, height))
                .peekable();
            if let (Some(last), Some(next)) = (boxes.last().copied(), placed.peek()) {
                text.push(' ');
                boxes.push(last.gap_to(next, rotation));
            }
            text.extend(word.text.chars());
            boxes.extend(placed);
        }
        let baseline = baseline as f32;
        Self {
            across: match rotation {
                TextRotation::Clockwise => -baseline,
                TextRotation::Counterclockwise | TextRotation::UpsideDown => baseline,
                TextRotation::Upright => height - baseline,
            },
            boxes,
            rotation,
            text,
        }
    }
}

// ========================================================================
// PageText
// ========================================================================

impl PageText {
    /// A page reading `lines`, in that order.
    pub fn new(lines: Vec<Line>) -> Self {
        Self {
            breaks: paragraph_breaks(&lines),
            lines,
        }
    }

    /// `page`, the text of a page `height` points high whose boxes are
    /// measured up from its bottom.
    pub fn read(page: &text::PageText, height: f32) -> Self {
        let lines = page.blocks.iter().flat_map(|block| &block.lines);
        Self::new(
            lines
                .map(|line| Line::read(&line.words, line.baseline, line.rotation, height))
                .collect(),
        )
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The smallest box holding both `(left, top, width, height)` boxes.
pub fn union(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let left = a.0.min(b.0);
    let top = a.1.min(b.1);
    let right = (a.0 + a.2).max(b.0 + b.2);
    let bottom = (a.1 + a.3).max(b.1 + b.3);
    (left, top, right - left, bottom - top)
}

/// Whether text turned as `rotation` says runs up or down the page.
fn is_sideways(rotation: TextRotation) -> bool {
    match rotation {
        TextRotation::Clockwise | TextRotation::Counterclockwise => true,
        TextRotation::Upright | TextRotation::UpsideDown => false,
    }
}

/// The lines that start a paragraph: those after a gap much wider than the
/// page's usual one, those running another way than the one before, and the
/// first of each block after the first.
fn paragraph_breaks(lines: &[Line]) -> HashSet<usize> {
    let gap = |from: &Line, to: &Line| match from.rotation == to.rotation {
        true => to.across - from.across,
        false => 0.0,
    };
    let gaps: Vec<f32> = lines
        .windows(2)
        .map(|pair| gap(&pair[0], &pair[1]))
        .collect();
    let mut positive: Vec<f32> = gaps.iter().copied().filter(|gap| *gap > 0.0).collect();
    positive.sort_by(f32::total_cmp);
    let Some(median) = positive.get(positive.len() / 2).copied() else {
        return HashSet::new();
    };
    gaps.iter()
        .enumerate()
        .filter(|(_, gap)| **gap <= 0.0 || **gap > median * PARAGRAPH_GAP_MULTIPLIER)
        .map(|(at, _)| at + 1)
        .collect()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// The line `text` set from `(x, y)` at size `size`, each character and
    /// space half the size wide; none for no text.
    pub(in super::super) fn words(text: &str, x: f32, y: f32, size: f32) -> Option<Line> {
        let advance = size / 2.0;
        let boxes = text.chars().enumerate().map(|(at, _)| CharBox {
            height: size,
            width: advance,
            x: x + advance * at as f32,
            y,
        });
        (!text.is_empty()).then(|| Line {
            across: y,
            boxes: boxes.collect(),
            rotation: TextRotation::Upright,
            text: text.chars().collect(),
        })
    }

    /// A word of `text`, each character 10 points wide from `x` on, or
    /// back from it for a word read from the right.
    fn word(text: &str, x: f64, step: f64) -> TextWord {
        let char_bounds: Vec<Rect> = (0..text.chars().count())
            .map(|at| x + step * at as f64)
            .map(|x0| Rect {
                x0,
                x1: x0 + 10.0,
                y0: 88.0,
                y1: 98.0,
            })
            .collect();
        TextWord {
            bounds: char_bounds[0],
            char_bounds,
            text: text.to_string(),
        }
    }

    fn line(words: Vec<TextWord>) -> Line {
        Line::read(&words, 90.0, TextRotation::Upright, 100.0)
    }

    #[test]
    fn test_a_line_is_read_from_the_page_s_bottom_with_the_gap_as_a_space() {
        let line = line(vec![word("ab", 20.0, 10.0), word("c", 46.0, 10.0)]);
        assert_eq!(line.text, ['a', 'b', ' ', 'c']);
        assert_eq!(line.boxes[2].bounds(), (40.0, 2.0, 6.0, 10.0));
        assert_eq!(
            (line.across, line.boxes[0].y),
            (10.0, 10.0),
            "down the page"
        );
    }

    #[test]
    fn test_a_line_read_from_the_right_is_spanned_and_pointed_at_by_its_boxes() {
        // Two words read right to left: the first starts furthest right.
        let line = line(vec![word("ab", 80.0, -10.0), word("cd", 56.0, -10.0)]);
        assert_eq!(line.boxes[2].bounds(), (66.0, 2.0, 4.0, 10.0));
        assert_eq!(line.bounds(), Some((46.0, 2.0, 44.0, 10.0)));
        assert_eq!(line.nearest((85.0, 7.0)), 0);
        assert_eq!(line.nearest((50.0, 7.0)), 4);
        assert_eq!(line.nearest((0.0, 7.0)), 4, "past its end");
    }

    /// A line of `ab c` running up the page, its baseline `x` from the left.
    fn climbing(x: f64) -> Line {
        let up = |text: &str, from: f64| {
            let char_bounds: Vec<Rect> = (0..text.len())
                .map(|at| from + 10.0 * at as f64)
                .map(|y0| Rect {
                    x0: x - 8.0,
                    x1: x + 2.0,
                    y0,
                    y1: y0 + 10.0,
                })
                .collect();
            TextWord {
                bounds: char_bounds[0],
                char_bounds,
                text: text.to_string(),
            }
        };
        let words = [up("ab", 20.0), up("c", 46.0)];
        Line::read(&words, x, TextRotation::Counterclockwise, 100.0)
    }

    #[test]
    fn test_a_line_up_the_page_is_pointed_at_by_height_and_spaced_along_it() {
        let line = climbing(30.0);
        let (left, top, width, height) = line.boxes[2].bounds();
        assert_eq!((left, width), (22.0, 10.0));
        assert!((top - 54.0).abs() < 0.01 && (height - 6.0).abs() < 0.01);
        assert_eq!(line.nearest((25.0, 75.0)), 0);
        assert_eq!(line.nearest((25.0, 65.0)), 1);
        assert_eq!(line.nearest((25.0, 10.0)), 3, "past its end");
    }

    #[test]
    fn test_lines_up_the_page_are_one_paragraph_until_a_wide_gap_or_another_way_to_run() {
        let mut lines: Vec<Line> = [30.0, 44.0, 58.0, 82.0].map(climbing).into();
        lines.extend(words("upright", 10.0, 90.0, 10.0));
        assert_eq!(PageText::new(lines).breaks, HashSet::from([3, 4]));
    }

    #[test]
    fn test_a_wide_gap_between_lines_starts_a_paragraph() {
        let rows = [20.0, 34.0, 48.0, 72.0, 86.0];
        let page = PageText::new(
            rows.into_iter()
                .filter_map(|y| words("a line", 10.0, y, 10.0))
                .collect(),
        );
        assert_eq!(page.breaks, HashSet::from([3]));
    }
}
