//! The bundled SVG icon set: which icon names a path, and its SVG document.
//!
//! `build.rs` deflates every file under `assets/icons/` into one payload and
//! generates the sorted name-to-slice index beside it, both included here. An
//! icon is inflated only when something asks to draw it, so showing a listing
//! unpacks the dozen icons on screen rather than the whole set.
//!
//! The artwork is drawn for dark themes. On a light one its colors are swapped
//! for the light ones the artwork is designed with, so whoever keeps an icon
//! asks again once the theme changes.
//!
//! Rasterizing is the renderer's job: this module hands out SVG bytes, or
//! adds them to a misty widget's icons, and leaves the pixels to others.

mod map;

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use flate2::read::DeflateDecoder;
use misty::{IconSet, Svg};

use winter_ext_api::Icon;
use winter_model::paint::IconKind;

include!(concat!(env!("OUT_DIR"), "/icons_index.rs"));

// ========================================================================
// Constants
// ========================================================================

/// The deflated icon payload, indexed by [`ICON_INDEX`].
static ICON_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icons.blob"));

/// Icons already inflated, by packed name, each held once however many rows
/// draw it. Bounded by the size of the bundled set.
static SHARED_SVGS: OnceLock<Mutex<SharedSvgs>> = OnceLock::new();

thread_local! {
    /// The colors icons are drawn in: of the thread that draws them, so each
    /// test has its own.
    static INK: Cell<Ink> = const { Cell::new(Ink::Dark) };
}

/// How many digits a color in the artwork has after its `#`.
const HEX_DIGITS: usize = 6;

/// Set prefix for the file-type icons.
const FILE_SET: &str = "file";

/// Set prefix for the Git status icons.
const GIT_SET: &str = "git";

/// The set gutter marks are drawn from.
const GUTTER_SET: &str = "gutter";

/// The set the codicon symbols are drawn from.
const SYMBOL_SET: &str = "symbols";

/// The set of Winter's own tab icons, drawn in color.
const TAB_SET: &str = "tabs";

/// Where the SVGs extensions bring are kept, in the shared cache only.
const EXTENSION_SET: &str = "extension";

/// Where the desktop's app icons are kept once read, in the shared cache
/// only.
const DESKTOP_APP_SET: &str = "desktop-app";

/// The bundled sets an extension may name its icons from: their names are
/// kept, so an extension naming one finds it in every Winter after.
const STABLE_SETS: [&str; 3] = ["apps", SYMBOL_SET, TAB_SET];

/// Editor kind to the packed icon naming it. A kind not listed gets
/// [`FALLBACK_EDITOR_ICON`].
const EDITOR_ICONS: [(&str, &str); 35] = [
    ("agents", "tabs/agents"),
    ("bib", "file/bibtex"),
    ("bibliography", "file/bibtex"),
    ("bookmarks", "tabs/bookmarks"),
    ("annotations", "tabs/annotations"),
    ("calendar", "tabs/calendar"),
    ("compile", "tabs/compile"),
    ("debug", "tabs/debug"),
    ("debug-console", "tabs/debug-console"),
    ("diff", "file/diff"),
    ("dir", "file/folder"),
    ("docker", "file/docker"),
    ("extensions", "tabs/extensions"),
    ("files", "tabs/files"),
    ("git", "file/git"),
    ("gtd", "tabs/todo"),
    ("ideas", "tabs/ideas"),
    ("journal", "tabs/journal"),
    ("keys", "tabs/keyboard"),
    ("launcher", "tabs/launcher"),
    ("list", "tabs/list"),
    ("meetings", "tabs/meetings"),
    ("notifications", "tabs/notifications"),
    ("outline", "tabs/outline"),
    ("output", "tabs/output"),
    ("preview", "file/markdown"),
    ("problems", "tabs/problems"),
    ("reading", "tabs/reading"),
    ("search", "tabs/search"),
    ("sessions", "tabs/sessions"),
    ("settings", "tabs/settings"),
    ("tests", "tabs/tests"),
    ("today", "tabs/today"),
    ("todo", "tabs/todo"),
    ("writing", "file/markdown"),
];

/// The icon for a terminal tab.
const TERMINAL_ICON: &str = "tabs/terminal";

