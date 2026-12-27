//! What the Debug Console holds: what the program and its debugger wrote,
//! the expressions typed and what each came to, line by line.

use winter_dap::protocol::{Output, OutputFrom};

// ========================================================================
// Constants
// ========================================================================

/// The most lines kept, and how many go at once past it, so that a program
/// writing without end does not move every line for each it writes.
const MAX_LINES: usize = 10_000;
const DROPPED_LINES: usize = 2_000;

/// The longest a line grows before it is broken.
const MAX_LINE_CHARS: usize = 4_000;

/// What starts an escape sequence, and what rings.
const ESCAPE: char = '\u{1b}';
const BELL: char = '\u{7}';

/// What leads an expression typed.
const TYPED_MARK: &str = "\u{203a} ";

// ========================================================================
// Data Structures
// ========================================================================

/// The lines, oldest first.
#[derive(Debug, Default)]
pub(in crate::window) struct Console {
    lines: Vec<ConsoleLine>,
    /// Counts the changes, for the view to know it is behind.
    revision: u64,
    /// Counts the times lines went, which moves all the others.
    shifts: u64,
}

/// One line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) struct ConsoleLine {
    pub(in crate::window) kind: LineKind,
    pub(in crate::window) text: String,
    /// Whether it has ended, so that what is written next starts another.
    ended: bool,
}

/// What a line is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) enum LineKind {
    /// Said by the debugger or by Winter.
    Aside,
    /// Written by the program to its error stream, or an error.
    Error,
    /// What an expression came to.
    Result,
    /// Written by the program.
    Program,
    /// An expression typed.
    Typed,
}

// ========================================================================
// Console Implementations
// ========================================================================

impl Console {
    /// Every line.
    pub(in crate::window) fn lines(&self) -> &[ConsoleLine] {
        &self.lines
    }

    /// Counts the changes; the second counts the times lines went.
    pub(in crate::window) fn revision(&self) -> (u64, u64) {
        (self.revision, self.shifts)
    }

    /// Take `output`, which may end in the middle of a line.
    pub(in crate::window) fn write(&mut self, output: &Output) {
        let kind = match output.from {
            OutputFrom::Adapter => LineKind::Aside,
            OutputFrom::Program => LineKind::Program,
            OutputFrom::ProgramError => LineKind::Error,
        };
        self.append(kind, &output.text);
    }

    /// Say `text`, whole lines of `kind`.
    pub(in crate::window) fn say(&mut self, kind: LineKind, text: &str) {
        self.end_line();
        let text = match kind {
            LineKind::Typed => format!("{TYPED_MARK}{text}"),
            LineKind::Aside | LineKind::Error | LineKind::Result | LineKind::Program => {
                text.to_string()
            }
        };
        self.append(kind, &text);
        self.end_line();
    }

    /// Forget every line.
    pub(in crate::window) fn clear(&mut self) {
        self.lines.clear();
        self.revision += 1;
        self.shifts += 1;
    }

    /// End the last line.
    fn end_line(&mut self) {
        if let Some(last) = self.lines.last_mut() {
            last.ended = true;
        }
    }

    /// Write `text` on the last line where that is of `kind` and has not
    /// ended, and on lines after it.
    fn append(&mut self, kind: LineKind, text: &str) {
        for piece in text.split_inclusive('\n') {
            let ended = piece.ends_with('\n');
            let piece = plain(piece);
            match self.lines.last_mut() {
                Some(last)
                    if last.kind == kind && !last.ended && last.text.len() < MAX_LINE_CHARS =>
                {
                    last.text.push_str(&piece);
                    last.ended = ended;
                }
                _ => self.lines.push(ConsoleLine {
                    ended,
                    kind,
                    text: piece,
                }),
            }
        }
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..DROPPED_LINES);
            self.shifts += 1;
        }
        self.revision += 1;
    }
}

// ========================================================================
// Functions
// ========================================================================

/// `text` with no escape sequences and no control characters, a tab as the
/// spaces it stands for.
fn plain(text: &str) -> String {
    let mut said = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ESCAPE => match chars.next() {
                // A control sequence, to its final letter.
                Some('[') => {
                    chars.by_ref().find(|c| ('\u{40}'..='\u{7e}').contains(c));
                }
                // An operating system command, to its bell or `ESC \`.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == BELL || (c == ESCAPE && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => said.push_str("    "),
            c if c.is_control() => {}
            c => said.push(c),
        }
    }
    said
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn wrote(text: &str) -> Output {
        Output {
            from: OutputFrom::Program,
            text: text.to_string(),
        }
    }

    fn texts(console: &Console) -> Vec<&str> {
        let lines = console.lines().iter();
        lines.map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn test_output_in_pieces_makes_whole_lines_apart_from_what_is_typed() {
        let mut console = Console::default();
        console.write(&wrote("one "));
        console.write(&wrote("two\nthr"));
        console.say(LineKind::Typed, "x");
        console.say(LineKind::Result, "5");
        console.write(&wrote("ee\n\n"));
        assert_eq!(
            texts(&console),
            ["one two", "thr", "\u{203a} x", "5", "ee", ""]
        );
    }

    #[test]
    fn test_colors_and_links_leave_only_their_words() {
        let mut console = Console::default();
        console.write(&wrote(
            "\u{1b}[1;31mred\u{1b}[0m\r\n\u{1b}]8;;http://x\u{1b}\\link\u{1b}]8;;\u{7}\n",
        ));
        assert_eq!(texts(&console), ["red", "link"]);
    }

    #[test]
    fn test_endless_output_keeps_the_newest_lines() {
        let mut console = Console::default();
        let (_, before) = console.revision();
        for at in 0..=MAX_LINES {
            console.write(&wrote(&format!("{at}\n")));
        }
        assert!(console.lines().len() <= MAX_LINES);
        let last = MAX_LINES.to_string();
        assert_eq!(texts(&console).last(), Some(&last.as_str()));
        assert_ne!(console.revision().1, before, "the others have moved");
    }
}
