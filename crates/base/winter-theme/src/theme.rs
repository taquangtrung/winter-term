//! Terminal color theme: all visual colors used by the GPU renderer. The
//! built-in presets are read from their theme files in `builtin/themes`; user
//! overrides are applied by the app layer from the settings file.

use std::sync::LazyLock;

use crate::syntax::SyntaxColors;
use crate::theme_file::{DARK_THEME, LIGHT_THEME, builtin_theme};

// ========================================================================
// Constants
// ========================================================================

/// How CSS's translucent color opens, which a theme file may write a color
/// as: `rgba(255, 122, 0, 0.5)`.
const RGBA_OPEN: &str = "rgba(";

/// How far the title bar band is pulled from the background toward black, on
/// a dark background and on a light one: enough to read as a band of its own,
/// little enough that it belongs with the terminal under it. The presets use
/// the same proportions, so every theme's band sits the same way.
/// How far dim text (an editor's line numbers, its metadata) is blended from
/// the foreground toward the background.
pub const PAGE_DIM_MIX: f32 = 0.45;

/// How far the accent is brightened toward the foreground for the spinner of
/// work under way, where a theme names no color for it.
const BUSY_MIX: f32 = 0.3;

/// The orange of the spinner of work left running in the background,
/// where a theme names no color for it: for a dark background, then a
/// light one.
const RUNNING_ON_DARK: Rgb = Rgb::new(0xfa, 0xb3, 0x87);
const RUNNING_ON_LIGHT: Rgb = Rgb::new(0xfe, 0x64, 0x0b);

/// The blue of the count of an agent's shells after that spinner, where a
/// theme names no color for it: for a dark background, then a light one.
const PROCESSES_ON_DARK: Rgb = Rgb::new(0x89, 0xb4, 0xfa);
const PROCESSES_ON_LIGHT: Rgb = Rgb::new(0x1e, 0x66, 0xf5);

/// The teal of an agent's subagents, counted beside the running spinner,
/// where a theme names no color for them: for a dark background, then a
/// light one.
const SUBTASKS_ON_DARK: Rgb = Rgb::new(0x94, 0xe2, 0xd5);
const SUBTASKS_ON_LIGHT: Rgb = Rgb::new(0x17, 0x92, 0x99);

/// The orange of the heading over a section of a picker's rows, where a
/// theme names no color for it: for a dark background, then a light one.
const SECTION_HEADING_ON_DARK: Rgb = Rgb::new(0xda, 0x85, 0x48);
const SECTION_HEADING_ON_LIGHT: Rgb = Rgb::new(0x98, 0x68, 0x01);

/// The amber of an entry marked for an operation, where a theme names no
/// color for it: for a dark background, then a light one.
const MARKED_ON_DARK: Rgb = Rgb::new(0xec, 0xbe, 0x7b);
const MARKED_ON_LIGHT: Rgb = Rgb::new(0xc1, 0x84, 0x01);

/// How far a detail column the user turned on (a file's size, mode, and
/// date, a commit's author and age) is blended from the foreground toward
/// the background: easy to read, a step behind the names beside it.
pub const PAGE_DETAIL_MIX: f32 = 0.2;

const BAND_SHADE_DARK: f32 = 0.2;
const BAND_SHADE_LIGHT: f32 = 0.08;

/// How far a pane's tab strip is shaded from the background toward black on
/// a dark theme with no strip color of its own: darker than the title bar,
/// so the strips read as the frame between panes.
const TAB_STRIP_SHADE_DARK: f32 = 0.3;

/// The same on a light theme, where a little shade already reads as a frame.
const TAB_STRIP_SHADE_LIGHT: f32 = 0.08;

/// The surface of every popup on a dark background: the menus, the pickers,
/// the dialogs, the cards, the toasts, and the hints, as VS Code's dark
/// popups are. On a light one the popups are white outright, so the theme's
/// dark text still reads on them.
const POPUP_BG_DARK: &str = "#252526";

/// The selected item's background on dark themes: strong enough that the eye
/// finds where the keys go from across the window.
const MENU_HOVER_DARK: &str = "#274f8a";

/// The selected item's background on light themes.
const MENU_HOVER_LIGHT: &str = "#9dc3f2";

/// How much of the text color tints the selected item of a view without the
/// keyboard: a gray that keeps the place, with none of the blue that says
/// where the keys go.
const INACTIVE_SELECTED_TINT: f32 = 0.06;

/// How much of the text color tints the cursor's row.
const CURSOR_LINE_TINT: f32 = 0.06;

/// The same wash in a pane without the keyboard: half as strong, so the
/// selected row stays in sight but plainly not where the keys go.
const INACTIVE_CURSOR_LINE_TINT: f32 = 0.03;

/// How much of the active indicator tints the target row during jump preview.
const JUMP_TARGET_TINT_DARK: f32 = 0.28;
const JUMP_TARGET_TINT_LIGHT: f32 = 0.18;

/// How many steps [`Rgb::legible_on`] takes from a color to black or white,
/// the first that reads being the one kept.
const LEGIBLE_STEPS: u8 = 40;

/// The luminance below which a background counts as dark.
const DARK_LUMINANCE: f32 = 0.5;

