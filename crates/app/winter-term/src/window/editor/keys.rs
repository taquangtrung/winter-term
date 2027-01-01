//! Offering keys, clicks, and scrolls to the focused editor before the window
//! keymap sees them, and acting on what the editor answers.

use std::path::{Path, PathBuf};

use misty::picker::{Resume, Row, RowKey};
use winter_model::editor::{EditorOutcome, EditorRequest, FileEdit, Nav, Notice, PickPlacement};
use winter_model::input::{Key, KeyCode, Mods};
use winter_model::layout::TabId;
use winter_model::modal::EditMode;
use winter_model::paint::Point;
use winter_model::vim::nav::space_page;

use crate::window::App;
use crate::window::input::overlay::{Asker, Overlay};
use crate::window::picker::WindowOutcome;
use crate::window::picker::sources::IconRow;
use crate::window::picker::sources::{BrowserSource, Chooser, Choosing, Entry, Listing};
use crate::window::runtime::jobs::STOP_TASKS_KEY;

use super::EditorKind;
use super::buffers::Owner;
use super::prompt::{ActionMenuCard, ActivePick, ActivePrompt};
use crate::window::editor::notice::{FileFailure, HostNotice};
use crate::window::terminal::notice::TerminalNotice;
use winter_text::TextEditor;
use winter_text::diff::DiffEditor;

// ========================================================================
// App: editor input
// ========================================================================

