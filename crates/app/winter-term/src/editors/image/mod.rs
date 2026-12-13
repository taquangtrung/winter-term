//! Image: one picture, drawn by Winter itself over the pane.
//!
//! The editor reads the file and keeps how it is shown, fitted or zoomed and
//! where it is scrolled to; the host decodes it and draws it on the GPU.
//! Shown, it watches the file and reads it again when it changes; shown again
//! after being out of sight or buried, it reads it again if it changed since.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime};

use super::notice::{FileFailure, ImageNotice};
use winter_base::watch::FileWatch;
use winter_model::editor::{
    Editor, EditorMenuItem, EditorOutcome, EditorStatus, Nav, Notice, OpenTarget, Page,
    ScrollPosition, menu_groups, navigate_by_scroll, present,
};
use winter_model::input::table::{self, Binding, KeyHelp, KeyTable, Listed};
use winter_model::input::{Key, KeyCode};
use winter_model::paint::{Frame, IconKind};
use winter_model::path::abbreviate_home;
use winter_model::picture::{Content, Picture, PictureView};

// ========================================================================
// Constants
// ========================================================================

/// Each extension the viewer draws, lowercase, and whether it is vectors.
const IMAGE_KINDS: [(&str, bool); 8] = [
    ("bmp", false),
    ("gif", false),
    ("ico", false),
    ("jpeg", false),
    ("jpg", false),
    ("png", false),
    ("svg", true),
    ("webp", false),
];

/// The largest file the viewer reads: it is read whole, on the window's
/// thread, and a picture past this is more than any screen shows.
const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;

/// Pane pixels one `j`/`k` or `h`/`l` scrolls.
const STEP_PX: f32 = 48.0;

/// Fraction of the pane `C-d` and `C-u` move.
const HALF_SCREEN: f32 = 0.5;

/// Fraction of the pane the page keys move, short of a whole screen so the
/// band at the edge stays in view.
const FULL_SCREEN: f32 = 0.9;

/// The viewer's keys: scrolling round an image zoomed past the pane, and the
/// zoom itself.
const KEYS: KeyTable<Act> = KeyTable {
    block: "image",
    bindings: &[
        Binding {
            action: Act::Pan(0.0, 1.0),
            id: "scroll_down",
            keys: &["j", "<down>"],
            label: "Scroll down",
        },
        Binding {
            action: Act::Pan(0.0, -1.0),
            id: "scroll_up",
            keys: &["k", "<up>"],
            label: "Scroll up",
        },
        Binding {
            action: Act::Pan(-1.0, 0.0),
            id: "scroll_left",
            keys: &["h", "<left>"],
            label: "Scroll left",
        },
        Binding {
            action: Act::Pan(1.0, 0.0),
            id: "scroll_right",
            keys: &["l", "<right>"],
            label: "Scroll right",
        },
        Binding {
            action: Act::Screens(FULL_SCREEN),
            id: "scroll_down_screen",
            keys: &["SPC", "C-f"],
            label: "Scroll down a screen",
        },
        Binding {
            action: Act::Screens(-FULL_SCREEN),
            id: "scroll_up_screen",
            keys: &["b", "S-SPC", "C-b"],
            label: "Scroll up a screen",
        },
        Binding {
            action: Act::Screens(HALF_SCREEN),
            id: "scroll_down_half_screen",
            keys: &["C-d"],
            label: "Scroll down half a screen",
        },
        Binding {
            action: Act::Screens(-HALF_SCREEN),
            id: "scroll_up_half_screen",
            keys: &["C-u"],
            label: "Scroll up half a screen",
        },
        Binding {
            action: Act::Zoom(1),
            id: "zoom",
            keys: &["+", "S-="],
            label: "Zoom in",
        },
        Binding {
            action: Act::Zoom(-1),
            id: "zoom_out",
            keys: &["-"],
            label: "Zoom out",
        },
        Binding {
            action: Act::Fit,
            id: "fit",
            keys: &["="],
            label: "Fit the image to the pane",
        },
        Binding {
            action: Act::ActualSize,
            id: "actual_size",
            keys: &["1"],
            label: "Show the image at its own size",
        },
        Binding {
            action: Act::Position,
            id: "position",
            keys: &["C-g"],
            label: "Say what the image is and how it is drawn",
        },
    ],
    configurable: true,
    title: "Image",
};

