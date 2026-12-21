//! The tools Winter builds in but may switch off, as extensions are: the one
//! place the core names them. Everything else the window knows of them it
//! learns from what they register (see [`winter_model::built_in`]), and only
//! from those enabled, so one disabled leaves no command, tab, key, or work.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use winter_model::built_in::{BuiltIn, OpenCommand, Registrar, TabKind};
use winter_model::editor::{JobReply, JobRequest};
use winter_model::input::table::Listed;

// ========================================================================
// Constants
// ========================================================================

/// Every tool Winter builds in and may switch off.
static BUILT_INS: &[&dyn BuiltIn] = &[&winter_monitor::Monitor];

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

/// The key tables of the enabled tools' tabs.
pub(crate) fn key_tables() -> impl Iterator<Item = &'static dyn Listed> {
    tabs().iter().flat_map(|tab| tab.key_tables.iter().copied())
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

    #[test]
    fn test_a_tool_disabled_registers_nothing_but_its_commands_kept_quiet() {
        for built_in in BUILT_INS {
            let id = built_in.id();
            let on = registered(&[*built_in], &HashSet::new());
            assert!(!on.enabled.tabs().is_empty(), "{id} opens no tab");
            assert!(on.switched_off.is_empty(), "{id}");

            let off = registered(&[*built_in], &HashSet::from([id.to_string()]));
            assert!(off.enabled.tabs().is_empty(), "{id}: no tab");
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
        // crate anywhere else would keep a part of it when disabled.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let this = src.join("built_ins.rs");
        let mut named = Vec::new();
        let mut folders = vec![src];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the sources").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    folders.push(path);
                } else if path != this
                    && path.extension().is_some_and(|ext| ext == "rs")
                    && std::fs::read_to_string(&path)
                        .is_ok_and(|text| text.contains("winter_monitor"))
                {
                    named.push(path);
                }
            }
        }
        assert!(named.is_empty(), "named outside built_ins.rs: {named:?}");
    }
}
