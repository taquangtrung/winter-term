//! An extension's package: the `package.darl` its component carries,
//! embedded as it was built (see `winter_wasm::package_of`), saying what it
//! is, what it asks to reach beyond its own directory, and what its
//! commands are called.
//!
//! ```text
//! package {
//!   id = "example"
//!   name = "Example Extension"
//!   version = "0.1.0"
//!   api = 1
//!   namespace = "example"
//!   description = "Notes and tasks"
//!   permissions {
//!     read = ["~/Notes", "~/Documents"]
//!     write = ["~/Notes"]
//!     run = ["some-language-server"]
//!     net = ["api.example.com"]
//!   }
//!   folder = { setting = "folder", ask = "Where should Example keep its notes?" }
//!   commands {
//!     "magic.gtd" = { title = "Magic: Open GTD Tasks" }
//!   }
//! }
//! ```
//!
//! `folder` says the extension keeps the user's files in one folder the
//! user chooses: Winter asks `ask` the first time the extension is used,
//! keeps the answer as its setting `setting`, and lets it read and write
//! that folder. The answer is the user's approval, so it is never asked of
//! the user again, nor kept with the approvals.
//!
//! `api` is the version of this format the package is written in, 1 where
//! it is left out; a later one names what this Winter has no place for, so
//! it is refused by its number rather than by the first word it cannot
//! read. A command is named by its full id, under the package's
//! namespace: its id, unless `namespace` names another, so an extension
//! called one thing may keep the command names its users already bind. No
//! two extensions share a namespace (see `wasm::with_installed`).
//!
//! What it asks is only asked: an extension installed as a file reaches
//! what the user approved (see `approvals`), never what it says of itself.

use std::collections::HashMap;
use std::fmt;
use std::str::FromStr;

use crate::config::diagnostics::ConfigProblem;
use crate::config::document;
use crate::config::schema::present_list;

// ========================================================================
// Constants
// ========================================================================

/// What may stand in an extension's id besides letters and digits: its id
/// names its directory, so nothing that leads out of one.
const ID_PUNCTUATION: [char; 3] = ['-', '_', '.'];

/// The latest version of the package format this Winter reads.
const PACKAGE_API: u32 = 1;

// ========================================================================
// Data Structures
// ========================================================================

/// What a package says of its extension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Package {
    /// What it asks to reach.
    pub(crate) asks: Grants,
    pub(crate) description: Option<String>,
    /// The folder of the user's it keeps its files in, if it keeps any.
    pub(crate) folder: Option<FolderAsk>,
    pub(crate) id: String,
    pub(crate) name: Option<String>,
    /// What the full id of everything it adds starts with: its id, unless
    /// it names another.
    pub(crate) namespace: String,
    /// What its commands are called, by their ids.
    pub(crate) titles: HashMap<String, String>,
    pub(crate) version: Option<String>,
}

/// What an extension may reach beyond its own directory: the hosts it may
/// make web requests of, directories to read, directories to read and
/// write, and the programs it may have Winter run, each as
/// written, a directory's `~` not yet expanded.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Grants {
    pub(crate) net: Vec<String>,
    pub(crate) read: Vec<String>,
    pub(crate) run: Vec<String>,
    pub(crate) write: Vec<String>,
}

/// The folder an extension keeps the user's files in: the question Winter
/// asks for it, and the setting the answer is kept in.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FolderAsk {
    pub(crate) ask: String,
    pub(crate) setting: String,
}

/// One kind of grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GrantKind {
    Net,
    Read,
    Run,
    Write,
}

/// A `package.darl`, as written.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageFile {
    package: PackageEntry,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PackageEntry {
    #[serde(default)]
    api: Option<u32>,
    #[serde(default)]
    commands: Option<HashMap<String, CommandEntry>>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    folder: Option<FolderAsk>,
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
    #[serde(default)]
    permissions: Option<GrantsEntry>,
    #[serde(default)]
    version: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandEntry {
    title: String,
}

#[derive(Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GrantsEntry {
    #[serde(default, deserialize_with = "present_list")]
    net: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_list")]
    read: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_list")]
    run: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present_list")]
    write: Option<Vec<String>>,
}

// ========================================================================
// Package
// ========================================================================

