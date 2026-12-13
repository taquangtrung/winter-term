//! The shared key layer of the Vim foundation: one key-to-motion mapping
//! that every surface resolves through, so a key means the same motion
//! wherever it is not otherwise claimed. See [`super`] for the layering and
//! the override contract.

use winter_keys::table::{self, Binding, KeyHelp, KeyTable, Listed, TableMatch};
use winter_keys::{Key, KeyCode, Mods};

use super::motion::CursorMove;

// ========================================================================
// Constants
// ========================================================================

/// The bare motion keys, matched on the key's code alone: see
/// [`bare_motion`].
const MOTIONS: KeyTable<CursorMove> = KeyTable {
    block: "vim",
    bindings: &[
        Binding {
            action: CursorMove::Left,
            id: "left",
            keys: &["h", "<left>"],
            label: "Left",
        },
        Binding {
            action: CursorMove::Down,
            id: "down",
            keys: &["j", "<down>"],
            label: "Down",
        },
        Binding {
            action: CursorMove::Up,
            id: "up",
            keys: &["k", "<up>"],
            label: "Up",
        },
        Binding {
            action: CursorMove::Right,
            id: "right",
            keys: &["l", "<right>"],
            label: "Right",
        },
        // `|` with no count is column one, same as `0`.
        Binding {
            action: CursorMove::LineStart,
            id: "line_start",
            keys: &["0", "|", "<home>"],
            label: "Start of the line",
        },
        Binding {
            action: CursorMove::LineEnd,
            id: "line_end",
            keys: &["$", "<end>"],
            label: "End of the line",
        },
        Binding {
            action: CursorMove::FirstNonBlank,
            id: "first_non_blank",
            keys: &["^", "_"],
            label: "First non-blank of the line",
        },
        Binding {
            action: CursorMove::WordForward,
            id: "word_forward",
            keys: &["w"],
            label: "Next word",
        },
        Binding {
            action: CursorMove::WordForwardBig,
            id: "word_forward_big",
            keys: &["W"],
            label: "Next WORD",
        },
        Binding {
            action: CursorMove::WordBack,
            id: "word_back",
            keys: &["b"],
            label: "Previous word",
        },
        Binding {
            action: CursorMove::WordBackBig,
            id: "word_back_big",
            keys: &["B"],
            label: "Previous WORD",
        },
        Binding {
            action: CursorMove::WordEnd,
            id: "word_end",
            keys: &["e"],
            label: "End of the word",
        },
        Binding {
            action: CursorMove::WordEndBig,
            id: "word_end_big",
            keys: &["E"],
            label: "End of the WORD",
        },
        Binding {
            action: CursorMove::ParagraphBack,
            id: "paragraph_back",
            keys: &["{"],
            label: "Previous paragraph",
        },
        Binding {
            action: CursorMove::ParagraphForward,
            id: "paragraph_forward",
            keys: &["}"],
            label: "Next paragraph",
        },
        Binding {
            action: CursorMove::MatchingBracket,
            id: "matching_bracket",
            keys: &["%"],
            label: "Matching bracket",
        },
        Binding {
            action: CursorMove::ScreenTop,
            id: "screen_top",
            keys: &["H"],
            label: "Top of the screen",
        },
        Binding {
            action: CursorMove::ScreenMiddle,
            id: "screen_middle",
            keys: &["M"],
            label: "Middle of the screen",
        },
        Binding {
            action: CursorMove::ScreenBottom,
            id: "screen_bottom",
            keys: &["L"],
            label: "Bottom of the screen",
        },
        Binding {
            action: CursorMove::Bottom,
            id: "bottom",
            keys: &["G"],
            label: "Bottom",
        },
        Binding {
            action: CursorMove::PageDown,
            id: "page_down",
            keys: &["<next>"],
            label: "Page down",
        },
        Binding {
            action: CursorMove::PageUp,
            id: "page_up",
            keys: &["<prior>"],
            label: "Page up",
        },
    ],
    configurable: false,
    title: "Vim Motions",
};