/// The contrast text is brought to where it has to be recolored, as WCAG
/// measures it (`1.0` none, `21.0` black on white): the bar its level AA
/// sets for large text.
const MIN_TEXT_CONTRAST: f64 = 3.0;

/// The contrast below which text counts as nearly its fill's own color, and
/// is inverted to stay visible on it.
const NEAR_FILL_CONTRAST: f64 = 1.6;
/// The xterm 256-color palette past the 16 ANSI colors: a 6x6x6 color cube
/// from index 16, then a 24-step grey ramp from index 232.
const PALETTE_CUBE_FIRST: u8 = 16;
const PALETTE_GREY_FIRST: u8 = 232;
const PALETTE_CUBE_SIDE: u8 = 6;
/// A cube channel's level `n` (1-5) is `CUBE_BASE + CUBE_STEP * n`; level 0 is 0.
const PALETTE_CUBE_BASE: u8 = 55;
const PALETTE_CUBE_STEP: u8 = 40;
/// Grey ramp step `n` is `GREY_BASE + GREY_STEP * n`.
const PALETTE_GREY_BASE: u8 = 8;
const PALETTE_GREY_STEP: u8 = 10;

/// The built-in presets, each read from its file once.
static DARK: LazyLock<Theme> = LazyLock::new(|| builtin_theme(DARK_THEME));
static LIGHT: LazyLock<Theme> = LazyLock::new(|| builtin_theme(LIGHT_THEME));

// ========================================================================
// Data Structures
// ========================================================================

/// A 24-bit RGB color stored as three `u8` values, plus an opacity.
///
/// A color a [`Theme`] holds is always opaque: translucent colors written in
/// the config are blended over the surface beneath them with [`Rgb::over`] when
/// the overrides are applied, so no renderer has to know about alpha.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rgb {
    /// Opacity, 0 (invisible) to 255 (solid).
    pub a: u8,
    /// Blue channel, 0-255.
    pub b: u8,
    /// Green channel, 0-255.
    pub g: u8,
    /// Red channel, 0-255.
    pub r: u8,
}

/// The complete set of colors used to render the terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// The accent that marks what is active: the bar on a pane's selected
    /// tab, and a drop target while a tab is dragged.
    pub active_indicator: Rgb,
    /// The thin line along the bottom of the focused pane when several are
    /// shown. Kept apart from `active_indicator` so it reads as a quiet edge,
    /// not a second copy of the active tab's bar.
    pub active_pane_border: Rgb,
    /// The 16 ANSI colors: indices 0-7 normal, 8-15 bright.
    pub ansi: [Rgb; 16],
    /// Terminal background, and the window's clear color.
    pub background: Rgb,
    /// How opaque the terminal background is, 0 (see-through) to 255 (solid).
    /// Below 255 the window is translucent: the background and the cells that
    /// leave it showing let the desktop through, while the bars stay solid.
    pub background_alpha: u8,
    /// Color used to tint the tab bar briefly on a bell event and for the
    /// bell-dot indicator. Falls back to `cursor_bg` for the dot when `None`.
    pub bell: Option<Rgb>,
    /// Fill of the cursor.
    pub cursor_bg: Rgb,
    /// Color of the character under a block cursor.
    pub cursor_fg: Rgb,
    /// Background of the row the Normal-mode cursor is on (Vim's `cursorline`).
    /// Only painted where a cell has no background color of its own.
    pub cursor_line_bg: Rgb,
    /// [`Theme::cursor_line_bg`] in a pane without the keyboard, dimmer.
    pub inactive_cursor_line_bg: Rgb,
    /// [`Theme::menu_hover_bg`] of a selected item in a view without the
    /// keyboard, a faint gray.
    pub inactive_selected_bg: Rgb,
    /// Background of the target row during jump preview (e.g. Buffer Jump, Outline, Skim).
    /// Only painted where a cell has no background color of its own.
    pub jump_target_bg: Rgb,
    /// Color of the line drawn between adjacent panes.
    pub divider: Rgb,
    /// Background of an `f`/`t` jump-label box (the easymotion-style overlay).
    pub find_label_bg: Rgb,
    /// Text color of an `f`/`t` jump label.
    pub find_label_fg: Rgb,
    /// Default text color.
    pub foreground: Rgb,
    /// Overrides for individual 256-color palette entries, as `(index, color)`.
    /// Sparse: an index absent here uses the computed xterm palette value.
    pub indexed: Vec<(u8, Rgb)>,
    /// The number of the line the cursor is on. Drawn like the other line
    /// numbers when `None`.
    pub line_number_active: Option<Rgb>,
    /// Elevated surface of the dropdown menu panel, lighter than the terminal so
    /// the menu reads as a card floating above it.
    pub menu_bg: Rgb,
    /// Highlight behind a menu's hovered item and a view's selected one.
    pub menu_hover_bg: Rgb,
    /// The spinner of work under way (a busy tab, an agent at work), or
    /// `None` for [`Self::active_indicator`] brightened toward the
    /// foreground: see [`Self::busy`].
    pub busy: Option<Rgb>,
    /// The spinner of work left running in the background while its owner
    /// waits (an agent's shells and subagents), or `None` for orange: see
    /// [`Self::running`].
    pub running: Option<Rgb>,
    /// The count of an agent's shells after the running spinner, or `None`
    /// for blue: see [`Self::processes`].
    pub processes: Option<Rgb>,
    /// The count of an agent's subagents beside the running spinner, or
    /// `None` for teal: see [`Self::subtasks`].
    pub subtasks: Option<Rgb>,
    /// The heading over a section of a picker's rows (Quick Open's Tabs and
    /// Files), or `None` for orange: see [`Self::section_heading`].
    pub section_heading: Option<Rgb>,
    /// The faint band behind an entry marked for an operation (a Dir row),
    /// or `None` for amber: see [`Self::marked`].
    pub marked: Option<Rgb>,
    /// How strongly the pointer lights a control, as the foreground's alpha
    /// out of 255 laid over it, or `None` for the toolkit's own for the
    /// background's brightness: a theme file's `states { hover … }`.
    pub hover_layer: Option<u8>,
    /// How strongly a press lights a control, as [`Self::hover_layer`]
    /// says: a theme file's `states { press … }`.
    pub press_layer: Option<u8>,
    /// Color of the scrollbar thumb (the active pane's; inactive panes dim it).
    pub scrollbar: Rgb,
    /// Color of the scrollbar thumb when hovered or dragged. Falls back to
    /// [`Self::scrollbar`] when unset.
    pub scrollbar_hover: Option<Rgb>,
    /// Highlight behind the match `n`/`N` is currently sitting on, distinct from
    /// the other matches (Vim's `CurSearch` vs `Search`). Blended over the cell's
    /// own background so the text's foreground stays readable: see
    /// `renderer::SEARCH_CURRENT_ALPHA`.
    pub search_current_bg: Rgb,
    /// Highlight behind the search matches other than the current one.
    pub search_match_bg: Rgb,
    /// Fill behind selected text.
    pub selection_bg: Rgb,
    /// Text color inside a selection.
    pub selection_fg: Rgb,
    /// Color of the 1px separator line between the status bar and terminal content.
    pub status_bar_border: Rgb,
    /// Text color of the status bar.
    pub status_bar_fg: Rgb,
    /// Fill behind the active tab in the tabbar.
    pub tab_active_bg: Rgb,
    /// Text color of the active tab's title.
    pub tab_active_fg: Rgb,
    /// The band a pane's tabs sit on. Shaded from the background when `None`.
    pub tab_strip: Option<Rgb>,
    /// Background of the tabbar / menubar bands.
    pub tabbar_bg: Rgb,
    /// The colors of the git views.
    pub git: GitColors,
    /// The colors drawn over PDF pages.
    pub pdf: PdfColors,
    /// The colors source is read in.
    pub syntax: SyntaxColors,
    /// Color of the 1px outline drawn around the window's outer edge when it
    /// has no OS-drawn frame (the "Modern", undecorated title bar style).
    pub window_border: Rgb,
}