impl Package {
    /// The package `text` writes, or why it does not read.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let said = |problem: ConfigProblem| match is_older_format(text) {
            true => format!(
                "its package is in the format of an older Winter, KDL or Darl 0.0: \
                 rebuild the extension with its package in Darl (line {}: {})",
                problem.line, problem.message
            ),
            false => format!(
                "its package does not read: line {}: {}",
                problem.line, problem.message
            ),
        };
        let read = |text: &str| -> Result<PackageFile, ConfigProblem> {
            let root = document::read(text)?;
            document::deserialize(&root, text)
        };
        let file = read(text).map_err(said)?;
        let package = file.package;
        if let Some(api) = package.api.filter(|api| *api > PACKAGE_API) {
            return Err(format!(
                "its package is written for format {api}, and this Winter reads up to \
                 {PACKAGE_API}: update Winter"
            ));
        }
        if !is_valid_id(&package.id) {
            return Err(format!("its id {:?} cannot name a directory", package.id));
        }
        if let Some(named) = &package.namespace
            && (!is_valid_id(named) || named.contains('.'))
        {
            return Err(format!(
                "its namespace {named:?} is not one word: letters, digits, - and _"
            ));
        }
        let namespace = package.namespace.unwrap_or_else(|| package.id.clone());
        let asks = package.permissions.unwrap_or_default();
        let titles = package.commands.unwrap_or_default();
        let prefix = format!("{namespace}.");
        if let Some(stray) = titles.keys().find(|id| !id.starts_with(&prefix)) {
            return Err(format!(
                "its command {stray:?} is not under its namespace: name it {prefix}…, or \
                 give the package namespace = \"{}\"",
                stray.split('.').next().unwrap_or_default()
            ));
        }
        Ok(Self {
            asks: Grants {
                net: asks.net.unwrap_or_default(),
                read: asks.read.unwrap_or_default(),
                run: asks.run.unwrap_or_default(),
                write: asks.write.unwrap_or_default(),
            },
            description: package.description,
            folder: package.folder,
            id: package.id,
            name: package.name,
            namespace,
            titles: titles
                .into_iter()
                .map(|(id, command)| (id, command.title))
                .collect(),
            version: package.version,
        })
    }

    /// How it is named to the user: its name, else its id, and its version.
    pub(crate) fn heading(&self) -> String {
        let name = self.name.as_deref().unwrap_or(&self.id);
        match &self.version {
            Some(version) => format!("{name} {version} ({})", self.id),
            None => format!("{name} ({})", self.id),
        }
    }
}

// ========================================================================
// Grants
// ========================================================================

impl Grants {
    /// The grants of `kind`.
    pub(crate) fn of(&self, kind: GrantKind) -> &[String] {
        match kind {
            GrantKind::Net => &self.net,
            GrantKind::Read => &self.read,
            GrantKind::Run => &self.run,
            GrantKind::Write => &self.write,
        }
    }

    fn of_mut(&mut self, kind: GrantKind) -> &mut Vec<String> {
        match kind {
            GrantKind::Net => &mut self.net,
            GrantKind::Read => &mut self.read,
            GrantKind::Run => &mut self.run,
            GrantKind::Write => &mut self.write,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        GrantKind::ALL.iter().all(|kind| self.of(*kind).is_empty())
    }

    /// Grant `value` of `kind`; whether it was not granted already.
    pub(crate) fn add(&mut self, kind: GrantKind, value: &str) -> bool {
        let listed = self.of_mut(kind);
        let fresh = !listed.iter().any(|had| had == value);
        if fresh {
            listed.push(value.to_string());
        }
        fresh
    }

    /// Take back `value` of `kind`; whether it was granted.
    pub(crate) fn remove(&mut self, kind: GrantKind, value: &str) -> bool {
        let listed = self.of_mut(kind);
        let before = listed.len();
        listed.retain(|had| had != value);
        listed.len() != before
    }

    /// What these hold that `other` does not.
    pub(crate) fn beyond(&self, other: &Grants) -> Grants {
        let mut beyond = Grants::default();
        for kind in GrantKind::ALL {
            for value in self.of(kind) {
                if !other.of(kind).contains(value) {
                    beyond.add(kind, value);
                }
            }
        }
        beyond
    }

    /// These, with every one of `more` besides.
    pub(crate) fn with(&self, more: &Grants) -> Grants {
        let mut joined = self.clone();
        for kind in GrantKind::ALL {
            for value in more.of(kind) {
                joined.add(kind, value);
            }
        }
        joined
    }

    /// Each grant as a line: its kind, then what it reaches.
    pub(crate) fn lines(&self) -> Vec<String> {
        GrantKind::ALL
            .iter()
            .flat_map(|kind| {
                self.of(*kind)
                    .iter()
                    .map(move |value| format!("{kind}  {value}"))
            })
            .collect()
    }
}

// ========================================================================
// GrantKind
// ========================================================================

impl GrantKind {
    /// Every kind, in the order they are shown.
    pub(crate) const ALL: [GrantKind; 4] = [
        GrantKind::Read,
        GrantKind::Write,
        GrantKind::Run,
        GrantKind::Net,
    ];