impl App {
    /// Carry out the standard navigation `nav` in tab `tab_id`'s page;
    /// whether it took it. A terminal has none, and a page declines one
    /// while something of its own (a field, a menu) holds the keys.
    pub(in crate::window) fn navigate_page(&mut self, tab_id: TabId, nav: Nav) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        match slot.page.navigate(nav) {
            EditorOutcome::Ignored => false,
            outcome => self.act_on_editor_outcome(tab_id, outcome),
        }
    }

    /// Offer `key` to the editor covering `tab_id`. Returns whether the key was
    /// spent, so a key the editor declines still reaches the ordinary keymap.
    pub(in crate::window) fn offer_key_to_editor(&mut self, tab_id: TabId, key: &Key) -> bool {
        // The editor's running tasks stop on the stop key, ahead of any use the
        // editor makes of it (the PDF editor's `C-g`), but only while there is
        // something to stop.
        let owner = self.open_tabs.owner_of(&tab_id);
        if *key == STOP_TASKS_KEY
            && let Some(owner) = owner.filter(|owner| self.host.jobs.is_busy_for(*owner))
        {
            self.stop_tasks(owner);
            return true;
        }
        // Wrap belongs to the pane, not the editor: every editor gets the
        // toggle, so no editor has to claim it itself. An editor that wraps
        // its own text (the text editor, whose Cherry binds `toggle_wrap`
        // there) is offered the key first, the pane's wrap being no use to it.
        if key.chord() == (Mods::ALT, KeyCode::Char('z'))
            && let Some(slot) = self.open_tabs.page_mut(&tab_id)
        {
            let outcome = slot.page.on_key(&key.canonical());
            if !matches!(outcome, EditorOutcome::Ignored) {
                return self.act_on_editor_outcome(tab_id, outcome);
            }
            if let Some(slot) = self.open_tabs.page_mut(&tab_id) {
                slot.view.wrap = !slot.view.wrap;
            }
            self.dirty = true;
            return true;
        }
        // The editor binds the plain key; `S-RET` is a different key, and `s-x`
        // is none an editor binds. Both are the window's to match.
        let windows_key = key.is_shifted_plain_key() || key.sup; // key-exact: routing, not matching
        if windows_key {
            return false;
        }
        let neighbors: Vec<PathBuf> = self
            .layout()
            .shown_tabs()
            .into_iter()
            .filter(|pane| *pane != tab_id)
            .filter_map(|pane| {
                self.open_tabs
                    .page(&pane)
                    .and_then(|slot| slot.page.as_editor().and_then(|editor| editor.root_dir()))
            })
            .collect();
        // A card held for a list is the last key's: this key asks anew.
        self.parts.action_menu_card = None;
        let card = self.action_menu_card_rect();
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        slot.page.set_neighbors(neighbors);
        slot.view.keyed = true;
        let had_action_menu = slot.page.action_menu().is_some();
        let outcome = slot.page.on_key(&key.canonical());
        // A key that closes an action menu leaves its card for the list the
        // choice asks for, which may come back only once a job has run.
        if had_action_menu && slot.page.action_menu().is_none() {
            self.parts.action_menu_card = card.map(|rect| ActionMenuCard { rect, tab: tab_id });
        }
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        if slot.page.picks_rows()
            && slot.page.status().mode != Some(EditMode::Insert)
            && is_row_step_key(key)
        {
            slot.view.column.place(0);
        }
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// The card of the action menu `tab_id`'s last key closed, for the list or
    /// question that key asked for: spent on the first that comes.
    pub(in crate::window) fn take_action_menu_card(
        &mut self,
        tab_id: TabId,
    ) -> Option<(f32, f32, f32, f32)> {
        self.parts
            .action_menu_card
            .take()
            .filter(|card| card.tab == tab_id)
            .map(|card| card.rect)
    }

    /// Offer a pointer press or drag to the editor covering `tab_id`, as the
    /// row and column of the pane it landed on. Returns whether the editor took
    /// it, so a click it declines still reaches the pane underneath.
    pub(in crate::window) fn offer_mouse_to_editor(&mut self, tab_id: TabId, at: Point) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        let outcome = slot.page.on_mouse(slot.view.editor_point(at));
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// Offer a double-click to the editor covering `tab_id`, after the press
    /// ending it went through [`Self::offer_mouse_to_editor`].
    pub(in crate::window) fn offer_double_click_to_editor(&mut self, tab_id: TabId, at: Point) {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return;
        };
        let outcome = slot.page.on_double_click(slot.view.editor_point(at));
        self.act_on_editor_outcome(tab_id, outcome);
    }

    /// Offer a touchpad's scroll, in pixels, to the editor covering `tab_id`.
    pub(in crate::window) fn offer_pixel_scroll_to_editor(
        &mut self,
        tab_id: TabId,
        pixels: f32,
    ) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        let outcome = slot.page.on_scroll_pixels(pixels);
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// Offer a turn of the wheel to the editor covering `tab_id`.
    pub(in crate::window) fn offer_scroll_to_editor(
        &mut self,
        tab_id: TabId,
        lines: isize,
    ) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        let outcome = slot.page.on_scroll(lines);
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// Offer a press of the mouse's back (`back`) or forward side button to
    /// the editor covering `tab_id`.
    pub(in crate::window) fn offer_side_button_to_editor(
        &mut self,
        tab_id: TabId,
        back: bool,
    ) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        let outcome = slot.page.on_side_button(back);
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// Tell the editor covering `tab_id` the cell the pointer rests on, or
    /// that it has left (`None`).
    pub(in crate::window) fn offer_hover_to_editor(
        &mut self,
        tab_id: TabId,
        at: Option<Point>,
    ) -> bool {
        let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
            return false;
        };
        let outcome = slot.page.on_hover(at.map(|at| slot.view.editor_point(at)));
        self.act_on_editor_outcome(tab_id, outcome)
    }

    /// Put `text` on the clipboard for an editor and say `notice`, or say the
    /// clipboard could not be reached.
    fn copy_for_editor(&mut self, text: &str, notice: String) {
        let copied = self.input.copy_to_system(text);
        // Kept either way: a paste falls back on the history where the
        // system has no clipboard to give.
        self.input.remember_copy(text);
        if copied {
            self.notify(HostNotice::Copied(notice));
        } else {
            self.notify(HostNotice::ClipboardFailed);
        }
    }

    /// Do what an editor asked of the window beyond its own file.
    fn carry_out_request(&mut self, request: EditorRequest) {
        match request {
            EditorRequest::Open(target) => self.open_path_editor(target),
            EditorRequest::Edit { edits, path } => self.edit_file(&path, &edits),
            EditorRequest::Rebind {
                block,
                chords,
                command,
                platform,
            } => self.save_binding(&block, &command, &chords, platform.as_deref()),
            EditorRequest::ResetSetting(key) => {
                self.reset_workspace_setting(&key);
                self.refresh_settings_page();
            }
            EditorRequest::Setting(edit) => {
                self.apply_scoped_edit(edit.scope, &edit.key, &edit.value);
                self.refresh_settings_page();
            }
        }
    }

    /// Make `edits` to the file at `path` in the buffer holding it, shown or
    /// buried, else in a buffer opened for it and left buried, unsaved, as
    /// the edits were made to it rather than to the disk.
    pub(in crate::window) fn edit_file(&mut self, path: &Path, edits: &[FileEdit]) {
        let held = self.buffer_holding(EditorKind::Text, |editor| editor.holds_file(path));
        let buffer = match held {
            Some(buffer) => buffer,
            None => match TextEditor::new(path.to_path_buf(), None) {
                Ok(editor) => self
                    .open_tabs
                    .insert_buried_editor(EditorKind::Text, Box::new(editor)),
                Err(e) => {
                    self.notify(HostNotice::ReadFailed(FileFailure {
                        error: e.to_string(),
                        path: path.to_path_buf(),
                    }));
                    return;
                }
            },
        };
        if let Some(slot) = self.open_tabs.owner_page_mut(Owner::Buffer(buffer)) {
            slot.page
                .with_kind_mut(|text: &mut TextEditor| text.apply_text_edits(edits));
        }
    }

    /// Put what a delete took on the clipboard and in the clipboard history,
    /// saying nothing: a clipboard the system cannot give still leaves the
    /// history, which a paste falls back on.
    pub(in crate::window) fn copy_quietly(&mut self, text: &str) {
        self.input.copy_to_system(text);
        self.input.remember_copy(text);
    }

    /// Put `rows` on the clipboard as rich text in the theme's colors, with
    /// `text` for what takes only plain text.
    fn copy_styled(&mut self, rows: &[winter_model::paint::Row], text: String) {
        let theme = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.theme())
            .cloned()
            .unwrap_or_default();
        let html = crate::window::frame::frame_grid::styled_html(rows, &theme);
        let lines = rows.len();
        let copied = self.input.clipboard().write_html(&html, &text).is_ok();
        match copied {
            true => self.notify(HostNotice::CopiedRich(lines)),
            false => self.notify(HostNotice::ClipboardFailed),
        }
    }

    /// Carry out what the editor of `owner` asked for unprompted, a job's
    /// answer or a build run in the background: in a tab showing it, as any
    /// outcome; buried, only what needs no tab, its notice said and its work
    /// carried on, since nothing on screen is there to ask or open beside.
    pub(in crate::window) fn act_on_owner_outcome(&mut self, owner: Owner, outcome: EditorOutcome) {
        if let Some(tab) = self.open_tabs.owner_tab(owner) {
            self.act_on_editor_outcome(tab, outcome);
            return;
        }
        self.take_page_news(owner, None);
        let Some(slot) = self.open_tabs.owner_page_mut(owner) else {
            return;
        };
        let source = slot.kind().title();
        let notice = slot
            .page
            .take_notice()
            .map(|notice| from_tab(notice, source));
        let requests = slot.page.take_requests();
        if let Some(notice) = notice {
            self.notify_from(None, notice);
        }
        for request in requests {
            self.carry_out_request(request);
        }
        match (outcome, owner) {
            (EditorOutcome::Build(build), Owner::Buffer(run)) => self.on_build_start(run, build),
            (EditorOutcome::Job(request), _) => self.host.jobs.spawn(owner, request),
            (EditorOutcome::CancelJobs, _) => self.host.jobs.cancel_for(owner),
            (EditorOutcome::Wrote(path), _) => self.on_file_written(&path),
            _ => {}
        }
        self.dirty = true;
    }

    /// `Tab: Read Again`: have the page in `focused` read what it shows
    /// again, where it has anything to read.
    pub(in crate::window) fn read_tab_again(&mut self, focused: TabId) {
        let outcome = self
            .open_tabs
            .page_mut(&focused)
            .and_then(|slot| slot.page.read_again());
        if let Some(outcome) = outcome {
            self.act_on_editor_outcome(focused, outcome);
        }
    }

    /// Carry out what an editor asked for. Returns whether the input that produced
    /// it was spent.
    pub(in crate::window) fn act_on_editor_outcome(
        &mut self,
        tab_id: TabId,
        outcome: EditorOutcome,
    ) -> bool {
        let notice = self.open_tabs.page_mut(&tab_id).and_then(|slot| {
            let source = slot.kind().title();
            slot.page
                .take_notice()
                .map(|notice| from_tab(notice, source))
        });
        if let Some(notice) = notice {
            self.notify_from(Some(tab_id), notice);
        }
        if let Some(owner) = self.open_tabs.owner_of(&tab_id) {
            self.take_page_news(owner, Some(tab_id));
        }
        let requests = self
            .open_tabs
            .page_mut(&tab_id)
            .map(|slot| slot.page.take_requests())
            .unwrap_or_default();
        for request in requests {
            self.carry_out_request(request);
        }
        let calls = self
            .open_tabs
            .page_mut(&tab_id)
            .map(|slot| slot.page.take_extension_calls())
            .unwrap_or_default();
        for (extension, call) in calls {
            self.as_extension(extension, tab_id, call);
        }
        match outcome {
            EditorOutcome::Close => {
                self.close_editor(tab_id);
                true
            }
            EditorOutcome::Consumed => {
                self.dirty = true;
                true
            }
            EditorOutcome::Ignored => false,
            EditorOutcome::OpenExternal(path) => {
                match winter_base::process::open_externally(&path) {
                    Ok(()) => self.notify(TerminalNotice::Opened(path.clone())),
                    Err(e) => self.notify(HostNotice::CouldNotOpen(FileFailure {
                        error: e.to_string(),
                        path: path.clone(),
                    })),
                }
                true
            }
            EditorOutcome::OpenPath(target) => {
                self.open_path_editor(target);
                true
            }
            EditorOutcome::OpenInPlace(target) => {
                self.open_file_editor(target);
                let shown = self.layout().focused();
                self.take_place_of(shown, tab_id);
                true
            }
            EditorOutcome::Build(build) => {
                if let Some(run) = self.open_tabs.buffer_of(&tab_id) {
                    self.on_build_start(run, build);
                }
                true
            }
            EditorOutcome::Compare(request) => {
                self.open_comparison(request);
                true
            }
            EditorOutcome::GitView(view) => {
                self.open_git_view(view);
                true
            }
            EditorOutcome::Diff(request) => {
                self.show_editor(EditorKind::Diff, Box::new(DiffEditor::new(request)));
                true
            }
            EditorOutcome::CopyStyled { rows, text } => {
                self.copy_styled(&rows, text);
                true
            }
            EditorOutcome::OpenBeside(target) => {
                self.open_beside(tab_id, target);
                true
            }
            EditorOutcome::Wrote(path) => {
                self.dirty = true;
                self.on_file_written(&path);
                true
            }
            EditorOutcome::ShowInPdf { beside, mark, path } => {
                self.show_in_pdf(path, mark, beside);
                true
            }
            EditorOutcome::OpenHex(path) => {
                if !self.open_as_bytes(path.clone()) {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.notify(HostNotice::NoOtherEditor(name.into_owned()));
                }
                true
            }
            EditorOutcome::SpawnEditor(target) => {
                self.open_file_in_new_tab(target.path, target.line);
                true
            }
            EditorOutcome::CancelJobs => {
                if let Some(owner) = self.open_tabs.owner_of(&tab_id) {
                    self.host.jobs.cancel_for(owner);
                }
                self.dirty = true;
                true
            }
            EditorOutcome::Job(request) => {
                self.spawn_job(tab_id, request);
                true
            }
            EditorOutcome::Launch(launch) => {
                self.launch_from(tab_id, launch);
                true
            }
            EditorOutcome::RunTask(build) => {
                self.run_requested_task(build);
                true
            }
            EditorOutcome::SendToTerminal(text) => {
                self.send_to_terminal(tab_id, &text);
                true
            }
            EditorOutcome::Spawn(request) => {
                self.spawn_in_tab(request);
                true
            }
            EditorOutcome::Paste => {
                // The system clipboard, else the newest copy this window made,
                // where the system has no clipboard to give.
                let text = self
                    .clipboard_text()
                    .or_else(|| self.input.clipboards.latest().map(str::to_string))
                    .unwrap_or_default();
                let Some(slot) = self.open_tabs.page_mut(&tab_id) else {
                    return true;
                };
                let outcome = slot.page.on_paste(text);
                self.act_on_editor_outcome(tab_id, outcome)
            }
            EditorOutcome::Yank(value) => {
                let notice = format!("copied {value}");
                self.copy_for_editor(&value, notice);
                true
            }
            EditorOutcome::Cut(text) => {
                self.copy_quietly(&text);
                true
            }
            EditorOutcome::Copy { notice, text } => {
                self.copy_for_editor(&text, notice);
                true
            }
            EditorOutcome::Confirm(asked) => {
                self.confirm_for_editor(tab_id, asked);
                true
            }
            EditorOutcome::ConfirmLostEdits(asked) => {
                let card = self.take_action_menu_card(tab_id);
                self.confirm_lost_edits(asked, Asker::Editor { card, tab: tab_id });
                true
            }
            EditorOutcome::Prompt(request) => {
                // A question an action menu's choice asked opens on its card.
                let mut prompt = ActivePrompt::new(tab_id, request);
                prompt.origin = self.take_action_menu_card(tab_id);
                self.open_overlay(Overlay::EditorPrompt(Box::new(prompt)));
                true
            }
            EditorOutcome::Pick(request) => {
                // The picker every list is: what an editor adds is where the
                // choice goes when it is made, and where the list is shown.
                let mut listing = Listing::new("question", request.label)
                    .placeholder(request.placeholder)
                    .resume(Resume::Never);
                let mut icons = request.icons.into_iter();
                for item in request.items {
                    let mut row = Row::new(RowKey(0), item.clone());
                    if let Some(icon) = icons.next() {
                        row = row.with_icon_kind(icon);
                    }
                    listing.push(Entry::new(row, WindowOutcome::AnswerEditor(item)));
                }
                let header_part = match request.placement {
                    PickPlacement::HeaderPart => self.input.pointer.pressed_header_part.take(),
                    _ => None,
                };
                let pick = ActivePick {
                    header_part,
                    origin: self.take_action_menu_card(tab_id),
                    placement: request.placement,
                    tab: tab_id,
                    tag: request.tag,
                };
                self.open_picker_answering(Box::new(listing), Some(pick));
                true
            }
            EditorOutcome::ChooseFolder(request) => {
                // The browser every path is chosen in, its choice the
                // editor's answer, as a pick's is.
                let chooser = Chooser {
                    choose: Box::new(|path| {
                        WindowOutcome::AnswerEditor(path.display().to_string())
                    }),
                    kind: Choosing::Folder,
                    title: request.title,
                };
                let pick = ActivePick {
                    header_part: None,
                    origin: self.take_action_menu_card(tab_id),
                    placement: PickPlacement::Centered,
                    tab: tab_id,
                    tag: request.tag,
                };
                let browser = BrowserSource::choosing(request.start, chooser);
                self.open_picker_answering(Box::new(browser), Some(pick));
                true
            }
            EditorOutcome::RunAction(action) => {
                // The editor is done once it has named the command, and the
                // command runs against the tab shown in its place.
                self.close_editor(tab_id);
                let focused = self.layout().focused();
                self.run_command(&action, focused);
                true
            }
            EditorOutcome::RunActionHere(action) => {
                self.run_command(&action, tab_id);
                true
            }
            EditorOutcome::ShowValue(expression) => {
                self.show_pointed_value(tab_id, expression);
                true
            }
            EditorOutcome::RunActionInPlace(action) => {
                self.run_command(&action, tab_id);
                let shown = self.layout().focused();
                self.take_place_of(shown, tab_id);
                true
            }
            EditorOutcome::Macro(step) => {
                self.run_macro_step(step);
                true
            }
        }
    }
}

// ========================================================================
// Free functions
// ========================================================================

/// `notice` from a page, named after its tab's kind `kind` unless the page
/// named a source of its own, which says more.
fn from_tab(notice: Notice, kind: &str) -> Notice {
    match notice.source {
        Some(_) => notice,
        None => notice.from_source(kind),
    }
}

/// Whether `key` is a vertical motion, stepping from row to row.
fn is_row_step_key(key: &Key) -> bool {
    matches!(
        key.chord(),
        (
            Mods::NONE,
            KeyCode::Char('j' | 'k' | 'G' | 'g')
                | KeyCode::Down
                | KeyCode::Up
                | KeyCode::PageDown
                | KeyCode::PageUp
                | KeyCode::Home
                | KeyCode::End
        ) | (Mods::CTRL, KeyCode::Char('d' | 'u' | 'f' | 'b'))
            | (Mods::ALT, KeyCode::Char('n' | 'p' | 'u' | 'd'))
    ) || space_page(key).is_some()
}
