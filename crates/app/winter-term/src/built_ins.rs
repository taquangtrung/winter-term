//! The tools Winter builds in but may switch off, as extensions are: the one
//! place the core names them. Everything else the window knows of them it
//! learns from what they register (see [`winter_model::built_in`]), and only
//! from those enabled, so one disabled leaves no command, tab, key, or work.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use winter_model::built_in::{BuiltIn, FileViewer, OpenCommand, Registrar, TabKind};
use winter_model::editor::{JobReply, JobRequest};
use winter_model::input::table::Listed;

// ========================================================================
// Constants
// ========================================================================

/// Every tool Winter builds in and may switch off.
static BUILT_INS: &[&dyn BuiltIn] = &[
    &winter_monitor::Monitor,
    &winter_hex::Hex,
    &winter_image::Image,
    &winter_pdf::Pdf,
];

/// What the built-in tools registered, read the first time it is asked
/// for, after the extension registry says which are disabled.
static REGISTERED: LazyLock<Registered> =
    LazyLock::new(|| registered(BUILT_INS, crate::extensions::disabled()));

// ========================================================================
// Data Structures
// ========================================================================

/// What the built-in tools registered.
#[derive(Default)]
struct Registered {
    /// All the enabled tools registered.
    enabled: Registrar,
    /// The commands of the tools disabled, known so a key bound to one is
    /// not reported as a mistake: it does nothing until the tool is back.
    switched_off: HashSet<&'static str>,
}

// ========================================================================
// Functions
// ========================================================================

/// What `built_ins` register, but for those `disabled` names, whose commands
/// alone are kept, as switched off.
fn registered(built_ins: &[&dyn BuiltIn], disabled: &HashSet<String>) -> Registered {
    let mut registered = Registered::default();
    for built_in in built_ins {
        let mut registrar = Registrar::default();
        built_in.register(&mut registrar);
        match disabled.contains(built_in.id()) {
            true => registered
                .switched_off
                .extend(registrar.commands().iter().map(|command| command.id)),
            false => registered.enabled.extend(registrar),
        }
    }
    registered
}

/// The id of every built-in tool, enabled or not, in their order.
pub(crate) fn ids() -> impl Iterator<Item = &'static str> {
    BUILT_INS.iter().map(|built_in| built_in.id())
}

/// The commands of the enabled tools.
pub(crate) fn commands() -> &'static [OpenCommand] {
    REGISTERED.enabled.commands()
}

/// Whether `id` is a command of a tool that is disabled.
pub(crate) fn is_switched_off_command(id: &str) -> bool {
    REGISTERED.switched_off.contains(id)
}

/// The kinds of tab the enabled tools open.
pub(crate) fn tabs() -> &'static [TabKind] {
    REGISTERED.enabled.tabs()
}

/// The enabled tools' kind of tab named `name`.
pub(crate) fn tab(name: &str) -> Option<&'static TabKind> {
    tabs().iter().find(|tab| tab.name == name)
}

/// The kinds of tab showing a file the enabled tools open.
pub(crate) fn viewers() -> &'static [FileViewer] {
    REGISTERED.enabled.viewers()
}

/// The enabled tools' kind of tab showing a file named `name`.
pub(crate) fn viewer(name: &str) -> Option<&'static FileViewer> {
    viewers().iter().find(|viewer| viewer.name == name)
}

/// The name and title of the enabled tools' kind of tab named `name`,
/// showing a file or not.
pub(crate) fn kind(name: &str) -> Option<(&'static str, &'static str)> {
    tab(name)
        .map(|tab| (tab.name, tab.title))
        .or_else(|| viewer(name).map(|viewer| (viewer.name, viewer.title)))
}

/// The file at `path` shown in the enabled tool's viewer `name`, for a test
/// to hold one without naming the tool's crate.
#[cfg(test)]
pub(crate) fn open_in(
    name: &str,
    path: std::path::PathBuf,
) -> Box<dyn winter_model::editor::Editor> {
    let viewer = viewer(name).unwrap_or_else(|| panic!("no viewer {name}"));
    (viewer.open)(path, None)
}