/// The motions the layer answers beyond the bare ones: the paging chords and
/// the `g` sequence.
const CHORDS: KeyTable<CursorMove> = KeyTable {
    block: "vim.chords",
    bindings: &[
        Binding {
            action: CursorMove::Top,
            id: "top",
            keys: &["g g"],
            label: "Top",
        },
        Binding {
            action: CursorMove::HalfPageDown,
            id: "half_page_down",
            keys: &["C-d"],
            label: "Half a page down",
        },
        Binding {
            action: CursorMove::HalfPageUp,
            id: "half_page_up",
            keys: &["C-u"],
            label: "Half a page up",
        },
        Binding {
            action: CursorMove::PageDown,
            id: "page_down",
            keys: &["C-f"],
            label: "Page down",
        },
        Binding {
            action: CursorMove::PageUp,
            id: "page_up",
            keys: &["C-b"],
            label: "Page up",
        },
    ],
    configurable: false,
    title: "Vim Motions: Paging and g",
};

/// The space bar, paging as it does in a reader: a page down, and with
/// Shift a page up. See [`space_page`].
const SPACE_BAR: KeyTable<CursorMove> = KeyTable {
    block: "vim.space",
    bindings: &[
        Binding {
            action: CursorMove::PageDown,
            id: "page_down",
            keys: &["SPC"],
            label: "Page down",
        },
        Binding {
            action: CursorMove::PageUp,
            id: "page_up",
            keys: &["S-SPC"],
            label: "Page up",
        },
    ],
    configurable: false,
    title: "Vim Motions: Space Bar",
};

/// Emacs' `M-<` and `M->`, as their unshifted keys with Shift held, and
/// the `C-<home>` and `C-<end>` of editors at large: see [`buffer_end`].
const BUFFER_ENDS: KeyTable<CursorMove> = KeyTable {
    block: "vim.ends",
    bindings: &[
        Binding {
            action: CursorMove::Top,
            id: "top",
            keys: &["M-S-,", "C-<home>"],
            label: "Top",
        },
        Binding {
            action: CursorMove::Bottom,
            id: "bottom",
            keys: &["M-S-.", "C-<end>"],
            label: "Bottom",
        },
    ],
    configurable: false,
    title: "Vim Motions: Buffer Ends",
};

/// Every key table of this surface, for the Keys editor to list.
pub const KEY_TABLES: &[&dyn Listed] = &[&MOTIONS, &CHORDS, &SPACE_BAR, &BUFFER_ENDS];

// ========================================================================
// Data Structures
// ========================================================================

/// What offering a key to the shared layer produced.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VimKey {
    /// The key named a motion, which the surface should now interpret.
    Motion(CursorMove),
    /// The key opened or continued a sequence (`g` awaiting its `g`); it is
    /// spent, and nothing else should see it.
    Pending,
    /// Not a shared key: the surface keeps it.
    Unhandled,
}

/// The shared motion key state a surface keeps between keys: the `g` prefix.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VimNav {
    /// The first key of a sequence waiting for its follow key.
    pending: Option<Key>,
}

// ========================================================================
// VimNav
// ========================================================================

impl VimNav {
    /// A nav with no sequence open.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a `g` sequence is open, so the next key resolves here before
    /// the surface's own bindings see it.
    pub fn in_sequence(&self) -> bool {
        self.pending.is_some()
    }

    /// Offer one key to the shared layer. Window chords (Alt, and the Ctrl
    /// keys the layer does not bind) fall through unhandled so the host keeps
    /// them, save for the two Alt chords [`buffer_end`] claims.
    pub fn key(&mut self, key: &Key) -> VimKey {
        if let Some(motion) = buffer_end(key) {
            return VimKey::Motion(motion);
        }
        let alt_held = key.alt; // key-exact: every Alt chord is the window's, mid-sequence too
        if alt_held {
            return match buffer_end(key) {
                Some(motion) => VimKey::Motion(motion),
                None => VimKey::Unhandled,
            };
        }
        if let Some(first) = self.pending.take() {
            return match table::lookup(&CHORDS, &[first, *key]) {
                TableMatch::Exact(motion) => VimKey::Motion(motion),
                // The sequence is abandoned and the key spent, matching how a
                // stray follow key abandons dir's own two-key leaders.
                TableMatch::Miss | TableMatch::Prefix => VimKey::Pending,
            };
        }
        if let Some(motion) = space_page(key) {
            return VimKey::Motion(motion);
        }
        match table::lookup(&CHORDS, std::slice::from_ref(key)) {
            TableMatch::Exact(motion) => return VimKey::Motion(motion),
            TableMatch::Prefix => {
                self.pending = Some(*key);
                return VimKey::Pending;
            }
            TableMatch::Miss => {}
        }
        match bare_motion(key) {
            Some(motion) => VimKey::Motion(motion),
            None => VimKey::Unhandled,
        }
    }