// ========================================================================
// GitColors
// ========================================================================

/// Declares a set of optional theme colors and the config names of its colors
/// from one list, so a color is added in one place. A color left `None` is
/// derived from the theme's own palette by whatever draws it, so a theme that
/// sets none still gets hues that belong to it. A color may be translucent;
/// the drawing code lays it over the background.
macro_rules! color_set {
    ($(#[$sdoc:meta])* $set:ident { $($(#[$doc:meta])* $field:ident = $name:literal,)* }) => {
        $(#[$sdoc])*
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
        pub struct $set {
            $($(#[$doc])* pub $field: Option<Rgb>,)*
        }

        impl $set {
            /// The config name of every color, in declaration order.
            pub const NAMES: &'static [&'static str] = &[$($name),*];

            /// The color called `name` in the config.
            pub fn get(&self, name: &str) -> Option<Rgb> {
                match name {
                    $($name => self.$field,)*
                    _ => None,
                }
            }

            /// Set the color called `name`; a name nothing has is ignored.
            pub fn set(&mut self, name: &str, color: Option<Rgb>) {
                match name {
                    $($name => self.$field = color,)*
                    _ => {}
                }
            }
        }
    };
}

color_set! {
    /// The colors of the git views.
    GitColors {
    /// A file that arrived.
    added = "added",
    /// A file that left.
    deleted = "deleted",
    /// The words a diff's added line gained.
    inserted_text = "inserted-text",
    /// A diff's added line.
    inserted_line = "inserted-line",
    /// A file edited where it stands.
    modified = "modified",
    /// A file that moved.
    renamed = "renamed",
    /// A file a merge left contested.
    unmerged = "unmerged",
    /// The path of a file with a conflict, on its row.
    file_conflict = "file-conflict",
    /// The path of a staged file, on its row.
    file_staged = "file-staged",
    /// The path of an unstaged file, on its row.
    file_unstaged = "file-unstaged",
    /// The path of an untracked file, on its row.
    file_untracked = "file-untracked",
    /// The band behind a file's row, folded or not: the change's name sits on
    /// it beside the fold mark, so a band that changed with the fold would
    /// split the row into two tones.
    file_band = "file-band",
    /// The band behind a hunk's header.
    hunk_band = "hunk-band",
    /// The staged section's heading.
    header_staged = "header-staged",
    /// The unstaged section's heading.
    header_unstaged = "header-unstaged",
    /// The untracked section's heading.
    header_untracked = "header-untracked",
    /// Every other heading.
    header = "header",
    /// The checked-out branch.
    ref_head = "ref-head",
    /// A local branch.
    ref_local = "ref-local",
    /// A branch on a remote.
    ref_remote = "ref-remote",
    /// A tag.
    ref_tag = "ref-tag",
    /// The words a diff's removed line lost.
    removed_text = "removed-text",
    /// A diff's removed line.
    removed_line = "removed-line",
    /// A commit on the upstream that has not been pulled yet.
    unpulled = "unpulled",
    /// A commit the upstream has not seen.
    unpushed = "unpushed",
    }
}

color_set! {
    /// The colors drawn over PDF pages: the cursor, the selection, links,
    /// spelling, sentence tints, and the search matches, which come in pairs
    /// for light (normal) and dark (inverted) pages so they read on either.
    PdfColors {
    /// A highlight, as drawn before it is saved and as saved in the file.
    annotation_highlight = "annotation-highlight",
    /// A note's square, and the note as saved.
    annotation_note = "annotation-note",
    /// A line through struck-out text.
    annotation_strike_out = "annotation-strike-out",
    /// A line under underlined text.
    annotation_underline = "annotation-underline",
    /// The colors an annotation may be given in place of its kind's own.
    annotation_blue = "annotation-blue",
    /// Green, for an annotation.
    annotation_green = "annotation-green",
    /// Orange, for an annotation.
    annotation_orange = "annotation-orange",
    /// Pink, for an annotation.
    annotation_pink = "annotation-pink",
    /// Purple, for an annotation.
    annotation_purple = "annotation-purple",
    /// Red, for an annotation.
    annotation_red = "annotation-red",
    /// Yellow, for an annotation.
    annotation_yellow = "annotation-yellow",
    /// The cursor's bar in the text.
    caret = "caret",
    /// The frame around a link to a spot in the document.
    link = "link",
    /// What is selected.
    selection = "selection",
    /// The first of the tints sentences are told apart by.
    sentence_1 = "sentence-1",
    /// The second sentence tint.
    sentence_2 = "sentence-2",
    /// The third sentence tint.
    sentence_3 = "sentence-3",
    /// The fourth sentence tint.
    sentence_4 = "sentence-4",
    /// The line under a word spelled wrong.
    spelling = "spelling",
    /// The line under a link to a web address.
    url = "url",
    /// Active search match on a dark (inverted) PDF page.
    search_current_dark = "search-current-dark",
    /// Active search match on a light (non-inverted) PDF page.
    search_current_light = "search-current-light",
    /// Other search matches on a dark (inverted) PDF page.
    search_match_dark = "search-match-dark",
    /// Other search matches on a light (non-inverted) PDF page.
    search_match_light = "search-match-light",
    }
}

// ========================================================================
// Rgb
// ========================================================================

impl Default for Rgb {
    fn default() -> Self {
        Self::new(0, 0, 0)
    }
}

impl Rgb {
    /// A solid color from its three channels.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { a: 255, b, g, r }
    }

    /// The same color at opacity `a`.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Whether the color hides nothing beneath it.
    pub const fn is_opaque(self) -> bool {
        self.a == 255
    }

    /// The solid color this one makes when laid over `under`, whose own opacity
    /// is not looked at: what a translucent color on a surface comes to.
    pub fn over(self, under: Rgb) -> Rgb {
        let t = self.a as f32 / 255.0;
        under.with_alpha(255).mix(self.with_alpha(255), t)
    }

    /// This color as text on `fill`, inverted where it is so close to the
    /// fill it would vanish into it: text in the selection's own blue, say.
    /// The inverse is then pulled back toward the fill as far as it still
    /// reads, so it never comes out glaring. Any color that reads at all is
    /// kept as it is.
    pub fn readable_on(self, fill: Rgb) -> Rgb {
        if contrast_ratio(self, fill) >= NEAR_FILL_CONTRAST {
            return self;
        }
        let inverted = Rgb::new(255 - self.r, 255 - self.g, 255 - self.b);
        (0..=LEGIBLE_STEPS)
            .rev()
            .map(|step| inverted.mix(fill, step as f32 / LEGIBLE_STEPS as f32))
            .find(|color| contrast_ratio(*color, fill) >= MIN_TEXT_CONTRAST)
            .unwrap_or_else(|| inverted.legible_on(fill, MIN_TEXT_CONTRAST))
    }

    /// This color as text on `fill`, moved toward black on a light fill or
    /// white on a dark one by the least that gives it `contrast`, so it keeps
    /// what hue it can. A color that already reads is kept as it is.
    pub fn legible_on(self, fill: Rgb, contrast: f64) -> Rgb {
        let far = match relative_luminance(fill) >= relative_luminance(Rgb::new(128, 128, 128)) {
            true => Rgb::new(0, 0, 0),
            false => Rgb::new(255, 255, 255),
        };
        (0..=LEGIBLE_STEPS)
            .map(|step| self.mix(far, step as f32 / LEGIBLE_STEPS as f32))
            .find(|color| contrast_ratio(*color, fill) >= contrast)
            .unwrap_or(far)
    }

    /// The channels as `0.0..=1.0` floats, the form wgpu wants. Despite the
    /// name this is a plain rescale, not an sRGB-to-linear conversion; the
    /// surface is configured to do that transfer itself.
    pub fn as_linear(self) -> (f32, f32, f32) {
        (
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
        )
    }

    /// Parse `#rrggbb` or `#rrggbbaa`, returning `None` for any other shape.
    /// The leading `#` is required and three-digit shorthand is not accepted.
    pub fn parse_hex(s: &str) -> Option<Self> {
        let s = s.strip_prefix('#')?;
        if !s.is_ascii() || !matches!(s.len(), 6 | 8) {
            return None;
        }
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        let a = match s.len() {
            8 => u8::from_str_radix(&s[6..8], 16).ok()?,
            _ => 255,
        };
        Some(Self { a, b, g, r })
    }

    /// `self` moved `t` of the way toward `other`, channel by channel.
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb::new(
            channel(self.r, other.r),
            channel(self.g, other.g),
            channel(self.b, other.b),
        )
    }

    /// Perceived brightness, from 0.0 for black to 1.0 for white.
    pub fn luminance(self) -> f32 {
        (0.2126 * self.r as f32 + 0.7152 * self.g as f32 + 0.0722 * self.b as f32) / 255.0
    }

    /// Format as `#rrggbb`, or `#rrggbbaa` when translucent: the inverse of
    /// [`Self::parse_hex`].
    pub fn to_hex(self) -> String {
        match self.is_opaque() {
            true => format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b),
            false => format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a),
        }
    }

    /// Parse a color as a theme or settings file writes it: `#rrggbb`,
    /// `#rrggbbaa`, or CSS's `rgba(r, g, b, a)` with the opacity from 0 to 1,
    /// for someone used to writing it so. `None` for any other shape.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        match s.starts_with('#') {
            true => Self::parse_hex(s),
            false => Self::parse_rgba(s),
        }
    }

    /// Parse CSS's `rgba(r, g, b, a)`: three channels from 0 to 255 and an
    /// opacity from 0 to 1.
    fn parse_rgba(s: &str) -> Option<Self> {
        let inner = s.strip_prefix(RGBA_OPEN)?.strip_suffix(')')?;
        let mut parts = inner.split(',').map(str::trim);
        let mut channel = || parts.next()?.parse::<u8>().ok();
        let (r, g, b) = (channel()?, channel()?, channel()?);
        let alpha: f32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(0.0..=1.0).contains(&alpha) {
            return None;
        }
        Some(Self::new(r, g, b).with_alpha((alpha * 255.0).round() as u8))
    }
}