/// The enabled tools' viewer claiming the file at `path`, if any does.
pub(crate) fn claiming(path: &std::path::Path) -> Option<&'static FileViewer> {
    viewers().iter().find(|viewer| (viewer.claims)(path))
}

/// The text of each page of the file at `path`, read by the enabled tool
/// claiming it, for project search; `None` where none reads its text, or
/// it will not read.
pub(crate) fn page_text(path: &std::path::Path) -> Option<Vec<Vec<String>>> {
    let read = claiming(path)?.page_text?;
    read(std::fs::read(path).ok()?)
}

/// The icon of the enabled tools' kind of tab named `name`.
pub(crate) fn icon(name: &str) -> Option<&'static str> {
    tab(name)
        .map(|tab| tab.icon)
        .or_else(|| viewer(name).map(|viewer| viewer.icon))
}

/// The key tables of the enabled tools' tabs.
pub(crate) fn key_tables() -> impl Iterator<Item = &'static dyn Listed> {
    let tabs = tabs().iter().map(|tab| tab.key_tables);
    let viewers = viewers().iter().map(|viewer| viewer.key_tables);
    tabs.chain(viewers)
        .flat_map(|tables| tables.iter().copied())
}

/// The reply of the enabled tool that answers `request`, run on the
/// calling thread, or `None` when no enabled tool answers it.
pub(crate) fn run_job(request: &JobRequest, cancel: &AtomicBool) -> Option<JobReply> {
    REGISTERED
        .enabled
        .job_runners()
        .iter()
        .find_map(|run| run(request, cancel))
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// The crates of the built-in tools, as Rust names them.
    const TOOL_CRATES: [&str; 4] = ["winter_monitor", "winter_hex", "winter_image", "winter_pdf"];

    #[test]
    fn test_a_tool_disabled_registers_nothing_but_its_commands_kept_quiet() {
        for built_in in BUILT_INS {
            let id = built_in.id();
            let on = registered(&[*built_in], &HashSet::new());
            let opens = on.enabled.tabs().len() + on.enabled.viewers().len();
            assert!(opens > 0, "{id} opens no tab");
            assert!(on.switched_off.is_empty(), "{id}");

            let off = registered(&[*built_in], &HashSet::from([id.to_string()]));
            assert!(off.enabled.tabs().is_empty(), "{id}: no tab");
            assert!(off.enabled.viewers().is_empty(), "{id}: no file shown");
            assert!(off.enabled.commands().is_empty(), "{id}: no command");
            assert!(off.enabled.job_runners().is_empty(), "{id}: no work");
            let commands: HashSet<_> = on.enabled.commands().iter().map(|c| c.id).collect();
            assert_eq!(
                off.switched_off, commands,
                "{id}: a key to one is no mistake"
            );
        }
    }

    #[test]
    fn test_each_command_opens_a_tab_its_tool_registers() {
        let all = registered(BUILT_INS, &HashSet::new());
        for command in all.enabled.commands() {
            assert!(
                all.enabled
                    .tabs()
                    .iter()
                    .any(|tab| tab.name == command.opens),
                "{} opens {}, which is no tab",
                command.id,
                command.opens
            );
        }
    }

    #[test]
    fn test_the_core_names_a_built_in_tool_only_here() {
        // The core learns of a tool from what it registers; naming its
        // crate anywhere else would keep a part of it when disabled. A test
        // may name one, to build what it checks with.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let is_test = |path: &Path| {
            path.file_name().is_some_and(|name| name == "tests.rs")
                || path.components().any(|part| part.as_os_str() == "tests")
        };
        let this = src.join("built_ins.rs");
        let mut named = Vec::new();
        let mut folders = vec![src];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the sources").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path != this
                    && !is_test(&path)
                    && path.extension().is_some_and(|ext| ext == "rs")
                    && std::fs::read_to_string(&path).is_ok_and(|text| {
                        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
                        TOOL_CRATES.iter().any(|name| code.contains(name))
                    })
                {
                    named.push(path);
                }
            }
        }
        assert!(named.is_empty(), "named outside built_ins.rs: {named:?}");
    }
}
