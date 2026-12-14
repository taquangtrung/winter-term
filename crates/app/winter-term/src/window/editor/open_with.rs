//! "Open With": the focused tab's file, opened again in another editor that
//! can show it, beside the tab it was showing in: an SVG read as markup in
//! the editor, then drawn as a picture by the image viewer. Or handed to an
//! app outside Winter: the one the desktop opens it with, or one chosen
//! from those the desktop offers for it.

use std::path::{Path, PathBuf};

use crate::editors::image::ImageEditor;
use crate::window::picker::sources::IconRow;
use misty::picker::{Resume, Row, RowKey};
use winter_base::desktop_apps::{self, DesktopApp};
use winter_base::remote;
use winter_model::editor::{Editor, EditorOutcome, OpenTarget};
use winter_model::layout::TabId;
use winter_model::paint::IconKind;
use winter_pdf::PdfEditor;

use crate::window::App;
use crate::window::editor::EditorKind;
use crate::window::editor::buffers::BufferId;
use crate::window::editor::notice::{FileFailure, HostNotice};
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::{Entry, Listing};
use crate::window::terminal::notice::TerminalNotice;

// ========================================================================
// Constants
// ========================================================================

/// The icon on each app the external app list offers that opens a window.
pub(in crate::window) const EXTERNAL_APP_ICON: &str = "link-external";

/// The icon on each app the list offers that runs in a terminal tab.
pub(in crate::window) const TERMINAL_APP_ICON: &str = "terminal";

/// What marks the app the desktop opens the file with by itself.
const DEFAULT_HINT: &str = "Default";

// ========================================================================
// App: open with
// ========================================================================

impl App {
    /// List the editors able to show the file in tab `focused`, other than the
    /// one showing it, to pick where to open it.
    pub(in crate::window) fn open_with_list(&mut self, focused: TabId) {
        let Some((path, showing)) = self.shown_file(focused) else {
            self.notify(HostNotice::NoFileToOpenWith);
            return;
        };
        let name = file_name(&path);
        let title = format!("Open {name} with");
        let mut listing = crate::window::picker::sources::Listing::new("open_with", title)
            .placeholder("Editor name")
            .resume(Resume::Never);
        for kind in file_editors(&path)
            .into_iter()
            .filter(|kind| *kind != showing)
        {
            let row = Row::new(RowKey(0), kind.title())
                .with_icon_kind(IconKind::Editor { kind: kind.name() });
            let open = crate::window::picker::WindowOutcome::OpenWith(kind.name().to_string());
            listing.push(crate::window::picker::sources::Entry::new(row, open));
        }
        if listing.is_empty() {
            self.notify(HostNotice::NoOtherEditor(name));
            return;
        }
        self.open_picker(Box::new(listing));
    }

    /// Open the file in tab `focused` in the editor `kind` names, in a tab
    /// beside it, or go to the tab of that kind in the same pane already
    /// showing it, rather than opening it a second time.
    pub(in crate::window) fn open_focused_with(&mut self, kind: &str, focused: TabId) {
        let (Some((path, _)), Some(kind)) = (self.shown_file(focused), EditorKind::from_name(kind))
        else {
            return;
        };
        if self.reveal_held_file(&OpenTarget::file(path.clone()), Some(kind)) {
            return;
        }
        // Where the file was read up to means nothing to another editor: a
        // PDF's page is not the editor's line.
        let target = OpenTarget::file(path);
        if kind == EditorKind::Text {
            self.open_text_editor(target);
        } else if let Some(opens) = kind.info().and_then(|info| info.opens) {
            self.show_editor(kind, opens(target.path));
        }
    }

    /// Hand the file in tab `focused` to the app the desktop opens it with,
    /// as a double click in the file manager would, saying so; or say why
    /// there is none to hand over.
    pub(in crate::window) fn open_in_external_app(&mut self, focused: TabId) {
        match self.file_for_external_app(focused) {
            Ok(path) => {
                self.act_on_editor_outcome(focused, EditorOutcome::OpenExternal(path));
            }
            Err(refusal) => self.notify(refusal),
        }
    }