/// Program a terminal runs to the packed icon its tab is drawn with in place
/// of the terminal's. A program not listed keeps the terminal's.
const PROGRAM_ICONS: [(&str, &str); 11] = [
    ("agy", "apps/antigravity"),
    ("antigravity", "apps/antigravity"),
    ("claude", "apps/claude"),
    ("codex", "apps/openai"),
    ("copilot", "apps/copilot"),
    ("gemini", "apps/gemini"),
    ("kiro", "apps/kiro"),
    ("kiro-cli", "apps/kiro"),
    ("opencode", "apps/opencode"),
    ("pi", "apps/pi-code"),
    ("summer", "apps/summer"),
];

/// The icon for an editor with no artwork of its own.
const FALLBACK_EDITOR_ICON: &str = "file/file";

// ========================================================================
// Data Structures
// ========================================================================

/// Which theme's colors icons are drawn in.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Ink {
    /// The artwork's own, drawn for dark themes.
    #[default]
    Dark,
    /// Their counterparts on a light theme.
    Light,
}

/// One icon in one theme's colors.
#[derive(Clone)]
struct Artwork {
    document: Arc<[u8]>,
    /// The document parsed, or `None` for a broken one.
    parsed: Option<Svg>,
}

/// Packed name to its artwork, or `None` for a name that failed to inflate,
/// so it is not retried every frame.
type SvgCache = HashMap<String, Option<Artwork>>;

/// The icons inflated so far, in each theme's colors.
#[derive(Default)]
struct SharedSvgs {
    dark: SvgCache,
    light: SvgCache,
}

// ========================================================================
// Artwork
// ========================================================================