    /// [`Self::key`] for a surface whose cursor is a whole row: a motion
    /// along a line is left unhandled, for the column cursor the window
    /// keeps on that row, save `Home` and `End`, which over a list go to its
    /// first and last rows.
    pub fn row_key(&mut self, key: &Key) -> VimKey {
        match (self.key(key), key.chord()) {
            (VimKey::Motion(_), (Mods::NONE, KeyCode::Home)) => VimKey::Motion(CursorMove::Top),
            (VimKey::Motion(_), (Mods::NONE, KeyCode::End)) => VimKey::Motion(CursorMove::Bottom),
            (VimKey::Motion(motion), _) if motion.is_along_line() => VimKey::Unhandled,
            (step, _) => step,
        }
    }

    /// Every key the layer answers, for a surface's help list.
    pub fn help() -> Vec<KeyHelp> {
        let mut rows = table::help(&MOTIONS);
        rows.extend(table::help(&CHORDS));
        rows.extend(table::help(&SPACE_BAR));
        rows.extend(table::help(&BUFFER_ENDS));
        rows
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Emacs' `M-<` and `M->`, beginning and end of the buffer, and the
/// `C-<home>` and `C-<end>` of editors at large, as the chords every surface
/// answers to beside its Vim motions, since the editors are read with every
/// set of habits and `gg`/`G` are the only way there otherwise.
///
/// Every spelling of each lands here: a layout that reports the shifted
/// punctuation (`<`, `>`), one that reports the unshifted key with a shift
/// flag (`,`, `.`), and one with `<` on a key of its own are the same chord.
pub fn buffer_end(key: &Key) -> Option<CursorMove> {
    let code = match key.chord() {
        (Mods::CTRL, code @ (KeyCode::Home | KeyCode::End)) => {
            return table::find(&BUFFER_ENDS, &Key::with_ctrl(code));
        }
        // `M-<` is Alt with Shift held: `M-,` and `C-M-<` are different chords.
        (Mods::ALT_SHIFT, code) => code,
        _ => return None,
    };
    let code = match code {
        KeyCode::Char('<') => KeyCode::Char(','),
        KeyCode::Char('>') => KeyCode::Char('.'),
        code => code,
    };
    table::find(
        &BUFFER_ENDS,
        &Key {
            shift: true,
            ..Key::with_alt(code)
        },
    )
}

/// `key` as the plain `<home>` or `<end>` it means when it is one of the
/// [`buffer_end`] chords, for a surface whose own table binds those two to
/// its first and its last row; any other key as it is.
pub fn ends_as_home_end(key: &Key) -> Key {
    match buffer_end(key) {
        Some(CursorMove::Top) => Key::plain(KeyCode::Home),
        Some(_) => Key::plain(KeyCode::End),
        None => *key,
    }
}

/// The default key-to-motion mapping every surface shares, factored out of
/// the terminal's Normal mode so a motion key resolves identically over the
/// grid, the listing, and the git view. Only a key typed with no modifier
/// is one: `S-<down>` and `s-j` are chords of their own, not `j`.
pub fn bare_motion(key: &Key) -> Option<CursorMove> {
    match key.chord() {
        (Mods::NONE, code) => table::find(&MOTIONS, &Key::plain(code)),
        _ => None,
    }
}

/// The page the space bar `key` turns: `SPC` a page down, `S-SPC` one up.
/// A space a surface has already read as the character it types (a text
/// editor's keys are) still counts, Shift and all.
pub fn space_page(key: &Key) -> Option<CursorMove> {
    // A typed space is the space bar it came from, its modifiers kept.
    let typed = Key {
        code: KeyCode::Char(' '),
        ..*key
    };
    let bar = match *key == typed {
        true => Key {
            code: KeyCode::Space,
            ..*key
        },
        false => *key,
    };
    table::find(&SPACE_BAR, &bar)
}

/// The paging chord `key` is (`C-d`, `C-u`, `C-f`, `C-b`), so the terminal's
/// own Ctrl chords page with the same keys the editors do.
pub fn chord_motion(key: &Key) -> Option<CursorMove> {
    table::find(&CHORDS, key)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(code: KeyCode) -> Key {
        Key {
            alt: false,
            code,
            ctrl: false,
            shift: false,
            sup: false,
        }
    }

    fn ctrl(c: char) -> Key {
        Key {
            alt: false,
            code: KeyCode::Char(c),
            ctrl: true,
            shift: false,
            sup: false,
        }
    }

    #[test]
    fn test_the_space_bar_pages_down_and_with_shift_up_even_once_typed() {
        let shifted = |code| Key {
            shift: true,
            ..plain(code)
        };
        assert_eq!(
            space_page(&plain(KeyCode::Space)),
            Some(CursorMove::PageDown)
        );
        assert_eq!(
            space_page(&shifted(KeyCode::Space)),
            Some(CursorMove::PageUp)
        );
        // A text editor reads the key as the space it types, Shift kept.
        assert_eq!(
            space_page(&plain(KeyCode::Char(' '))),
            Some(CursorMove::PageDown)
        );
        assert_eq!(
            space_page(&shifted(KeyCode::Char(' '))),
            Some(CursorMove::PageUp)
        );
        assert_eq!(space_page(&ctrl(' ')), None, "C-SPC is completion's");
        let mut nav = VimNav::default();
        assert_eq!(
            nav.key(&plain(KeyCode::Space)),
            VimKey::Motion(CursorMove::PageDown)
        );
        assert_eq!(
            nav.row_key(&shifted(KeyCode::Space)),
            VimKey::Motion(CursorMove::PageUp)
        );
    }

    fn alt(c: char) -> Key {
        Key {
            alt: true,
            code: KeyCode::Char(c),
            ctrl: false,
            shift: false,
            sup: false,
        }
    }

    #[test]
    fn test_the_bare_motions_match_the_terminal_normals_vocabulary() {
        // The same key resolving to the same motion everywhere is the whole
        // point of the layer: spot-check the mapping against the keys the
        // terminal's Normal mode has always used.
        let cases = [
            (KeyCode::Char('w'), CursorMove::WordForward),
            (KeyCode::Char('B'), CursorMove::WordBackBig),
            (KeyCode::Char('}'), CursorMove::ParagraphForward),
            (KeyCode::Char('$'), CursorMove::LineEnd),
            (KeyCode::Char('|'), CursorMove::LineStart),
            (KeyCode::Char('_'), CursorMove::FirstNonBlank),
            (KeyCode::Char('G'), CursorMove::Bottom),
            (KeyCode::Char('%'), CursorMove::MatchingBracket),
            (KeyCode::Home, CursorMove::LineStart),
            (KeyCode::End, CursorMove::LineEnd),
            (KeyCode::PageDown, CursorMove::PageDown),
        ];
        for (code, want) in cases {
            assert_eq!(bare_motion(&plain(code)), Some(want), "{code:?}");
        }
        assert_eq!(bare_motion(&plain(KeyCode::Char('x'))), None);
        // Prefix openers are the caller's to arm, not bare motions.
        assert_eq!(bare_motion(&plain(KeyCode::Char('f'))), None);
        assert_eq!(bare_motion(&plain(KeyCode::Char('z'))), None);
    }

    #[test]
    fn test_a_bare_motion_with_a_modifier_is_declined() {
        // Regression: the motion was read off the code alone, so `S-<down>`
        // and `s-j` moved as `<down>` and `j` did.
        let mut nav = VimNav::new();
        let shift_down = Key {
            shift: true,
            ..plain(KeyCode::Down)
        };
        let super_j = Key {
            sup: true,
            ..plain(KeyCode::Char('j'))
        };
        assert_eq!(nav.key(&shift_down), VimKey::Unhandled);
        assert_eq!(nav.key(&super_j), VimKey::Unhandled);
        assert_eq!(nav.key(&ctrl('j')), VimKey::Unhandled);
        assert_eq!(
            nav.key(&plain(KeyCode::Char('G'))),
            VimKey::Motion(CursorMove::Bottom)
        );
    }

    #[test]
    fn test_gg_completes_and_a_stray_follow_key_abandons() {
        let mut nav = VimNav::new();
        assert_eq!(nav.key(&plain(KeyCode::Char('g'))), VimKey::Pending);
        assert!(nav.in_sequence());
        assert_eq!(
            nav.key(&plain(KeyCode::Char('g'))),
            VimKey::Motion(CursorMove::Top)
        );
        assert!(!nav.in_sequence(), "the sequence resolved");

        nav.key(&plain(KeyCode::Char('g')));
        assert_eq!(
            nav.key(&plain(KeyCode::Char('!'))),
            VimKey::Pending,
            "a stray follow key is spent, abandoning the sequence"
        );
        assert!(!nav.in_sequence());
        assert_eq!(
            nav.key(&plain(KeyCode::Char('w'))),
            VimKey::Motion(CursorMove::WordForward),
            "the next key starts fresh"
        );
    }

    #[test]
    fn test_the_editor_chords_and_the_window_chords_fall_through() {
        let mut nav = VimNav::new();
        assert_eq!(
            nav.key(&ctrl('d')),
            VimKey::Motion(CursorMove::HalfPageDown)
        );
        assert_eq!(nav.key(&ctrl('f')), VimKey::Motion(CursorMove::PageDown));
        // Window chords the layer does not bind stay with the host.
        assert_eq!(nav.key(&alt('h')), VimKey::Unhandled);
        assert_eq!(nav.key(&ctrl('x')), VimKey::Unhandled);
    }

    #[test]
    fn test_a_paging_chord_with_an_extra_modifier_is_declined() {
        // `C-S-d` is the window's `dir_page`, not a half page down.
        let mut nav = VimNav::new();
        for code in ['d', 'u', 'f', 'b'] {
            let shifted = Key {
                shift: true,
                sup: false,
                ..ctrl(code)
            };
            let alted = Key {
                alt: true,
                ..ctrl(code)
            };
            assert_eq!(nav.key(&shifted), VimKey::Unhandled, "ctrl-shift-{code}");
            assert_eq!(nav.key(&alted), VimKey::Unhandled, "ctrl-alt-{code}");
        }
        let ctrl_alt_end = Key {
            ctrl: true,
            ..alt('>')
        };
        assert_eq!(buffer_end(&ctrl_alt_end), None);
    }

    #[test]
    fn test_every_motion_key_is_spelled_right() {
        for keys in [&MOTIONS, &CHORDS, &BUFFER_ENDS] {
            assert_eq!(table::invalid_specs(keys), Vec::<&str>::new());
        }
    }

    #[test]
    fn test_the_emacs_buffer_ends_resolve_however_the_layout_spells_them() {
        // `M-<` and `M->` reach the top and the bottom whether the layout
        // reports the shifted punctuation or the unshifted key with a shift
        // flag, and the two chords are claimed from the Alt keys the layer
        // otherwise leaves to the window.
        let shifted = |c: char| Key {
            alt: true,
            code: KeyCode::Char(c),
            ctrl: false,
            shift: true,
            sup: false,
        };
        assert_eq!(
            buffer_end(&Key {
                shift: true,
                ..alt('<')
            }),
            Some(CursorMove::Top)
        );
        assert_eq!(
            buffer_end(&Key {
                shift: true,
                ..alt('>')
            }),
            Some(CursorMove::Bottom)
        );
        assert_eq!(buffer_end(&shifted(',')), Some(CursorMove::Top));
        assert_eq!(buffer_end(&shifted('.')), Some(CursorMove::Bottom));

        // A layout with `<` on a key of its own types it without Shift, and
        // that is still `M-<`.
        assert_eq!(buffer_end(&alt('<')), Some(CursorMove::Top));

        // `C-<home>` and `C-<end>` are the same two ends; with more held they
        // are chords of their own.
        assert_eq!(
            buffer_end(&Key::with_ctrl(KeyCode::Home)),
            Some(CursorMove::Top)
        );
        assert_eq!(
            buffer_end(&Key::with_ctrl(KeyCode::End)),
            Some(CursorMove::Bottom)
        );
        let ctrl_shift_end = Key {
            shift: true,
            ..Key::with_ctrl(KeyCode::End)
        };
        assert_eq!(buffer_end(&ctrl_shift_end), None);
        assert_eq!(
            VimNav::new().key(&Key::with_ctrl(KeyCode::Home)),
            VimKey::Motion(CursorMove::Top)
        );

        // A surface whose own table binds `<home>` and `<end>` reads them all
        // as those two, and any other key as it is.
        assert_eq!(
            ends_as_home_end(&Key::with_ctrl(KeyCode::End)),
            Key::plain(KeyCode::End)
        );
        assert_eq!(ends_as_home_end(&shifted(',')), Key::plain(KeyCode::Home));
        assert_eq!(ends_as_home_end(&alt(',')), alt(','));

        // Without Alt they are ordinary text, and an unshifted comma is a key
        // of its own.
        assert_eq!(buffer_end(&plain(KeyCode::Char('<'))), None);
        assert_eq!(buffer_end(&alt(',')), None);

        let mut nav = VimNav::new();
        assert_eq!(
            nav.key(&Key {
                shift: true,
                ..alt('>')
            }),
            VimKey::Motion(CursorMove::Bottom)
        );
    }
}