    /// List the apps the desktop offers for the file in tab `focused`, the
    /// one it opens the file with by itself first, to open it in one.
    pub(in crate::window) fn open_with_external_app_list(&mut self, focused: TabId) {
        let path = match self.file_for_external_app(focused) {
            Ok(path) => path,
            Err(refusal) => {
                self.notify(refusal);
                return;
            }
        };
        let name = file_name(&path);
        let apps = desktop_apps::apps_for(&path);
        if apps.is_empty() {
            self.notify(HostNotice::NoExternalApp(name));
            return;
        }
        let mut listing = Listing::new("open_with_external_app", format!("Open {name} in"))
            .placeholder("App name")
            .resume(Resume::Never);
        for app in apps {
            let fallback = IconKind::Symbol {
                name: match app.in_terminal {
                    true => TERMINAL_APP_ICON,
                    false => EXTERNAL_APP_ICON,
                },
            };
            let icon = crate::icons::desktop_app_icon(app.icon.as_deref(), fallback);
            let mut row = Row::new(RowKey(0), app.name.clone()).with_icon_kind(icon);
            if app.is_default {
                row = row.with_hint(DEFAULT_HINT);
            }
            listing.push(Entry::new(row, WindowOutcome::OpenInApp(app)));
        }
        self.open_picker(Box::new(listing));
    }

    /// Open the file in tab `focused` in `app`, saying so, or why not: one
    /// that runs in a terminal in a new terminal tab, in the file's folder.
    pub(in crate::window) fn open_focused_in_app(&mut self, app: &DesktopApp, focused: TabId) {
        let path = match self.file_for_external_app(focused) {
            Ok(path) => path,
            Err(refusal) => {
                self.notify(refusal);
                return;
            }
        };
        let opened = match app.in_terminal {
            true => {
                let folder = path
                    .parent()
                    .map(|folder| folder.to_string_lossy().into_owned());
                self.open_program_tab(&app.command_line(&path), folder)
            }
            false => app.open(&path).map_err(anyhow::Error::from),
        };
        match opened {
            // A new tab shows it opened; a window of its own may take a while.
            Ok(()) if app.in_terminal => {}
            Ok(()) => self.notify(TerminalNotice::Opened(path)),
            Err(error) => self.notify(HostNotice::CouldNotOpen(FileFailure {
                error: error.to_string(),
                path,
            })),
        }
    }

    /// The file in tab `focused` an app on this machine can open: none for a
    /// tab showing no file, or one on another machine, which the desktop's
    /// apps cannot reach.
    pub(in crate::window) fn file_for_external_app(
        &self,
        focused: TabId,
    ) -> Result<PathBuf, HostNotice> {
        match self.shown_file(focused) {
            Some((path, _)) if remote::parse(&path).is_none() => Ok(path),
            _ => Err(HostNotice::NoFileForExternalApp),
        }
    }