impl Artwork {
    fn new(document: impl Into<Arc<[u8]>>) -> Self {
        let document = document.into();
        Self {
            parsed: Svg::parse(&document).ok(),
            document,
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The SVG document for a packed icon, inflated on demand.
///
/// `name` is `<set>/<stem>`, as [`file_icon`] and friends return.
fn svg(name: &str) -> Option<Vec<u8>> {
    let position = ICON_INDEX
        .binary_search_by(|(packed, _, _, _)| (*packed).cmp(name))
        .ok()?;
    let (_, offset, packed_len, raw_len) = ICON_INDEX[position];
    let start = offset as usize;
    let packed = ICON_BLOB.get(start..start + packed_len as usize)?;
    let mut out = Vec::with_capacity(raw_len as usize);
    DeflateDecoder::new(packed).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The colors icons are drawn in now.
pub(crate) fn ink() -> Ink {
    INK.get()
}

/// Draw icons in `ink` from now on.
pub(crate) fn set_ink(ink: Ink) {
    INK.set(ink);
}

/// Add each of `names` that `icons` lacks in the colors in use, from the
/// bundled icons, for a misty widget to draw them by name.
pub(crate) fn add_to(icons: &mut IconSet, names: &[String]) {
    for name in names {
        // Winter's bundled icons keep their own colors, as its bars draw
        // them.
        add_missing(icons, name, false);
    }
}

/// Add the icon `name` to `icons` unless it is there in the colors in use:
/// `tinted` in the color of the words it is with, else in its own.
pub(crate) fn add_missing(icons: &mut IconSet, name: &str, tinted: bool) {
    let Some(svg) = parsed_svg(name) else {
        return;
    };
    // One parsed copy is shared, so another one is of other colors.
    if icons.get(name) == Some(&svg) {
        return;
    }
    match tinted {
        true => icons.insert(name, svg),
        false => icons.insert_colored(name, svg),
    }
}

/// The SVG for the packed icon `name`, as [`name_for`] gives it, in the
/// colors in use.
pub(crate) fn named_svg(name: &str) -> Option<Arc<[u8]>> {
    artwork(name).map(|art| art.document)
}

/// The icon `name` parsed, in the colors in use: the same copy each time.
pub(crate) fn parsed_svg(name: &str) -> Option<Svg> {
    artwork(name)?.parsed
}

/// The artwork of `name` in the colors in use, inflated the first time
/// anything asks and shared after that. A list redraws every visible row
/// each frame and many rows share an icon, so inflating per row would repeat
/// the same work hundreds of times over.
fn artwork(name: &str) -> Option<Artwork> {
    let mut shared = lock_shared();
    // What came from outside the bundle keeps the colors it came with.
    let is_bundled = !in_set(name, EXTENSION_SET) && !in_set(name, DESKTOP_APP_SET);
    let light = is_bundled && ink() == Ink::Light;
    if light && let Some(hit) = shared.light.get(name) {
        return hit.clone();
    }
    if !shared.dark.contains_key(name) {
        let inflated = svg(name).map(Artwork::new);
        shared.dark.insert(name.to_string(), inflated);
    }
    let drawn = shared.dark.get(name).cloned().flatten();
    if !light {
        return drawn;
    }
    let lit = drawn.map(|art| Artwork::new(light_document(&art.document)));
    shared.light.insert(name.to_string(), lit.clone());
    lit
}

/// `document` with each color that has a light counterpart swapped for it.
fn light_document(document: &[u8]) -> Vec<u8> {
    let mut lit = document.to_vec();
    for at in 0..lit.len() {
        let Some(color) = lit.get(at..=at + HEX_DIGITS).filter(|hex| hex[0] == b'#') else {
            continue;
        };
        let color = String::from_utf8_lossy(color).to_ascii_uppercase();
        if let Some(light) = lookup(map::LIGHT_COLORS, &color) {
            lit[at..=at + HEX_DIGITS].copy_from_slice(light.as_bytes());
        }
    }
    lit
}

/// The icons inflated so far.
fn lock_shared() -> MutexGuard<'static, SharedSvgs> {
    SHARED_SVGS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// The icon naming a file, chosen by exact name first and extension second, so
/// that `Makefile` and `Cargo.toml` beat what their extensions would say;
/// failing both, by the name's first word, so `LICENSE-MIT` and
/// `Dockerfile.prod` take the icons their families do.
fn file_icon(file_name: &str) -> String {
    let lowercase = file_name.to_ascii_lowercase();
    let stem = lookup(map::FILE_NAMES, &lowercase)
        .or_else(|| extension_stem(map::FILE_EXTENSIONS, &lowercase))
        .or_else(|| lead_word_stem(&lowercase))
        .unwrap_or(map::DEFAULT_FILE);
    qualified(FILE_SET, stem)
}

/// The icon naming a directory, which differs by whether it is expanded.
fn dir_icon(dir_name: &str, expanded: bool) -> String {
    let lowercase = dir_name.to_ascii_lowercase();
    if let Some(stem) = lookup(map::FOLDER_NAMES, &lowercase) {
        // The expanded artwork is the same stem with `-open` appended, and
        // not every folder has one: fall back to the collapsed icon rather
        // than to the generic folder, which would lose the folder's identity.
        if expanded {
            let opened = format!("{stem}-open");
            if contains(&qualified(FILE_SET, &opened)) {
                return qualified(FILE_SET, &opened);
            }
        }
        return qualified(FILE_SET, stem);
    }
    let fallback = if expanded {
        map::DEFAULT_FOLDER_OPEN
    } else {
        map::DEFAULT_FOLDER
    };
    qualified(FILE_SET, fallback)
}

/// The icon for a Git working-tree status.
fn git_icon(status: &str) -> String {
    qualified(GIT_SET, status)
}

/// The icon naming a kind of editor (`dir`, `git`, ...), or the default file
/// icon when the kind has none of its own.
fn editor_icon(kind: &str) -> String {
    if let Some((_, icon)) = EDITOR_ICONS.iter().find(|(name, _)| *name == kind) {
        return icon.to_string();
    }
    if let Some(icon) = crate::built_ins::icon(kind) {
        return icon.to_string();
    }
    if let Some((_, tail)) = kind.split_once('.')
        && let Some((_, icon)) = EDITOR_ICONS.iter().find(|(name, _)| *name == tail)
    {
        return icon.to_string();
    }
    FALLBACK_EDITOR_ICON.to_string()
}

/// What an extension's `icon` is drawn as: the icon of a file of its name,
/// one of the bundled sets whose names are kept, or the SVG it brought,
/// kept in the shared cache under a name of its content's. A bundled name
/// from another set is the fallback's, those names being Winter's own to
/// change.
pub(crate) fn extension_icon(icon: &Icon) -> IconKind {
    match icon {
        Icon::File(name) => IconKind::File { name: name.clone() },
        Icon::Named(name) => {
            let kept = STABLE_SETS.iter().any(|set| in_set(name, set));
            IconKind::Named {
                name: match kept && contains(name) {
                    true => name.clone(),
                    false => FALLBACK_EDITOR_ICON.to_string(),
                },
            }
        }
        Icon::Svg(svg) => loaded_svg(EXTENSION_SET, svg.as_bytes()),
        // A kind of icon added to the API after this Winter was built.
        _ => IconKind::Named {
            name: FALLBACK_EDITOR_ICON.to_string(),
        },
    }
}

/// What a desktop app's icon is drawn as: the SVG file at `path`, or
/// `fallback` when it cannot be read.
pub(crate) fn desktop_app_icon(path: Option<&Path>, fallback: IconKind) -> IconKind {
    match path.and_then(|path| std::fs::read(path).ok()) {
        Some(svg) => loaded_svg(DESKTOP_APP_SET, &svg),
        None => fallback,
    }
}

/// `svg`, read from outside the bundle, kept in the shared cache of the
/// set `set` under a name of its content's, so one read twice is held once.
fn loaded_svg(set: &str, svg: &[u8]) -> IconKind {
    let mut hasher = DefaultHasher::new();
    svg.hash(&mut hasher);
    let name = qualified(set, &format!("{:016x}", hasher.finish()));
    lock_shared()
        .dark
        .entry(name.clone())
        .or_insert_with(|| Some(Artwork::new(svg)));
    IconKind::Named { name }
}

/// The SVG `kind` is drawn with, if any.
pub(crate) fn svg_of(kind: &IconKind) -> Option<Arc<[u8]>> {
    named_svg(&name_for(kind)?)
}

/// The icon naming a terminal tab.
fn terminal_icon() -> String {
    TERMINAL_ICON.to_string()
}

/// Whether a dedicated bundled app icon exists for terminal program `name`.
pub(crate) fn has_program_icon(name: &str) -> bool {
    PROGRAM_ICONS.iter().any(|(program, _)| *program == name)
}

/// The icon naming a terminal tab running program `name`: the program's own,
/// or the terminal's for one with none bundled.
fn program_icon(name: &str) -> String {
    PROGRAM_ICONS
        .iter()
        .find(|(program, _)| *program == name)
        .map_or_else(terminal_icon, |(_, icon)| icon.to_string())
}

/// The packed name for an editor's declared icon, or `None` when nothing is
/// bundled for it.
pub(crate) fn name_for(kind: &IconKind) -> Option<String> {
    let name = match kind {
        IconKind::Dir { name, expanded } => dir_icon(name, *expanded),
        IconKind::File { name } => file_icon(name),
        IconKind::Git { status } => git_icon(status),
        IconKind::Gutter { mark } => qualified(GUTTER_SET, mark),
        IconKind::Symbol { name } => qualified(SYMBOL_SET, name),
        IconKind::Program { name } => program_icon(name),
        IconKind::Terminal => terminal_icon(),
        // Drawn from the font as a busy tab's is, never as artwork.
        IconKind::Spinner => return None,
        IconKind::Editor { kind } => editor_icon(kind),
        IconKind::Named { name }
            if in_set(name, EXTENSION_SET) || in_set(name, DESKTOP_APP_SET) =>
        {
            return Some(name.clone());
        }
        IconKind::Named { name } => name.clone(),
    };
    contains(&name).then_some(name)
}

/// Whether `name` is of the set `set`: `<set>/<stem>`.
fn in_set(name: &str, set: &str) -> bool {
    name.strip_prefix(set)
        .is_some_and(|stem| stem.starts_with('/'))
}

/// Whether a packed icon exists under this name.
pub(crate) fn contains(name: &str) -> bool {
    ICON_INDEX
        .binary_search_by(|(packed, _, _, _)| (*packed).cmp(name))
        .is_ok()
}

/// The stem for the longest extension suffix of `lowercase` the table names.
///
/// Every suffix is tried, longest first, so a theme carrying a compound
/// extension (`tar.gz`, `d.ts`) wins over its tail (`gz`, `ts`). Starting at
/// the first dot rather than the last also gives a dotfile the extension its
/// name implies: `.bashrc` resolves through `bashrc`, where the standard
/// library would call the whole thing a stem with no extension at all.
fn extension_stem<'t>(table: &'t [(&'t str, &'t str)], lowercase: &str) -> Option<&'t str> {
    let mut rest = lowercase;
    while let Some((_, extension)) = rest.split_once('.') {
        if let Ok(position) = table.binary_search_by(|(key, _)| (*key).cmp(extension)) {
            return Some(table[position].1);
        }
        rest = extension;
    }
    None
}

/// The icon of a known file name that `lowercase` starts with as its first
/// word, up to its first `-`, `_`, or `.`: a variant of that file, such as
/// `license-apache` or `dockerfile.prod`. A dotfile has no first word.
fn lead_word_stem(lowercase: &str) -> Option<&'static str> {
    let (word, _) = lowercase.split_once(['-', '_', '.'])?;
    match word.is_empty() {
        true => None,
        false => lookup(map::FILE_NAMES, word),
    }
}

/// Binary search one of the generated tables.
fn lookup(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    let position = table
        .binary_search_by(|(packed, _)| (*packed).cmp(key))
        .ok()?;
    Some(table[position].1)
}

/// Join a set prefix and a stem into the name [`svg`] indexes by.
fn qualified(set: &str, stem: &str) -> String {
    format!("{set}/{stem}")
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_desktop_app_s_svg_is_drawn_and_one_unread_falls_back() {
        let file = std::env::temp_dir().join(format!("winter-app-icon-{}.svg", std::process::id()));
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";
        std::fs::write(&file, svg).expect("an icon");
        let read = desktop_app_icon(Some(&file), IconKind::Terminal);
        std::fs::remove_file(&file).expect("cleaned up");
        let name = name_for(&read).expect("drawn by a name");
        assert_eq!(named_svg(&name).as_deref(), Some(&svg[..]), "its own SVG");
        let gone = desktop_app_icon(Some(&file), IconKind::Terminal);
        assert_eq!(gone, IconKind::Terminal, "an icon gone falls back");
    }

    #[test]
    fn test_exact_file_name_beats_the_extension() {
        // `Cargo.toml` and `Makefile` are the reason the name table is
        // consulted first: matching on the extension would draw the generic
        // TOML icon for the one and the default for the other.
        assert_eq!(file_icon("Cargo.toml"), "file/cargo");
        assert_ne!(file_icon("Cargo.toml"), file_icon("config.toml"));
    }

    #[test]
    fn test_compound_extension_beats_its_tail() {
        // Against a synthetic table, because the shipped theme happens to carry
        // no compound extensions: this pins the walk itself, which a swap to a
        // theme that does carry them (Material, say) would otherwise rely on
        // untested. Splitting on the last dot alone resolves `tar.gz` as `gz`.
        let table: &[(&str, &str)] = &[("gz", "plain"), ("tar.gz", "tarball")];
        assert_eq!(extension_stem(table, "archive.tar.gz"), Some("tarball"));
        assert_eq!(extension_stem(table, "archive.gz"), Some("plain"));
        assert_eq!(extension_stem(table, "archive.zip"), None);
    }

    #[test]
    fn test_a_dotfile_resolves_through_its_tail() {
        // `Path::extension` calls `.bashrc` a stem with no extension, so
        // anything built on it draws the default icon for every dotfile that
        // is not spelled out in the name table.
        let table: &[(&str, &str)] = &[("bashrc", "shell")];
        assert_eq!(extension_stem(table, ".bashrc"), Some("shell"));
    }

    #[test]
    fn test_a_variant_of_a_known_file_takes_its_family_s_icon() {
        let license = file_icon("LICENSE");
        assert_eq!(file_icon("LICENSE-APACHE"), license);
        assert_eq!(file_icon("LICENSE-MIT"), license);
        assert_eq!(file_icon("license_bsd"), license);
        assert_eq!(
            file_icon("LICENSE.json"),
            file_icon("data.json"),
            "a known extension still wins"
        );
    }

    #[test]
    fn test_unknown_file_falls_back_to_the_default_icon() {
        assert_eq!(file_icon("mystery.qqqqq"), "file/file");
        assert_eq!(file_icon("no-extension-at-all"), "file/file");
    }

    #[test]
    fn test_wit_file_takes_wit_icon() {
        assert_eq!(file_icon("winter.wit"), "file/wit");
    }

    #[test]
    fn test_the_tables_are_sorted_with_no_key_twice() {
        // They are edited by hand and binary searched: a key out of order
        // is never found, and may hide others.
        for table in [map::FILE_EXTENSIONS, map::FILE_NAMES, map::FOLDER_NAMES] {
            for pair in table.windows(2) {
                assert!(pair[0].0 < pair[1].0, "{:?} then {:?}", pair[0], pair[1]);
            }
        }
    }

    #[test]
    fn test_every_name_the_tables_reach_is_actually_packed() {
        // The tables and the artwork are edited apart. A mapping naming an
        // icon that is not there would draw nothing at all, silently, for
        // every file of that type.
        for (key, stem) in map::FILE_EXTENSIONS
            .iter()
            .chain(map::FILE_NAMES)
            .chain(map::FOLDER_NAMES)
        {
            assert!(
                contains(&qualified(FILE_SET, stem)),
                "{key:?} maps to {stem:?}, which is not packed"
            );
        }
        for stem in [
            map::DEFAULT_FILE,
            map::DEFAULT_FOLDER,
            map::DEFAULT_FOLDER_OPEN,
        ] {
            assert!(
                contains(&qualified(FILE_SET, stem)),
                "{stem:?} is not packed"
            );
        }
    }

    #[test]
    fn test_a_light_theme_swaps_the_colors_and_a_kept_icon_follows() {
        let name = "file/rust".to_string();
        let dark = named_svg(&name).expect("bundled");
        let mut kept = IconSet::new();
        add_to(&mut kept, std::slice::from_ref(&name));
        let was = kept.get(&name).cloned().expect("added");

        set_ink(Ink::Light);
        let light = named_svg(&name).expect("bundled");
        assert_ne!(dark, light);
        add_to(&mut kept, std::slice::from_ref(&name));
        assert_ne!(kept.get(&name), Some(&was), "drawn again in light colors");

        set_ink(Ink::Dark);
        add_to(&mut kept, std::slice::from_ref(&name));
        assert_eq!(kept.get(&name), Some(&was), "and back");
    }

    #[test]
    fn test_a_color_with_no_light_one_stays_and_case_does_not_matter() {
        let art = br##"<path fill="#f0f3f6"/><path fill="#FFFFFF"/><path fill="#F0"/>"##;
        let lit = String::from_utf8(light_document(art)).expect("text");
        assert_eq!(
            lit,
            r##"<path fill="#1F2328"/><path fill="#FFFFFF"/><path fill="#F0"/>"##
        );
    }

    #[test]
    fn test_an_icon_from_outside_the_bundle_keeps_its_colors() {
        let brought = r##"<svg xmlns="http://www.w3.org/2000/svg"><path fill="#F0F3F6"/></svg>"##;
        let icon = extension_icon(&Icon::Svg(brought.into()));
        set_ink(Ink::Light);
        assert_eq!(svg_of(&icon).as_deref(), Some(brought.as_bytes()));
    }

    #[test]
    fn test_a_terminal_running_a_known_program_takes_its_icon() {
        // A program's icon is named by hand, so a typo would quietly fall
        // back to the terminal's: each must be packed.
        for (program, icon) in PROGRAM_ICONS {
            assert!(
                contains(icon),
                "{program:?} names {icon:?}, which is not packed"
            );
        }
        let program = |name: &str| {
            name_for(&IconKind::Program {
                name: name.to_string(),
            })
        };
        assert_eq!(program("claude").as_deref(), Some("apps/claude"));
        assert_eq!(program("summer").as_deref(), Some("apps/summer"));
        assert_eq!(program("pi").as_deref(), Some("apps/pi-code"));
        assert_eq!(program("agy").as_deref(), Some("apps/antigravity"));
        assert_eq!(program("antigravity").as_deref(), Some("apps/antigravity"));
        assert_eq!(
            program("vim"),
            name_for(&IconKind::Terminal),
            "one with no icon of its own"
        );
    }

    #[test]
    fn test_packed_icons_inflate_to_the_recorded_length() {
        // Guards the offset arithmetic: a wrong offset or length still inflates
        // for most entries, but comes back the wrong size.
        for (name, _, _, raw_len) in ICON_INDEX.iter().take(64) {
            let svg = svg(name).unwrap_or_else(|| panic!("{name} failed to inflate"));
            assert_eq!(svg.len(), *raw_len as usize, "{name}");
            assert!(
                svg.starts_with(b"<") || svg.starts_with(b"\xef\xbb\xbf"),
                "{name}"
            );
        }
    }

    #[test]
    fn test_the_last_packed_icon_inflates() {
        // The final entry is the one a length computed from the *next* offset
        // would get wrong, so it is worth naming separately from the sample above.
        let (name, _, _, raw_len) = ICON_INDEX.last().expect("the set is not empty");
        assert_eq!(svg(name).expect("inflates").len(), *raw_len as usize);
    }

    #[test]
    fn test_git_statuses_all_have_artwork() {
        for status in [
            "git-added",
            "git-clean",
            "git-conflict",
            "git-deleted",
            "git-ignored",
            "git-modified",
            "git-renamed",
            "git-untracked",
        ] {
            assert!(contains(&git_icon(status)), "{status} is not packed");
        }
    }

    #[test]
    fn test_editor_icons_are_all_packed() {
        for (kind, icon) in EDITOR_ICONS {
            assert_eq!(editor_icon(kind), icon);
            assert!(contains(icon), "{icon} is not packed");
        }
        let tabs = crate::built_ins::tabs()
            .iter()
            .map(|tab| (tab.name, tab.icon));
        let viewers = crate::built_ins::viewers()
            .iter()
            .map(|viewer| (viewer.name, viewer.icon));
        for (name, icon) in tabs.chain(viewers) {
            assert_eq!(editor_icon(name), icon);
            assert!(contains(icon), "{icon} is not packed");
        }
        assert!(contains(TERMINAL_ICON));
        assert!(contains(FALLBACK_EDITOR_ICON));
        assert_eq!(editor_icon("no-such-tool"), FALLBACK_EDITOR_ICON);
        assert_eq!(editor_icon("magic.meetings"), "tabs/meetings");
    }

    #[test]
    fn test_an_extension_names_only_the_kept_sets_and_brings_its_own_svg() {
        let named = |name: &str| name_for(&extension_icon(&Icon::Named(name.to_string())));
        assert_eq!(named("apps/claude").as_deref(), Some("apps/claude"));
        assert_eq!(
            named("file/docker").as_deref(),
            Some(FALLBACK_EDITOR_ICON),
            "a set whose names are Winter's to change"
        );
        assert_eq!(
            named("symbols/no-such-symbol").as_deref(),
            Some(FALLBACK_EDITOR_ICON),
            "a name the set lacks draws the fallback, not nothing"
        );
        let file = extension_icon(&Icon::File("Dockerfile".to_string()));
        assert_eq!(name_for(&file).as_deref(), Some("file/docker"));
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
        let own = extension_icon(&Icon::Svg(svg.to_string()));
        assert_eq!(
            svg_of(&own).as_deref(),
            Some(svg.as_bytes()),
            "its own SVG, as it brought it"
        );
        assert_eq!(
            own,
            extension_icon(&Icon::Svg(svg.to_string())),
            "kept once"
        );
    }

    #[test]
    fn test_every_symbol_a_tool_s_header_names_is_bundled() {
        let viewers = crate::built_ins::viewers().iter();
        for name in viewers.flat_map(|viewer| viewer.header_icons.iter().copied()) {
            assert!(name_for(&IconKind::Symbol { name }).is_some(), "{name}");
        }
    }

    #[test]
    fn test_the_gutter_mark_is_packed() {
        // A name the set does not hold draws nothing at all in the gutter.
        let mark = IconKind::Gutter { mark: "edited" };
        assert_eq!(name_for(&mark).as_deref(), Some("gutter/edited"));
    }

    #[test]
    fn test_no_bundled_icon_draws_its_letters_as_live_text() {
        // Icons are drawn with no fonts loaded, so text left in one (an
        // Inkscape export whose letters were never turned into outlines)
        // draws nothing at all: `file_kdl` showed blank that way.
        let with_text: Vec<&str> = ICON_INDEX
            .iter()
            .map(|(name, _, _, _)| *name)
            .filter(|name| {
                svg(name).is_some_and(|bytes| String::from_utf8_lossy(&bytes).contains("<text"))
            })
            .collect();
        assert!(
            with_text.is_empty(),
            "convert their text to paths: {with_text:?}"
        );
    }

    #[test]
    fn test_every_bundled_stable_icon_parses() {
        let mut count = 0;
        for (name, _, _, _) in ICON_INDEX {
            if !STABLE_SETS.iter().any(|set| in_set(name, set)) {
                continue;
            }
            let bytes = svg(name).expect("icon inflates");
            assert!(
                misty::Svg::parse(&bytes).is_ok(),
                "{name} SVG failed to parse"
            );
            count += 1;
        }
        assert!(count > 0, "at least one bundled stable icon");
    }
}
