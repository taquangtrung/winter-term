//! The menubar: the menus each title-bar style offers, built from the same
//! command names the palette runs, opened and closed, and the state the
//! menubar shares with the right-click context menu, which lives in
//! [`context`]. Misty's [`Menu`] draws both and follows the pointer and the
//! keys over them (see [`crate::window::frame::menus`]).

pub(in crate::window) mod context;

use std::cell::RefCell;

use crate::render::MenuStyle;
use misty::widgets::{Menu, MenuEntry, MenuItem, PopupSide};

use winter_model::input::{Keymap, format_key};

use crate::window::App;

use self::context::ContextAction;

// ========================================================================
// Constants
// ========================================================================

/// A horizontal separator line.
pub(in crate::window) const SEPARATOR: ItemDef = leaf("-", "-");

const WORKSPACE_ITEMS: &[ItemDef] = &[
    leaf("switch_workspace", "Switch…"),
    leaf("open_recent_workspace", "Open Recent…"),
    SEPARATOR,
    leaf("add_workspace_folder", "Add Folder"),
    leaf("rename_workspace", "Rename…"),
    leaf("remove_workspace", "Remove…"),
];

const SEARCH_ITEMS: &[ItemDef] = &[
    leaf("find_project_file", "Find File in Project"),
    leaf("search_project", "Search Project"),
    leaf("skim_text", "Skim Text"),
    SEPARATOR,
    leaf("search_blocks", "Search Blocks"),
    leaf("quick_select", "Quick Select"),
];

const THEME_ITEMS: &[ItemDef] = &[
    leaf("auto_theme", "Auto"),
    leaf("dark_theme", "Dark"),
    leaf("light_theme", "Light"),
];

const FONT_ITEMS: &[ItemDef] = &[
    leaf("increase_font_size", "Increase"),
    leaf("decrease_font_size", "Decrease"),
    leaf("reset_font_size", "Reset"),
];

const VIEW_ITEMS: &[ItemDef] = &[
    leaf("toggle_left_sidebar", "Left Sidebar"),
    leaf("toggle_right_sidebar", "Right Sidebar"),
    leaf("toggle_bottom_panel", "Bottom Panel"),
    SEPARATOR,
    leaf("split_right", "Split Right"),
    leaf("split_down", "Split Down"),
    leaf("zoom_pane", "Zoom Pane"),
    leaf("close_pane", "Close Pane"),
    SEPARATOR,
    parent("Theme", THEME_ITEMS),
    parent("Font Size", FONT_ITEMS),
    SEPARATOR,
    leaf("toggle_fullscreen", "Full Screen"),
    leaf("reset_layout", "Reset Layout"),
];

const TOOLS_ITEMS: &[ItemDef] = &[
    leaf("git_status", "Git Status"),
    leaf("list_todos", "Todos"),
    SEPARATOR,
    leaf("new_agent", "New Agent…"),
    leaf("show_all_agents", "Show All Agents"),
    SEPARATOR,
    leaf("process_monitor", "Process Monitor"),
    leaf("system_monitor", "Resource Monitor"),
    leaf("ports_monitor", "Port Monitor"),
    leaf("open_notifications", "Notifications"),
];

const TAB_ITEMS: &[ItemDef] = &[
    leaf("rename_tab", "Rename Tab…"),
    leaf("reopen_closed_tab", "Reopen Closed Tab"),
    SEPARATOR,
    leaf("close_tab", "Close Tab"),
    leaf("close_other_tabs", "Close Other Tabs"),
    leaf("close_tabs_to_left", "Close Tabs to the Left"),
    leaf("close_tabs_to_right", "Close Tabs to the Right"),
];

const FOCUS_PANE_ITEMS: &[ItemDef] = &[
    leaf("focus_left", "Focus Left"),
    leaf("focus_down", "Focus Down"),
    leaf("focus_up", "Focus Up"),
    leaf("focus_right", "Focus Right"),
];

const MOVE_TAB_ITEMS: &[ItemDef] = &[
    leaf("move_tab_left", "Move Tab Left"),
    leaf("move_tab_below", "Move Tab Down"),
    leaf("move_tab_above", "Move Tab Up"),
    leaf("move_tab_right", "Move Tab Right"),
];

const HELP_ITEMS: &[ItemDef] = &[
    leaf("available_shortcut_keys", "Available Shortcut Keys"),
    leaf("describe_key", "Describe Key"),
];