    /// The tab in the pane holding `focused` that has the file at `path`
    /// open, of `kind` where one is named, the most recently shown first,
    /// and the path it holds the file under.
    pub(in crate::window) fn pane_tab_holding(
        &self,
        focused: TabId,
        kind: Option<EditorKind>,
        path: &Path,
    ) -> Option<(TabId, PathBuf)> {
        // Either spelling, the one asked about or the one through every
        // symlink, since an editor holds a file under the path it was given.
        let real = path.canonicalize().ok();
        let spellings: Vec<&Path> = [Some(path), real.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        self.layout()
            .recent_in_pane(focused)
            .into_iter()
            .find_map(|tab| {
                let slot = self
                    .open_tabs
                    .page(&tab)
                    .filter(|slot| kind.is_none_or(|kind| slot.kind() == kind))?;
                let held = spellings.iter().find(|spelling| {
                    slot.page
                        .as_editor()
                        .is_some_and(|editor| editor.holds_file(spelling))
                })?;
                Some((tab, held.to_path_buf()))
            })
    }

    /// A buffer, shown or buried, that has the file at `path` open, of
    /// `kind` where one is named, and the path it holds the file under.
    pub(in crate::window) fn any_buffer_holding(
        &self,
        kind: Option<EditorKind>,
        path: &Path,
    ) -> Option<(BufferId, PathBuf)> {
        let real = path.canonicalize().ok();
        let spellings: Vec<&Path> = [Some(path), real.as_deref()]
            .into_iter()
            .flatten()
            .collect();
        self.open_tabs
            .editor_buffers()
            .filter(|(_, held)| kind.is_none_or(|kind| held.kind == kind))
            .find_map(|(buffer, held)| {
                let path = spellings
                    .iter()
                    .find(|spelling| held.editor.borrow().holds_file(spelling))?;
                Some((buffer, path.to_path_buf()))
            })
    }

    /// The editor buffer, shown or buried, of `kind` whose editor `holds`.
    pub(in crate::window) fn buffer_holding(
        &self,
        kind: EditorKind,
        holds: impl Fn(&dyn Editor) -> bool,
    ) -> Option<BufferId> {
        self.open_tabs
            .editor_buffers()
            .find(|(_, held)| held.kind == kind && holds(held.editor.borrow().as_ref()))
            .map(|(buffer, _)| buffer)
    }

    /// Go to buffer `buffer`: to a tab showing it, wherever that is, or
    /// buried, to a new tab in the focused pane. The tab it is in.
    pub(in crate::window) fn go_to_buffer(&mut self, buffer: BufferId) -> Option<TabId> {
        match self.open_tabs.tab_of(buffer) {
            Some(tab) => {
                self.show_tab(tab);
                Some(tab)
            }
            None => {
                self.show_buffer(buffer);
                self.open_tabs.tab_of(buffer)
            }
        }
    }

    /// The file tab `id` shows, and the kind of editor showing it. `None` for
    /// a terminal, or an editor that shows a directory or nothing on disk.
    fn shown_file(&self, id: TabId) -> Option<(PathBuf, EditorKind)> {
        let slot = self.open_tabs.page(&id)?;
        let path = slot
            .page
            .as_editor()
            .and_then(|editor| editor.snapshot())?
            .path;
        let local = remote::parse(&path).is_none();
        (!local || path.is_file()).then_some((path, slot.kind()))
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// The editors that can show the file at `path`, in the order they are
/// offered: the viewer it is drawn in first, then the text editor, for
/// every file, then its bytes. The viewers and the bytes read the local disk
/// alone. A file the text editor finds is no text opens as its bytes, saying
/// so, as it does from anywhere.
fn file_editors(path: &Path) -> Vec<EditorKind> {
    let local = remote::parse(path).is_none();
    let pdf = local && PdfEditor::handles(path);
    let image = local && ImageEditor::handles(path);
    [
        (EditorKind::Image, image),
        (EditorKind::Pdf, pdf),
        (EditorKind::Text, true),
        (EditorKind::Hex, local),
    ]
    .into_iter()
    .filter_map(|(kind, shows)| shows.then_some(kind))
    .collect()
}

/// The last component of `path`, for the picker's title.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_each_file_is_offered_to_the_editors_that_can_show_it() {
        let editors = |path: &str| file_editors(Path::new(path));
        // Every file on this machine can be read as its bytes, last.
        assert_eq!(
            editors("/art/logo.svg"),
            vec![EditorKind::Image, EditorKind::Text, EditorKind::Hex],
            "a picture and markup both, the picture as it opens"
        );
        assert_eq!(
            editors("/art/photo.png"),
            vec![EditorKind::Image, EditorKind::Text, EditorKind::Hex],
            "the text editor for every file"
        );
        assert_eq!(
            editors("/docs/paper.pdf"),
            vec![EditorKind::Pdf, EditorKind::Text, EditorKind::Hex]
        );
        assert_eq!(
            editors("/src/main.rs"),
            vec![EditorKind::Text, EditorKind::Hex]
        );
    }

    #[test]
    fn test_a_remote_file_is_offered_to_the_editor_alone() {
        // The viewers read the local disk; handing one a remote path opens
        // a blank surface.
        assert_eq!(
            file_editors(Path::new("ssh://host/art/logo.svg")),
            vec![EditorKind::Text]
        );
    }

    #[test]
    fn test_open_with_from_a_terminal_says_there_is_no_file() {
        let mut app = App::new();
        let focused = app.layout().focused();
        app.open_with_list(focused);
        assert!(app.parts.picker().is_none(), "nothing to pick from");
    }

    #[test]
    fn test_an_editor_already_holding_the_file_in_the_pane_is_gone_to() {
        let dir = std::env::temp_dir().join(format!("winter-open-with-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        let svg = dir.join("logo.svg");
        std::fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg'/>").expect("an svg");

        let mut app = App::new();
        let viewer = app.show_editor(EditorKind::Image, Box::new(ImageEditor::new(svg.clone())));
        app.open_text_editor(OpenTarget::file(svg.clone()));
        let editor = app.layout().focused();
        assert_ne!(editor, viewer, "the editor opened a tab of its own");
        let tabs = app.layout().tabs_in_pane(editor).len();

        app.open_focused_with(EditorKind::Image.name(), editor);
        assert_eq!(app.layout().focused(), viewer, "back to the viewer");
        assert_eq!(
            app.layout().tabs_in_pane(viewer).len(),
            tabs,
            "no second viewer"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
