//! What a picker's row shows, and so what it can do: a row naming a file
//! offers a file's actions in every picker that lists one, the same keys
//! running them.
//!
//! A source says what each of its rows shows as a [`Subject`]; the subject's
//! kind lists its actions ([`RowAct`]) in the order the action menu shows
//! them, the first run by `Enter`, and carries each out. A new kind of row is
//! a variant of [`Subject`]; a new action is a variant of [`RowAct`], bound in
//! [`KEYS`] and listed by the kinds that offer it.

use std::path::PathBuf;

use misty::picker::{Action, ActionId};
use winter_base::remote;
use winter_model::editor::OpenTarget;
use winter_model::input::table::{Binding, KeyTable};
use winter_model::layout::TabId;
use winter_model::paint::IconKind;

use crate::window::editor::buffers::BufferId;
use crate::window::picker::WindowOutcome;

// ========================================================================
// Constants
// ========================================================================

/// The actions of each kind of row, in the order their menu lists them.
const BUFFER_ACTS: &[RowAct] = &[RowAct::GoTo, RowAct::KillBuffer];
const DIR_ACTS: &[RowAct] = &[RowAct::Open, RowAct::OpenTerminal];
const FILE_ACTS: &[RowAct] = &[RowAct::Open, RowAct::OpenBeside, RowAct::OpenAsRoot];
const PLACE_ACTS: &[RowAct] = &[RowAct::Open, RowAct::OpenBeside];

/// The row actions' keys, one table for every picker: a key bound to an
/// action runs it on the selected row wherever that row offers it. None is
/// bound until the user binds one.
pub(crate) const KEYS: KeyTable<RowAct> = KeyTable {
    block: "picker.rows",
    bindings: &[
        Binding {
            action: RowAct::GoTo,
            id: "go_to",
            keys: &[],
            label: "Go to the Selected Buffer",
        },
        Binding {
            action: RowAct::KillBuffer,
            id: "kill_buffer",
            keys: &[],
            label: "Kill the Selected Buffer",
        },
        Binding {
            action: RowAct::Open,
            id: "open",
            keys: &[],
            label: "Open the Selected File or Folder",
        },
        Binding {
            action: RowAct::OpenAsRoot,
            id: "open_as_root",
            keys: &[],
            label: "Open the Selected File as Root",
        },
        Binding {
            action: RowAct::OpenBeside,
            id: "open_beside",
            keys: &[],
            label: "Open the Selected File Beside",
        },
        Binding {
            action: RowAct::OpenTerminal,
            id: "open_terminal",
            keys: &[],
            label: "Open a Terminal in the Selected Folder",
        },
    ],
    configurable: true,
    title: "Picker: Rows",
};

/// The icon of the button opening a file beside.
const BESIDE_ICON: IconKind = IconKind::Symbol {
    name: "split-horizontal",
};

/// The icon of the button killing a buffer.
const KILL_ICON: IconKind = IconKind::Symbol { name: "close" };

// ========================================================================
// Data Structures
// ========================================================================

/// What a row shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::window) enum Subject {
    /// A buffer, an editor's or a terminal's.
    Buffer(BufferRow),
    /// A folder.
    Dir(PathBuf),
    /// A file, opened at its top or where it was left.
    File(PathBuf),
    /// A place in a file: a line a search found, a definition.
    Place(OpenTarget),
}

/// A buffer's row, and where going to it goes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::window) struct BufferRow {
    pub(in crate::window) buffer: BufferId,
    /// The tab gone to, where the row names one; with none the buffer is
    /// shown where it is, or brought back in the focused pane.
    pub(in crate::window) tab: Option<TabId>,
}

/// One thing a row can do. Its id is the action's id in the picker, and its
/// binding's in [`KEYS`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RowAct {
    /// Go to a buffer: its tab, or the buffer shown.
    GoTo,
    /// Kill a buffer, asking first when it holds work.
    KillBuffer,
    /// Open a file or a place in it over the focused pane, or a folder in
    /// Dir.
    Open,
    /// Open a file on this machine as root.
    OpenAsRoot,
    /// Open a file or a place in it in a pane beside the focused one.
    OpenBeside,
    /// Open a terminal tab started in a folder on this machine.
    OpenTerminal,
}

// ========================================================================
// RowAct
// ========================================================================

impl RowAct {
    /// What the action is run and bound by.
    pub(in crate::window) fn id(self) -> ActionId {
        ActionId(self.binding().id)
    }