pub(in crate::window) const MODERN_ITEMS: &[ItemDef] = &[
    leaf("new_terminal", "New Terminal"),
    leaf("new_window", "New Window"),
    leaf("find_file", "Open File…"),
    leaf("open_working_dir", "Open Directory"),
    parent("Workspace", WORKSPACE_ITEMS),
    SEPARATOR,
    parent("Find & Search", SEARCH_ITEMS),
    parent("View", VIEW_ITEMS),
    parent("Tools", TOOLS_ITEMS),
    parent("Tab", TAB_ITEMS),
    SEPARATOR,
    leaf("open_settings", "Settings"),
    leaf("shortcut_keys", "Shortcut Keys"),
    #[cfg(feature = "wasm-extensions")]
    leaf("manage_extensions", "Extensions"),
    parent("Help", HELP_ITEMS),
];

const MODERN_MENUS: &[MenuDef] = &[MenuDef {
    items: MODERN_ITEMS,
    title: "Menu",
}];

const CLASSIC_MENUS: &[MenuDef] = &[
    MenuDef {
        title: "File",
        items: &[
            leaf("new_terminal", "New Terminal"),
            leaf("new_window", "New Window"),
            SEPARATOR,
            leaf("find_file", "Open File…"),
            leaf("open_working_dir", "Open Directory"),
            leaf("open_scratchpad", "Open Scratchpad"),
            SEPARATOR,
            parent("Workspace", WORKSPACE_ITEMS),
            SEPARATOR,
            leaf("close_tab", "Close Tab"),
            leaf("reopen_closed_tab", "Reopen Closed Tab"),
            leaf("close_pane", "Close Pane"),
            SEPARATOR,
            leaf("open_settings", "Settings"),
            leaf("shortcut_keys", "Shortcut Keys"),
            #[cfg(feature = "wasm-extensions")]
            leaf("manage_extensions", "Extensions"),
        ],
    },
    MenuDef {
        title: "Edit",
        items: &[
            leaf("search_project", "Search Project"),
            leaf("skim_text", "Skim Text"),
            SEPARATOR,
            leaf("search_blocks", "Search Blocks"),
            leaf("quick_select", "Quick Select"),
            leaf("yank_block", "Yank Block Source"),
            leaf("toggle_fold", "Toggle Fold"),
        ],
    },
    MenuDef {
        title: "View",
        items: &[
            leaf("toggle_left_sidebar", "Left Sidebar"),
            leaf("toggle_right_sidebar", "Right Sidebar"),
            leaf("toggle_bottom_panel", "Bottom Panel"),
            SEPARATOR,
            parent("Theme", THEME_ITEMS),
            parent("Font Size", FONT_ITEMS),
            SEPARATOR,
            leaf("toggle_fullscreen", "Full Screen"),
            leaf("reset_layout", "Reset Layout"),
        ],
    },
    MenuDef {
        title: "Tools",
        items: TOOLS_ITEMS,
    },
    MenuDef {
        title: "Window",
        items: &[
            leaf("split_right", "Split Right"),
            leaf("split_down", "Split Down"),
            leaf("zoom_pane", "Zoom Pane"),
            leaf("close_pane", "Close Pane"),
            SEPARATOR,
            parent("Focus Pane", FOCUS_PANE_ITEMS),
            parent("Move Tab", MOVE_TAB_ITEMS),
            SEPARATOR,
            leaf("rename_tab", "Rename Tab…"),
            leaf("close_other_tabs", "Close Other Tabs"),
            leaf("close_tabs_to_left", "Close Tabs to the Left"),
            leaf("close_tabs_to_right", "Close Tabs to the Right"),
        ],
    },
    MenuDef {
        title: "Help",
        items: HELP_ITEMS,
    },
];

// ========================================================================
// Data Structures
// ========================================================================

/// What the menubar and the right-click context menu currently have open.
#[derive(Default)]
pub(in crate::window) struct MenuState {
    /// The right-click context menu, its items numbered by their place in
    /// `context_actions`, or `None` while closed.
    /// Behind a cell, so the window's tree can draw it.
    pub(in crate::window) context: Option<RefCell<Menu<usize>>>,
    /// What each context-menu item runs, parallel to its entries.
    pub(in crate::window) context_actions: Vec<ContextAction>,
    /// The open menubar menu, its items naming the commands they run, or
    /// `None` while closed.
    /// Behind a cell, so the window's tree can draw it.
    pub(in crate::window) dropdown: Option<RefCell<Menu<&'static str>>>,
    /// The open menu (index into the tabbar's menu list), whose title is lit,
    /// or `None`.
    pub(in crate::window) open: Option<usize>,
}