/// Every key table of this surface, for the Keys editor to list.
pub(crate) const KEY_TABLES: &[&dyn Listed] = &[&KEYS];

/// The menu, a group at a time: the zoom, then what the image is. Each
/// entry is named shorter than the help list names its key.
const MENU: [&[(Act, &str)]; 2] = [
    &[
        (Act::Zoom(1), "Zoom In"),
        (Act::Zoom(-1), "Zoom Out"),
        (Act::Fit, "Fit to Pane"),
        (Act::ActualSize, "Actual Size"),
    ],
    &[(Act::Position, "Image Info")],
];

/// Hands each image read a key of its own, so the host tells a file read
/// again from the one it already decoded.
static NEXT_KEY: AtomicU64 = AtomicU64::new(1);

// ========================================================================
// Data Structures
// ========================================================================

/// What a key of the viewer's own does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    /// Show the image at its own size.
    ActualSize,
    /// Fit the image to the pane.
    Fit,
    /// Scroll by these many steps across and down.
    Pan(f32, f32),
    /// Say what the image is and how it is drawn.
    Position,
    /// Scroll down by this fraction of the pane.
    Screens(f32),
    /// Zoom by this many steps.
    Zoom(i32),
}

/// A tab showing one image file.
pub struct ImageEditor {
    /// The size the host decoded the image at, and the pane it last drew it
    /// in, once it has.
    geometry: Option<Geometry>,
    /// Whether the tab is out of sight: behind another, zoomed away, or
    /// buried. It starts so, until the window first shows it.
    hidden: bool,
    /// How the picture was zoomed and scrolled while it is let go, buried,
    /// for the read that brings it back.
    kept_view: Option<PictureView>,
    /// When the file was last changed as of the last read, to tell whether
    /// it changed while out of sight.
    /// Whether the file was not on disk when last read.
    missing: bool,
    modified: Option<SystemTime>,
    notice: Option<ImageNotice>,
    path: PathBuf,
    /// The file's contents, or `None` for one that could not be read.
    picture: Option<Picture>,
    /// Whether the file is to be read again at the next tick.
    stale: bool,
    /// The watch on the file while the tab is shown.
    watch: Option<FileWatch>,
}

/// The sizes a zoom or a scroll is reckoned from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Geometry {
    natural: (f32, f32),
    pane: (f32, f32),
}

/// What one tab's view of the image keeps while another tab on it is the
/// one acted on: its zoom and scroll, and the pane it was drawn in. The
/// picture itself, and what the host decoded of it, the tabs share.
#[derive(Clone, Copy, Debug)]
struct ImageView {
    geometry: Option<Geometry>,
    view: PictureView,
}

// ========================================================================
// ImageEditor
// ========================================================================

impl ImageEditor {
    /// A tab showing `path`, read now.
    pub fn new(path: PathBuf) -> Self {
        let mut editor = Self {
            geometry: None,
            hidden: true,
            kept_view: None,
            missing: false,
            modified: None,
            notice: None,
            path,
            picture: None,
            stale: false,
            watch: None,
        };
        editor.read();
        editor
    }