// ========================================================================
// Theme
// ========================================================================

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    /// Whichever of the foreground and the background reads better as text
    /// on `fill`, for text on a color the theme chose without knowing which.
    pub fn text_on(&self, fill: Rgb) -> Rgb {
        let on_background = contrast_ratio(self.background, fill);
        match on_background >= contrast_ratio(self.foreground, fill) {
            true => self.background,
            false => self.foreground,
        }
    }

    /// The built-in dark preset: the One Color theme, from its editor and
    /// terminal colors, with the window's bars and menus derived from the background
    /// as for any theme.
    pub fn dark() -> Self {
        DARK.clone()
    }

    /// The built-in light preset: the dark palette on a light surface, its
    /// source colors darkened until they read there.
    pub fn light() -> Self {
        LIGHT.clone()
    }

    /// A theme that sets no color, each one black and the background solid:
    /// what a built-in theme file is laid over, so every color it shows is
    /// the file's.
    pub(crate) fn unset() -> Self {
        let none = Rgb::default();
        Self {
            active_indicator: none,
            active_pane_border: none,
            ansi: [none; 16],
            background: none,
            background_alpha: u8::MAX,
            bell: None,
            cursor_bg: none,
            cursor_fg: none,
            cursor_line_bg: none,
            inactive_cursor_line_bg: none,
            inactive_selected_bg: none,
            jump_target_bg: none,
            divider: none,
            find_label_bg: none,
            find_label_fg: none,
            foreground: none,
            indexed: Vec::new(),
            line_number_active: None,
            menu_bg: none,
            menu_hover_bg: none,
            busy: None,
            running: None,
            processes: None,
            subtasks: None,
            section_heading: None,
            marked: None,
            hover_layer: None,
            press_layer: None,
            scrollbar: none,
            scrollbar_hover: None,
            search_current_bg: none,
            search_match_bg: none,
            selection_bg: none,
            selection_fg: none,
            status_bar_border: none,
            status_bar_fg: none,
            tab_active_bg: none,
            tab_active_fg: none,
            tab_strip: None,
            tabbar_bg: none,
            git: GitColors::default(),
            pdf: PdfColors::default(),
            syntax: SyntaxColors::default(),
            window_border: none,
        }
    }

    /// Re-derive the window's bars and menus from the background and the text color in
    /// effect: the title bar band, the active tab, the menu card, and the
    /// cursor's row. A theme or a color override that changes the background
    /// would otherwise sit under the preset's bars, a dark title bar over a
    /// light terminal or the reverse.
    pub fn fit_ui_to_background(&mut self) {
        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        let dark = self.background.luminance() < DARK_LUMINANCE;
        let (band, menu) = match dark {
            true => (BAND_SHADE_DARK, Rgb::parse_hex(POPUP_BG_DARK).unwrap()),
            false => (BAND_SHADE_LIGHT, white),
        };
        self.tabbar_bg = self.background.mix(black, band);
        self.tab_active_bg = self.background;
        self.tab_active_fg = self.foreground;
        self.menu_bg = menu;
        self.menu_hover_bg = match dark {
            true => Rgb::parse_hex(MENU_HOVER_DARK).unwrap(),
            false => Rgb::parse_hex(MENU_HOVER_LIGHT).unwrap(),
        };
        self.cursor_line_bg = self.background.mix(self.foreground, CURSOR_LINE_TINT);
        self.inactive_cursor_line_bg = self
            .background
            .mix(self.foreground, INACTIVE_CURSOR_LINE_TINT);
        self.inactive_selected_bg = self.background.mix(self.foreground, INACTIVE_SELECTED_TINT);
        let jump_tint = match dark {
            true => JUMP_TARGET_TINT_DARK,
            false => JUMP_TARGET_TINT_LIGHT,
        };
        self.jump_target_bg = self.background.mix(self.active_indicator, jump_tint);
    }

    /// The number of the line the cursor is on: the theme's own color, else
    /// the dim one every other line number is drawn in.
    pub fn line_number_active_fg(&self) -> Rgb {
        self.line_number_active
            .unwrap_or_else(|| self.foreground.mix(self.background, PAGE_DIM_MIX))
    }

    /// The spinner of work under way: the theme's own, else the accent
    /// brightened toward the foreground, so it stands out from the accent's
    /// other marks.
    pub fn busy(&self) -> Rgb {
        self.busy
            .unwrap_or_else(|| self.active_indicator.mix(self.foreground, BUSY_MIX))
    }

    /// The spinner of work left running in the background: the theme's own,
    /// else orange, deeper on a light background.
    pub fn running(&self) -> Rgb {
        self.running
            .unwrap_or(match self.background.luminance() < DARK_LUMINANCE {
                true => RUNNING_ON_DARK,
                false => RUNNING_ON_LIGHT,
            })
    }

    /// The count of an agent's shells: the theme's own, else blue, deeper
    /// on a light background.
    pub fn processes(&self) -> Rgb {
        self.processes
            .unwrap_or(match self.background.luminance() < DARK_LUMINANCE {
                true => PROCESSES_ON_DARK,
                false => PROCESSES_ON_LIGHT,
            })
    }

    /// The count of an agent's subagents: the theme's own, else teal,
    /// deeper on a light background.
    pub fn subtasks(&self) -> Rgb {
        self.subtasks
            .unwrap_or(match self.background.luminance() < DARK_LUMINANCE {
                true => SUBTASKS_ON_DARK,
                false => SUBTASKS_ON_LIGHT,
            })
    }

    /// The heading over a section of a picker's rows: the theme's own, else
    /// orange, deeper on a light background.
    pub fn section_heading(&self) -> Rgb {
        self.section_heading
            .unwrap_or(match self.background.luminance() < DARK_LUMINANCE {
                true => SECTION_HEADING_ON_DARK,
                false => SECTION_HEADING_ON_LIGHT,
            })
    }

    /// An entry marked for an operation: the theme's own, else amber,
    /// deeper on a light background.
    pub fn marked(&self) -> Rgb {
        self.marked
            .unwrap_or(match self.background.luminance() < DARK_LUMINANCE {
                true => MARKED_ON_DARK,
                false => MARKED_ON_LIGHT,
            })
    }

    /// Color of the scrollbar thumb when hovered or dragged: the theme's own,
    /// else falling back to [`Self::scrollbar`].
    pub fn scrollbar_hover(&self) -> Rgb {
        self.scrollbar_hover.unwrap_or(self.scrollbar)
    }

    /// The band a pane's tabs sit on: the theme's own, else the background
    /// shaded toward black, so the strips frame the panes.
    pub fn tab_strip_bg(&self) -> Rgb {
        self.tab_strip.unwrap_or_else(|| {
            let shade = match self.background.luminance() < DARK_LUMINANCE {
                true => TAB_STRIP_SHADE_DARK,
                false => TAB_STRIP_SHADE_LIGHT,
            };
            self.background.mix(Rgb::new(0, 0, 0), shade)
        })
    }

    /// The ANSI color at `index` as an RGB triple, or black when out of range.
    pub fn ansi_color(&self, index: u8) -> (u8, u8, u8) {
        if (index as usize) < self.ansi.len() {
            let c = self.ansi[index as usize];
            (c.r, c.g, c.b)
        } else {
            (0, 0, 0)
        }
    }

    /// The theme's override for 256-color palette `index`, if it sets one.
    pub fn indexed_color(&self, index: u8) -> Option<(u8, u8, u8)> {
        for &(idx, c) in &self.indexed {
            if idx == index {
                return Some((c.r, c.g, c.b));
            }
        }
        None
    }

    /// The color 256-color palette `index` draws in: the theme's 16 ANSI
    /// colors, then any override the theme sets, then xterm's standard cube
    /// and grey ramp. What programs see when they ask (OSC 4) is this too.
    pub fn palette_color(&self, index: u8) -> (u8, u8, u8) {
        if index < PALETTE_CUBE_FIRST {
            return self.ansi_color(index);
        }
        self.indexed_color(index)
            .unwrap_or_else(|| xterm_palette_color(index))
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// xterm's standard color for palette `index` past the ANSI colors.
fn xterm_palette_color(index: u8) -> (u8, u8, u8) {
    if index >= PALETTE_GREY_FIRST {
        let grey = PALETTE_GREY_BASE + PALETTE_GREY_STEP * (index - PALETTE_GREY_FIRST);
        return (grey, grey, grey);
    }
    let cube = index.saturating_sub(PALETTE_CUBE_FIRST);
    let level = |n: u8| {
        if n == 0 {
            0
        } else {
            PALETTE_CUBE_BASE + PALETTE_CUBE_STEP * n
        }
    };
    let side = PALETTE_CUBE_SIDE;
    (
        level(cube / (side * side) % side),
        level(cube / side % side),
        level(cube % side),
    )
}

/// How far apart two colors are in brightness, as WCAG measures it: from
/// `1.0` (the same) to `21.0` (black and white).
pub(crate) fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (light, dark) = match relative_luminance(a) >= relative_luminance(b) {
        true => (relative_luminance(a), relative_luminance(b)),
        false => (relative_luminance(b), relative_luminance(a)),
    };
    (light + 0.05) / (dark + 0.05)
}