/// A menu line: its display `label` and the `command` dispatched by
/// [`App::run_command`], shown with the keys the keymap binds that command
/// to, if any. An item with `children` is a submenu parent that opens a child
/// panel on hover instead of running a command.
pub(in crate::window) struct ItemDef {
    pub(in crate::window) children: &'static [ItemDef],
    pub(in crate::window) command: &'static str,
    pub(in crate::window) label: &'static str,
}

/// One menu: a `title` (shown only in the classic menubar) and its items.
pub(in crate::window) struct MenuDef {
    pub(in crate::window) items: &'static [ItemDef],
    pub(in crate::window) title: &'static str,
}

// ========================================================================
// Functions
// ========================================================================

/// A command leaf: no children.
pub(in crate::window) const fn leaf(command: &'static str, label: &'static str) -> ItemDef {
    ItemDef {
        children: &[],
        command,
        label,
    }
}

/// A submenu parent: a label and its children, with no command of its own.
pub(in crate::window) const fn parent(
    label: &'static str,
    children: &'static [ItemDef],
) -> ItemDef {
    ItemDef {
        children,
        command: "",
        label,
    }
}

/// The menus for a given style.
pub(in crate::window) fn menu_defs(style: MenuStyle) -> &'static [MenuDef] {
    match style {
        MenuStyle::Classic => CLASSIC_MENUS,
        MenuStyle::Modern => MODERN_MENUS,
    }
}

/// How a menu shows the keys an entry types: run together when each is one
/// character (`gg`, `"+y`), apart when any is a chord (`C-c C-k`).
pub(in crate::window) fn keys_label(keys: &[winter_model::input::Key]) -> String {
    let names: Vec<String> = keys.iter().map(format_key).collect();
    let separator = match names.iter().all(|name| name.chars().count() == 1) {
        true => "",
        false => " ",
    };
    names.join(separator)
}