    /// Read the file again, keeping how it is zoomed and scrolled.
    fn read(&mut self) {
        let meta = std::fs::metadata(&self.path);
        self.missing = meta
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        self.modified = meta.as_ref().ok().and_then(|meta| meta.modified().ok());
        let read = match meta.is_ok_and(|meta| meta.len() > MAX_IMAGE_BYTES) {
            true => Err(std::io::Error::other("the file is too large to show")),
            false => std::fs::read(&self.path),
        };
        match read {
            Ok(bytes) => {
                let mut picture = picture_of(&self.path, bytes);
                let kept = self.picture.as_ref().map(|old| old.view);
                if let Some(view) = kept.or(self.kept_view.take()) {
                    picture.view = view;
                }
                self.picture = Some(picture);
            }
            Err(e) => {
                self.picture = None;
                self.notice = Some(ImageNotice::Unreadable(FileFailure {
                    error: e.to_string(),
                    path: self.path.clone(),
                }));
            }
        }
    }

    /// When the file on disk was last changed, if it can be told.
    fn modified_on_disk(&self) -> Option<SystemTime> {
        std::fs::metadata(&self.path)
            .and_then(|meta| meta.modified())
            .ok()
    }

    /// Whether `path` is a picture this viewer can draw.
    pub fn handles(path: &Path) -> bool {
        kind_of(path).is_some()
    }

    /// Whether `path` is a picture written as text, which the editor can
    /// open as its markup too.
    pub fn is_markup(path: &Path) -> bool {
        kind_of(path) == Some(true)
    }

    fn on_act(&mut self, act: Act) -> EditorOutcome {
        if act == Act::Position {
            self.notice = Some(ImageNotice::Described(self.description()));
            return EditorOutcome::Consumed;
        }
        let (Some(picture), Some(at)) = (self.picture.as_mut(), self.geometry) else {
            return EditorOutcome::Consumed;
        };
        let vector = picture.content.is_vector();
        let view = &mut picture.view;
        match act {
            Act::ActualSize => view.actual_size(),
            Act::Fit => view.fit(),
            Act::Pan(across, down) => view.pan(
                (across * STEP_PX, down * STEP_PX),
                at.natural,
                at.pane,
                vector,
            ),
            Act::Screens(fraction) => {
                view.pan((0.0, fraction * at.pane.1), at.natural, at.pane, vector)
            }
            Act::Zoom(steps) => view.zoom_by(steps, at.natural, at.pane, vector),
            Act::Position => {}
        }
        EditorOutcome::Consumed
    }

    /// How far into the picture the pane shows, in pane pixels, `across`
    /// or down: `None` along a side the picture fits.
    fn picture_scroll(&self, across: bool) -> Option<ScrollPosition> {
        let (start, extent, room) = self.picture_side(across)?;
        (extent > room && room > 0.0).then(|| {
            ScrollPosition::new(
                (-start).max(0.0).round() as usize,
                room.round() as usize,
                extent.round() as usize,
            )
        })
    }

    /// Scrolls the picture `across` or down so the pane starts `offset`
    /// pane pixels into it.
    fn picture_scroll_to(&mut self, across: bool, offset: usize) -> EditorOutcome {
        let Some((start, _, _)) = self.picture_side(across) else {
            return EditorOutcome::Ignored;
        };
        let (Some(picture), Some(at)) = (self.picture.as_mut(), self.geometry) else {
            return EditorOutcome::Ignored;
        };
        let by = offset as f32 + start;
        let delta = match across {
            true => (by, 0.0),
            false => (0.0, by),
        };
        let vector = picture.content.is_vector();
        picture.view.pan(delta, at.natural, at.pane, vector);
        EditorOutcome::Consumed
    }

    /// Where the drawn picture starts in the pane `across` or down, how long
    /// it is, and how long the pane is that way, in pane pixels.
    fn picture_side(&self, across: bool) -> Option<(f32, f32, f32)> {
        let (picture, at) = (self.picture.as_ref()?, self.geometry?);
        let frame = picture
            .view
            .frame(at.natural, at.pane, picture.content.is_vector());
        Some(match across {
            true => (frame.x, frame.width, at.pane.0),
            false => (frame.y, frame.height, at.pane.1),
        })
    }

    fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path.to_string_lossy().to_string())
    }

    /// The image's size, `640×480`, once it has been decoded.
    fn size(&self) -> Option<String> {
        let (width, height) = self.geometry?.natural;
        Some(format!("{}×{}", width.round(), height.round()))
    }

    /// How the image is drawn: `fit 42%`, or `150%` once zoomed by hand.
    fn scale(&self) -> Option<String> {
        let picture = self.picture.as_ref()?;
        let at = self.geometry?;
        let scale = picture
            .view
            .scale(at.natural, at.pane, picture.content.is_vector());
        let percent = (scale * 100.0).round();
        Some(match picture.view.zoom {
            None => format!("fit {percent}%"),
            Some(_) => format!("{percent}%"),
        })
    }

    /// The file, its size, and its scale, as `C-g` says them.
    fn description(&self) -> String {
        [Some(self.file_name()), self.size(), self.scale()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Page for ImageEditor {
    fn navigate(&mut self, nav: Nav) -> EditorOutcome {
        navigate_by_scroll(self, nav)
    }

    fn context_items(&self) -> Vec<EditorMenuItem> {
        menu_groups(MENU.iter().map(|group| {
            present(
                group
                    .iter()
                    .map(|&(act, label)| EditorMenuItem::bound_as(&KEYS, act, label)),
            )
        }))
    }

    fn title(&self) -> String {
        self.file_name()
    }

    fn icon(&self) -> Option<IconKind> {
        Some(IconKind::File {
            name: self.file_name(),
        })
    }

    fn content(&mut self, _rows: usize, _cols: usize, _wrap: bool) -> Frame {
        // Nothing: the picture the host draws covers every row.
        Frame::new(Vec::new())
    }

    fn take_notice(&mut self) -> Option<Notice> {
        self.notice.take().map(ImageNotice::into_notice)
    }

    fn status(&self) -> EditorStatus {
        EditorStatus {
            mode: None,
            segments: [self.size(), self.scale()].into_iter().flatten().collect(),
        }
    }

    fn on_key(&mut self, key: &Key) -> EditorOutcome {
        // The space bar may come as the character it types.
        // key-exact: rewrites the code alone, keeping every modifier
        let key = &match key.code {
            KeyCode::Char(' ') => Key {
                code: KeyCode::Space,
                ..*key
            },
            _ => *key,
        };
        match table::find(&KEYS, key) {
            Some(act) => self.on_act(act),
            None => EditorOutcome::Ignored,
        }
    }

    fn keys(&self) -> Vec<KeyHelp> {
        table::help(&KEYS)
    }

    fn on_scroll(&mut self, lines: isize) -> EditorOutcome {
        // The wheel reports rows the way the grid counts them, positive
        // upwards, which is the opposite of how far the image moves.
        self.on_act(Act::Pan(0.0, -lines as f32))
    }

    fn picture(&self) -> Option<Picture> {
        self.picture.clone()
    }

    fn scroll_position(&self) -> Option<ScrollPosition> {
        self.picture_scroll(false)
    }

    fn scroll_to(&mut self, offset: usize) -> EditorOutcome {
        self.picture_scroll_to(false, offset)
    }

    fn scroll_position_across(&self) -> Option<ScrollPosition> {
        self.picture_scroll(true)
    }

    fn scroll_across_to(&mut self, offset: usize) -> EditorOutcome {
        self.picture_scroll_to(true, offset)
    }

    fn set_picture_geometry(&mut self, natural: (f32, f32), pane: (f32, f32)) {
        self.geometry = Some(Geometry { natural, pane });
    }

    /// Shown, the viewer watches its file, and reads it again if it changed
    /// while out of sight. Not shown, it lets the watch go.
    fn set_shown(&mut self, shown: bool) -> EditorOutcome {
        match (shown, self.hidden) {
            (true, true) => {
                self.watch = FileWatch::start(&self.path);
                self.stale = self.kept_view.is_some() || self.modified_on_disk() != self.modified;
            }
            (false, _) => self.watch = None,
            (true, false) => {}
        }
        self.hidden = !shown;
        EditorOutcome::Consumed
    }

    fn next_tick(&self) -> Option<Instant> {
        let now = Instant::now();
        match self.stale {
            true => Some(now),
            false => self.watch.as_ref().and_then(|watch| watch.next_look(now)),
        }
    }

    fn on_tick(&mut self, now: Instant) -> EditorOutcome {
        let watched = self.watch.as_mut().is_some_and(|watch| watch.changed(now));
        if std::mem::take(&mut self.stale) || watched {
            self.read();
        }
        EditorOutcome::Consumed
    }

    fn header_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn cwd(&self) -> Option<PathBuf> {
        self.path.parent().map(Path::to_path_buf)
    }
}

impl Editor for ImageEditor {
    /// The file was not there when last read.
    fn is_missing_on_disk(&self) -> bool {
        self.missing
    }

    /// The image.
    fn presence_path(&self) -> Option<PathBuf> {
        Some(self.path.clone())
    }

    fn set_missing_on_disk(&mut self, missing: bool) {
        self.missing = missing;
    }

    fn address(&self) -> Option<String> {
        Some(abbreviate_home(&self.path))
    }

    fn file_reference(&self) -> Option<String> {
        Some(abbreviate_home(&self.path))
    }

    fn snapshot(&self) -> Option<OpenTarget> {
        Some(OpenTarget::file(self.path.clone()))
    }

    fn save_view(&self) -> Option<Box<dyn std::any::Any>> {
        let picture = self.picture.as_ref()?;
        Some(Box::new(ImageView {
            geometry: self.geometry,
            view: picture.view,
        }))
    }

    /// Buried, the viewer lets the file's bytes go, keeping how it was
    /// zoomed and scrolled; shown again, it reads the file afresh.
    fn shed_caches(&mut self) {
        if let Some(picture) = self.picture.take() {
            self.kept_view = Some(picture.view);
        }
    }

    fn restore_view(&mut self, state: Box<dyn std::any::Any>) {
        let (Ok(saved), Some(picture)) = (state.downcast::<ImageView>(), self.picture.as_mut())
        else {
            return;
        };
        self.geometry = saved.geometry;
        picture.view = saved.view;
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// Whether the image at `path` is vectors, by its extension, or `None` for
/// a file the viewer does not draw.
fn kind_of(path: &Path) -> Option<bool> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    IMAGE_KINDS
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, vector)| *vector)
}

/// The picture of the file at `path`, read as `bytes`, fitted to the pane.
fn picture_of(path: &Path, bytes: Vec<u8>) -> Picture {
    let bytes: Arc<[u8]> = bytes.into();
    let source = match kind_of(path) {
        Some(true) => Content::Vector(bytes),
        Some(false) | None => Content::Raster(bytes),
    };
    Picture {
        key: NEXT_KEY.fetch_add(1, Ordering::Relaxed),
        content: source,
        view: PictureView::fitted(),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_file_too_large_to_show_is_not_read() {
        // Read whole on the window's thread, however large: a stray huge
        // file named `.png` held the window while it loaded.
        let path =
            std::env::temp_dir().join(format!("winter-image-huge-{}.png", std::process::id()));
        let file = std::fs::File::create(&path).expect("file");
        file.set_len(MAX_IMAGE_BYTES + 1).expect("sparse length");
        let mut editor = ImageEditor::new(path.clone());
        let _ = std::fs::remove_file(&path);
        assert!(editor.picture.is_none());
        let Some(ImageNotice::Unreadable(failure)) = editor.notice.take() else {
            panic!("the failure is told");
        };
        assert!(failure.error.contains("too large"), "{failure:?}");
    }

    fn press(code: KeyCode) -> Key {
        Key {
            alt: false,
            code,
            ctrl: false,
            shift: false,
            sup: false,
        }
    }

    fn editor_with(path: &str) -> ImageEditor {
        ImageEditor {
            geometry: None,
            hidden: true,
            kept_view: None,
            missing: false,
            modified: None,
            notice: None,
            path: PathBuf::from(path),
            picture: Some(picture_of(Path::new(path), b"pixels".to_vec())),
            stale: false,
            watch: None,
        }
    }

    /// The bytes of the picture `editor` shows.
    fn shown_bytes(editor: &ImageEditor) -> Vec<u8> {
        match &editor.picture.as_ref().expect("a picture").content {
            Content::Vector(bytes) | Content::Raster(bytes) => bytes.to_vec(),
            _ => panic!("the viewer reads files as bytes"),
        }
    }

    #[test]
    fn test_buried_it_lets_the_bytes_go_and_shown_again_reads_them_keeping_the_zoom() {
        let dir = std::env::temp_dir().join(format!("winter-image-shed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let path = dir.join("logo.svg");
        std::fs::write(&path, "<svg id='kept'/>").expect("an svg");
        let mut editor = ImageEditor::new(path.clone());
        editor.set_shown(true);
        editor.set_picture_geometry((100.0, 100.0), (400.0, 300.0));
        editor.on_act(Act::Zoom(2));
        let zoomed = editor.picture.as_ref().expect("a picture").view;
        assert_ne!(zoomed, PictureView::fitted(), "zoomed in");

        editor.set_shown(false);
        editor.shed_caches();
        assert!(editor.picture.is_none(), "nothing held while buried");

        editor.set_shown(true);
        assert!(
            editor.next_tick().is_some(),
            "shown again, it reads the file"
        );
        editor.on_tick(Instant::now());
        assert_eq!(shown_bytes(&editor), b"<svg id='kept'/>");
        assert_eq!(editor.picture.as_ref().expect("a picture").view, zoomed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_a_file_changed_while_out_of_sight_is_read_again_when_shown() {
        let dir = std::env::temp_dir().join(format!("winter-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let path = dir.join("logo.svg");
        std::fs::write(&path, "<svg id='old'/>").expect("an svg");
        let mut editor = ImageEditor::new(path.clone());
        editor.set_shown(true);
        assert_eq!(editor.next_tick(), None, "unchanged, nothing to read again");

        editor.set_shown(false);
        assert!(editor.watch.is_none(), "out of sight, no watch");
        std::fs::write(&path, "<svg id='new'/>").expect("rewritten");
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(later))
            .expect("a later time");
        assert_eq!(editor.next_tick(), None, "not shown, nothing read");

        editor.set_shown(true);
        assert!(
            editor.next_tick().is_some(),
            "shown again, it reads the file"
        );
        editor.on_tick(Instant::now());
        assert_eq!(shown_bytes(&editor), b"<svg id='new'/>");
        assert_eq!(editor.next_tick(), None, "then only when the file changes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_every_menu_entry_is_a_key_the_viewer_answers() {
        let editor = editor_with("/tmp/a.png");
        let items: Vec<EditorMenuItem> = editor
            .context_items()
            .into_iter()
            .filter(|item| !item.is_separator())
            .collect();
        for item in items {
            let mut probe = editor_with("/tmp/a.png");
            assert_ne!(
                probe.on_key(&item.keys()[0]),
                EditorOutcome::Ignored,
                "{}",
                item.label
            );
        }
    }

    #[test]
    fn test_an_image_is_known_by_its_extension_in_any_case() {
        assert!(ImageEditor::handles(Path::new("/shots/Screen.PNG")));
        assert!(ImageEditor::handles(Path::new("logo.svg")));
        assert!(!ImageEditor::handles(Path::new("notes.txt")));
        assert!(
            !ImageEditor::handles(Path::new("png")),
            "a name, not a type"
        );
        assert!(ImageEditor::is_markup(Path::new("logo.SVG")));
        assert!(!ImageEditor::is_markup(Path::new("photo.jpg")));
    }

    #[test]
    fn test_an_svg_is_drawn_from_vectors_and_a_photo_from_pixels() {
        let svg = editor_with("logo.svg").picture().expect("a picture");
        assert!(svg.content.is_vector());
        let photo = editor_with("a.JPG").picture().expect("a picture");
        assert!(!photo.content.is_vector());
    }

    #[test]
    fn test_a_zoom_waits_for_the_sizes_and_then_scales_from_the_fit() {
        let mut editor = editor_with("a.png");
        assert_eq!(
            editor.on_key(&press(KeyCode::Char('+'))),
            EditorOutcome::Consumed
        );
        assert_eq!(
            editor.picture().expect("a picture").view,
            PictureView::fitted(),
            "nothing to reckon from before the first frame"
        );
        editor.set_picture_geometry((1600.0, 1200.0), (800.0, 600.0));
        editor.on_key(&press(KeyCode::Char('+')));
        assert_eq!(editor.picture().expect("a picture").view.zoom, Some(0.625));
        assert_eq!(
            editor.on_key(&press(KeyCode::Char('q'))),
            EditorOutcome::Ignored
        );
    }

    #[test]
    fn test_a_zoomed_image_scrolls_both_ways_from_its_scrollbars() {
        let mut editor = editor_with("a.png");
        editor.set_picture_geometry((1600.0, 1200.0), (800.0, 600.0));
        assert_eq!(editor.scroll_position(), None, "fitted, it fits");
        assert_eq!(editor.scroll_position_across(), None);
        editor.on_key(&press(KeyCode::Char('1')));
        let centred = |offset, visible, total| Some(ScrollPosition::new(offset, visible, total));
        assert_eq!(editor.scroll_position_across(), centred(400, 800, 1600));
        assert_eq!(editor.scroll_position(), centred(300, 600, 1200));
        assert_eq!(editor.scroll_across_to(0), EditorOutcome::Consumed);
        assert_eq!(editor.scroll_to(600), EditorOutcome::Consumed);
        assert_eq!(editor.scroll_position_across(), centred(0, 800, 1600));
        assert_eq!(editor.scroll_position(), centred(600, 600, 1200));
    }

    #[test]
    fn test_the_status_shows_the_size_and_scale() {
        let mut editor = editor_with("a.png");
        assert!(editor.status().segments.is_empty(), "nothing known yet");
        editor.set_picture_geometry((1600.0, 1200.0), (800.0, 600.0));
        assert_eq!(editor.status().segments, vec!["1600×1200", "fit 50%"]);
        editor.on_key(&press(KeyCode::Char('1')));
        assert_eq!(editor.status().segments, vec!["1600×1200", "100%"]);
    }

    #[test]
    fn test_a_tab_s_zoom_comes_back_after_another_tab_zoomed_in() {
        // Two tabs on one image: the window keeps each one's view while the
        // other's is loaded.
        let mut editor = editor_with("a.png");
        editor.set_picture_geometry((1600.0, 1200.0), (800.0, 600.0));
        let first = editor.save_view().expect("a view to keep");
        editor.set_picture_geometry((1600.0, 1200.0), (400.0, 300.0));
        editor.on_key(&press(KeyCode::Char('1')));
        assert_eq!(editor.status().segments, vec!["1600×1200", "100%"]);
        editor.restore_view(first);
        assert_eq!(
            editor.status().segments,
            vec!["1600×1200", "fit 50%"],
            "fitted again, to its own pane"
        );
    }

    #[test]
    fn test_a_file_that_cannot_be_read_says_so() {
        let mut editor = ImageEditor::new(PathBuf::from("/no/such/dir/a.png"));
        assert!(editor.picture().is_none());
        assert!(editor.take_notice().is_some());
    }
}