    /// The action whose id is `id`, if a row action has it.
    pub(in crate::window) fn of(id: ActionId) -> Option<Self> {
        KEYS.bindings
            .iter()
            .find(|binding| binding.id == id.0)
            .map(|binding| binding.action)
    }

    /// What its row's action menu calls it.
    fn title(self) -> &'static str {
        match self {
            Self::GoTo => "Go to",
            Self::KillBuffer => "Kill Buffer",
            Self::Open => "Open",
            Self::OpenAsRoot => "Open as Root",
            Self::OpenBeside => "Open Beside",
            Self::OpenTerminal => "Open Terminal Here",
        }
    }

    /// The icon of its button on the row, for one that is a button.
    fn button(self) -> Option<IconKind> {
        match self {
            Self::KillBuffer => Some(KILL_ICON),
            Self::OpenBeside => Some(BESIDE_ICON),
            Self::GoTo | Self::Open | Self::OpenAsRoot | Self::OpenTerminal => None,
        }
    }

    /// Its binding in [`KEYS`], which every action has.
    fn binding(self) -> &'static Binding<Self> {
        KEYS.bindings
            .iter()
            .find(|binding| binding.action == self)
            .expect("every row action is bound in KEYS")
    }

    /// The action as the picker's menu and buttons show it.
    fn action(self) -> Action {
        Action {
            button: self.button().as_ref().and_then(crate::icons::colored_icon),
            id: self.id(),
            title: self.title().to_string(),
        }
    }
}

// ========================================================================
// Subject
// ========================================================================

impl Subject {
    /// The actions this row offers, its first run by `Enter`.
    pub(in crate::window) fn actions(&self) -> Vec<Action> {
        self.acts()
            .iter()
            .filter(|act| self.outcome(**act).is_some())
            .map(|act| act.action())
            .collect()
    }

    /// What the action `id` does to this row, when the row offers it.
    pub(in crate::window) fn run(&self, id: ActionId) -> Option<WindowOutcome> {
        let act = RowAct::of(id)?;
        if !self.acts().contains(&act) {
            return None;
        }
        self.outcome(act)
    }

    /// The actions of this kind of row.
    fn acts(&self) -> &'static [RowAct] {
        match self {
            Self::Buffer(_) => BUFFER_ACTS,
            Self::Dir(_) => DIR_ACTS,
            Self::File(_) => FILE_ACTS,
            Self::Place(_) => PLACE_ACTS,
        }
    }

    /// What `act` does to this row, or `None` where this row cannot: a
    /// remote file opened as root, a terminal in a remote folder.
    fn outcome(&self, act: RowAct) -> Option<WindowOutcome> {
        match (self, act) {
            (Self::Buffer(row), RowAct::GoTo) => Some(match row.tab {
                Some(tab) => WindowOutcome::FocusTab(tab),
                None => WindowOutcome::ShowBuffer(row.buffer),
            }),
            (Self::Buffer(row), RowAct::KillBuffer) => Some(WindowOutcome::KillBuffer(row.buffer)),
            (Self::Dir(dir), RowAct::Open) => Some(WindowOutcome::OpenDir(dir.clone())),
            (Self::Dir(dir), RowAct::OpenTerminal) => {
                is_local(dir).then(|| WindowOutcome::OpenTerminal(dir.clone()))
            }
            (Self::File(path), act) => open(OpenTarget::file(path.clone()), act),
            (Self::Place(_), RowAct::OpenAsRoot) => None,
            (Self::Place(target), act) => open(target.clone(), act),
            _ => None,
        }
    }
}

// ========================================================================
// Functions
// ========================================================================

/// What `act` does to a file opened at `target`.
fn open(target: OpenTarget, act: RowAct) -> Option<WindowOutcome> {
    match act {
        RowAct::Open => Some(WindowOutcome::OpenFile(target)),
        RowAct::OpenBeside => Some(WindowOutcome::OpenFileBeside(target)),
        RowAct::OpenAsRoot => {
            is_local(&target.path).then_some(WindowOutcome::OpenFileAsRoot(target))
        }
        RowAct::GoTo | RowAct::KillBuffer | RowAct::OpenTerminal => None,
    }
}