/// Misty's entries for `items`: a separator for `-`, a submenu for a parent,
/// and an item naming its command for a leaf, beside the keys `keymap` binds
/// that command to (none for a command it leaves unbound). A leaf whose
/// command is gone, a disabled tool's, is left out.
fn entries_of(items: &'static [ItemDef], keymap: &Keymap) -> Vec<MenuEntry<&'static str>> {
    items
        .iter()
        .filter(|item| {
            !item.children.is_empty()
                || item.label == SEPARATOR.label
                || crate::window::commands::command_label(item.command).is_some()
        })
        .map(|item| {
            if item.label == SEPARATOR.label {
                return MenuEntry::Separator;
            }
            let entry = MenuItem::new(item.command, item.label);
            let entry = match item.children.is_empty() {
                true => entry,
                false => entry.with_submenu(entries_of(item.children, keymap)),
            };
            let shortcut = match item.children.is_empty() {
                true => keymap.chord_hint(item.command),
                false => String::new(),
            };
            match shortcut.is_empty() {
                true => entry.into(),
                false => entry.with_accelerator(shortcut).into(),
            }
        })
        .collect()
}

// ========================================================================
// App: menus
// ========================================================================

impl App {
    /// Toggle the dropdown for menu `index` open or closed, dropping it from
    /// its title (or the hamburger button).
    pub(in crate::window) fn toggle_menu(&mut self, index: usize) {
        if self.parts.menus.open == Some(index) {
            self.close_menu();
            return;
        }
        let Some(def) = menu_defs(self.config.menu_style).get(index) else {
            return;
        };
        self.close_context_menu();
        self.parts.menus.open = Some(index);
        let anchor = self.menu_anchor(index).unwrap_or_default();
        // Built from the keymap as it opens, so it names the keys in force.
        let mut menu = Menu::new(entries_of(def.items, &self.keymap));
        menu.open(anchor, PopupSide::Below);
        self.parts.menus.dropdown = Some(RefCell::new(menu));
        self.dirty = true;
    }

    /// Rebuild the open dropdown, if one is, so the keys it shows follow a
    /// keymap just changed.
    pub(in crate::window) fn refresh_menu(&mut self) {
        if let Some(index) = self.parts.menus.open {
            self.close_menu();
            self.toggle_menu(index);
        }
    }

    /// Close any open dropdown (and its submenu).
    pub(in crate::window) fn close_menu(&mut self) {
        if self.parts.menus.open.is_some() {
            self.parts.menus.open = None;
            self.parts.menus.dropdown = None;
            self.dirty = true;
        }
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use crate::render::MenuStyle;

    use crate::window::App;

    use super::*;

    #[test]
    fn test_modern_has_one_menu_classic_has_several() {
        assert_eq!(menu_defs(MenuStyle::Modern).len(), 1);
        assert!(menu_defs(MenuStyle::Classic).len() >= 4);
    }

    #[test]
    fn test_leaves_dispatch_a_command_and_parents_open_submenus() {
        fn check(items: &[ItemDef]) {
            for item in items {
                if item.children.is_empty() {
                    if item.label != "-" {
                        assert!(!item.command.is_empty(), "{} has empty command", item.label);
                    }
                } else {
                    // A submenu parent opens a child panel; it has no command.
                    assert!(
                        item.command.is_empty(),
                        "parent {} should not dispatch",
                        item.label
                    );
                    check(item.children);
                }
            }
        }
        for style in [MenuStyle::Modern, MenuStyle::Classic] {
            for menu in menu_defs(style) {
                assert!(!menu.items.is_empty(), "{} has no items", menu.title);
                check(menu.items);
            }
        }
    }

    #[test]
    fn test_every_menu_leaf_is_a_known_command() {
        fn check(items: &[ItemDef]) {
            for item in items {
                if item.children.is_empty() {
                    if item.label != SEPARATOR.label {
                        let known = crate::window::commands::all()
                            .any(|builtin| builtin.id == item.command);
                        assert!(
                            known,
                            "unknown command {:?} for {:?}",
                            item.command, item.label
                        );
                    }
                } else {
                    check(item.children);
                }
            }
        }
        for style in [MenuStyle::Modern, MenuStyle::Classic] {
            for menu in menu_defs(style) {
                check(menu.items);
            }
        }
    }

    #[test]
    fn test_a_parent_opens_its_children_and_a_leaf_runs_its_command() {
        let mut app = App::new();
        app.toggle_menu(0);
        let menu = app.parts.menus.dropdown.as_mut().expect("open").get_mut();
        menu.move_highlight(1);
        assert_eq!(menu.highlighted(), Some("new_terminal"));
        // The highlight passes over the separators.
        let view = MODERN_ITEMS
            .iter()
            .filter(|item| item.label != SEPARATOR.label)
            .position(|item| item.label == "View")
            .expect("View");
        menu.move_highlight(view as isize);
        assert!(menu.open_submenu(), "View holds a submenu");
        assert_eq!(menu.choose(), Some("toggle_left_sidebar"));
    }

    #[test]
    fn test_a_shortcut_names_the_keys_the_user_bound_and_none_when_unbound() {
        let mut bindings = HashMap::new();
        bindings.insert("F5".to_string(), "new_terminal".to_string());
        let keymap = Keymap::from_config(Some(&bindings), None);
        let entries = entries_of(MODERN_ITEMS, &keymap);
        let entry = |command: &'static str, label: &str| {
            let at = MODERN_ITEMS
                .iter()
                .position(|item| item.command == command)
                .expect("in the menu");
            (entries[at].clone(), MenuItem::new(command, label))
        };
        let (new_terminal, item) = entry("new_terminal", "New Terminal");
        assert_eq!(new_terminal, item.with_accelerator("F5").into());
        let tab_entries = entries_of(TAB_ITEMS, &keymap);
        let at = TAB_ITEMS
            .iter()
            .position(|item| item.command == "rename_tab")
            .expect("in Tab submenu");
        assert_eq!(
            tab_entries[at],
            MenuItem::new("rename_tab", "Rename Tab…").into(),
            "an unbound command shows no keys"
        );
    }

    #[test]
    fn test_an_open_menu_is_rebuilt_when_the_keymap_changes() {
        let mut app = App::new();
        app.toggle_menu(0);
        app.refresh_menu();
        assert_eq!(app.parts.menus.open, Some(0), "still open, rebuilt");
        assert!(app.parts.menus.dropdown.is_some());
    }

    #[test]
    fn test_toggle_menu_opens_then_closes() {
        let mut app = App::new();
        app.toggle_menu(0);
        assert_eq!(app.parts.menus.open, Some(0));
        app.toggle_menu(0);
        assert_eq!(app.parts.menus.open, None);
    }
}