    /// Its name, as a package and the command line write it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            GrantKind::Net => "net",
            GrantKind::Read => "read",
            GrantKind::Run => "run",
            GrantKind::Write => "write",
        }
    }
}

impl fmt::Display for GrantKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:<5}", self.name())
    }
}

impl FromStr for GrantKind {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        GrantKind::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(|| format!("{name:?} is no kind of grant: read, write, run, or net"))
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Whether `id` can name an extension's directory: letters, digits, and
/// [`ID_PUNCTUATION`], not starting with a `.`.
fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ID_PUNCTUATION.contains(&c))
}

/// Whether `text`, a package that does not read, looks written for an older
/// Winter: in KDL (`package id="a" {`) or Darl 0.0 (`id "a"`, with no `=`),
/// which this Winter no longer converts.
fn is_older_format(text: &str) -> bool {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#') && !line.starts_with("//"))
        .any(|line| {
            let after = |word: &str| line.strip_prefix(word).filter(|rest| rest.starts_with(' '));
            let kdl_package = after("package")
                .map(str::trim_start)
                .is_some_and(|rest| !rest.starts_with('{') && !rest.starts_with('='));
            let darl_0_id = after("id").is_some_and(|rest| rest.trim_start().starts_with('"'));
            kdl_package || darl_0_id
        })
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_a_package_says_what_it_is_asks_and_calls_its_commands() {
        let text = r#"
package {
  id = "magic"
  name = "Magic Winter"
  version = "0.1.0"
  description = "Productivity suite"
  permissions {
    read = ["~/Notes", "~/Documents"]
    write = ["~/Notes"]
  }
  commands {
    "magic.gtd" = { title = "Magic: Open GTD Tasks" }
  }
}
"#;
        let package = Package::parse(text).expect("reads");
        assert_eq!(package.id, "magic");
        assert_eq!(package.heading(), "Magic Winter 0.1.0 (magic)");
        assert_eq!(package.asks.read, ["~/Notes", "~/Documents"]);
        assert_eq!(package.asks.write, ["~/Notes"]);
        assert!(package.asks.run.is_empty());
        assert_eq!(
            package.titles.get("magic.gtd").map(String::as_str),
            Some("Magic: Open GTD Tasks")
        );
    }

    #[test]
    fn test_a_package_may_keep_its_files_in_a_folder_the_user_chooses() {
        let text =
            "package {\n  id = \"a\"\n  folder = { setting = \"folder\", ask = \"Where?\" }\n}";
        let package = Package::parse(text).expect("reads");
        let folder = package.folder.expect("a folder");
        assert_eq!(
            (folder.setting.as_str(), folder.ask.as_str()),
            ("folder", "Where?")
        );
        assert_eq!(
            Package::parse("package { id = \"a\" }")
                .expect("reads")
                .folder,
            None
        );
        assert!(
            Package::parse("package {\n  id = \"a\"\n  folder = { setting = \"f\" }\n}").is_err(),
            "no ask"
        );
    }

    #[test]
    fn test_the_shipped_packages_read() {
        // Read from the workspace: the files are the extension crates'.
        let ext = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ext");
        for (dir, id) in [
            ("winter-agenda", "agenda"),
            ("winter-antigravity", "antigravity"),
            ("winter-claude", "claude"),
            ("winter-copilot", "copilot"),
            ("winter-docker", "docker"),
            ("winter-simple-ext", "example"),
            ("winter-zai", "zai"),
        ] {
            let text = std::fs::read_to_string(ext.join(dir).join("package.darl")).expect("there");
            assert_eq!(Package::parse(&text).expect(dir).id, id);
        }
    }

    #[test]
    fn test_a_package_naming_what_it_has_no_place_for_is_refused() {
        for text in [
            "package {\n  id = \"a\"\n  bindings { \"C-S-t\" = { action = \"a.b\" } }\n}",
            "package {\n  id = \"a\"\n  permissions { network = true }\n}",
            "read = \"/notes\"",
        ] {
            assert!(Package::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn test_a_package_in_an_older_winter_s_format_says_to_rebuild_it() {
        for older in [
            "package id=\"a\" name=\"A\" {\n    description \"x\"\n}",
            "package {\n  id \"a\"\n}",
        ] {
            let refused = Package::parse(older).expect_err("refused");
            assert!(refused.contains("older Winter"), "{refused}");
        }
        let broken = Package::parse("package {\n  id = \"a\"\n  name = \n}").expect_err("refused");
        assert!(broken.starts_with("its package does not read"), "{broken}");
    }

    #[test]
    fn test_a_package_in_a_later_format_is_refused_by_its_number() {
        assert!(Package::parse("package { id = \"a\", api = 1 }").is_ok());
        let later = format!("package {{ id = \"a\", api = {} }}", PACKAGE_API + 1);
        let refused = Package::parse(&later).expect_err("refused");
        assert!(refused.contains("update Winter"), "{refused}");
    }

    #[test]
    fn test_a_command_titled_outside_its_package_s_id_is_refused() {
        let text = "package {\n  id = \"a\"\n  commands { \"b.go\" = { title = \"Go\" } }\n}";
        let refused = Package::parse(text).expect_err("refused");
        assert!(refused.contains("a."), "{refused}");
        let own = "package {\n  id = \"a\"\n  commands { \"a.go\" = { title = \"Go\" } }\n}";
        assert!(Package::parse(own).is_ok());
    }

    #[test]
    fn test_a_package_may_name_its_commands_under_a_namespace_of_its_own() {
        let text = "package {\n  id = \"notes-suite\"\n  namespace = \"notes\"\n  \
                    commands { \"notes.inbox\" = { title = \"Notes: Open Inbox\" } }\n}";
        let package = Package::parse(text).expect("reads");
        assert_eq!(
            (package.id.as_str(), package.namespace.as_str()),
            ("notes-suite", "notes")
        );
        assert_eq!(
            Package::parse("package { id = \"a\" }")
                .expect("reads")
                .namespace,
            "a",
            "its id where it names none"
        );
        let stray = "package {\n  id = \"notes-suite\"\n  commands { \"notes.inbox\" = { title = \"G\" } }\n}";
        let refused = Package::parse(stray).expect_err("refused");
        assert!(
            refused.contains("namespace = \"notes\""),
            "says how to fix it: {refused}"
        );
        for namespace in ["a.b", "", "a b", "../x"] {
            let text = format!("package {{ id = \"a\", namespace = {namespace:?} }}");
            assert!(Package::parse(&text).is_err(), "{namespace:?}");
        }
    }

    #[test]
    fn test_an_id_that_could_lead_out_of_its_directory_is_refused() {
        for id in ["", "..", "../x", "a/b", ".hidden", "a b"] {
            let text = format!("package {{ id = {id:?} }}");
            assert!(Package::parse(&text).is_err(), "{id:?}");
        }
        assert!(Package::parse("package { id = \"my.ext-2_b\" }").is_ok());
    }

    #[test]
    fn test_grants_beyond_others_are_those_they_lack() {
        let asked = Grants {
            net: Vec::new(),
            read: vec!["~/a".into(), "~/b".into()],
            run: vec!["srv".into()],
            write: Vec::new(),
        };
        let mut granted = Grants::default();
        granted.add(GrantKind::Read, "~/a");
        let beyond = asked.beyond(&granted);
        assert_eq!(beyond.read, ["~/b"]);
        assert_eq!(beyond.run, ["srv"]);
        assert_eq!(granted.with(&beyond).beyond(&asked), Grants::default());
    }
}
