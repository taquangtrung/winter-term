//! What the user approved each extension installed as a file to reach:
//! kept in Winter's state directory, never beside the extension, each
//! approval for one component, known by its hash. A component not approved,
//! or changed since it was, is not run.
//!
//! ```text
//! approval.example {
//!   hash = "9f2c…"
//!   asked { read = ["~/Notes"], write = ["~/Notes"] }
//!   granted { read = ["~/Notes", "~/Papers"], write = ["~/Notes"] }
//! }
//! ```
//!
//! `asked` is what the component asked when it was approved, so a new one
//! asking the same again is not asked about; `granted` is what it reaches,
//! the user's to narrow or widen.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

use super::package::{GrantKind, Grants};
use crate::config::convert::{Shape, migrate};
use crate::config::document::{deserialize, member, members, read};
use crate::config::schema::{darl_key, darl_string};

// ========================================================================
// Constants
// ========================================================================

/// The block of one approval, by extension id.
const APPROVAL_BLOCK: &str = "approval";

/// The extension the approvals were kept under before Winter's files were
/// Darl, converted the first time they are read.
const OLD_EXTENSION: &str = "kdl";

// ========================================================================
// Data Structures
// ========================================================================

/// Every approval, by extension id.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Approvals {
    list: Vec<Approval>,
}

/// What the user approved one extension to reach.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Approval {
    /// What its component asked when it was approved.
    pub(crate) asked: Grants,
    /// What it reaches.
    pub(crate) granted: Grants,
    /// The hash of the component approved.
    pub(crate) hash: String,
    pub(crate) id: String,
}

/// An approval as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalEntry {
    #[serde(default)]
    asked: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    granted: BTreeMap<String, Vec<String>>,
    hash: String,
}

// ========================================================================
// Approvals
// ========================================================================

impl Approvals {
    /// The approvals kept at `path`: none where there is no file yet. Ones
    /// kept beside it in the old format are converted first.
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        if let Some(said) = migrate(&path.with_extension(OLD_EXTENSION), path, Shape::Approvals) {
            eprintln!("winter: extension approvals: {said}");
        }
        match std::fs::read_to_string(path) {
            Ok(text) => {
                Self::parse(&text).map_err(|why| format!("{} does not read: {why}", path.display()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("{} cannot be read: {error}", path.display())),
        }
    }

    /// Keep these at `path`.
    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("{} cannot be made: {error}", dir.display()))?;
        }
        std::fs::write(path, self.to_darl())
            .map_err(|error| format!("{} cannot be written: {error}", path.display()))
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Approval> {
        self.list.iter().find(|approval| approval.id == id)
    }

    /// Keep `approval`, in place of the one for its extension before.
    pub(crate) fn set(&mut self, approval: Approval) {
        self.remove(&approval.id);
        self.list.push(approval);
        self.list.sort_by(|a, b| a.id.cmp(&b.id));
    }

    /// Forget the approval for `id`; whether there was one.
    pub(crate) fn remove(&mut self, id: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|approval| approval.id != id);
        self.list.len() != before
    }

    fn parse(text: &str) -> Result<Self, String> {
        let said = |problem: crate::config::diagnostics::ConfigProblem| {
            format!("line {}: {}", problem.line, problem.message)
        };
        let root = read(text).map_err(said)?;
        if let Some((name, _)) = members(&root)
            .into_iter()
            .find(|(name, _)| *name != APPROVAL_BLOCK)
        {
            return Err(format!("{name} is not an approval"));
        }
        let mut approvals = Self::default();
        let entries = member(&root, APPROVAL_BLOCK)
            .map(members)
            .unwrap_or_default();
        for (id, entry) in entries {
            let entry: ApprovalEntry = deserialize(&entry.value, text).map_err(said)?;
            approvals.set(Approval {
                asked: grants_of(entry.asked)?,
                granted: grants_of(entry.granted)?,
                hash: entry.hash,
                id: id.to_string(),
            });
        }
        Ok(approvals)
    }

    fn to_darl(&self) -> String {
        let mut out = String::new();
        for approval in &self.list {
            out.push_str(&format!("{APPROVAL_BLOCK}.{} {{\n", darl_key(&approval.id)));
            out.push_str(&format!("  hash = {}\n", darl_string(&approval.hash)));
            out.push_str(&format!("  asked {}\n", grants_block(&approval.asked)));
            out.push_str(&format!("  granted {}\n", grants_block(&approval.granted)));
            out.push_str("}\n");
        }
        out
    }
}

// ========================================================================
// Functions
// ========================================================================

/// The grants an approval's list writes, by the kind each is named for.
fn grants_of(lists: BTreeMap<String, Vec<String>>) -> Result<Grants, String> {
    let mut grants = Grants::default();
    for (kind, values) in lists {
        let kind: GrantKind = kind.parse()?;
        for value in values {
            grants.add(kind, &value);
        }
    }
    Ok(grants)
}

/// `grants` as a block, a list for each kind granted.
fn grants_block(grants: &Grants) -> String {
    let lists: Vec<String> = GrantKind::ALL
        .into_iter()
        .filter(|kind| !grants.of(*kind).is_empty())
        .map(|kind| {
            let values: Vec<String> = grants
                .of(kind)
                .iter()
                .map(|value| darl_string(value))
                .collect();
            format!("{} = [{}]", darl_key(kind.name()), values.join(", "))
        })
        .collect();
    match lists.is_empty() {
        true => "{}".to_string(),
        false => format!("{{ {} }}", lists.join(", ")),
    }
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn approval(id: &str, granted: Grants) -> Approval {
        Approval {
            asked: Grants::default(),
            granted,
            hash: format!("{id}-hash"),
            id: id.to_string(),
        }
    }

    #[test]
    fn test_approvals_written_read_back_the_same() {
        let mut approvals = Approvals::default();
        let mut granted = Grants::default();
        granted.add(GrantKind::Read, "~/Notes");
        granted.add(GrantKind::Read, "/odd \"quoted\" \\ path\nwith a newline");
        granted.add(GrantKind::Run, "server");
        approvals.set(approval("b", granted));
        approvals.set(approval("a", Grants::default()));
        let text = approvals.to_darl();
        assert_eq!(Approvals::parse(&text), Ok(approvals.clone()), "{text}");
        let ids: Vec<&str> = approvals.list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn test_a_path_cannot_write_a_grant_of_its_own() {
        let mut granted = Grants::default();
        granted.add(GrantKind::Read, "x\" }\ngranted { write \"/\"");
        let mut approvals = Approvals::default();
        approvals.set(approval("a", granted));
        let read = Approvals::parse(&approvals.to_darl()).expect("reads");
        assert!(read.get("a").expect("kept").granted.write.is_empty());
    }

    #[test]
    fn test_setting_an_approval_replaces_the_one_before() {
        let mut approvals = Approvals::default();
        approvals.set(approval("a", Grants::default()));
        let mut granted = Grants::default();
        granted.add(GrantKind::Write, "~/Notes");
        approvals.set(approval("a", granted.clone()));
        assert_eq!(approvals.list.len(), 1);
        assert_eq!(approvals.get("a").expect("kept").granted, granted);
        assert!(approvals.remove("a"));
        assert!(!approvals.remove("a"));
    }
}