/// How bright `color` reads, `0.0..=1.0`, as WCAG defines it.
fn relative_luminance(color: Rgb) -> f64 {
    let channel = |c: u8| {
        let c = c as f64 / 255.0;
        match c <= 0.04045 {
            true => c / 12.92,
            false => ((c + 0.055) / 1.055).powf(2.4),
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use crate::syntax::SCOPE_COUNT;

    use super::*;

    #[test]
    fn test_only_text_close_to_its_fill_is_inverted_and_not_glaring() {
        let selection = Rgb::parse_hex("#2257a0").expect("the dark selection");
        let black = Rgb::new(0, 0, 0);
        assert_eq!(
            black.readable_on(selection),
            black,
            "dark but distinct: kept"
        );
        let light = Rgb::parse_hex("#bbc2cf").expect("the foreground");
        assert_eq!(light.readable_on(selection), light, "already reads: kept");
        let blue = Rgb::parse_hex("#2a60a8").expect("nearly the selection");
        let shown = blue.readable_on(selection);
        assert!(
            contrast_ratio(shown, selection) >= MIN_TEXT_CONTRAST,
            "{shown:?}"
        );
        let inverse = Rgb::new(255 - blue.r, 255 - blue.g, 255 - blue.b);
        assert!(
            relative_luminance(shown) <= relative_luminance(inverse),
            "toned down from the plain inverse: {shown:?}"
        );
        assert!(
            relative_luminance(shown) < relative_luminance(Rgb::new(255, 255, 255)) / 2.0,
            "not glaring: {shown:?}"
        );
    }

    #[test]
    fn test_every_popup_on_a_dark_background_is_the_one_popup_color() {
        assert_eq!(Theme::dark().menu_bg.to_hex(), POPUP_BG_DARK);
        // A dark background a theme set gets it too, not a shade of its own.
        let mut theme = Theme::dark();
        theme.background = Rgb::parse_hex("#002b36").unwrap();
        theme.fit_ui_to_background();
        assert_eq!(theme.menu_bg.to_hex(), POPUP_BG_DARK);
        // A light one keeps its white popups, which its dark text reads on.
        assert_eq!(Theme::light().menu_bg, Rgb::new(255, 255, 255));
    }

    #[test]
    fn test_the_bars_follow_a_background_the_theme_changed() {
        // A light background over the dark preset: the band must come out
        // light and just darker than the terminal, not the preset's near-black.
        let mut theme = Theme::dark();
        theme.background = Rgb::parse_hex("#fdf6e3").unwrap();
        theme.foreground = Rgb::parse_hex("#586e75").unwrap();
        theme.fit_ui_to_background();
        let band = theme.tabbar_bg.luminance();
        assert!(band > 0.7, "a light band: {}", theme.tabbar_bg.to_hex());
        assert!(
            band < theme.background.luminance(),
            "darker than the terminal"
        );
        assert_eq!(theme.tab_active_bg, theme.background);

        // And the presets' own bands are the ones the rule derives.
        for preset in [Theme::dark(), Theme::light()] {
            let mut fitted = preset.clone();
            fitted.fit_ui_to_background();
            assert_eq!(
                fitted.tabbar_bg,
                preset.tabbar_bg,
                "{}",
                preset.tabbar_bg.to_hex()
            );
        }
    }

    #[test]
    fn test_parse_hex_rgb() {
        assert_eq!(Rgb::parse_hex("#ff0000"), Some(Rgb::new(255, 0, 0)));
        assert_eq!(Rgb::parse_hex("#00ff00"), Some(Rgb::new(0, 255, 0)));
        assert_eq!(Rgb::parse_hex("#0000ff"), Some(Rgb::new(0, 0, 255)));
        assert_eq!(Rgb::parse_hex("ff0000"), None);
        assert_eq!(Rgb::parse_hex("#fff"), None);
        assert_eq!(Rgb::parse_hex("#gggggg"), None);
    }

    #[test]
    fn test_parse_hex_alpha_and_laying_it_over_a_surface() {
        let teal = Rgb::parse_hex("#14708acc").unwrap();
        assert_eq!((teal.r, teal.g, teal.b, teal.a), (0x14, 0x70, 0x8a, 0xcc));
        assert_eq!(teal.to_hex(), "#14708acc");
        assert_eq!(Rgb::parse_hex("#14708aff").unwrap().to_hex(), "#14708a");
        assert_eq!(Rgb::parse_hex("#14708a0"), None);
        assert_eq!(
            Rgb::parse_hex("#é4708a"),
            None,
            "multi-byte text must not panic"
        );

        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        assert_eq!(white.with_alpha(0).over(black), black);
        assert_eq!(white.over(black), white);
        assert_eq!(white.with_alpha(128).over(black), Rgb::new(128, 128, 128));
    }

    #[test]
    fn test_git_color_names_reach_their_fields_and_the_presets_differ() {
        let mut colors = GitColors::default();
        for (n, name) in GitColors::NAMES.iter().enumerate() {
            colors.set(name, Some(Rgb::new(n as u8, 0, 0)));
        }
        for (n, name) in GitColors::NAMES.iter().enumerate() {
            assert_eq!(colors.get(name), Some(Rgb::new(n as u8, 0, 0)), "{name}");
        }
        assert_eq!(colors.get("nonsense"), None);
        assert!(Theme::dark().git.file_band.is_some());
        // The light preset leaves the rest to its palette, whose yellow
        // and green are too faint on it for a branch's name.
        let light = Theme::light().git;
        assert!(light.ref_local.is_some());
        assert!(light.ref_remote.is_some());
        let rest = GitColors {
            ref_local: None,
            ref_remote: None,
            ..light
        };
        assert_eq!(rest, GitColors::default());
    }

    #[test]
    fn test_both_presets_define_every_pdf_color() {
        // The viewer has no palette to derive a missing one from, so each
        // preset, which every theme starts from, names them all.
        for (preset, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
            for name in PdfColors::NAMES {
                assert!(theme.pdf.get(name).is_some(), "{preset} sets pdf.{name}");
            }
        }
    }

    #[test]
    fn test_a_color_reads_as_hex_or_as_css_rgba() {
        let orange = Rgb::new(255, 122, 0);
        assert_eq!(Rgb::parse("#ff7a00"), Some(orange));
        assert_eq!(Rgb::parse("#ff7a0080"), Some(orange.with_alpha(128)));
        assert_eq!(
            Rgb::parse("rgba(255, 122, 0, 0.5)"),
            Some(orange.with_alpha(128))
        );
        assert_eq!(Rgb::parse(" rgba(255,122,0,1) "), Some(orange));
        assert_eq!(
            Rgb::parse("rgba(255, 122, 0, 0)"),
            Some(orange.with_alpha(0))
        );
        for wrong in [
            "rgba(256, 0, 0, 0.5)",
            "rgba(255, 122, 0, 1.5)",
            "rgba(255, 122, 0, -0.1)",
            "rgba(255, 122, 0)",
            "rgba(255, 122, 0, 0.5, 1)",
            "rgb(255, 122, 0)",
            "orange",
        ] {
            assert_eq!(Rgb::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn test_the_light_presets_source_colors_read_on_its_background() {
        // Body text's bar under WCAG level AA, less what rounding a channel
        // can cost.
        const BODY_TEXT_CONTRAST: f64 = 4.45;
        let light = Theme::light();
        for index in 0..SCOPE_COUNT {
            if let Some(color) = light.syntax.at(index) {
                let contrast = contrast_ratio(color, light.background);
                assert!(contrast >= BODY_TEXT_CONTRAST, "row {index}: {contrast}");
            }
        }
    }

    #[test]
    fn test_to_hex_roundtrips_parse_hex() {
        for hex in ["#ff0000", "#00ff00", "#0000ff", "#2a2f31", "#000000"] {
            assert_eq!(Rgb::parse_hex(hex).unwrap().to_hex(), hex);
        }
    }

    #[test]
    fn test_palette_color_layers_ansi_overrides_and_the_xterm_cube() {
        let mut theme = Theme::default();
        assert_eq!(theme.palette_color(1), theme.ansi_color(1));
        assert_eq!(theme.palette_color(16), (0, 0, 0), "cube origin");
        assert_eq!(theme.palette_color(16 + 36 + 6 + 1), (95, 95, 95));
        assert_eq!(theme.palette_color(231), (255, 255, 255), "cube corner");
        assert_eq!(theme.palette_color(232), (8, 8, 8), "grey ramp start");
        assert_eq!(theme.palette_color(255), (238, 238, 238), "grey ramp end");
        theme.indexed.push((100, Rgb::new(1, 2, 3)));
        assert_eq!(theme.palette_color(100), (1, 2, 3), "an override wins");
    }
}