/// Whether `path` is on this machine, not reached over ssh.
fn is_local(path: &std::path::Path) -> bool {
    remote::parse(path).is_none()
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use winter_model::input::table::{invalid_specs, repeated_ids};

    use super::*;

    /// Every row action, for the tests that go over them all.
    const ALL: [RowAct; 6] = [
        RowAct::GoTo,
        RowAct::KillBuffer,
        RowAct::Open,
        RowAct::OpenAsRoot,
        RowAct::OpenBeside,
        RowAct::OpenTerminal,
    ];

    fn ids(subject: &Subject) -> Vec<ActionId> {
        subject.actions().iter().map(|action| action.id).collect()
    }

    #[test]
    fn test_every_row_action_is_bound_once_and_found_by_its_id() {
        assert!(invalid_specs(&KEYS).is_empty());
        assert!(repeated_ids(&KEYS).is_empty());
        assert_eq!(KEYS.bindings.len(), ALL.len(), "one binding each");
        for act in ALL {
            assert_eq!(RowAct::of(act.id()), Some(act));
        }
    }

    #[test]
    fn test_a_file_opens_here_beside_or_as_root_and_a_remote_one_never_as_root() {
        let file = Subject::File(PathBuf::from("/work/notes.txt"));
        let open = [RowAct::Open, RowAct::OpenBeside, RowAct::OpenAsRoot];
        assert_eq!(ids(&file), open.map(RowAct::id));
        let target = OpenTarget::file(PathBuf::from("/work/notes.txt"));
        assert_eq!(
            file.run(RowAct::OpenBeside.id()),
            Some(WindowOutcome::OpenFileBeside(target.clone()))
        );
        assert_eq!(
            file.run(RowAct::OpenAsRoot.id()),
            Some(WindowOutcome::OpenFileAsRoot(target))
        );
        assert_eq!(file.run(RowAct::KillBuffer.id()), None, "not a buffer's");

        let remote = Subject::File(PathBuf::from("ssh://host/etc/hosts"));
        assert!(!ids(&remote).contains(&RowAct::OpenAsRoot.id()));
        assert_eq!(remote.run(RowAct::OpenAsRoot.id()), None);
    }

    #[test]
    fn test_a_place_opens_at_its_line_and_never_as_root() {
        let target = OpenTarget::at(PathBuf::from("/work/main.rs"), 12, Some(4));
        let place = Subject::Place(target.clone());
        assert_eq!(ids(&place), [RowAct::Open.id(), RowAct::OpenBeside.id()]);
        assert_eq!(
            place.run(RowAct::Open.id()),
            Some(WindowOutcome::OpenFile(target))
        );
        assert_eq!(place.run(RowAct::OpenAsRoot.id()), None);
    }

    #[test]
    fn test_a_folder_opens_in_dir_or_a_terminal_there_only_on_this_machine() {
        let dir = Subject::Dir(PathBuf::from("/work"));
        assert_eq!(ids(&dir), [RowAct::Open.id(), RowAct::OpenTerminal.id()]);
        assert_eq!(
            dir.run(RowAct::OpenTerminal.id()),
            Some(WindowOutcome::OpenTerminal(PathBuf::from("/work")))
        );
        assert_eq!(dir.run(RowAct::OpenBeside.id()), None, "a file's");
        let remote = Subject::Dir(PathBuf::from("ssh://host/srv"));
        assert_eq!(ids(&remote), [RowAct::Open.id()]);
    }

    #[test]
    fn test_a_buffer_goes_to_its_tab_or_is_shown_and_can_be_killed() {
        let buffer = BufferId(7);
        let tab = TabId(3);
        let shown = Subject::Buffer(BufferRow {
            buffer,
            tab: Some(tab),
        });
        assert_eq!(ids(&shown), [RowAct::GoTo.id(), RowAct::KillBuffer.id()]);
        assert_eq!(
            shown.run(RowAct::GoTo.id()),
            Some(WindowOutcome::FocusTab(tab))
        );
        let buried = Subject::Buffer(BufferRow { buffer, tab: None });
        assert_eq!(
            buried.run(RowAct::GoTo.id()),
            Some(WindowOutcome::ShowBuffer(buffer))
        );
        assert_eq!(
            buried.run(RowAct::KillBuffer.id()),
            Some(WindowOutcome::KillBuffer(buffer))
        );
    }

    #[test]
    fn test_only_the_buttons_name_an_icon_and_each_is_bundled() {
        for act in ALL {
            if let Some(icon) = act.button() {
                assert!(
                    crate::icons::name_for(&icon).is_some(),
                    "{act:?}'s button is bundled"
                );
            }
        }
    }
}
